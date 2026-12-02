use libloading::Library;
use serde_json::{Map, Value};
use std::{collections::HashSet, ffi::{c_char, CStr, CString}, path::PathBuf, sync::Mutex};
#[cfg(windows)]
use crate::helper::{self, RemoteEngine};

#[repr(C)]
#[derive(Clone, Copy)]
struct Pair { key: *const c_char, value: *const c_char }

type Parse = unsafe extern "C" fn(*const c_char) -> i32;
type Run = unsafe extern "C" fn(*const c_char) -> i32;
type Retain = unsafe extern "C" fn(*const *const c_char, usize) -> i32;
type Collect = unsafe extern "C" fn(*mut Pair, usize) -> i32;
type Error = unsafe extern "C" fn(*mut *const c_char);
type Free = unsafe extern "C" fn(*const c_char);

pub struct Engine {
    library: Mutex<Option<Library>>,
    path: PathBuf,
    active_instances: Mutex<HashSet<String>>,
    #[cfg(windows)]
    remote: Mutex<Option<RemoteEngine>>,
}

impl Engine {
    pub fn new(path: PathBuf) -> Self {
        Self {
            library: Mutex::new(None), path,
            active_instances: Mutex::new(HashSet::new()),
            #[cfg(windows)]
            remote: Mutex::new(None),
        }
    }

    #[cfg(windows)]
    pub fn ensure_elevated(&self) -> Result<bool, String> {
        let mut remote = self.remote.lock().map_err(|_| "管理员后台锁不可用")?;
        if let Some(connection) = remote.as_mut() {
            if connection.request("available", None).is_ok() { return Ok(false); }
            *remote = None;
        }
        let connection = helper::launch()?;
        // Existing local no-TUN instances remain active until the caller
        // restores them in the helper, then explicitly stops local copies.
        *remote = Some(connection);
        Ok(true)
    }

    #[cfg(windows)]
    pub fn local_instances(&self) -> Result<Vec<String>, String> {
        Ok(self.active_instances.lock().map_err(|_| "网络实例记录不可用")?.iter().cloned().collect())
    }

    #[cfg(windows)]
    pub fn stop_local_instance(&self, instance: &str) -> Result<(), String> {
        self.stop_local(instance)
    }

    #[cfg(windows)]
    pub fn start_local_instance(&self, config: &str) -> Result<(), String> {
        self.start_local(config)
    }

    fn collect_local(&self) -> Result<Map<String, Value>, String> {
        let mut result = self.with_library(|library| unsafe {
            let collect = library.get::<Collect>(b"collect_network_infos").map_err(|error| error.to_string())?;
            let free = library.get::<Free>(b"free_string").map_err(|error| error.to_string())?;
            let mut pairs = vec![Pair { key: std::ptr::null(), value: std::ptr::null() }; 256];
            let count = collect(pairs.as_mut_ptr(), pairs.len());
            let mut result = Map::new();
            for (index, pair) in pairs.iter().enumerate() {
                if !pair.key.is_null() && index < count.max(0) as usize {
                    let key = CStr::from_ptr(pair.key).to_string_lossy().into_owned();
                    if !pair.value.is_null() {
                        let raw = CStr::from_ptr(pair.value).to_bytes();
                        if let Ok(value) = serde_json::from_slice(raw) { result.insert(key, value); }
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
        if let Ok(mut remote) = self.remote.lock() {
            if let Some(remote) = remote.as_mut() {
                return remote.request("available", None)
                    .and_then(|value| value.as_bool().ok_or("后台状态无效".into()))
                    .unwrap_or(false);
            }
        }
        self.with_library(|_| Ok(())).is_ok()
    }

    #[cfg(windows)]
    pub fn using_remote(&self) -> bool {
        self.remote.lock().map(|remote| remote.is_some()).unwrap_or(false)
    }

    pub fn collect(&self) -> Result<Map<String, Value>, String> {
        #[cfg(windows)]
        if let Some(remote) = self.remote.lock().map_err(|_| "管理员后台锁不可用")?.as_mut() {
            return serde_json::from_value(remote.request("collect", None)?).map_err(|error| error.to_string());
        }
        self.collect_local()
    }

    pub fn active_instances(&self) -> Result<Vec<String>, String> {
        #[cfg(windows)]
        if let Some(remote) = self.remote.lock().map_err(|_| "管理员后台锁不可用")?.as_mut() {
            return serde_json::from_value(remote.request("instances", None)?).map_err(|error| error.to_string());
        }
        Ok(self.active_instances.lock().map_err(|_| "网络实例记录不可用")?.iter().cloned().collect())
    }

    pub fn start(&self, config: &str) -> Result<(), String> {
        #[cfg(windows)]
        if let Some(remote) = self.remote.lock().map_err(|_| "管理员后台锁不可用")?.as_mut() {
            remote.request("start", Some(config))?;
            return Ok(());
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
        if let Some(remote) = self.remote.lock().map_err(|_| "管理员后台锁不可用")?.as_mut() {
            remote.request("stop", Some(instance))?;
            return Ok(());
        }
        self.stop_local(instance)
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
