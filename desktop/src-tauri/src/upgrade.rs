//! NSIS runs this copy from its private extraction directory, never from a
//! destination that is about to be replaced. No WebView or network is started.
use crate::service;
use std::{
    ffi::OsString,
    fs, io,
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
        },
        Threading::{
            CreateEventW, OpenEventW, OpenProcess, QueryFullProcessImageNameW, SetEvent, TerminateProcess,
            WaitForSingleObject, EVENT_MODIFY_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            PROCESS_TERMINATE,
        },
    },
};

const CLIENT: &str = "kotier-desktop-web.exe";
const FILES: &[&str] = &[
    "Packet.dll",
    "easytier_ffi.dll",
    "wintun.dll",
    "WinDivert64.sys",
    "uninstall.exe",
    CLIENT,
];

fn event_name(pid: u32) -> Vec<u16> {
    format!(r"Local\Kotier.Upgrade.Exit.{pid}")
        .encode_utf16()
        .chain(Some(0))
        .collect()
}

pub fn shutdown_event() -> Option<OwnedHandle> {
    let raw = unsafe { CreateEventW(std::ptr::null(), 0, 0, event_name(std::process::id()).as_ptr()) };
    (!raw.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(raw) })
}

fn request_exit(pid: u32) -> bool {
    let raw = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, event_name(pid).as_ptr()) };
    if raw.is_null() {
        return false;
    }
    let event = unsafe { OwnedHandle::from_raw_handle(raw) };
    unsafe { SetEvent(event.as_raw_handle()) != 0 }
}

struct Client {
    pid: u32,
    handle: OwnedHandle,
    can_stop: bool,
}

impl Client {
    fn exited(&self, timeout: u32) -> bool {
        unsafe { WaitForSingleObject(self.handle.as_raw_handle(), timeout) == WAIT_OBJECT_0 }
    }

    fn matching(pid: u32, target: &Path, sid: &str) -> Option<Self> {
        if pid == std::process::id() {
            return None;
        }
        let query = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        let mut raw = unsafe { OpenProcess(query | PROCESS_TERMINATE, 0, pid) };
        let can_stop = !raw.is_null();
        if !can_stop {
            raw = unsafe { OpenProcess(query, 0, pid) };
        }
        if raw.is_null() {
            return None;
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut buffer = vec![0; 32768];
        let mut len = buffer.len() as u32;
        if unsafe { QueryFullProcessImageNameW(raw, 0, buffer.as_mut_ptr(), &mut len) } == 0 {
            return None;
        }
        let image = PathBuf::from(OsString::from_wide(&buffer[..len as usize]));
        if fs::canonicalize(image).ok()? != target || service::process_sid(raw).ok()? != sid {
            return None;
        }
        Some(Self {
            pid,
            handle,
            can_stop,
        })
    }
}

fn running_clients(target: &Path) -> io::Result<Vec<Client>> {
    let target = fs::canonicalize(target)?;
    let sid = service::current_sid().map_err(io::Error::other)?;
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut processes = Vec::new();
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while found != 0 {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        if String::from_utf16_lossy(&entry.szExeFile[..len]).eq_ignore_ascii_case(CLIENT) {
            if let Some(client) = Client::matching(entry.th32ProcessID, &target, &sid) {
                processes.push(client);
            }
        }
        found = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
        return Err(err);
    }
    Ok(processes)
}

// Ask the GUI to close first. Its watchdog also drains the elevated engine.
// Before beta.4 there was no quit event. Only fall back to terminating an
// exact path + owner match, using the original handle rather than a reused PID.
fn close_clients(dir: &Path) -> io::Result<()> {
    let target = dir.join(CLIENT);
    if !target.try_exists()? {
        return Ok(());
    }
    let clients = running_clients(&target)?;
    let mut signaled = false;
    for client in &clients {
        if !client.exited(0) {
            signaled |= request_exit(client.pid);
        }
    }
    if signaled {
        let until = Instant::now() + Duration::from_secs(4);
        for client in &clients {
            client.exited(until.saturating_duration_since(Instant::now()).as_millis() as u32);
        }
    }
    for client in &clients {
        if client.can_stop && !client.exited(0) {
            unsafe {
                TerminateProcess(client.handle.as_raw_handle(), 0);
            }
        }
    }
    let until = Instant::now() + Duration::from_secs(6);
    for client in &clients {
        if !client.exited(until.saturating_duration_since(Instant::now()).as_millis() as u32) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("Kotier 进程 {} 仍在运行", client.pid),
            ));
        }
    }
    Ok(())
}

// Staging on the same volume makes both the switchover and rollback renames.
// An in-use image can be renamed on Windows even if direct truncation fails.
fn move_file(source: &Path, destination: &Path) -> io::Result<()> {
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        match fs::rename(source, destination) {
            Err(err) if matches!(err.raw_os_error(), Some(5 | 32 | 33 | 1224)) && Instant::now() < until => {
                thread::sleep(Duration::from_millis(150));
            }
            result => return result,
        }
    }
}

