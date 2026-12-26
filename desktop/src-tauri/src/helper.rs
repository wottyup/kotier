use crate::engine::Engine;
use serde_json::{json, Value};
use std::{io::{BufRead, BufReader, Write}, net::{TcpListener, TcpStream}, os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle}, path::PathBuf, sync::Arc, time::{Duration, Instant}};

pub struct RemoteEngine {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    abort_handle: Arc<AbortHandle>,
    poisoned: bool,
    elevated: bool,
}

pub struct AbortHandle {
    watchdog: TcpStream,
    command: TcpStream,
    process: OwnedHandle,
    job: Option<OwnedHandle>,
}

struct PendingProcess(Option<OwnedHandle>);

impl PendingProcess {
    fn handle(&self) -> &OwnedHandle { self.0.as_ref().unwrap() }
    fn take(&mut self) -> OwnedHandle { self.0.take().unwrap() }
}

impl Drop for PendingProcess {
    fn drop(&mut self) {
        if let Some(process) = &self.0 { let _ = terminate_process(process); }
    }
}

fn process_has_exited(process: &OwnedHandle) -> bool {
    use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::{GetExitCodeProcess, WaitForSingleObject}};
    let mut code = 259;
    unsafe { WaitForSingleObject(process.as_raw_handle(), 0) == WAIT_OBJECT_0 ||
        (GetExitCodeProcess(process.as_raw_handle(), &mut code) != 0 && code != 259) }
}

fn terminate_process(process: &OwnedHandle) -> Result<(), String> {
    use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::{TerminateProcess, WaitForSingleObject}};
    let handle = process.as_raw_handle();
    if process_has_exited(process) { return Ok(()); }
    if unsafe { TerminateProcess(handle, 1) } == 0 {
        // Windows returns access denied if the process finished during the race.
        let error = std::io::Error::last_os_error();
        if unsafe { WaitForSingleObject(handle, 1000) } == WAIT_OBJECT_0 || process_has_exited(process) { return Ok(()); }
        return Err(format!("管理员后台无法结束：{error}"));
    }
    if unsafe { WaitForSingleObject(handle, 3000) } != WAIT_OBJECT_0 && !process_has_exited(process) {
        return Err("管理员后台退出超时".into());
    }
    Ok(())
}

impl AbortHandle {
    pub fn signal_abort(&self) -> Result<(), String> {
        // Wake a status reader holding the command mutex even if the helper
        // is stuck inside Windows or FFI and cannot close its socket itself.
        let _ = self.command.shutdown(std::net::Shutdown::Both);
        let mut signal = &self.watchdog;
        let _ = signal.write_all(&[1]);
        let _ = self.watchdog.shutdown(std::net::Shutdown::Both);
        if let Some(job) = &self.job {
            if unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(job.as_raw_handle(), 0) } == 0 { return Err(std::io::Error::last_os_error().to_string()); }
        }
        Ok(())
    }

    pub fn abort(&self) -> Result<(), String> {
        use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};
        if self.has_exited() { return Ok(()); }
        // The watchdog uses a separate socket, so a blocked FFI call cannot
        // hide a pending command from it.
        self.signal_abort()?;
        // Windows may report the exit code before signaling a process whose
        // suspended threads are finishing termination. Do not retry termination
        // on that already-exited process and turn a successful stop into error 5.
        if self.has_exited() || unsafe { WaitForSingleObject(self.process.as_raw_handle(), 400) } == WAIT_OBJECT_0 || self.has_exited() {
            return Ok(());
        }
        terminate_process(&self.process)
    }

    pub fn has_exited(&self) -> bool {
        process_has_exited(&self.process)
    }

    #[cfg(test)]
    pub(crate) fn suspend_for_test(&self) {
        #[link(name = "ntdll")]
        extern "system" { fn NtSuspendProcess(process: windows_sys::Win32::Foundation::HANDLE) -> i32; }
        assert_eq!(unsafe { NtSuspendProcess(self.process.as_raw_handle()) }, 0);
    }
}

const MAX_REQUEST_BYTES: usize = 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

impl Drop for RemoteEngine {
    fn drop(&mut self) {
        let _ = self.writer.shutdown(std::net::Shutdown::Both);
    }
}

impl RemoteEngine {
    pub fn abort_handle(&self) -> Arc<AbortHandle> { Arc::clone(&self.abort_handle) }

    pub fn has_exited(&self) -> bool { self.abort_handle.has_exited() }

    pub fn is_poisoned(&self) -> bool { self.poisoned }

    pub fn is_elevated(&self) -> bool { self.elevated }

    pub fn abort(&self) -> Result<(), String> {
        self.abort_handle.abort()
    }

