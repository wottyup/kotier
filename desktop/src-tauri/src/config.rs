use serde_json::{json, Value};
use std::{fs, path::PathBuf};
use uuid::Uuid;

pub fn data_dir() -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or("找不到 Windows 用户配置目录")?;
    let dir = PathBuf::from(base).join("Wotty").join("KotierDesktop");
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(dir)
}

pub fn load(file: &str) -> Result<Vec<Value>, String> {
    let path = data_dir()?.join(file);
    if !path.exists() { return Ok(Vec::new()); }
    serde_json::from_slice(&fs::read(path).map_err(|error| error.to_string())?).map_err(|error| error.to_string())
}

pub fn save(file: &str, data: &[Value]) -> Result<(), String> {
    let path = data_dir()?.join(file);
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, serde_json::to_vec_pretty(data).map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{ReplaceFileW, REPLACEFILE_IGNORE_MERGE_ERRORS};
        if path.exists() {
            let destination: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let source: Vec<u16> = temporary.as_os_str().encode_wide().chain(Some(0)).collect();
            let result = unsafe { ReplaceFileW(destination.as_ptr(), source.as_ptr(), std::ptr::null(), REPLACEFILE_IGNORE_MERGE_ERRORS, std::ptr::null(), std::ptr::null()) };
            if result == 0 { return Err(std::io::Error::last_os_error().to_string()); }
            return Ok(());
        }
    }
    fs::rename(&temporary, &path).map_err(|error| error.to_string())
}

pub fn new_profile() -> Value {
    json!({
        "instance_name": format!("EasyTierET-{}", Uuid::new_v4()),
        "network_label": "", "hostname": std::env::var("COMPUTERNAME").unwrap_or_default(),
        "network_name": "", "network_secret": "", "dhcp": true, "private_mode": true,
        "no_tun": false, "enable_encryption": true, "enable_kcp_proxy": true,
        "enable_quic_proxy": false, "bind_device": true, "multi_thread": true,
        "enable_udp_broadcast_relay": true, "foreign_network_whitelist_enabled": false,
        "enable_ipv6": true, "encryption_algorithm": "aes-gcm",
        "servers": ["tcp://225284.xyz:11010"],
        "listen_addresses": ["tcp://0.0.0.0:11010", "udp://0.0.0.0:11010"]
    })
}

