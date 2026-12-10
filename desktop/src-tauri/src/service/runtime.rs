use super::*;
use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
#[cfg(not(test))]
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::{atomic::{AtomicBool, AtomicU64, Ordering}, mpsc, MutexGuard, TryLockError};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use windows_service::{define_windows_service, service::{ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType}, service_control_handler::{self, ServiceControlHandlerResult}, service_dispatcher};

define_windows_service!(service_main_ffi, service_main);

struct Host {
    engine: Arc<crate::Engine>,
    config: Mutex<ServiceConfig>,
    changes: Mutex<()>,
    recovery: Mutex<()>,
    network_revision: AtomicU64,
    network_stopped: AtomicBool,
    error: Mutex<Option<String>>,
    room: Mutex<Option<Value>>,
    last_peer_rx: Mutex<HashMap<String, HashMap<u64, u128>>>,
    unhealthy_since: Mutex<HashMap<String, Instant>>,
    last_recovery_attempt: Mutex<HashMap<String, Instant>>,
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
    // SCM starts services in System32; keep relative core resources beside the host.
    std::env::set_current_dir(executable.parent().ok_or("找不到网络服务目录")?).map_err(|error| error.to_string())?;
    let host = Arc::new(Host { engine: Arc::new(crate::Engine::new(executable.with_file_name("easytier_ffi.dll"))), config: Mutex::new(config.clone()), changes: Mutex::new(()), recovery: Mutex::new(()), network_revision: AtomicU64::new(0), network_stopped: AtomicBool::new(config.desired.is_empty()), error: Mutex::new(None), room: Mutex::new(None), last_peer_rx: Mutex::new(HashMap::new()), unhealthy_since: Mutex::new(HashMap::new()), last_recovery_attempt: Mutex::new(HashMap::new()) });
    let stopping = Arc::new(AtomicBool::new(false));
    let mut listener = pipe::listener(&config.owner, true)?;
    report(handle, ServiceState::Running, false)?;
    let startup = Arc::clone(&host);
    std::thread::spawn(move || {
        if let Ok(_guard) = startup.changes.lock() { let _ = restore(&startup); }
    });
    let clients = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut next_retry = Instant::now() + Duration::from_secs(15);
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
            next_retry = Instant::now() + Duration::from_secs(15);
            let recovery = Arc::clone(&host);
            std::thread::spawn(move || {
                let Ok(_recovery_guard) = recovery.recovery.try_lock() else { return; };
                let network_revision = recovery.network_revision.load(Ordering::SeqCst);
                // Keep status collection and active probes outside the network-change lock so
                // a user can always stop the network while a peer is slow or unavailable.
                let runtime = recovery.engine.collect().unwrap_or_default();
                let config = match recovery.config.lock() { Ok(config) => config.clone(), Err(_) => return };
                let mut peer_health = HashMap::new();
                for name in &config.desired {
                    let Some(profile) = config.profiles.iter().find(|profile| crate::config::field(profile, "instance_name") == name) else { continue; };
                    if profile.get("no_tun").and_then(Value::as_bool).unwrap_or(false) { continue; }
                    if let Some(info) = runtime.get(name) {
                        let previous_rx = recovery.last_peer_rx.lock().ok().and_then(|state| state.get(name).cloned());
                        let (healthy, current_rx) = probe_data_plane(info, previous_rx.as_ref());
                        if let Ok(mut state) = recovery.last_peer_rx.lock() { state.insert(name.clone(), current_rx); }
                        if let Some(healthy) = healthy {
                            peer_health.insert(name.clone(), healthy);
                        }
                    }
                }
                if recovery.network_revision.load(Ordering::SeqCst) != network_revision { return; }
                if config.desired.is_empty() { return; }
                if let Ok(_guard) = recovery.changes.try_lock() {
                    if recovery.network_revision.load(Ordering::SeqCst) == network_revision {
                        let _ = restore_with_runtime(&recovery, runtime, Some(&peer_health), Some(network_revision));
                    }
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
    let runtime = host.engine.collect()?;
    restore_with_runtime(host, runtime, None, None)
}

fn restore_with_runtime(host: &Host, runtime: serde_json::Map<String, Value>, peer_health: Option<&HashMap<String, bool>>, expected_revision: Option<u64>) -> Result<(), String> {
    if expected_revision.is_some_and(|revision| host.network_revision.load(Ordering::SeqCst) != revision) { return Ok(()); }
    let config = host.config.lock().map_err(|_| "服务配置不可用")?.clone();
    let mut unhealthy = host.unhealthy_since.lock().map_err(|_| "网络恢复状态不可用")?;
    unhealthy.retain(|name, _| config.desired.contains(name));
    let mut recovery_attempts = host.last_recovery_attempt.lock().map_err(|_| "网络恢复状态不可用")?;
    recovery_attempts.retain(|name, _| config.desired.contains(name));
    let mut failures = Vec::new();
    for name in &config.desired {
        if expected_revision.is_some_and(|revision| host.network_revision.load(Ordering::SeqCst) != revision) { return Ok(()); }
        if host.network_stopped.load(Ordering::SeqCst) { return Ok(()); }
        let active = host.engine.active_instances()?;
        let helper_alive = host.engine.remote_abort_handle()?.is_some_and(|handle| !handle.has_exited());
        if helper_alive && active.contains(name) {
            let core_healthy = runtime.get(name).is_some_and(|info| info.get("running").and_then(Value::as_bool) == Some(true) && info.get("error_msg").and_then(Value::as_str).is_none_or(str::is_empty));
            let data_plane_healthy = peer_health.and_then(|health| health.get(name)).copied();
            let heartbeat_stalled = runtime.get(name).and_then(|info| info.get("core_heartbeat_age_ms")).and_then(Value::as_u64).is_some_and(|age| age > 15_000);
            let healthy = core_healthy && !heartbeat_stalled && data_plane_healthy.unwrap_or(true);
            if healthy {
                if unhealthy.remove(name).is_some() { recovery_log(&format!("network instance {name}: connectivity restored")); }
                recovery_attempts.remove(name);
                continue;
            }
            // Require a sustained failure; do not restart for a single lost ping.
            let since = unhealthy.entry(name.clone()).or_insert_with(Instant::now);
            // A stalled runtime heartbeat is independent of peer availability or
            // ICMP filtering. It already proves that the core stopped scheduling.
            let failure_grace = Duration::from_secs(if heartbeat_stalled { 15 } else { 60 });
            if since.elapsed() < failure_grace { continue; }
            if peer_health.is_some() && recovery_attempts.get(name).is_some_and(|attempt| attempt.elapsed() < Duration::from_secs(90)) { continue; }
            if peer_health.is_some() { recovery_attempts.insert(name.clone(), Instant::now()); }
            drop(recovery_attempts);
            drop(unhealthy);
            recovery_log(&format!("network instance {name}: {}; restarting EasyTier", if heartbeat_stalled { "network runtime heartbeat stopped" } else { "sustained core or data-plane failure" }));
            let result = restart_service_core(host, &config, expected_revision);
            match &result {
                Ok(()) => recovery_log(&format!("network instance {name}: restart completed; waiting for peers to reconnect")),
                Err(error) => recovery_log(&format!("network instance {name}: recovery failed: {error}")),
            }
            *host.error.lock().map_err(|_| "服务状态不可用")? = result.as_ref().err().cloned();
            return result;
        }
        if expected_revision.is_some_and(|revision| host.network_revision.load(Ordering::SeqCst) != revision) { return Ok(()); }
        if let Some(profile) = config.profiles.iter().find(|profile| crate::config::field(profile, "instance_name") == name) {
            if peer_health.is_some() && recovery_attempts.get(name).is_some_and(|attempt| attempt.elapsed() < Duration::from_secs(90)) { continue; }
            unhealthy.insert(name.clone(), Instant::now());
            recovery_attempts.insert(name.clone(), Instant::now());
            recovery_log(&format!("network instance {name}: starting saved configuration"));
            if let Err(error) = host.engine.start(&crate::config::to_toml(profile)) {
                recovery_log(&format!("network instance {name}: saved configuration start failed: {error}"));
                failures.push(error);
            }
        }
    }
    let error = if failures.is_empty() { None } else { Some(failures.join("；")) };
    *host.error.lock().map_err(|_| "服务状态不可用")? = error.clone();
    error.map_or(Ok(()), Err)
}

fn restart_service_core(host: &Host, config: &ServiceConfig, expected_revision: Option<u64>) -> Result<(), String> {
    if expected_revision.is_some_and(|revision| host.network_revision.load(Ordering::SeqCst) != revision) || host.network_stopped.load(Ordering::SeqCst) { return Ok(()); }
    let handle = host.engine.remote_abort_handle()?.ok_or("网络核心后台已退出")?;
    handle.signal_abort()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    while !handle.has_exited() && Instant::now() < deadline {
        if expected_revision.is_some_and(|revision| host.network_revision.load(Ordering::SeqCst) != revision) || host.network_stopped.load(Ordering::SeqCst) { return Ok(()); }
        std::thread::sleep(Duration::from_millis(25));
    }
    if !handle.has_exited() { handle.abort()?; }
    if expected_revision.is_some_and(|revision| host.network_revision.load(Ordering::SeqCst) != revision) || host.network_stopped.load(Ordering::SeqCst) { return Ok(()); }
    host.engine.clear_stopped_remote(&handle)?;
    if expected_revision.is_some_and(|revision| host.network_revision.load(Ordering::SeqCst) != revision) || host.network_stopped.load(Ordering::SeqCst) { return Ok(()); }
    let mut failures = Vec::new();
    for name in &config.desired {
        if expected_revision.is_some_and(|revision| host.network_revision.load(Ordering::SeqCst) != revision) || host.network_stopped.load(Ordering::SeqCst) { return Ok(()); }
        if let Some(profile) = config.profiles.iter().find(|profile| crate::config::field(profile, "instance_name") == name) {
            if let Err(error) = host.engine.start(&crate::config::to_toml(profile)) { failures.push(error); }
        }
    }
    if expected_revision.is_some_and(|revision| host.network_revision.load(Ordering::SeqCst) != revision) || host.network_stopped.load(Ordering::SeqCst) { return Ok(()); }
    host.unhealthy_since.lock().map_err(|_| "网络恢复状态不可用")?.clear();
    host.last_peer_rx.lock().map_err(|_| "网络检测状态不可用")?.clear();
    host.network_stopped.store(false, Ordering::SeqCst);
    let error = if failures.is_empty() { None } else { Some(failures.join("；")) };
    *host.error.lock().map_err(|_| "服务状态不可用")? = error.clone();
    error.map_or(Ok(()), Err)
}

fn probe_data_plane(info: &Value, previous_rx: Option<&HashMap<u64, u128>>) -> (Option<bool>, HashMap<u64, u128>) {
    if info.get("running").and_then(Value::as_bool) != Some(true) || info.get("error_msg").and_then(Value::as_str).is_some_and(|message| !message.is_empty()) { return (Some(false), HashMap::new()); }
    let Some(local) = info.get("my_node_info").and_then(|node| node.get("virtual_ipv4")).and_then(|ip| ip.get("address")).and_then(|address| address.get("addr")).and_then(Value::as_u64) else { return (None, HashMap::new()); };
    let Ok(local) = u32::try_from(local) else { return (None, HashMap::new()); };
    let source = Ipv4Addr::from(local);
    let Some(routes) = info.get("routes").and_then(Value::as_array) else { return (None, HashMap::new()); };
    if routes.is_empty() { return (Some(false), HashMap::new()); }
    let mut connected_peers = HashSet::new();
    for peer in info.get("peers").and_then(Value::as_array).into_iter().flatten() {
        let Some(peer_id) = peer.get("peer_id").and_then(Value::as_u64) else { continue; };
        let connected = peer.get("conns").and_then(Value::as_array).into_iter().flatten()
            .any(|connection| connection.get("is_closed").and_then(Value::as_bool) != Some(true));
        if connected { connected_peers.insert(peer_id); }
    }
    let mut targets = Vec::new();
    let mut seen = HashSet::new();
    let mut has_routed_peer = false;
    for route in routes {
        if route.get("feature_flag").and_then(|flags| flags.get("is_public_server")).and_then(Value::as_bool).unwrap_or(false) { continue; }
        let Some(raw_ip) = route.get("ipv4_addr").and_then(|address| address.get("address")).and_then(|address| address.get("addr")).and_then(Value::as_u64) else { continue; };
        let Ok(raw_ip) = u32::try_from(raw_ip) else { continue; };
        let target = Ipv4Addr::from(raw_ip);
        if target.is_unspecified() || target == source || !seen.insert(target) { continue; }
        let next_hop = route.get("next_hop_peer_id").and_then(Value::as_u64)
            .or_else(|| route.get("next_hop_peer_id").and_then(Value::as_str).and_then(|value| value.parse().ok()))
            .or_else(|| route.get("peer_id").and_then(Value::as_u64));
        let Some(next_hop) = next_hop else { continue; };
        has_routed_peer = true;
        if !connected_peers.contains(&next_hop) { continue; }
        targets.push((target, next_hop));
        if targets.len() == 3 { break; }
    }
    if targets.is_empty() { return (has_routed_peer.then_some(false), HashMap::new()); }
    let next_hops: HashSet<u64> = targets.iter().map(|(_, next_hop)| *next_hop).collect();
    let current_rx = peer_rx_total(info, &next_hops);
    for (target, _) in &targets {
        let source_text = source.to_string();
        let target_text = target.to_string();
        if Command::new("ping.exe").args(["-n", "1", "-w", "1000", "-S", source_text.as_str(), target_text.as_str()])
            .creation_flags(CREATE_NO_WINDOW).stdout(Stdio::null()).stderr(Stdio::null())
            .status().is_ok_and(|status| status.success()) { return (Some(true), current_rx); }
    }
    if current_rx.is_empty() { return (Some(false), current_rx); }
    // EasyTier exchanges tunnel keepalives even when the remote OS filters ICMP.
    // Receive counters may be idle for an interval (the keepalive backs off to
    // 32 seconds); restore_with_runtime requires 60 seconds of consecutive failure.
    // Do not classify frozen tunnels as unknown/healthy indefinitely.
    let Some(previous_rx) = previous_rx else { return (None, current_rx); };
    let healthy = received_since(previous_rx, &current_rx);
    (Some(healthy), current_rx)
}

fn received_since(previous: &HashMap<u64, u128>, current: &HashMap<u64, u128>) -> bool {
    current.iter().any(|(peer, received)| *received > previous.get(peer).copied().unwrap_or_default())
}

#[cfg(test)]
mod health_tests {
    use super::*;

    #[test]
    fn frozen_receive_counters_do_not_report_healthy() {
        let previous = HashMap::from([(1, 35_168_736)]);
        assert!(!received_since(&previous, &previous));
        assert!(received_since(&previous, &HashMap::from([(1, 35_168_737)])));
        // Connection counters can reset on reconnect; a smaller total is not
        // evidence of a response to the active probe.
        assert!(!received_since(&previous, &HashMap::from([(1, 74)])));
    }

    #[test]
    #[ignore = "Starts an isolated helper without changing the installed service; needs KOTIER_TEST_HELPER_EXE"]
    fn stalled_core_recovers_and_manual_stop_cancels_recovery() {
        let name = "kotier-service-health-test";
        let profile = json!({ "instance_name": name, "network_name": name, "network_secret": "local-test-only",
            "dhcp": false, "no_tun": true, "listen_addresses": [], "servers": [], "enable_kcp_proxy": false,
            "enable_quic_proxy": false, "enable_ipv6": false, "disable_upnp": true,
            "disable_tcp_hole_punching": true, "disable_udp_hole_punching": true });
        let engine = Arc::new(crate::Engine::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/easytier_ffi.dll")));
        struct Cleanup(Arc<crate::Engine>);
        impl Drop for Cleanup {
            fn drop(&mut self) { if let Ok(Some(handle)) = self.0.remote_abort_handle() { let _ = handle.abort(); } }
        }
        let _cleanup = Cleanup(Arc::clone(&engine));
        let host = Host { engine, config: Mutex::new(ServiceConfig { owner: String::new(), profiles: vec![profile.clone()], desired: vec![name.into()] }),
            changes: Mutex::new(()), recovery: Mutex::new(()), network_revision: AtomicU64::new(1), network_stopped: AtomicBool::new(false),
            error: Mutex::new(None), room: Mutex::new(None), last_peer_rx: Mutex::new(HashMap::new()),
            unhealthy_since: Mutex::new(HashMap::new()), last_recovery_attempt: Mutex::new(HashMap::new()) };
        host.engine.start(&crate::config::to_toml(&profile)).unwrap();
        let original = host.engine.remote_abort_handle().unwrap().unwrap();
        original.suspend_for_test();
        host.unhealthy_since.lock().unwrap().insert(name.into(), Instant::now() - Duration::from_secs(16));
        // Reproduce a frozen network with cached status still claiming to run.
        let frozen = serde_json::Map::from_iter([(name.into(), json!({ "running": true, "error_msg": null, "core_heartbeat_age_ms": 31_000 }))]);
        restore_with_runtime(&host, frozen.clone(), Some(&HashMap::new()), Some(1)).unwrap();
        assert!(original.has_exited());
        let replacement = host.engine.remote_abort_handle().unwrap().unwrap();
        assert!(!Arc::ptr_eq(&original, &replacement));
        assert!(!replacement.has_exited());
        assert_eq!(host.engine.active_instances().unwrap(), vec![name]);

        host.network_stopped.store(true, Ordering::SeqCst);
        host.network_revision.fetch_add(1, Ordering::SeqCst);
        assert!(tauri::async_runtime::block_on(crate::stop_engine(Arc::clone(&host.engine), name.into())).is_ok());
        host.config.lock().unwrap().desired.clear();
        restore_with_runtime(&host, frozen, Some(&HashMap::new()), Some(1)).unwrap();
        restore(&host).unwrap();
        assert!(host.engine.active_instances().unwrap().is_empty(), "manual stop must not be undone by recovery");
    }
}

fn peer_rx_total(info: &Value, peer_ids: &HashSet<u64>) -> HashMap<u64, u128> {
    let mut totals = HashMap::new();
    for peer in info.get("peers").and_then(Value::as_array).into_iter().flatten() {
        let Some(peer_id) = peer.get("peer_id").and_then(Value::as_u64).filter(|peer_id| peer_ids.contains(peer_id)) else { continue; };
        let connections: Vec<_> = peer.get("conns").and_then(Value::as_array).into_iter().flatten()
            .filter(|connection| connection.get("is_closed").and_then(Value::as_bool) != Some(true)).collect();
        if connections.is_empty() { continue; }
        let total: u128 = connections.iter()
            .filter_map(|connection| connection.get("stats")?.get("rx_bytes")?.as_u64())
            .map(u128::from).sum();
        totals.insert(peer_id, total);
    }
    totals
}

#[cfg(test)]
fn recovery_log(message: &str) { eprintln!("{message}"); }

#[cfg(not(test))]
fn recovery_log(message: &str) {
    let Ok(directory) = directory() else { return; };
    let _ = fs::create_dir_all(&directory);
    let path = directory.join("network-recovery.log");
    if fs::metadata(&path).is_ok_and(|metadata| metadata.len() > 1024 * 1024) {
        let previous = directory.join("network-recovery.previous.log");
        let _ = fs::remove_file(&previous);
        let _ = fs::rename(&path, previous);
    }
    let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) else { return; };
    let timestamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    let _ = writeln!(file, "{timestamp} {message}");
}

fn lock_changes_for_stop(host: &Host) -> Result<MutexGuard<'_, ()>, String> {
    let acquire = |timeout: Duration| -> Result<MutexGuard<'_, ()>, ()> {
        let deadline = Instant::now() + timeout;
        loop {
            match host.changes.try_lock() {
                Ok(guard) => return Ok(guard),
                Err(TryLockError::Poisoned(_)) => return Err(()),
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                Err(TryLockError::WouldBlock) => return Err(()),
            }
        }
    };
    if let Ok(guard) = acquire(Duration::from_millis(750)) { return Ok(guard); }
    let Some(handle) = host.engine.remote_abort_handle().map_err(|error| error.to_string())? else { return Err("网络操作仍在进行，稍后再关闭".into()); };
    if !handle.has_exited() {
        recovery_log("manual stop: ending a network helper that blocked the recovery lock");
        handle.abort()?;
        host.engine.clear_stopped_remote(&handle)?;
    }
    acquire(Duration::from_secs(1)).map_err(|_| "网络后台已结束，但关闭操作仍在等待，请再试一次".into())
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
            host.network_revision.fetch_add(1, Ordering::SeqCst);
            host.network_stopped.store(next.desired.is_empty(), Ordering::SeqCst);
            host.last_peer_rx.lock().map_err(|_| "网络检测状态不可用")?.clear();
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
            host.network_revision.fetch_add(1, Ordering::SeqCst);
            host.network_stopped.store(false, Ordering::SeqCst);
            host.engine.start(&crate::config::to_toml(&value))?;
            host.unhealthy_since.lock().map_err(|_| "网络恢复状态不可用")?.insert(name.clone(), Instant::now());
            host.last_peer_rx.lock().map_err(|_| "网络检测状态不可用")?.remove(&name);
            host.last_recovery_attempt.lock().map_err(|_| "网络恢复状态不可用")?.remove(&name);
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
            let name = value.as_str().ok_or("缺少网络实例")?;
            host.network_stopped.store(true, Ordering::SeqCst);
            host.network_revision.fetch_add(1, Ordering::SeqCst);
            let _guard = match lock_changes_for_stop(host) {
                Ok(guard) => guard,
                Err(error) => { host.network_stopped.store(false, Ordering::SeqCst); return Err(error); }
            };
            // Cancel any recovery pass that started while this stop was waiting for the change lock.
            host.network_stopped.store(true, Ordering::SeqCst);
            host.network_revision.fetch_add(1, Ordering::SeqCst);
            let engine = Arc::clone(&host.engine);
            let emergency = engine.remote_abort_handle()?;
            let stop = crate::stop_engine(Arc::clone(&engine), name.into());
            let result = tauri::async_runtime::block_on(async { tokio::time::timeout(Duration::from_secs(15), stop).await });
            let all_stopped = match result {
                Ok(Ok(all_stopped)) => all_stopped,
                Ok(Err(error)) => { host.network_stopped.store(false, Ordering::SeqCst); return Err(error); }
                Err(_) => if let Some(handle) = emergency {
                    handle.abort()?;
                    engine.clear_stopped_remote(&handle)?;
                    true
                } else {
                    host.network_stopped.store(false, Ordering::SeqCst);
                    return Err("网络后台启动尚未完成，请稍后重试关闭".into());
                },
            };
            let mut config = host.config.lock().map_err(|_| "服务配置不可用")?;
            if all_stopped { config.desired.clear(); } else { config.desired.retain(|item| item != name); }
            host.network_stopped.store(config.desired.is_empty(), Ordering::SeqCst);
            let mut unhealthy = host.unhealthy_since.lock().map_err(|_| "网络恢复状态不可用")?;
            if all_stopped { unhealthy.clear(); } else { unhealthy.remove(name); }
            let mut last_peer_rx = host.last_peer_rx.lock().map_err(|_| "网络检测状态不可用")?;
            if all_stopped { last_peer_rx.clear(); } else { last_peer_rx.remove(name); }
            let mut recovery_attempts = host.last_recovery_attempt.lock().map_err(|_| "网络恢复状态不可用")?;
            if all_stopped { recovery_attempts.clear(); } else { recovery_attempts.remove(name); }
            if all_stopped || name == "QtET-OneClick" { *host.room.lock().map_err(|_| "联机状态不可用")? = None; }
            save_config(&config)?;
            host.network_revision.fetch_add(1, Ordering::SeqCst);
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