    pub fn request(&mut self, command: &str, value: Option<&str>) -> Result<Value, String> {
        if self.poisoned { return Err("管理员后台状态通道已超时，请关闭旧网络后重试".into()); }
        let mut request = serde_json::to_vec(&json!({"command": command, "value": value})).map_err(|error| error.to_string())?;
        request.push(b'\n');
        if request.len() > MAX_REQUEST_BYTES { return Err("网络配置过大".into()); }
        // The first start can include Windows loading and inspecting the DLL.
        // Keep that allowance separate from status and shutdown timeouts.
        let timeout = match command { "start" => 7, "collect" => 4, _ => 3 };
        self.reader.get_ref().set_read_timeout(Some(Duration::from_secs(timeout))).map_err(|error| error.to_string())?;
        self.writer.write_all(&request).map_err(|error| { self.poisoned = true; error.to_string() })?;
        let mut line = String::new();
        if self.reader.read_line(&mut line).map_err(|error| { self.poisoned = true; format!("管理员后台无响应：{error}") })? == 0 {
            self.poisoned = true;
            return Err("管理员后台已退出，请重新运行网络".into());
        }
        if line.len() > MAX_RESPONSE_BYTES { self.poisoned = true; return Err("管理员后台响应过大".into()); }
        let response: Value = serde_json::from_str(&line).map_err(|error| { self.poisoned = true; error.to_string() })?;
        if let Some(error) = response.get("error").and_then(Value::as_str) { return Err(error.to_owned()); }
        response.get("result").cloned().ok_or_else(|| { self.poisoned = true; "管理员后台响应无效".into() })
    }
}

