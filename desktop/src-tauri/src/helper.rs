use crate::engine::Engine;
use serde_json::{json, Value};
use std::{io::{BufRead, BufReader, Write}, net::{TcpListener, TcpStream}, path::PathBuf, time::{Duration, Instant}};

pub struct RemoteEngine {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

const MAX_REQUEST_BYTES: usize = 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

impl Drop for RemoteEngine {
    fn drop(&mut self) {
        let _ = self.writer.shutdown(std::net::Shutdown::Both);
    }
}

impl RemoteEngine {
    pub fn request(&mut self, command: &str, value: Option<&str>) -> Result<Value, String> {
        let request = serde_json::to_vec(&json!({"command": command, "value": value})).map_err(|error| error.to_string())?;
        if request.len() > MAX_REQUEST_BYTES { return Err("网络配置过大".into()); }
        self.writer.write_all(&request).map_err(|error| error.to_string())?;
        self.writer.write_all(b"\n").map_err(|error| error.to_string())?;
        self.writer.flush().map_err(|error| error.to_string())?;
        let mut line = String::new();
        if self.reader.read_line(&mut line).map_err(|error| format!("管理员后台无响应：{error}"))? == 0 {
            return Err("管理员后台已退出，请重新运行网络".into());
        }
        if line.len() > MAX_RESPONSE_BYTES { return Err("管理员后台响应过大".into()); }
        let response: Value = serde_json::from_str(&line).map_err(|error| error.to_string())?;
        if let Some(error) = response.get("error").and_then(Value::as_str) { return Err(error.to_owned()); }
        response.get("result").cloned().ok_or("管理员后台响应无效".into())
    }
}

pub fn launch() -> Result<RemoteEngine, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_HIDE};
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|error| error.to_string())?;
    listener.set_nonblocking(true).map_err(|error| error.to_string())?;
    let port = listener.local_addr().map_err(|error| error.to_string())?.port();
    let token = uuid::Uuid::new_v4().to_string();
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let path: Vec<u16> = executable.as_os_str().encode_wide().chain(Some(0)).collect();
    let action: Vec<u16> = "runas".encode_utf16().chain(Some(0)).collect();
    let args: Vec<u16> = format!("--engine-helper={port}:{token}").encode_utf16().chain(Some(0)).collect();
    let launched = unsafe { ShellExecuteW(std::ptr::null_mut(), action.as_ptr(), path.as_ptr(), args.as_ptr(), std::ptr::null(), SW_HIDE) };
    if launched as isize <= 32 { return Err("Windows 管理员授权未完成".into()); }
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        match listener.accept() {
            Ok((stream, address)) if address.ip().is_loopback() => {
                // On Windows an accepted socket can inherit the listener's
                // nonblocking mode. Handshake and requests need blocking I/O.
                stream.set_nonblocking(false).map_err(|error| error.to_string())?;
                stream.set_read_timeout(Some(Duration::from_secs(45))).map_err(|error| error.to_string())?;
                stream.set_write_timeout(Some(Duration::from_secs(45))).map_err(|error| error.to_string())?;
                let mut reader = BufReader::new(stream.try_clone().map_err(|error| error.to_string())?);
                let mut greeting = String::new();
                reader.read_line(&mut greeting).map_err(|error| error.to_string())?;
                if greeting.trim_end() != token { continue; }
                return Ok(RemoteEngine { reader, writer: stream });
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(error.to_string()),
        }
        if Instant::now() >= deadline { return Err("管理员后台启动超时".into()); }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn run(argument: &str) -> Result<(), String> {
    if !crate::is_elevated() { return Err("管理员后台没有所需权限".into()); }
    let (port, token) = argument.split_once(':').ok_or("管理员后台参数无效")?;
    if uuid::Uuid::parse_str(token).is_err() { return Err("管理员后台令牌无效".into()); }
    let port: u16 = port.parse().map_err(|_| "管理员后台端口无效")?;
    let mut writer = TcpStream::connect(("127.0.0.1", port)).map_err(|error| error.to_string())?;
    writer.write_all(format!("{token}\n").as_bytes()).map_err(|error| error.to_string())?;
    writer.flush().map_err(|error| error.to_string())?;
    let mut reader = BufReader::new(writer.try_clone().map_err(|error| error.to_string())?);
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let install_dir = executable.parent().ok_or("找不到安装目录")?;
    let resource_path = install_dir.join("resources").join("easytier_ffi.dll");
    let path = if resource_path.exists() { resource_path } else { install_dir.join("easytier_ffi.dll") };
    let path: PathBuf = if path.exists() { path } else { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/easytier_ffi.dll") };
    let engine = Engine::new(path);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).map_err(|error| error.to_string())? == 0 { break; }
        if line.len() > MAX_REQUEST_BYTES { return Err("管理员后台请求过大".into()); }
        let result = (|| -> Result<Value, String> {
            let request: Value = serde_json::from_str(&line).map_err(|error| error.to_string())?;
            let value = request.get("value").and_then(Value::as_str).unwrap_or_default();
            match request.get("command").and_then(Value::as_str) {
                Some("available") => Ok(json!(engine.available())),
                Some("collect") => Ok(Value::Object(engine.collect()?)),
                Some("instances") => Ok(json!(engine.active_instances()?)),
                Some("start") => { engine.start(value)?; Ok(Value::Null) },
                Some("stop") => { engine.stop(value)?; Ok(Value::Null) },
                _ => Err("未知的管理员后台指令".into()),
            }
        })();
        let response = match result { Ok(value) => json!({"result": value}), Err(error) => json!({"error": error}) };
        serde_json::to_writer(&mut writer, &response).map_err(|error| error.to_string())?;
        writer.write_all(b"\n").map_err(|error| error.to_string())?;
        writer.flush().map_err(|error| error.to_string())?;
    }
    Ok(())
}
