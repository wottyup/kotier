use libloading::Library;
use serde_json::{Map, Value};
use std::{collections::HashSet, ffi::{c_char, CStr, CString}, path::PathBuf, sync::Mutex};
#[cfg(windows)]
use std::{collections::BTreeMap, sync::Arc};
#[cfg(windows)]
use crate::helper::{self, AbortHandle, RemoteEngine};

#[repr(C)]
#[derive(Clone, Copy)]
struct Pair { key: *const c_char, value: *const c_char }

type Parse = unsafe extern "C" fn(*const c_char) -> i32;
type Run = unsafe extern "C" fn(*const c_char) -> i32;
type Retain = unsafe extern "C" fn(*const *const c_char, usize) -> i32;
type Collect = unsafe extern "C" fn(*mut Pair, usize) -> i32;
type Error = unsafe extern "C" fn(*mut *const c_char);
type Free = unsafe extern "C" fn(*const c_char);
type HeartbeatAge = unsafe extern "C" fn(*const c_char) -> u64;

pub struct Engine {
    library: Mutex<Option<Library>>,
    path: PathBuf,
    active_instances: Mutex<HashSet<String>>,
    #[cfg(windows)]
    remote: Mutex<Option<RemoteEngine>>,
    #[cfg(windows)]
    remote_abort: Mutex<Option<Arc<AbortHandle>>>,
    #[cfg(windows)]
    isolated: bool,
    #[cfg(windows)]
    remote_configs: Mutex<BTreeMap<String, String>>,
}

impl Engine {
    pub fn new(path: PathBuf) -> Self {
        let mut engine = Self::local(path);
        #[cfg(windows)]
        { engine.isolated = true; }
        engine
    }

    pub(crate) fn local(path: PathBuf) -> Self {
        Self {
            library: Mutex::new(None), path,
            active_instances: Mutex::new(HashSet::new()),
            #[cfg(windows)]
            remote: Mutex::new(None),
            #[cfg(windows)]
            remote_abort: Mutex::new(None),
            #[cfg(windows)]
            isolated: false,
            #[cfg(windows)]
            remote_configs: Mutex::new(BTreeMap::new()),
        }
    }

    #[cfg(windows)]
    fn prepare_remote(&self, remote: &mut Option<RemoteEngine>, require_admin: bool) -> Result<(), String> {
        let mut configs = self.remote_configs.lock().map_err(|_| "网络恢复配置不可用")?;
        if let Some(connection) = remote.as_ref().filter(|connection| connection.is_poisoned() && configs.is_empty()) {
            // A timed-out first launch has no switch to stop it from the UI.
            // Never reuse its delayed reply or disrupt a different network.
            connection.abort()?;
        }
        if remote.as_ref().is_some_and(RemoteEngine::has_exited) {
            *remote = None;
            *self.remote_abort.lock().map_err(|_| "管理员后台恢复锁不可用")? = None;
            configs.clear();
        }
        if let Some(connection) = remote.as_mut() {
            if connection.is_poisoned() {
                return Err("网络后台状态通道已超时，请先关闭网络后重试".into());
            }
            if !require_admin || connection.is_elevated() { return Ok(()); }

            // Obtain elevation before stopping an existing no-TUN session, so
            // cancelling UAC leaves that session running. Only the helper loads FFI.
            let mut replacement = helper::launch(true)?;
            if let Err(error) = connection.abort() {
                let _ = replacement.abort();
                return Err(error);
            }
            *remote = None;
            *self.remote_abort.lock().map_err(|_| "管理员后台恢复锁不可用")? = None;
            for config in configs.values() {
                if let Err(error) = replacement.request("start", Some(config)) {
                    let _ = replacement.abort();
                    configs.clear();
                    return Err(format!("恢复已运行网络失败：{error}"));
                }
            }
            *self.remote_abort.lock().map_err(|_| "管理员后台恢复锁不可用")? = Some(replacement.abort_handle());
            *remote = Some(replacement);
            return Ok(());
        }
        drop(configs);
        let connection = helper::launch(require_admin)?;
        *self.remote_abort.lock().map_err(|_| "管理员后台恢复锁不可用")? = Some(connection.abort_handle());
        *remote = Some(connection);
        Ok(())
    }

