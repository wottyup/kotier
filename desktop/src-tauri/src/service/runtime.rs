use super::*;
use std::sync::{atomic::{AtomicBool, Ordering}, mpsc};
use windows_service::{define_windows_service, service::{ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType}, service_control_handler::{self, ServiceControlHandlerResult}, service_dispatcher};

define_windows_service!(service_main_ffi, service_main);

struct Host {
    engine: Arc<crate::Engine>,
    config: Mutex<ServiceConfig>,
    changes: Mutex<()>,
    error: Mutex<Option<String>>,
    room: Mutex<Option<Value>>,
}

pub fn run() -> Result<(), String> { service_dispatcher::start(NAME, service_main_ffi).map_err(|error| error.to_string()) }

fn report(handle: &windows_service::service_control_handler::ServiceStatusHandle, state: ServiceState, error: bool) -> Result<(), String> {
    handle.set_service_status(ServiceStatus { service_type: ServiceType::OWN_PROCESS, current_state: state,
        controls_accepted: if state == ServiceState::Running { ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN } else { ServiceControlAccept::empty() },
        exit_code: ServiceExitCode::Win32(if error { 1 } else { 0 }), checkpoint: if matches!(state, ServiceState::StartPending | ServiceState::StopPending) { 1 } else { 0 },
        wait_hint: if matches!(state, ServiceState::StartPending | ServiceState::StopPending) { Duration::from_secs(25) } else { Duration::ZERO }, process_id: None,
    }).map_err(|error| error.to_string())
}

fn service_main(_: Vec<std::ffi::OsString>) {
    let (shutdown, receiver) = mpsc::channel();
    let handle = service_control_handler::register(NAME, move |control| match control {
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        ServiceControl::Stop | ServiceControl::Shutdown => { let _ = shutdown.send(()); ServiceControlHandlerResult::NoError }
        _ => ServiceControlHandlerResult::NotImplemented,
    });
    let Ok(handle) = handle else { return; };
    let _ = report(&handle, ServiceState::StartPending, false);
    let result = serve(&handle, receiver);
    if let Err(error) = &result {
        if let Ok(path) = directory() { let _ = fs::write(path.join("last-error.txt"), error); }
    }
    let _ = report(&handle, ServiceState::Stopped, result.is_err());
    // End any blocked worker threads as well; the child watchdog closes its core.
    std::process::exit(if result.is_err() { 1 } else { 0 });
}

