use super::*;
use windows_service::service::{ServiceAction, ServiceActionType, ServiceErrorControl, ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceType};

#[derive(Deserialize, Serialize)]
struct Request { operation: String, config: ServiceConfig }

pub fn elevated(operation: &str, config: &ServiceConfig) -> Result<(), String> {
    let request = Request { operation: operation.to_owned(), config: config.clone() };
    if crate::is_elevated() { return execute(request); }
    use windows_sys::Win32::{System::Threading::{GetExitCodeProcess, WaitForSingleObject}, UI::{Shell::{ShellExecuteExW, SHELLEXECUTEINFOW, SEE_MASK_NOCLOSEPROCESS}, WindowsAndMessaging::SW_HIDE}, Foundation::WAIT_OBJECT_0};
    let path = crate::config::data_dir()?.join(format!("service-request-{}.json", uuid::Uuid::new_v4()));
    fs::write(&path, serde_json::to_vec(&request).map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
    let result = (|| {
        let executable = wide(std::env::current_exe().map_err(|error| error.to_string())?);
        let args = wide(format!("\"--service-setup={}\"", path.display()));
        let action = wide("runas");
        let mut info = SHELLEXECUTEINFOW::default();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = action.as_ptr(); info.lpFile = executable.as_ptr(); info.lpParameters = args.as_ptr(); info.nShow = SW_HIDE;
        if unsafe { ShellExecuteExW(&mut info) } == 0 { return Err(format!("服务管理员授权未完成：{}", std::io::Error::last_os_error())); }
        if info.hProcess.is_null() { return Err("无法记录服务安装进程".into()); }
        let process = unsafe { OwnedHandle::from_raw_handle(info.hProcess) };
        if unsafe { WaitForSingleObject(process.as_raw_handle(), 120000) } != WAIT_OBJECT_0 { return Err("服务设置仍在进行，请稍后刷新状态".into()); }
        let mut code = 1;
        if unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } == 0 { return Err(std::io::Error::last_os_error().to_string()); }
        if code != 0 {
            let error = fs::read_to_string(path.with_extension("result")).unwrap_or_else(|_| "网络服务设置失败，请检查管理员授权和服务状态".into());
            return Err(error);
        }
        Ok(())
    })();
    let _ = fs::remove_file(path.with_extension("result"));
    let _ = fs::remove_file(path);
    result
}

pub fn from_request(path: PathBuf) -> Result<(), String> {
    let result = (|| {
        if !crate::is_elevated() { return Err("服务设置需要管理员权限".into()); }
        let metadata = fs::metadata(&path).map_err(|error| error.to_string())?;
        if metadata.len() > 1024 * 1024 { return Err("服务配置过大".into()); }
        let request: Request = serde_json::from_slice(&fs::read(&path).map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
        execute(request)
    })();
    if let Err(error) = &result { let _ = fs::write(path.with_extension("result"), error); }
    result
}

fn protect(path: &std::path::Path, owner: &str, execute: bool) -> Result<(), String> {
    use windows_sys::Win32::{Foundation::LocalFree, Security::{Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1}, SetFileSecurityW, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION}};
    let access = if execute { "GRGX" } else { "GR" };
    let sddl = wide(format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;{access};;;{owner})"));
    let mut descriptor = std::ptr::null_mut();
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut descriptor, std::ptr::null_mut()) } == 0 { return Err(std::io::Error::last_os_error().to_string()); }
    let result = unsafe { SetFileSecurityW(wide(path.as_os_str()).as_ptr(), DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, descriptor) };
    unsafe { LocalFree(descriptor); }
    if result == 0 { return Err(format!("保护服务目录失败：{}", std::io::Error::last_os_error())); }
    Ok(())
}