pub fn launch(require_admin: bool) -> Result<RemoteEngine, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::{Shell::{ShellExecuteExW, SHELLEXECUTEINFOW, SEE_MASK_NOCLOSEPROCESS}, WindowsAndMessaging::SW_HIDE};
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|error| error.to_string())?;
    listener.set_nonblocking(true).map_err(|error| error.to_string())?;
    let port = listener.local_addr().map_err(|error| error.to_string())?.port();
    let token = uuid::Uuid::new_v4().to_string();
    #[cfg(not(test))]
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    #[cfg(test)]
    let executable = PathBuf::from(std::env::var_os("KOTIER_TEST_HELPER_EXE")
        .ok_or("KOTIER_TEST_HELPER_EXE must point to the built desktop executable")?);
    let elevated = crate::is_elevated();
    let argument = format!("--engine-helper={port}:{token}");
    let handle = if !require_admin || elevated {
        use std::{os::windows::process::CommandExt, process::{Command, Stdio}};
        // A system service has no interactive shell; inherit its session and token.
        let child = Command::new(&executable).arg(&argument)
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn().map_err(|error| format!("网络后台启动失败：{error}"))?;
        OwnedHandle::from(child)
    } else {
        let path: Vec<u16> = executable.as_os_str().encode_wide().chain(Some(0)).collect();
        let action: Vec<u16> = "runas".encode_utf16().chain(Some(0)).collect();
        let args: Vec<u16> = argument.encode_utf16().chain(Some(0)).collect();
        let mut info = SHELLEXECUTEINFOW::default();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = action.as_ptr(); info.lpFile = path.as_ptr(); info.lpParameters = args.as_ptr(); info.nShow = SW_HIDE;
        if unsafe { ShellExecuteExW(&mut info) } == 0 { return Err(format!("Windows 网络后台启动或授权未完成：{}", std::io::Error::last_os_error())); }
        if info.hProcess.is_null() { return Err("无法记录管理员后台进程".into()); }
        unsafe { OwnedHandle::from_raw_handle(info.hProcess) }
    };
    // Retaining the exact process handle prevents PID reuse from targeting another process.
    let mut process = PendingProcess(Some(handle));
    let job = if !require_admin || elevated {
        use windows_sys::Win32::System::JobObjects::*;
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() { return Err(std::io::Error::last_os_error().to_string()); }
        let job = unsafe { OwnedHandle::from_raw_handle(handle) };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if unsafe { SetInformationJobObject(job.as_raw_handle(), JobObjectExtendedLimitInformation, (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(), std::mem::size_of_val(&info) as u32) } == 0 ||
            unsafe { AssignProcessToJobObject(job.as_raw_handle(), process.handle().as_raw_handle()) } == 0 { return Err(std::io::Error::last_os_error().to_string()); }
        Some(job)
    } else { None };
    // ShellExecuteExW already waited for the interactive consent dialog.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut command_stream = None;
    let mut watchdog_stream = None;
    let mut command_at = None;
    loop {
        if unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(process.handle().as_raw_handle(), 0) }
            == windows_sys::Win32::Foundation::WAIT_OBJECT_0 {
            return Err("管理员后台提前退出".into());
        }
        match listener.accept() {
            Ok((stream, address)) if address.ip().is_loopback() => {
                // On Windows an accepted socket can inherit the listener's
                // nonblocking mode. Handshake and requests need blocking I/O.
                stream.set_nonblocking(false).map_err(|error| error.to_string())?;
                stream.set_nodelay(true).map_err(|error| error.to_string())?;
                stream.set_read_timeout(Some(Duration::from_secs(3))).map_err(|error| error.to_string())?;
                stream.set_write_timeout(Some(Duration::from_secs(2))).map_err(|error| error.to_string())?;
                let mut reader = BufReader::new(stream.try_clone().map_err(|error| error.to_string())?);
                let mut greeting = String::new();
                reader.read_line(&mut greeting).map_err(|error| error.to_string())?;
                if greeting.trim_end() == format!("{token}:command") {
                    command_stream = Some(stream);
                    command_at = Some(Instant::now());
                }
                else if greeting.trim_end() == format!("{token}:watchdog") { watchdog_stream = Some(stream); }
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(error.to_string()),
        }
        if command_stream.is_some() && watchdog_stream.is_some() {
            let stream = command_stream.take().unwrap();
            let watchdog = watchdog_stream.take().unwrap();
            watchdog.set_write_timeout(Some(Duration::from_secs(2))).map_err(|error| error.to_string())?;
            let reader = BufReader::new(stream.try_clone().map_err(|error| error.to_string())?);
            let command = stream.try_clone().map_err(|error| error.to_string())?;
            let abort_handle = Arc::new(AbortHandle { watchdog, command, process: process.take(), job });
            return Ok(RemoteEngine { reader, writer: stream, abort_handle, poisoned: false, elevated: elevated || require_admin });
        }
        if command_at.is_some_and(|started| started.elapsed() > Duration::from_secs(12)) {
            return Err("管理员后台监控通道启动超时".into());
        }
        if Instant::now() >= deadline {
            return Err("管理员后台启动超时".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn run(argument: &str) -> Result<(), String> {
    let (port, token) = argument.split_once(':').ok_or("管理员后台参数无效")?;
    if uuid::Uuid::parse_str(token).is_err() { return Err("管理员后台令牌无效".into()); }
    let port: u16 = port.parse().map_err(|_| "管理员后台端口无效")?;
    let mut writer = TcpStream::connect(("127.0.0.1", port)).map_err(|error| error.to_string())?;
    writer.set_nodelay(true).map_err(|error| error.to_string())?;
    writer.write_all(format!("{token}:command\n").as_bytes()).map_err(|error| error.to_string())?;
    writer.flush().map_err(|error| error.to_string())?;
    let mut reader = BufReader::new(writer.try_clone().map_err(|error| error.to_string())?);
    let mut parent_connection = TcpStream::connect(("127.0.0.1", port)).map_err(|error| error.to_string())?;
    parent_connection.write_all(format!("{token}:watchdog").as_bytes()).map_err(|error| error.to_string())?;
    parent_connection.write_all(&[10]).map_err(|error| error.to_string())?;
    parent_connection.flush().map_err(|error| error.to_string())?;
    // A separate socket keeps watchdog signals independent of command data.
    std::thread::spawn(move || {
        let end_process = || unsafe {
            use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
            // ExitProcess can wait on a wedged DLL's detach handler. A stop or
            // lost parent is an explicit abort and must terminate independently.
            TerminateProcess(GetCurrentProcess(), 0);
        };
        let mut byte = [0u8; 1];
        loop {
            match std::io::Read::read(&mut parent_connection, &mut byte) {
                Ok(0) | Err(_) => { end_process(); break; }
                Ok(_) if byte[0] == 1 => { end_process(); break; }
                Ok(_) => {}
            }
        }
    });
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let install_dir = executable.parent().ok_or("找不到安装目录")?;
    let resource_path = install_dir.join("resources").join("easytier_ffi.dll");
    let path = if resource_path.exists() { resource_path } else { install_dir.join("easytier_ffi.dll") };
    let path: PathBuf = if path.exists() { path } else { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/easytier_ffi.dll") };
    let engine = Engine::local(path);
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
        // Writing each JSON token to a TCP socket separately used to block
        // control commands behind thousands of tiny writes for every poll.
        let mut frame = serde_json::to_vec(&response).map_err(|error| error.to_string())?;
        frame.push(b'\n');
        writer.write_all(&frame).map_err(|error| error.to_string())?;
    }
    Ok(())
}