pub(crate) struct Payload {
    root: PathBuf,
    stage: PathBuf,
    files: Vec<String>,
    keep_backup: bool,
}

impl Payload {
    pub fn new(root: &Path) -> io::Result<Self> {
        let stage = root.join(format!(".kotier-update-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&stage)?;
        Ok(Self {
            root: root.to_owned(),
            stage,
            files: vec![],
            keep_backup: false,
        })
    }

    pub fn add(&mut self, source: &Path, name: &str) -> io::Result<()> {
        let destination = self.root.join(name);
        if !source.is_file() || fs::metadata(source)?.len() == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("安装包缺少 {name}"),
            ));
        }
        if let Ok(metadata) = fs::symlink_metadata(&destination) {
            if !metadata.is_file() || metadata.is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("安装位置异常：{name}"),
                ));
            }
            if fs::metadata(source)?.len() == metadata.len()
                && fs::read(&destination).is_ok_and(|old| fs::read(source).is_ok_and(|new| new == old))
            {
                return Ok(());
            }
        }
        self.files.push(name.to_owned());
        fs::copy(source, self.stage.join(name))?;
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn apply(&mut self) -> io::Result<()> {
        let mut changed = Vec::new();
        for name in &self.files {
            let dest = self.root.join(name);
            let backup = self.stage.join(format!("{name}.old"));
            let staged = self.stage.join(name);
            let result = (|| {
                let existed = dest.try_exists()?;
                if existed {
                    if let Err(error) = move_file(&dest, &backup) {
                        // A loaded driver stays in place until a future upgrade.
                        if name == "WinDivert64.sys"
                            && matches!(error.raw_os_error(), Some(5 | 32 | 33 | 1224))
                        {
                            return Ok(());
                        }
                        return Err(error);
                    }
                }
                changed.push((dest.clone(), staged.clone(), existed.then_some(backup)));
                move_file(&staged, &dest)
            })();
            if let Err(err) = result {
                for (dest, staged, backup) in changed.into_iter().rev() {
                    if !staged.exists() && move_file(&dest, &staged).is_err() {
                        self.keep_backup = true;
                    }
                    if let Some(backup) = backup {
                        if move_file(&backup, &dest).is_err() {
                            self.keep_backup = true;
                        }
                    }
                }
                if self.keep_backup {
                    return Err(io::Error::other(format!(
                        "替换 {name} 失败，备份保留在 {}：{err}",
                        self.stage.display()
                    )));
                }
                return Err(io::Error::other(format!("无法替换 {name}：{err}")));
            }
        }
        Ok(())
    }
}

impl Drop for Payload {
    fn drop(&mut self) {
        if !self.keep_backup {
            // Only touch the known payload names in this instance's private directory.
            for name in &self.files {
                let _ = fs::remove_file(self.stage.join(name));
                let _ = fs::remove_file(self.stage.join(format!("{name}.old")));
            }
            let _ = fs::remove_dir(&self.stage);
        }
    }
}

fn install(source: &Path, destination: &Path) -> io::Result<()> {
    let mut payload = Payload::new(destination)?;
    for &name in FILES {
        let file = if name == "WinDivert64.sys" {
            "WinDivert64.sys.new"
        } else {
            name
        };
        payload
            .add(&source.join(file), name)
            .map_err(|err| io::Error::other(format!("准备 {name} 失败：{err}")))?;
    }
    close_clients(destination)?;
    payload.apply()
}

pub fn installer_entry() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    let command = args.next()?;
    if command != "--install-kotier" && command != "--close-kotier" {
        return None;
    }
    let result = (|| -> io::Result<()> {
        let dir = args
            .next()
            .map(PathBuf::from)
            .ok_or(io::ErrorKind::InvalidInput)?;
        if !dir.is_absolute() || !dir.is_dir() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if command == "--close-kotier" {
            return close_clients(&dir);
        }
        let exe = std::env::current_exe()?;
        let source = exe.parent().ok_or(io::ErrorKind::InvalidInput)?;
        install(source, &dir)
    })();
    match result {
        Ok(()) => Some(0),
        Err(err) => {
            eprintln!("Kotier 安装失败：{err}");
            let msg = format!("{err}");
            let mut bytes = vec![0xff, 0xfe];
            bytes.extend(msg.encode_utf16().flat_map(u16::to_le_bytes));
            if let Ok(exe) = std::env::current_exe() {
                let _ = fs::write(exe.with_file_name("kotier-install-error.txt"), bytes);
            }
            Some(if err.kind() == io::ErrorKind::PermissionDenied {
                5
            } else {
                1
            })
        }
    }
}