fn stop(service: &windows_service::service::Service) -> Result<(), String> {
    let state = service.query_status().map_err(|error| error.to_string())?.current_state;
    if state == ServiceState::Stopped { return Ok(()); }
    // Another stop/uninstall request may already be draining the service.
    // SCM rejects duplicate STOP controls while StopPending; wait for the
    // existing stop instead of reporting an administrator-permission failure.
    if state != ServiceState::StopPending {
        if let Err(error) = service.stop() {
            let current = service.query_status().map_err(|_| error.to_string())?.current_state;
            if !matches!(current, ServiceState::Stopped | ServiceState::StopPending) { return Err(error.to_string()); }
        }
    }
    let deadline = Instant::now() + Duration::from_secs(25);
    while service.query_status().map_err(|error| error.to_string())?.current_state != ServiceState::Stopped {
        if Instant::now() >= deadline { return Err("网络服务停止超时，请稍后重试".into()); }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn start(service: &windows_service::service::Service) -> Result<(), String> {
    if service.query_status().map_err(|error| error.to_string())?.current_state != ServiceState::Running {
        service.start(&[] as &[&OsStr]).map_err(|error| error.to_string())?;
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if service.query_status().map_err(|error| error.to_string())?.current_state == ServiceState::Running { return Ok(()); }
        if Instant::now() >= deadline { return Err("网络服务启动超时，请稍后刷新状态".into()); }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn execute(request: Request) -> Result<(), String> {
    if !crate::is_elevated() { return Err("网络服务设置需要管理员权限".into()); }
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE).map_err(|error| error.to_string())?;
    let existing = match manager.open_service(NAME, ServiceAccess::ALL_ACCESS) {
        Ok(service) => Some(service),
        Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(1060) => None,
        Err(error) => return Err(error.to_string()),
    };
    match request.operation.as_str() {
        "disable" => {
            if let Some(service) = existing {
                stop(&service)?;
                service.delete().map_err(|error| error.to_string())?;
                drop(service);
                let deadline = Instant::now() + Duration::from_secs(5);
                while super::enabled()? {
                    if Instant::now() >= deadline { return Err("服务已停止，Windows 正在移除服务记录，请稍后刷新".into()); }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            return Ok(());
        }
        "start" => return start(&existing.ok_or("网络服务尚未安装")?),
        "enable" => {}
        _ => return Err("未知的服务设置操作".into()),
    }
    let owner = &request.config.owner;
    if !owner.starts_with("S-1-") || owner.len() > 184 || !owner.bytes().all(|byte| byte.is_ascii_digit() || matches!(byte, b'S' | b'-')) { return Err("服务所属用户无效".into()); }
    if existing.is_some() && load_config()?.owner != *owner { return Err("网络服务已由另一 Windows 用户启用".into()); }
    let data = directory()?;
    fs::create_dir_all(&data).map_err(|error| error.to_string())?;
    protect(&data, owner, true)?;
    let program = PathBuf::from(std::env::var_os("ProgramFiles").ok_or("找不到系统程序目录")?).join("KotierNetworkService");
    fs::create_dir_all(&program).map_err(|error| error.to_string())?;
    protect(&program, owner, true)?;
    #[cfg(not(test))]
    let source = std::env::current_exe().map_err(|error| error.to_string())?;
    #[cfg(test)]
    let source = PathBuf::from(std::env::var_os("KOTIER_TEST_HELPER_EXE").ok_or("KOTIER_TEST_HELPER_EXE must point to the built app")?);
    let source_dir = source.parent().ok_or("找不到 Kotier 程序目录")?;
    let host = program.join("kotier-service.exe");
    // Stage before stopping: SCM can report Stopped while the child is still
    // releasing its executable and core. Never truncate either live image.
    let mut payload = crate::upgrade::Payload::new(&program).map_err(|error| format!("准备服务更新失败：{error}"))?;
    payload.add(&source, "kotier-service.exe").map_err(|error| format!("准备服务程序失败：{error}"))?;
    for name in ["easytier_ffi.dll", "wintun.dll", "Packet.dll", "WinDivert64.sys"] {
        let source = [source_dir.join(name), source_dir.join("resources").join(name), PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime").join(name)].into_iter().find(|path| path.is_file()).ok_or_else(|| format!("缺少网络服务组件 {name}"))?;
        payload.add(&source, name).map_err(|error| format!("准备服务组件 {name} 失败：{error}"))?;
    }
    if let Some(service) = &existing {
        if payload.is_empty() { return start(service); }
        stop(service)?;
    }
    if let Err(error) = payload.apply() {
        if let Some(service) = &existing {
            start(service).map_err(|restart| format!("更新服务失败：{error}；恢复服务失败：{restart}"))?;
        }
        return Err(format!("更新服务失败：{error}"));
    }
    if existing.is_none() {
        // The first service launch stays idle until the GUI has released its core.
        save_config(&ServiceConfig { desired: Vec::new(), ..request.config.clone() })?;
    }
    protect(&data.join("service.json"), owner, false)?;
    let info = ServiceInfo {
        name: NAME.into(), display_name: "Kotier 网络服务".into(), service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart, error_control: ServiceErrorControl::Normal,
        executable_path: host, launch_arguments: vec!["--network-service".into()], dependencies: Vec::new(), account_name: None, account_password: None,
    };
    let service = if let Some(service) = existing { service.change_config(&info).map_err(|error| error.to_string())?; service }
        else { manager.create_service(&info, ServiceAccess::ALL_ACCESS).map_err(|error| error.to_string())? };
    service.set_description("开机恢复 Kotier 内网，无需登录 Windows 或启动图形界面。").map_err(|error| error.to_string())?;
    service.update_failure_actions(ServiceFailureActions { reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86400)), reboot_msg: None, command: None,
        actions: Some([3, 10, 30].into_iter().map(|delay| ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(delay) }).collect()) }).map_err(|error| error.to_string())?;
    service.set_failure_actions_on_non_crash_failures(true).map_err(|error| error.to_string())?;
    start(&service)
}
