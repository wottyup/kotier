mod pipe;
mod runtime;
mod setup;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{ffi::OsStr, fs, os::windows::{ffi::OsStrExt, io::{AsRawHandle, FromRawHandle, OwnedHandle}}, path::PathBuf, sync::{Arc, Mutex}, time::{Duration, Instant}};
use windows_service::{service::{ServiceAccess, ServiceState}, service_manager::{ServiceManager, ServiceManagerAccess}};

pub const NAME: &str = "KotierNetwork";

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct ServiceConfig {
    owner: String,
    profiles: Vec<Value>,
    desired: Vec<String>,
}

#[derive(Default, Serialize)]
pub struct Status {
    pub installed: bool,
    pub running: bool,
    pub state: String,
    pub error: Option<String>,
}

pub fn directory() -> Result<PathBuf, String> {
    Ok(PathBuf::from(std::env::var_os("ProgramData").ok_or("找不到系统数据目录")?).join("Kotier").join("NetworkService"))
}

fn load_config() -> Result<ServiceConfig, String> {
    let path = directory()?.join("service.json");
    if !path.exists() { return Ok(ServiceConfig::default()); }
    serde_json::from_slice(&fs::read(path).map_err(|error| error.to_string())?).map_err(|error| error.to_string())
}

fn save_config(config: &ServiceConfig) -> Result<(), String> {
    let path = directory()?.join("service.json");
    let temp = path.with_extension("tmp");
    fs::write(&temp, serde_json::to_vec_pretty(config).map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
    if path.exists() {
        use windows_sys::Win32::Storage::FileSystem::{ReplaceFileW, REPLACEFILE_IGNORE_MERGE_ERRORS};
        let destination = wide(path.as_os_str());
        let source = wide(temp.as_os_str());
        if unsafe { ReplaceFileW(destination.as_ptr(), source.as_ptr(), std::ptr::null(), REPLACEFILE_IGNORE_MERGE_ERRORS, std::ptr::null(), std::ptr::null()) } == 0 { return Err(std::io::Error::last_os_error().to_string()); }
    } else { fs::rename(temp, path).map_err(|error| error.to_string())?; }
    Ok(())
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> { value.as_ref().encode_wide().chain(Some(0)).collect() }

pub(crate) fn current_sid() -> Result<String, String> {
    process_sid(unsafe { windows_sys::Win32::System::Threading::GetCurrentProcess() })
}

pub(crate) fn process_sid(process: windows_sys::Win32::Foundation::HANDLE) -> Result<String, String> {
    use windows_sys::Win32::{Foundation::LocalFree, Security::{Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER}, System::Threading::OpenProcessToken};
    let mut raw = std::ptr::null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut raw) } == 0 { return Err(std::io::Error::last_os_error().to_string()); }
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut size = 0;
    unsafe { GetTokenInformation(token.as_raw_handle(), TokenUser, std::ptr::null_mut(), 0, &mut size); }
    let mut buffer = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
    if unsafe { GetTokenInformation(token.as_raw_handle(), TokenUser, buffer.as_mut_ptr().cast(), size, &mut size) } == 0 { return Err(std::io::Error::last_os_error().to_string()); }
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut sid = std::ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut sid) } == 0 { return Err(std::io::Error::last_os_error().to_string()); }
    let mut length = 0;
    unsafe { while *sid.add(length) != 0 { length += 1; } }
    let result = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(sid, length) });
    unsafe { LocalFree(sid.cast()); }
    Ok(result)
}

fn system_status() -> Result<Option<windows_service::service::ServiceStatus>, String> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).map_err(|error| error.to_string())?;
    match manager.open_service(NAME, ServiceAccess::QUERY_STATUS) {
        Ok(service) => service.query_status().map(Some).map_err(|error| error.to_string()),
        Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(1060) => Ok(None),
        Err(error) => Err(format!("读取网络服务状态失败：{error}")),
    }
}

pub fn enabled() -> Result<bool, String> { Ok(system_status()?.is_some()) }

pub fn status() -> Status {
    match system_status() {
        Ok(None) => Status { state: "未启用".into(), ..Status::default() },
        Ok(Some(status)) => Status { installed: true, running: status.current_state == ServiceState::Running,
            state: match status.current_state { ServiceState::Running => "运行中", ServiceState::Stopped => "已停止", ServiceState::StartPending => "启动中", ServiceState::StopPending => "停止中", _ => "状态变更中" }.into(), error: None },
        Err(error) => Status { state: "状态读取失败".into(), error: Some(error), ..Status::default() },
    }
}

