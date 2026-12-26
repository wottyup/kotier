use std::{fs::{File, OpenOptions}, io::{Read, Write}, os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::{AsRawHandle, FromRawHandle}}, sync::atomic::{AtomicBool, Ordering}, time::{Duration, Instant}};
use windows_sys::Win32::{Foundation::{LocalFree, INVALID_HANDLE_VALUE}, Security::{Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1}, SECURITY_ATTRIBUTES}, Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX}, System::Pipes::*};

pub const NAME: &str = r"\\.\pipe\KotierNetwork";
const MAX_BYTES: usize = 8 * 1024 * 1024;
// FILE_GENERIC_READ | FILE_GENERIC_WRITE, excluding FILE_CREATE_PIPE_INSTANCE.
const CLIENT_ACCESS: u32 = 0x0012_019B;

fn wide(value: &str) -> Vec<u16> { std::ffi::OsStr::new(value).encode_wide().chain(Some(0)).collect() }

pub fn listener(owner: &str, first: bool) -> Result<File, String> {
    // Clients may exchange data, but may not create another pipe instance.
    // A medium integrity GUI can control its system service without elevation.
    let sddl = wide(&format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x{CLIENT_ACCESS:08X};;;{owner})S:(ML;;NW;;;ME)"));
    let mut descriptor = std::ptr::null_mut();
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut descriptor, std::ptr::null_mut()) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let security = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: descriptor, bInheritHandle: 0 };
    let handle = unsafe { CreateNamedPipeW(wide(NAME).as_ptr(), PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 }, PIPE_TYPE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS, 16, 65536, 65536, 0, &security) };
    unsafe { LocalFree(descriptor); }
    if handle == INVALID_HANDLE_VALUE { return Err(format!("创建网络服务通道失败：{}", std::io::Error::last_os_error())); }
    Ok(unsafe { File::from_raw_handle(handle) })
}

pub fn connected(pipe: &File) -> Result<bool, String> {
    if unsafe { ConnectNamedPipe(pipe.as_raw_handle(), std::ptr::null_mut()) } != 0 { return Ok(true); }
    match std::io::Error::last_os_error().raw_os_error() {
        Some(535) => Ok(true), // ERROR_PIPE_CONNECTED
        Some(232) => Ok(true), // Client disconnected before the server accepted.
        Some(536) => Ok(false), // ERROR_PIPE_LISTENING (nonblocking listener)
        _ => Err(std::io::Error::last_os_error().to_string()),
    }
}

pub fn client(expected_pid: u32) -> Result<File, String> {
    // Identification prevents a counterfeit server from impersonating this client.
    // The service creates its next listener after accepting the previous
    // request. A control command can arrive in that short gap during polling.
    let deadline = Instant::now() + Duration::from_millis(600);
    let file = loop {
        match OpenOptions::new().access_mode(CLIENT_ACCESS).security_qos_flags(0x0010_0000 | 0x0001_0000).open(NAME) {
            Ok(file) => break file,
            Err(error) if matches!(error.raw_os_error(), Some(231 | 2)) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(12));
            }
            Err(error) => return Err(format!("无法连接 Kotier 网络服务：{error}")),
        }
    };
    let mut pid = 0;
    if unsafe { GetNamedPipeServerProcessId(file.as_raw_handle(), &mut pid) } == 0 || pid != expected_pid {
        return Err("网络服务身份不匹配，请重新启动服务".into());
    }
    let mode = PIPE_READMODE_BYTE | PIPE_NOWAIT;
    if unsafe { SetNamedPipeHandleState(file.as_raw_handle(), &mode, std::ptr::null(), std::ptr::null()) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(file)
}

fn transfer(pipe: &mut File, bytes: &mut [u8], writing: bool, deadline: Instant, stopping: Option<&AtomicBool>) -> Result<(), String> {
    let mut offset = 0;
    while offset < bytes.len() {
        if stopping.is_some_and(|flag| flag.load(Ordering::Relaxed)) { return Err("网络服务正在停止".into()); }
        if Instant::now() >= deadline { return Err("网络服务响应超时，请关闭网络后重试".into()); }
        let result = if writing { pipe.write(&bytes[offset..]) } else { pipe.read(&mut bytes[offset..]) };
        match result {
            Ok(0) => std::thread::sleep(Duration::from_millis(10)),
            Ok(count) => offset += count,
            Err(error) if matches!(error.raw_os_error(), Some(232 | 231)) || error.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(10)),
            Err(error) => return Err(format!("网络服务通信失败：{error}")),
        }
    }
    Ok(())
}

pub fn send(pipe: &mut File, value: &serde_json::Value, deadline: Instant, stopping: Option<&AtomicBool>) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|error| error.to_string())?;
    if bytes.len() > MAX_BYTES { return Err("网络服务数据过大".into()); }
    let mut framed = (bytes.len() as u32).to_le_bytes().to_vec();
    framed.extend(bytes);
    transfer(pipe, &mut framed, true, deadline, stopping)
}

pub fn receive(pipe: &mut File, deadline: Instant, stopping: Option<&AtomicBool>) -> Result<serde_json::Value, String> {
    let mut size = [0u8; 4];
    transfer(pipe, &mut size, false, deadline, stopping)?;
    let size = u32::from_le_bytes(size) as usize;
    if size > MAX_BYTES { return Err("网络服务数据过大".into()); }
    let mut bytes = vec![0; size];
    transfer(pipe, &mut bytes, false, deadline, stopping)?;
    serde_json::from_slice(&bytes).map_err(|_| "网络服务返回了无效数据".into())
}
