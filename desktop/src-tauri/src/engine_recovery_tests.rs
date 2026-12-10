use super::*;
use std::time::{Duration, Instant};

struct Cleanup(Arc<Engine>);

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Ok(Some(handle)) = self.0.remote_abort_handle() { let _ = handle.abort(); }
    }
}

fn profile(name: &str, tun: bool) -> String {
    format!(r#"instance_name = "{name}"
dhcp = false
listeners = []
[network_identity]
network_name = "kotier-recovery-test"
network_secret = "local-test-only"
[flags]
no_tun = {}
enable_kcp_proxy = false
disable_kcp_input = true
enable_quic_proxy = false
disable_quic_input = true
enable_ipv6 = false
disable_upnp = true
disable_tcp_hole_punching = true
disable_udp_hole_punching = true
"#, !tun)
}

#[test]
#[ignore = "Starts a real Windows helper; set KOTIER_TEST_HELPER_EXE to the built app"]
fn isolated_core_stops_after_status_hang_and_restarts() {
    let core = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/easytier_ffi.dll");
    let engine = Arc::new(Engine::new(core));
    let _cleanup = Cleanup(Arc::clone(&engine));
    assert!(engine.available());
    assert!(engine.collect().unwrap().is_empty());
    assert!(!engine.test_core_loaded_in_window());

    let name = "kotier-recovery-test";
    let config = profile(name, false);
    engine.start(&config).unwrap();
    let original = engine.remote_abort_handle().unwrap().expect("isolated helper must exist");
    assert!(!engine.test_core_loaded_in_window(), "FFI must never load in the window process");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let infos = engine.collect().unwrap();
        if let Some(info) = infos.get(name).filter(|info| info.get("running").and_then(Value::as_bool) == Some(true)) {
            assert!(info.get("core_heartbeat_age_ms").and_then(Value::as_u64).is_some_and(|age| age < 15_000),
                "the packaged core must expose a live network runtime heartbeat");
            break;
        }
        assert!(Instant::now() < deadline, "test instance did not start");
        std::thread::sleep(Duration::from_millis(100));
    }

    // Reproduce the real contention: status holds the command mutex while the
    // helper is unable to answer; stopping must still terminate that process.
    original.suspend_for_test();
    let reader = Arc::clone(&engine);
    let collection = std::thread::spawn(move || reader.collect());
    std::thread::sleep(Duration::from_millis(200));
    let stopped_at = Instant::now();
    let all_stopped = tauri::async_runtime::block_on(stop_engine(Arc::clone(&engine), name.into())).unwrap();
    assert!(all_stopped);
    assert!(stopped_at.elapsed() < Duration::from_secs(23));
    assert!(original.has_exited());
    assert!(collection.join().unwrap().is_err());
    assert!(engine.active_instances().unwrap().is_empty());
    assert!(engine.collect().unwrap().is_empty());
    eprintln!("unresponsive helper stopped in {:.2}s", stopped_at.elapsed().as_secs_f64());

    engine.start(&config).unwrap();
    let replacement = engine.remote_abort_handle().unwrap().unwrap();
    assert!(!Arc::ptr_eq(&original, &replacement));
    assert!(engine.stop_with_expected_remote(name, Some(original)).is_err(), "stale stop must not affect replacement");
    assert!(!replacement.has_exited());
    tauri::async_runtime::block_on(stop_engine(Arc::clone(&engine), name.into())).unwrap();
    assert!(engine.active_instances().unwrap().is_empty());
    assert!(engine.collect().unwrap().is_empty());

    if is_elevated() {
        engine.start(&profile("kotier-admin-recovery-test", true)).unwrap();
        assert!(engine.remote_abort_handle().unwrap().is_some());
        assert!(!engine.test_core_loaded_in_window(), "admin startup must also use the helper");
        tauri::async_runtime::block_on(stop_engine(Arc::clone(&engine), "kotier-admin-recovery-test".into())).unwrap();
        assert!(engine.active_instances().unwrap().is_empty());
    }
}