pub fn request(command: &str, value: Value) -> Result<Value, String> {
    let status = system_status()?.ok_or("尚未启用网络服务")?;
    if status.current_state != ServiceState::Running { return Err("网络服务未运行，请到设置中启动服务".into()); }
    let pid = status.process_id.ok_or("网络服务尚未就绪")?;
    let deadline = Instant::now() + Duration::from_secs(match command {
        "instances" => 1,
        "snapshot" => 3,
        "stop" => 8,
        _ => 18,
    });
    let mut channel = pipe::client(pid)?;
    pipe::send(&mut channel, &json!({ "command": command, "value": value }), deadline, None)?;
    let response = pipe::receive(&mut channel, deadline, None)?;
    if let Some(error) = response.get("error").and_then(Value::as_str) { return Err(error.to_owned()); }
    response.get("result").cloned().ok_or("网络服务返回了无效响应".into())
}

pub fn snapshot(status: &mut Status) -> (bool, serde_json::Map<String, Value>, Option<String>, Option<Value>) {
    if !status.running {
        let error = status.error.clone().unwrap_or_else(|| "网络服务未运行，请到设置中启动服务".into());
        status.error = Some(error.clone());
        return (false, serde_json::Map::new(), Some(error), None);
    }
    match request("snapshot", Value::Null) {
        Ok(snapshot) => (snapshot["core_available"].as_bool().unwrap_or(false), snapshot["runtime"].as_object().cloned().unwrap_or_default(), snapshot["resume_error"].as_str().map(str::to_owned), snapshot.get("one_click").filter(|value| !value.is_null()).cloned()),
        Err(error) => {
            status.error = Some(error.clone());
            // Desired connections are not evidence of running instances. If
            // the status channel is blocked, ask for the control-plane list.
            let mut runtime = serde_json::Map::new();
            if let Ok(names) = request("instances", Value::Null) {
                for name in names.as_array().into_iter().flatten().filter_map(Value::as_str) {
                    runtime.insert(name.to_owned(), json!({ "running": false }));
                }
            }
            (false, runtime, Some(error), None)
        }
    }
}

pub async fn set_mode(engine: Arc<crate::Engine>, enabled: bool) -> Result<(), String> {
    if !enabled {
        return crate::run_engine(engine, |_| setup::elevated("disable", &ServiceConfig::default())).await;
    }
    if self::enabled()? {
        return crate::run_engine(engine, |_| setup::elevated("start", &ServiceConfig::default())).await;
    }
    let active = engine.active_instances()?;
    if active.iter().any(|name| name == "QtET-OneClick") { return Err("请先关闭联机房间，运行需要开机恢复的网络后再启用服务模式".into()); }
    let profiles = crate::config::load("networks.json")?;
    let desired: Vec<String> = active.iter().filter(|name| profiles.iter().any(|profile| crate::config::field(profile, "instance_name") == *name)).cloned().collect();
    if desired.is_empty() { return Err("请先运行需要开机恢复的网络，再启用服务模式".into()); }
    let config = ServiceConfig { owner: current_sid()?, profiles, desired: desired.clone() };
    let install = config.clone();
    crate::run_engine(Arc::clone(&engine), move |_| setup::elevated("enable", &install)).await?;
    // UAC is complete and the service is ready but idle before the GUI core stops.
    for name in active { crate::stop_engine(Arc::clone(&engine), name).await?; }
    let activation = config.clone();
    if let Err(error) = crate::run_engine(Arc::clone(&engine), move |_| request("activate", serde_json::to_value(activation).map_err(|error| error.to_string())?).map(|_| ())).await {
        // Do not start a second core when the activation outcome is unknown.
        return Err(format!("服务已安装，请在网络页面确认连接状态：{error}"));
    }
    crate::set_autostart(false)?;
    for name in desired { crate::remember_connection(&name, true)?; }
    Ok(())
}

pub fn entry() -> Option<Result<(), String>> {
    if std::env::args().any(|argument| argument == "--network-service") {
        return Some(runtime::run());
    }
    if let Some(path) = std::env::args().find_map(|argument| argument.strip_prefix("--service-setup=").map(PathBuf::from)) {
        return Some(setup::from_request(path));
    }
    if std::env::args().any(|argument| argument == "--service-uninstall") {
        return Some(enabled().and_then(|enabled| if enabled { setup::elevated("disable", &ServiceConfig::default()) } else { Ok(()) }));
    }
    if std::env::args().any(|argument| argument == "--service-update") {
        // An enabled service owns a separate executable/core. Updating only the
        // GUI would leave its network fixes unapplied until a manual reinstall.
        return Some(enabled().and_then(|enabled| if enabled {
            setup::elevated("enable", &load_config()?)
        } else { Ok(()) }));
    }
    None
}