    fn collect_local(&self) -> Result<Map<String, Value>, String> {
        let mut result = self.with_library(|library| unsafe {
            let collect = library.get::<Collect>(b"collect_network_infos").map_err(|error| error.to_string())?;
            let free = library.get::<Free>(b"free_string").map_err(|error| error.to_string())?;
            let heartbeat = library.get::<HeartbeatAge>(b"network_heartbeat_age_ms").ok();
            let mut pairs = vec![Pair { key: std::ptr::null(), value: std::ptr::null() }; 256];
            let count = collect(pairs.as_mut_ptr(), pairs.len());
            let mut result = Map::new();
            for (index, pair) in pairs.iter().enumerate() {
                if !pair.key.is_null() && index < count.max(0) as usize {
                    let key = CStr::from_ptr(pair.key).to_string_lossy().into_owned();
                    if !pair.value.is_null() {
                        let raw = CStr::from_ptr(pair.value).to_bytes();
                        if let Ok(mut value) = serde_json::from_slice::<Value>(raw) {
                            // These duplicate peer/route details or contain raw event
                            // payloads. Neither the UI nor recovery consumes them.
                            if let Some(info) = value.as_object_mut() {
                                info.remove("peer_route_pairs");
                                info.remove("foreign_network_summary");
                                info.remove("events");
                            }
                            if let Some(heartbeat) = &heartbeat {
                                let age = heartbeat(pair.key);
                                if age != u64::MAX {
                                    value["core_heartbeat_age_ms"] = Value::from(age);
                                    if age > 15_000 && value.get("running").and_then(Value::as_bool) == Some(true) {
                                        value["error_msg"] = Value::from("EasyTier 网络线程无响应，正在恢复连接");
                                    }
                                }
                            }
                            #[cfg(windows)]
                            crate::health::annotate_adapter(&mut value);
                            result.insert(key, value);
                        }
                    }
                }
                if !pair.key.is_null() { free(pair.key); }
                if !pair.value.is_null() { free(pair.value); }
            }
            if count < 0 || count >= 256 { return Err(Self::last_error(library)); }
            Ok(result)
        })?;
        // EasyTier can omit an instance whose status RPC fails. Keep it
        // visible so the user can still stop that instance and recover.
        let active = self.active_instances.lock().map_err(|_| "网络实例记录不可用")?;
        for name in active.iter() {
            result.entry(name.clone()).or_insert_with(|| serde_json::json!({
                "running": false,
                "error_msg": "EasyTier 未返回该网络的状态，请停止网络后重试"
            }));
        }
        Ok(result)
    }

    fn with_library<T>(&self, action: impl FnOnce(&Library) -> Result<T, String>) -> Result<T, String> {
        #[cfg(windows)]
        if self.isolated { return Err("EasyTier 核心只能在独立后台运行".into()); }
        let mut guard = self.library.lock().map_err(|_| "EasyTier 核心锁不可用".to_string())?;
        if guard.is_none() {
            let lib = unsafe { Library::new(&self.path) }.map_err(|error| format!("EasyTier 核心加载失败：{error}"))?;
            *guard = Some(lib);
        }
        action(guard.as_ref().unwrap())
    }

    fn last_error(library: &Library) -> String {
        unsafe {
            let error = match library.get::<Error>(b"get_error_msg") { Ok(value) => value, Err(_) => return "未知错误".into() };
            let free = match library.get::<Free>(b"free_string") { Ok(value) => value, Err(_) => return "未知错误".into() };
            let mut pointer = std::ptr::null();
            error(&mut pointer);
            if pointer.is_null() { return "EasyTier 未提供错误信息".into(); }
            let message = CStr::from_ptr(pointer).to_string_lossy().into_owned();
            free(pointer);
            message
        }
    }

    pub fn available(&self) -> bool {
        #[cfg(windows)]
        if self.isolated { return self.path.is_file(); }
        self.with_library(|_| Ok(())).is_ok()
    }

    #[cfg(windows)]
    pub fn using_remote(&self) -> bool {
        self.remote.lock().map(|remote| remote.is_some()).unwrap_or(false)
    }

    #[cfg(windows)]
    pub fn remote_abort_handle(&self) -> Result<Option<Arc<AbortHandle>>, String> {
        Ok(self.remote_abort.lock().map_err(|_| "管理员后台恢复锁不可用")?.clone())
    }