fn serve(handle: &windows_service::service_control_handler::ServiceStatusHandle, shutdown: mpsc::Receiver<()>) -> Result<(), String> {
    let config = load_config()?;
    if config.owner.is_empty() { return Err("网络服务缺少所属用户".into()); }
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let host = Arc::new(Host { engine: Arc::new(crate::Engine::new(executable.with_file_name("easytier_ffi.dll"))), config: Mutex::new(config.clone()), changes: Mutex::new(()), error: Mutex::new(None), room: Mutex::new(None) });
    let stopping = Arc::new(AtomicBool::new(false));
    let mut listener = pipe::listener(&config.owner, true)?;
    report(handle, ServiceState::Running, false)?;
    let startup = Arc::clone(&host);
    std::thread::spawn(move || {
        if let Ok(_guard) = startup.changes.lock() { let _ = restore(&startup); }
    });
    let clients = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut next_retry = Instant::now() + Duration::from_secs(30);
    loop {
        match shutdown.try_recv() { Ok(_) | Err(mpsc::TryRecvError::Disconnected) => break, Err(mpsc::TryRecvError::Empty) => {} }
        if pipe::connected(&listener)? {
            let client = listener;
            listener = pipe::listener(&config.owner, false)?;
            if clients.load(Ordering::Relaxed) < 14 {
                clients.fetch_add(1, Ordering::Relaxed);
                let host = Arc::clone(&host); let stopping = Arc::clone(&stopping); let clients = Arc::clone(&clients);
                std::thread::spawn(move || {
                    let _ = connection(&host, client, &stopping);
                    clients.fetch_sub(1, Ordering::Relaxed);
                });
            }
        }
        if Instant::now() >= next_retry {
            next_retry = Instant::now() + Duration::from_secs(30);
            let recovery = Arc::clone(&host);
            std::thread::spawn(move || {
                if let Ok(_guard) = recovery.changes.try_lock() {
                    // Keep SCM stop handling independent of a slow or blocked core.
                    if recovery.engine.collect().is_err() {
                        if let Ok(Some(handle)) = recovery.engine.remote_abort_handle() {
                            if handle.abort().is_ok() { let _ = recovery.engine.clear_stopped_remote(&handle); }
                        }
                    }
                    let _ = restore(&recovery);
                }
            });
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    stopping.store(true, Ordering::Relaxed);
    report(handle, ServiceState::StopPending, false)?;
    let shutdown_engine = Arc::clone(&host.engine);
    let (done, completed) = mpsc::channel();
    std::thread::spawn(move || {
        if let Ok(names) = shutdown_engine.active_instances() {
            for name in names {
                let _ = tauri::async_runtime::block_on(crate::stop_engine(Arc::clone(&shutdown_engine), name));
            }
        }
        let _ = done.send(());
    });
    let _ = completed.recv_timeout(Duration::from_secs(16));
    // This path must never wait for status/FFI locks before ending the owned core.
    host.engine.shutdown_remote()?;
    Ok(())
}

fn restore(host: &Host) -> Result<(), String> {
    let config = host.config.lock().map_err(|_| "服务配置不可用")?.clone();
    let active = host.engine.active_instances()?;
    let helper_alive = host.engine.remote_abort_handle()?.is_some_and(|handle| !handle.has_exited());
    let mut failures = Vec::new();
    for name in &config.desired {
        if helper_alive && active.contains(name) { continue; }
        if let Some(profile) = config.profiles.iter().find(|profile| crate::config::field(profile, "instance_name") == name) {
            if let Err(error) = host.engine.start(&crate::config::to_toml(profile)) { failures.push(error); }
        }
    }
    let error = if failures.is_empty() { None } else { Some(failures.join("；")) };
    *host.error.lock().map_err(|_| "服务状态不可用")? = error.clone();
    error.map_or(Ok(()), Err)
}

fn connection(host: &Arc<Host>, mut channel: fs::File, stopping: &AtomicBool) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(25);
    let request = pipe::receive(&mut channel, deadline, Some(stopping))?;
    let result = action(host, request);
    let response = match result { Ok(value) => json!({ "result": value }), Err(error) => json!({ "error": error }) };
    pipe::send(&mut channel, &response, Instant::now() + Duration::from_secs(3), Some(stopping))
}

fn action(host: &Arc<Host>, request: Value) -> Result<Value, String> {
    let command = request.get("command").and_then(Value::as_str).ok_or("缺少网络服务指令")?;
    let value = request.get("value").cloned().unwrap_or(Value::Null);
    match command {
        "snapshot" => {
            let runtime = host.engine.collect()?;
            Ok(json!({ "runtime": runtime, "core_available": host.engine.available(), "resume_error": host.error.lock().map_err(|_| "服务状态不可用")?.clone(), "one_click": host.room.lock().map_err(|_| "联机状态不可用")?.clone() }))
        }
        "instances" => Ok(json!(host.engine.active_instances()?)),
        "activate" => {
            let _guard = host.changes.lock().map_err(|_| "服务设置不可用")?;
            let mut next: ServiceConfig = serde_json::from_value(value).map_err(|error| error.to_string())?;
            let mut stored = host.config.lock().map_err(|_| "服务配置不可用")?;
            if stored.owner != next.owner { return Err("网络服务所属用户不匹配".into()); }
            next.desired.retain(|name| next.profiles.iter().any(|profile| crate::config::field(profile, "instance_name") == name));
            save_config(&next)?;
            *stored = next;
            drop(stored);
            restore(host)?;
            Ok(Value::Null)
        }
        "start" => {
            let _guard = host.changes.lock().map_err(|_| "服务设置不可用")?;
            if host.engine.active_instances()?.contains(&"QtET-OneClick".to_owned()) { return Err("请先关闭联机房间，再运行其他网络".into()); }
            let name = crate::config::field(&value, "instance_name").to_owned();
            if name.is_empty() || crate::config::field(&value, "network_name").trim().is_empty() { return Err("网络配置不完整".into()); }
            host.engine.start(&crate::config::to_toml(&value))?;
            let mut config = host.config.lock().map_err(|_| "服务配置不可用")?;
            config.profiles.retain(|profile| crate::config::field(profile, "instance_name") != name);
            config.profiles.push(value);
            if !config.desired.contains(&name) { config.desired.push(name); }
            save_config(&config)?;
            *host.error.lock().map_err(|_| "服务状态不可用")? = None;
            Ok(Value::Null)
        }
        "start_room" => {
            let _guard = host.changes.lock().map_err(|_| "服务设置不可用")?;
            if !host.engine.active_instances()?.is_empty() { return Err("请先停止其他网络实例，再使用联机房间".into()); }
            if crate::config::field(&value, "instance_name") != "QtET-OneClick" { return Err("联机房间配置无效".into()); }
            let mode = crate::config::field(&value, "hostname");
            if mode != "host" && mode != "guest" { return Err("联机房间模式无效".into()); }
            let network = crate::config::field(&value, "network_name");
            let code = crate::connection::encode(network, crate::config::field(&value, "network_secret"))?;
            host.engine.start(&crate::config::to_toml(&value))?;
            *host.room.lock().map_err(|_| "联机状态不可用")? = Some(json!({ "mode": mode, "network": network, "code": code }));
            Ok(Value::Null)
        }
        "stop" => {
            let _guard = host.changes.lock().map_err(|_| "服务设置不可用")?;
            let name = value.as_str().ok_or("缺少网络实例")?;
            let all_stopped = tauri::async_runtime::block_on(crate::stop_engine(Arc::clone(&host.engine), name.into()))?;
            let mut config = host.config.lock().map_err(|_| "服务配置不可用")?;
            if all_stopped { config.desired.clear(); } else { config.desired.retain(|item| item != name); }
            if all_stopped || name == "QtET-OneClick" { *host.room.lock().map_err(|_| "联机状态不可用")? = None; }
            save_config(&config)?;
            *host.error.lock().map_err(|_| "服务状态不可用")? = None;
            Ok(json!(all_stopped))
        }
        "save" => {
            let _guard = host.changes.lock().map_err(|_| "服务设置不可用")?;
            let name = crate::config::field(&value, "instance_name");
            let mut config = host.config.lock().map_err(|_| "服务配置不可用")?;
            config.profiles.retain(|profile| crate::config::field(profile, "instance_name") != name);
            config.profiles.push(value);
            save_config(&config)?;
            Ok(Value::Null)
        }
        "delete" => {
            let _guard = host.changes.lock().map_err(|_| "服务设置不可用")?;
            let name = value.as_str().ok_or("缺少网络实例")?;
            if host.engine.active_instances()?.iter().any(|item| item == name) { return Err("请先停止网络，再删除配置".into()); }
            let mut config = host.config.lock().map_err(|_| "服务配置不可用")?;
            config.profiles.retain(|profile| crate::config::field(profile, "instance_name") != name);
            config.desired.retain(|item| item != name);
            save_config(&config)?;
            Ok(Value::Null)
        }
        _ => Err("未知的网络服务指令".into()),
    }
}
