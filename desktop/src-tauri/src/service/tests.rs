use super::*;

static TEST_SERVICE: Mutex<()> = Mutex::new(());

struct Cleanup;
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = setup::elevated("disable", &ServiceConfig::default());
    }
}

fn restart() {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).unwrap();
    let service = manager.open_service(NAME, ServiceAccess::ALL_ACCESS).unwrap();
    service.stop().unwrap();
    let deadline = Instant::now() + Duration::from_secs(25);
    while service.query_status().unwrap().current_state != ServiceState::Stopped {
        assert!(Instant::now() < deadline, "SCM service stop timed out");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(service.query_status().unwrap().exit_code, windows_service::service::ServiceExitCode::Win32(0), "SCM must report a clean stop");
    service.start(&[] as &[&OsStr]).unwrap();
    while !status().running {
        assert!(Instant::now() < deadline, "SCM service restart timed out");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn running() -> bool {
    request("snapshot", Value::Null).ok().and_then(|snapshot| snapshot["runtime"]["kotier-service-test"]["running"].as_bool()).unwrap_or(false)
}

fn await_running(expected: bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if running() == expected { break; }
        assert!(Instant::now() < deadline, "service network state did not converge to {expected}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn as_ordinary_owner<T>(action: impl FnOnce() -> T) -> T {
    use windows_sys::Win32::{Security::*, System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION}, UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId}};
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetShellWindow(), &mut pid); }
    assert_ne!(pid, 0, "test needs an ordinary Windows desktop session");
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    assert!(!process.is_null());
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    let mut raw = std::ptr::null_mut();
    assert_ne!(unsafe { OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY | TOKEN_DUPLICATE, &mut raw) }, 0);
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut administrators = [0u32; (SECURITY_MAX_SID_SIZE as usize).div_ceil(4)];
    let mut size = std::mem::size_of_val(&administrators) as u32;
    assert_ne!(unsafe { CreateWellKnownSid(WinBuiltinAdministratorsSid, std::ptr::null_mut(), administrators.as_mut_ptr().cast(), &mut size) }, 0);
    assert_ne!(unsafe { DuplicateTokenEx(token.as_raw_handle(), TOKEN_QUERY | TOKEN_IMPERSONATE, std::ptr::null(), SecurityImpersonation, TokenImpersonation, &mut raw) }, 0);
    let restricted = unsafe { OwnedHandle::from_raw_handle(raw) };
    struct Revert;
    impl Drop for Revert { fn drop(&mut self) { unsafe { RevertToSelf(); } } }
    assert_ne!(unsafe { ImpersonateLoggedOnUser(restricted.as_raw_handle()) }, 0);
    let _revert = Revert;
    let mut member = 1;
    let checked = unsafe { CheckTokenMembership(std::ptr::null_mut(), administrators.as_mut_ptr().cast(), &mut member) };
    let error = std::io::Error::last_os_error();
    if checked == 0 || member != 0 {
        drop(_revert);
        panic!("test token must be nonadministrator: checked={checked}, member={member}, error={error}");
    }
    let result = action();
    drop(_revert);
    result
}

#[test]
#[ignore = "Uses the real service pipe name; run only with KotierNetwork uninstalled"]
fn pipe_allows_owner_without_administrator_membership() {
    let _exclusive = TEST_SERVICE.lock().unwrap();
    assert!(!enabled().unwrap());
    let _listener = pipe::listener(&current_sid().unwrap(), true).unwrap();
    as_ordinary_owner(|| pipe::client(std::process::id())).unwrap();
}

#[test]
#[ignore = "Installs a temporary real Windows service; needs admin and KOTIER_TEST_HELPER_EXE"]
fn service_survives_clients_and_restores_only_connected_networks() {
    let _exclusive = TEST_SERVICE.lock().unwrap();
    assert!(crate::is_elevated());
    assert!(!enabled().unwrap(), "never replace an existing user service during a test");
    assert!(!directory().unwrap().exists(), "test needs a clean service data directory");
    let _cleanup = Cleanup;
    let profile = json!({ "instance_name": "kotier-service-test", "network_name": "kotier-local-service-test", "network_secret": "local-test-only",
        "dhcp": false, "no_tun": true, "listen_addresses": ["tcp://127.0.0.1:0"], "servers": [], "enable_kcp_proxy": false, "enable_quic_proxy": false,
        "enable_ipv6": false, "disable_upnp": true, "disable_tcp_hole_punching": true, "disable_udp_hole_punching": true });
    let config = ServiceConfig { owner: current_sid().unwrap(), profiles: vec![profile.clone()], desired: vec!["kotier-service-test".into()] };
    setup::elevated("enable", &config).unwrap();
    assert!(status().running);
    std::thread::sleep(Duration::from_millis(300));
    assert!(request("instances", Value::Null).unwrap().as_array().unwrap().is_empty(), "first service launch must stay idle until handover");
    as_ordinary_owner(|| request("activate", serde_json::to_value(&config).unwrap())).unwrap();
    await_running(true);
    // Each request closes its client connection. Core ownership remains in SCM.
    assert!(status().running);
    assert!(as_ordinary_owner(running));
    let service_status = system_status().unwrap().unwrap();
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).unwrap();
    let service = manager.open_service(NAME, ServiceAccess::QUERY_CONFIG).unwrap();
    assert_eq!(service.query_config().unwrap().start_type, windows_service::service::ServiceStartType::AutoStart);
    drop(service);
    drop(manager);
    eprintln!("service running without GUI, PID {}", service_status.process_id.unwrap());
    restart();
    await_running(true);
    as_ordinary_owner(|| request("stop", json!("kotier-service-test"))).unwrap();
    await_running(false);
    assert!(load_config().unwrap().desired.is_empty());
    restart();
    await_running(false);
    assert!(request("instances", Value::Null).unwrap().as_array().unwrap().is_empty());
    request("start", profile.clone()).unwrap();
    await_running(true);
    request("stop", json!("kotier-service-test")).unwrap();
    await_running(false);
    let (network, secret, code) = crate::connection::generate().unwrap();
    let mut room = profile;
    room["instance_name"] = json!("QtET-OneClick");
    room["hostname"] = json!("host");
    room["network_name"] = json!(network);
    room["network_secret"] = json!(secret);
    request("start_room", room).unwrap();
    assert_eq!(request("snapshot", Value::Null).unwrap()["one_click"]["code"], json!(code));
    request("stop", json!("QtET-OneClick")).unwrap();
    assert!(request("snapshot", Value::Null).unwrap()["one_click"].is_null());
    setup::elevated("disable", &ServiceConfig::default()).unwrap();
    assert!(!enabled().unwrap());
}