    #[cfg(test)]
    pub(crate) fn test_core_loaded_in_window(&self) -> bool { self.library.lock().unwrap().is_some() }

    pub fn collect(&self) -> Result<Map<String, Value>, String> {
        #[cfg(windows)]
        if self.isolated {
            // No instance needs a status RPC after stop or a failed first start.
            // Do not block the next attempt on an idle helper's health.
            if self.remote_configs.lock().map_err(|_| "网络恢复配置不可用")?.is_empty() {
                return Ok(Map::new());
            }
            let mut remote = self.remote.lock().map_err(|_| "管理员后台锁不可用")?;
            if remote.as_ref().is_some_and(RemoteEngine::has_exited) { return Err("管理员后台已退出，网络连接状态已失效；请关闭网络后重试".into()); }
            if remote.as_ref().is_some_and(RemoteEngine::is_poisoned) { return Err("网络后台无响应，请关闭网络后重试".into()); }
            if let Some(connection) = remote.as_mut() {
                return serde_json::from_value(connection.request("collect", None)?).map_err(|error| error.to_string());
            }
            return Ok(Map::new());
        }
        self.collect_local()
    }

    pub fn active_instances(&self) -> Result<Vec<String>, String> {
        #[cfg(windows)]
        if self.isolated {
            return Ok(self.remote_configs.lock().map_err(|_| "网络恢复配置不可用")?.keys().cloned().collect());
        }
        Ok(self.active_instances.lock().map_err(|_| "网络实例记录不可用")?.iter().cloned().collect())
    }

    pub fn start(&self, config: &str) -> Result<(), String> {
        #[cfg(windows)]
        if self.isolated {
            let parsed: toml::Value = config.parse().map_err(|error| format!("网络配置解析失败：{error}"))?;
            let name = parsed.get("instance_name").and_then(toml::Value::as_str)
                .filter(|name| !name.is_empty()).ok_or("网络实例名称缺失")?.to_owned();
            let require_admin = !parsed.get("flags").and_then(|flags| flags.get("no_tun"))
                .and_then(toml::Value::as_bool).unwrap_or(false);
            let mut remote = self.remote.lock().map_err(|_| "管理员后台锁不可用")?;
            self.prepare_remote(&mut remote, require_admin)?;
            if let Some(connection) = remote.as_mut() {
                if self.remote_configs.lock().map_err(|_| "网络恢复配置不可用")?.get(&name).is_some_and(|current| current == config) {
                    return Ok(());
                }
                if let Err(error) = connection.request("start", Some(config)) {
                    if connection.is_poisoned() && self.remote_configs.lock().map_err(|_| "网络恢复配置不可用")?.is_empty() {
                        connection.abort()?;
                        *remote = None;
                        *self.remote_abort.lock().map_err(|_| "管理员后台恢复锁不可用")? = None;
                    }
                    return Err(error);
                }
                self.remote_configs.lock().map_err(|_| "网络恢复配置不可用")?.insert(name, config.to_owned());
                return Ok(());
            }
            return Err("网络后台启动失败".into());
        }
        self.start_local(config)
    }

    fn start_local(&self, config: &str) -> Result<(), String> {
        let parsed: toml::Value = config.parse().map_err(|error| format!("网络配置解析失败：{error}"))?;
        let name = parsed.get("instance_name").and_then(toml::Value::as_str)
            .filter(|name| !name.is_empty()).ok_or("网络实例名称缺失")?.to_owned();
        self.with_library(|library| unsafe {
            let parse = library.get::<Parse>(b"parse_config").map_err(|error| error.to_string())?;
            let run = library.get::<Run>(b"run_network_instance").map_err(|error| error.to_string())?;
            let source = CString::new(config).map_err(|_| "网络配置包含非法空字符".to_string())?;
            if parse(source.as_ptr()) != 0 { return Err(format!("配置校验失败：{}", Self::last_error(library))); }
            if run(source.as_ptr()) != 0 { return Err(format!("启动失败：{}", Self::last_error(library))); }
            Ok(())
        })?;
        self.active_instances.lock().map_err(|_| "网络实例记录不可用".to_string())?.insert(name);
        Ok(())
    }