pub fn field<'a>(value: &'a Value, key: &str) -> &'a str { value.get(key).and_then(Value::as_str).unwrap_or("") }
pub fn flag(value: &Value, key: &str, fallback: bool) -> bool { value.get(key).and_then(Value::as_bool).unwrap_or(fallback) }
pub fn strings(value: &Value, key: &str) -> Vec<String> {
    value.get(key).and_then(Value::as_array).map(|list| list.iter().filter_map(Value::as_str)
        .filter(|s| !s.trim().is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

fn quote(value: &str) -> String { toml::Value::String(value.to_string()).to_string() }

pub fn to_toml(profile: &Value) -> String {
    let mut output = Vec::new();
    let instance = field(profile, "instance_name");
    if !instance.is_empty() { output.push(format!("instance_name = {}", quote(instance))); }
    output.push(format!("hostname = {}", quote(field(profile, "hostname"))));
    let dhcp = flag(profile, "dhcp", true);
    output.push(format!("dhcp = {dhcp}"));
    if !dhcp && !field(profile, "ipv4").is_empty() {
        let ip = field(profile, "ipv4");
        let address = if ip.contains('/') { ip.to_string() } else { format!("{ip}/24") };
        output.push(format!("ipv4 = {}", quote(&address)));
    }
    let listeners = strings(profile, "listen_addresses");
    if !listeners.is_empty() {
        output.push("listeners = [".into());
        for entry in listeners { output.push(format!("    {},", quote(&entry))); }
        output.push("]".into());
    }
    for (key, target) in [("custom_routes", "routes"), ("exit_nodes", "exit_nodes")] {
        let values = strings(profile, key);
        if values.is_empty() { continue; }
        output.push(format!("{target} = ["));
        for entry in values { output.push(format!("    {},", quote(&entry))); }
        output.push("]".into());
    }
    output.push("[network_identity]".into());
    output.push(format!("network_name = {}", quote(field(profile, "network_name"))));
    output.push(format!("network_secret = {}", quote(field(profile, "network_secret"))));
    for server in strings(profile, "servers") {
        output.push("[[peer]]".into());
        output.push(format!("uri = {}", quote(&server)));
    }
    for network in strings(profile, "proxy_networks") {
        let mut parts = network.splitn(2, "->");
        let cidr = parts.next().unwrap_or("").trim();
        if cidr.is_empty() { continue; }
        output.push("[[proxy_network]]".into());
        output.push(format!("cidr = {}", quote(cidr)));
        if let Some(mapped) = parts.next() { output.push(format!("mapped_cidr = {}", quote(mapped.trim()))); }
    }
    output.push("[flags]".into());
    for (key, default) in [
        ("enable_encryption", true), ("latency_first", false), ("private_mode", true),
        ("no_tun", false), ("enable_kcp_proxy", true), ("enable_quic_proxy", false),
        ("bind_device", true), ("multi_thread", true), ("enable_udp_broadcast_relay", true),
    ] { output.push(format!("{key} = {}", flag(profile, key, default))); }
    let ipv6 = profile.get("disable_ipv6").and_then(Value::as_bool)
        .map(|disabled| !disabled).unwrap_or(flag(profile, "enable_ipv6", true));
    output.push(format!("enable_ipv6 = {ipv6}"));
    if !field(profile, "dev_name").is_empty() {
        output.push(format!("dev_name = {}", quote(field(profile, "dev_name"))));
    } else if !instance.is_empty() && !flag(profile, "no_tun", false) {
        // Bound the number of Windows adapter names/rules across restarts.
        use sha2::{Digest, Sha256};
        let id = format!("{:x}", Sha256::digest(instance.as_bytes()));
        output.push(format!(r#"dev_name = "Kotier-{}""#, &id[..12]));
    }
    if let Some(mtu) = profile.get("mtu").and_then(Value::as_i64).filter(|value| *value > 0) { output.push(format!("mtu = {mtu}")); }
    if flag(profile, "foreign_network_whitelist_enabled", false) {
        let whitelist = strings(profile, "foreign_network_whitelist").join(" ");
        if !whitelist.is_empty() { output.push(format!("foreign_network_whitelist = {}", quote(&whitelist))); }
    }
    output.push(format!("proxy_forward_by_system = {}", flag(profile, "system_forwarding", false)));
    for key in [
        "enable_exit_node", "disable_kcp_input", "disable_quic_input", "disable_relay_kcp",
        "disable_relay_quic", "enable_relay_foreign_network_kcp", "enable_relay_foreign_network_quic",
        "disable_p2p", "need_p2p", "lazy_p2p", "p2p_only", "use_smoltcp",
        "disable_udp_hole_punching", "disable_tcp_hole_punching", "disable_upnp",
        "disable_sym_hole_punching", "relay_all_peer_rpc", "accept_dns",
    ] { output.push(format!("{key} = {}", flag(profile, key, false))); }
    if !field(profile, "default_protocol").is_empty() { output.push(format!("default_protocol = {}", quote(field(profile, "default_protocol")))); }
    output.push(format!("encryption_algorithm = {}", quote(profile.get("encryption_algorithm").and_then(Value::as_str).unwrap_or("aes-gcm"))));
    output.join("\n") + "\n"
}

pub fn import_profile(source: &str) -> Result<Value, String> {
    if let Ok(mut profile) = serde_json::from_str::<Value>(source) {
        if !profile.is_object() { return Err("一次只能导入一个网络配置".into()); }
        if field(&profile, "network_name").is_empty() { return Err("JSON 缺少网络名称".into()); }
        if field(&profile, "instance_name").is_empty() { profile["instance_name"] = new_profile()["instance_name"].clone(); }
        profile["is_running"] = json!(false);
        return Ok(profile);
    }
    let parsed = source.parse::<toml::Value>().map_err(|error| error.to_string())?;
    let identity = parsed.get("network_identity");
    let network = identity.and_then(|v| v.get("network_name"))
        .or_else(|| parsed.get("network_name")).or_else(|| parsed.get("network"))
        .and_then(toml::Value::as_str).unwrap_or("");
    if network.is_empty() { return Err("TOML 缺少网络名称".into()); }
    let mut profile = new_profile();
    profile["network_name"] = json!(network);
    profile["network_label"] = json!(network);
    if let Some(secret) = identity.and_then(|v| v.get("network_secret")).and_then(toml::Value::as_str) { profile["network_secret"] = json!(secret); }
    for key in ["hostname", "ipv4"] {
        if let Some(value) = parsed.get(key).and_then(toml::Value::as_str) { profile[key] = json!(value); }
    }
    if let Some(value) = parsed.get("dhcp").and_then(toml::Value::as_bool) { profile["dhcp"] = json!(value); }
    if let Some(flags) = parsed.get("flags").and_then(toml::Value::as_table) {
        for (key, value) in flags { profile[key] = serde_json::to_value(value).unwrap_or(Value::Null); }
    }
    if let Some(peers) = parsed.get("peer").and_then(toml::Value::as_array) {
        profile["servers"] = json!(peers.iter().filter_map(|v| v.get("uri").and_then(toml::Value::as_str)).collect::<Vec<_>>());
    }
    for (source_key, target) in [("listeners", "listen_addresses"), ("routes", "custom_routes"), ("exit_nodes", "exit_nodes")] {
        if let Some(items) = parsed.get(source_key).and_then(toml::Value::as_array) {
            profile[target] = json!(items.iter().filter_map(toml::Value::as_str).collect::<Vec<_>>());
        }
    }
    Ok(profile)
}