    pub fn stop(&self, instance: &str) -> Result<(), String> {
        #[cfg(windows)]
        {
            let expected = self.remote_abort_handle()?;
            return self.stop_with_expected_remote(instance, expected);
        }
        #[cfg(not(windows))]
        self.stop_local(instance)
    }

    #[cfg(windows)]
    pub fn stop_with_expected_remote(&self, instance: &str, expected: Option<Arc<AbortHandle>>) -> Result<(), String> {
        if self.isolated {
            let mut remote = self.remote.lock().map_err(|_| "管理员后台锁不可用")?;
            let current = remote.as_ref().map(RemoteEngine::abort_handle);
            if !matches!((&expected, &current), (None, None)) &&
                !matches!((&expected, &current), (Some(left), Some(right)) if Arc::ptr_eq(left, right)) {
                return Err("原来的管理员后台已退出，请刷新网络状态后重试".into());
            }
            if remote.as_ref().is_some_and(RemoteEngine::has_exited) {
                *remote = None;
                *self.remote_abort.lock().map_err(|_| "管理员后台恢复锁不可用")? = None;
                self.remote_configs.lock().map_err(|_| "网络恢复配置不可用")?.clear();
                return Ok(());
            }
            if remote.as_ref().is_some_and(RemoteEngine::is_poisoned) {
                remote.as_ref().unwrap().abort()?;
                *remote = None;
                *self.remote_abort.lock().map_err(|_| "管理员后台恢复锁不可用")? = None;
                self.remote_configs.lock().map_err(|_| "网络恢复配置不可用")?.clear();
                return Ok(());
            }
            if let Some(connection) = remote.as_mut() {
                let result = connection.request("stop", Some(instance));
                if let Err(error) = &result {
                    if !connection.is_poisoned() { return Err(error.clone()); }
                    connection.abort()?;
                    *remote = None;
                    *self.remote_abort.lock().map_err(|_| "管理员后台恢复锁不可用")? = None;
                    self.remote_configs.lock().map_err(|_| "网络恢复配置不可用")?.clear();
                    return Ok(());
                }
                result?;
                self.remote_configs.lock().map_err(|_| "网络恢复配置不可用")?.remove(instance);
                return Ok(());
            }
            return Ok(());
        }
        self.stop_local(instance)
    }

    #[cfg(windows)]
    pub fn clear_stopped_remote(&self, expected: &Arc<AbortHandle>) -> Result<(), String> {
        if !expected.has_exited() { return Err("网络后台仍未退出，请稍后重试".into()); }
        let mut remote = self.remote.lock().map_err(|_| "管理员后台锁不可用")?;
        if remote.as_ref().is_some_and(|connection| Arc::ptr_eq(&connection.abort_handle(), expected)) {
            *remote = None;
            *self.remote_abort.lock().map_err(|_| "管理员后台恢复锁不可用")? = None;
            self.remote_configs.lock().map_err(|_| "网络恢复配置不可用")?.clear();
        }
        Ok(())
    }

    #[cfg(windows)]
    pub fn shutdown_remote(&self) -> Result<(), String> {
        let abort = self.remote_abort_handle()?;
        if let Ok(mut remote) = self.remote.try_lock() { *remote = None; }
        if let Some(handle) = abort { handle.signal_abort()?; }
        *self.remote_abort.lock().map_err(|_| "后台恢复锁不可用")? = None;
        Ok(())
    }

    fn stop_local(&self, instance: &str) -> Result<(), String> {
        // Stopping must not depend on collect_network_infos: that function
        // performs RPCs for every peer and may omit an unhealthy instance.
        let names = self.active_instances.lock().map_err(|_| "网络实例记录不可用")?
            .iter().filter(|name| name.as_str() != instance)
            .map(|name| CString::new(name.as_str()).map_err(|_| "网络实例名称无效".to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        self.with_library(|library| unsafe {
            let retain = library.get::<Retain>(b"retain_network_instance").map_err(|error| error.to_string())?;
            let pointers: Vec<*const c_char> = names.iter().map(|name| name.as_ptr()).collect();
            if retain(pointers.as_ptr(), pointers.len()) != 0 { return Err(Self::last_error(library)); }
            Ok(())
        })?;
        self.active_instances.lock().map_err(|_| "网络实例记录不可用".to_string())?.remove(instance);
        Ok(())
    }
}
