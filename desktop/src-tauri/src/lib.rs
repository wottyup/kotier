mod config;
mod connection;
mod engine;
#[cfg(windows)]
mod helper;
#[cfg(windows)]
mod health;
#[cfg(windows)]
mod service;
#[cfg(windows)]
mod upgrade;
#[cfg(all(test, windows))]
mod engine_recovery_tests;

use engine::Engine;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::{fs::{self, File}, io::{Read, Write}, path::PathBuf, sync::{Arc, Mutex}};
use sha2::{Digest, Sha256};
use tauri::Manager;
use std::sync::{OnceLock, atomic::{AtomicBool, Ordering}};
use std::time::Instant;

static FIRST_FRAME: AtomicBool = AtomicBool::new(false);
static GUI_START: OnceLock<Instant> = OnceLock::new();
static WEBVIEW_SETUP: OnceLock<Instant> = OnceLock::new();

#[tauri::command]
fn window_ready(app: tauri::AppHandle) {
    let fallback_shown = FIRST_FRAME.swap(true, Ordering::AcqRel);
    if !fallback_shown { show_main_window(&app); }
    // Keep one local timing sample so a slow WebView can be distinguished
    // from a slow frontend without recording any configuration or peers.
    let (Some(start), Some(setup)) = (GUI_START.get(), WEBVIEW_SETUP.get()) else { return; };
    let setup_ms = setup.duration_since(*start).as_millis();
    let mounted_ms = start.elapsed().as_millis();
    tauri::async_runtime::spawn_blocking(move || {
        if let Ok(dir) = config::data_dir() {
            let _ = fs::write(dir.join("desktop-startup.log"), format!("setup_ms={setup_ms} mounted_ms={mounted_ms} fallback_shown={fallback_shown}"));
        }
    });
}

#[cfg(windows)]
fn gui_activation() -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::{Foundation::{GetLastError, ERROR_ALREADY_EXISTS}, System::Threading::{CreateEventW, SetEvent}};
    // One GUI per interactive session and user. Helpers and SCM never enter here.
    let name = format!(r"Local\Kotier.Desktop.{}", service::current_sid().ok()?);
    let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
    if event.is_null() { return None; }
    let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let owned = unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(event) };
    if existed && unsafe { SetEvent(event) } != 0 { std::process::exit(0); }
    Some(owned)
}

struct AppState { engine: Arc<Engine>, one_click: Mutex<Option<Value>>, resume_error: Mutex<Option<String>> }
const UPDATE_VERSION: &str = env!("CARGO_PKG_VERSION");
const UPDATE_RELEASES_URL: &str = "https://api.github.com/repos/wottyup/kotier/releases?per_page=100";
const UPDATE_MAX_BYTES: u64 = 200 * 1024 * 1024;
#[derive(serde::Deserialize, Serialize)]
struct DesktopUpdate { version: String, sha256: String, size: u64, url: String }
#[derive(serde::Deserialize)]
struct GitHubRelease { draft: bool, assets: Vec<GitHubAsset> }
#[derive(serde::Deserialize)]
struct GitHubAsset { name: String, size: u64, digest: Option<String>, browser_download_url: String }

fn update_order(value: &str) -> Option<(u64, u64, u64, u8, u64)> {
    let version = value.strip_prefix('v').unwrap_or(value);
    let (base, phase, sequence) = if let Some((base, seq)) = version.split_once("-dev.") { (base, 0, seq.parse().ok()?) }
        else if let Some((base, seq)) = version.split_once("-beta.") { (base, 1, seq.parse().ok()?) }
        else { (version, 2, 0) };
    let mut parts = base.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() { return None; }
    Some((major, minor, patch, phase, sequence))
}

fn validate_update(update: &DesktopUpdate) -> Result<(), String> {
    if update_order(&update.version).is_none() { return Err("GitHub Release 的版本号无效".into()); }
    if update.sha256.len() != 64 || !update.sha256.chars().all(|ch| ch.is_ascii_hexdigit()) { return Err("GitHub 安装包缺少有效的 SHA-256 校验值".into()); }
    if update.size == 0 || update.size > UPDATE_MAX_BYTES { return Err("更新包大小无效或超过 200 MB".into()); }
    let url = reqwest::Url::parse(&update.url).map_err(|error| error.to_string())?;
    if url.scheme() != "https" || url.host_str() != Some("github.com") ||
        !url.path().starts_with("/wottyup/kotier/releases/download/") || url.query().is_some() || url.fragment().is_some() {
        return Err("GitHub 安装包地址无效".into());
    }
    Ok(())
}

fn desktop_assets(release: GitHubRelease) -> Result<Vec<DesktopUpdate>, String> {
    if release.draft { return Ok(Vec::new()); }
    let mut updates = Vec::new();
    for asset in release.assets {
        let name = asset.name.to_ascii_lowercase();
        let Some(version) = name.strip_prefix("kotier_").and_then(|name| name.strip_suffix("_x64-setup.exe")) else { continue; };
        if update_order(version).is_none() { continue; }
        let Some(digest) = asset.digest.as_deref().and_then(|digest| digest.strip_prefix("sha256:")) else { continue; };
        let update = DesktopUpdate {
            version: format!("v{version}"),
            sha256: digest.to_ascii_lowercase(),
            size: asset.size,
            url: asset.browser_download_url,
        };
        validate_update(&update)?;
        updates.push(update);
    }
    Ok(updates)
}

fn github_releases(client: &reqwest::blocking::Client) -> Result<Vec<GitHubRelease>, String> {
    client.get(UPDATE_RELEASES_URL).send()
        .map_err(|error| format!("无法连接 GitHub Releases：{error}"))?
        .error_for_status().map_err(|error| format!("GitHub 更新接口返回错误：{error}"))?
        .json().map_err(|error| format!("解析 GitHub Releases 失败：{error}"))
}

fn fetch_desktop_update(client: &reqwest::blocking::Client) -> Result<Option<DesktopUpdate>, String> {
    let mut latest: Option<DesktopUpdate> = None;
    for release in github_releases(client)? {
        for update in desktop_assets(release)? {
            if latest.as_ref().is_some_and(|found| update_order(&found.version) >= update_order(&update.version)) { continue; }
            latest = Some(update);
        }
    }
    Ok(latest)
}

#[tauri::command]
async fn check_desktop_update() -> Result<Option<DesktopUpdate>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let client = desktop_update_client(8)?;
        let Some(update) = fetch_desktop_update(&client)? else { return Ok(None); };
        let Some(latest) = update_order(&update.version) else { return Err("更新版本号无效".into()); };
        let Some(current) = update_order(UPDATE_VERSION) else { return Err("当前程序版本号无效".into()); };
        if latest <= current { return Ok(None); }
        Ok(Some(update))
    }).await.map_err(|error| error.to_string())?
}

fn desktop_update_client(timeout_seconds: u64) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent("Kotier-Desktop-Updater")
        .timeout(std::time::Duration::from_secs(timeout_seconds))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn download_desktop_update(version: String) -> Result<u64, String> {
    let requested = update_order(&version).ok_or("更新版本号无效")?;
    let current = update_order(UPDATE_VERSION).ok_or("当前程序版本号无效")?;
    if requested <= current { return Err("本机更新版本没有高于当前版本".into()); }
    let staging = {
        let directory = config::data_dir()?.join("updates");
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        directory.join(format!("Kotier_{version}_x64-setup.exe.part"))
    };
    tauri::async_runtime::spawn_blocking(move || {
        let client = desktop_update_client(90)?;
        let update = fetch_desktop_update(&client)?.ok_or("GitHub 没有可用的 Windows 安装包")?;
        if update.version != version { return Err("GitHub 发布版本已变化，请重新检测更新".into()); }
        let installer = config::data_dir()?.join("updates").join(format!("Kotier_{}_x64-setup.exe", update.version));
        let mut response = client.get(&update.url).send().map_err(|error| format!("下载更新安装包失败：{error}"))?
            .error_for_status().map_err(|error| format!("下载服务返回错误：{error}"))?;
        if response.content_length().is_some_and(|size| size != update.size) { return Err("更新包长度与清单不一致".into()); }
        let mut file = File::create(&staging).map_err(|error| error.to_string())?;
        let mut hash = Sha256::new();
        let mut total = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let count = response.read(&mut buffer).map_err(|error| format!("读取更新包失败：{error}"))?;
            if count == 0 { break; }
            total = total.checked_add(count as u64).ok_or("更新包长度溢出")?;
            if total > UPDATE_MAX_BYTES || total > update.size { return Err("更新包超过清单声明的大小".into()); }
            hash.update(&buffer[..count]);
            file.write_all(&buffer[..count]).map_err(|error| error.to_string())?;
        }
        file.sync_all().map_err(|error| error.to_string())?;
        if total != update.size { let _ = fs::remove_file(&staging); return Err("更新包下载不完整".into()); }
        let digest = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        if digest != update.sha256 { let _ = fs::remove_file(&staging); return Err("更新包 SHA-256 校验失败，已拒绝运行".into()); }
        if !installer.exists() { fs::rename(&staging, &installer).map_err(|error| format!("保存已校验更新包失败：{error}"))?; }
        else {
            let existing = fs::read(&installer).map_err(|error| error.to_string())?;
            let existing_hash = Sha256::digest(&existing).iter().map(|byte| format!("{byte:02x}")).collect::<String>();
            if existing_hash != update.sha256 { return Err("同版本安装包已存在但校验值不同，请手动处理更新缓存".into()); }
            fs::remove_file(&staging).map_err(|error| error.to_string())?;
        }
        Ok(total)
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn install_desktop_update(app: tauri::AppHandle, version: String) -> Result<(), String> {
    if update_order(&version).is_none() { return Err("更新版本号无效".into()); }
    let directory = config::data_dir()?.join("updates");
    let installer = directory.join(format!("Kotier_{version}_x64-setup.exe"));
    let metadata = fs::metadata(&installer).map_err(|error| format!("找不到已下载的更新包：{error}"))?;
    if metadata.len() == 0 || metadata.len() > UPDATE_MAX_BYTES { return Err("已下载的更新包大小异常".into()); }
    let requested_version = version.clone();
    let expected: DesktopUpdate = tauri::async_runtime::spawn_blocking(move || {
        let client = desktop_update_client(8)?;
        for release in github_releases(&client)? {
            for update in desktop_assets(release)? {
                if update.version == requested_version { return Ok(update); }
            }
        }
        Err("GitHub 上找不到对应版本的 Windows 安装包".to_string())
    }).await.map_err(|error| error.to_string())??;
    if expected.version != version || expected.size != metadata.len() { return Err("安装包与 GitHub 发布资源不一致".into()); }
    let bytes = fs::read(&installer).map_err(|error| error.to_string())?;
    let digest = Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    if digest != expected.sha256 { return Err("安装包 SHA-256 校验失败，已拒绝启动".into()); }
    #[cfg(windows)]
    {
        let current_exe = std::env::current_exe().map_err(|error| format!("找不到当前安装目录：{error}"))?;
        let install_dir = current_exe.parent().ok_or("当前安装目录无效")?;
        std::process::Command::new(&installer)
            .arg("/UPDATE")
            .arg(format!("/D={}", install_dir.display()))
            .spawn().map_err(|error| format!("启动安装程序失败：{error}"))?;
    }
    #[cfg(not(windows))]
    return Err("应用内安装更新只支持 Windows".into());
    app.exit(0);
    Ok(())
}
static CONNECTIONS_LOCK: Mutex<()> = Mutex::new(());

fn reconnect_enabled() -> Result<bool, String> {
    Ok(config::load("startup.json")?.first().and_then(|value| value.get("auto_reconnect")).and_then(Value::as_bool).unwrap_or(false))
}

fn save_reconnect_enabled(enabled: bool) -> Result<(), String> {
    config::save("startup.json", &[json!({ "auto_reconnect": enabled })])
}

fn saved_connections() -> Result<Vec<String>, String> {
    Ok(config::load("active-networks.json")?.into_iter().filter_map(|value| value.as_str().map(str::to_owned)).collect())
}

fn remember_connection(instance: &str, connected: bool) -> Result<(), String> {
    let _guard = CONNECTIONS_LOCK.lock().map_err(|_| "网络恢复记录不可用")?;
    let mut names = saved_connections()?;
    names.retain(|name| name != instance);
    if connected { names.push(instance.to_owned()); }
    config::save("active-networks.json", &names.into_iter().map(Value::String).collect::<Vec<_>>())
}

fn forget_connections() -> Result<(), String> {
    let _guard = CONNECTIONS_LOCK.lock().map_err(|_| "网络恢复记录不可用")?;
    config::save("active-networks.json", &Vec::<Value>::new())
}

async fn run_engine<T, F>(engine: Arc<Engine>, action: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&Engine) -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || action(&engine))
        .await.map_err(|error| format!("EasyTier 后台任务失败：{error}"))?
}

#[cfg(windows)]
fn is_elevated() -> bool {
    use windows_sys::Win32::{Foundation::CloseHandle, Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY}, System::Threading::{GetCurrentProcess, OpenProcessToken}};
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 { return false; }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0u32;
        let result = GetTokenInformation(token, TokenElevation, &mut elevation as *mut _ as *mut _, std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut size) != 0;
        CloseHandle(token);
        result && elevation.TokenIsElevated != 0
    }
}

#[derive(Serialize)]
struct Snapshot {
    profiles: Vec<Value>,
    favorites: Vec<Value>,
    device_icons: Map<String, Value>,
    runtime: Map<String, Value>,
    core_available: bool,
    data_directory: String,
    autostart: bool,
    auto_reconnect: bool,
    #[cfg(windows)]
    service: service::Status,
    one_click: Option<Value>,
    resume_error: Option<String>,
}

#[tauri::command]
async fn local_profiles() -> Result<Vec<Value>, String> {
    tauri::async_runtime::spawn_blocking(|| config::load("networks.json")).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn snapshot(state: tauri::State<'_, AppState>) -> Result<Snapshot, String> {
    let engine = Arc::clone(&state.engine);
    let one_click = state.one_click.lock().map_err(|_| "联机状态不可用")?.clone();
    let resume_error = state.resume_error.lock().map_err(|_| "网络恢复状态不可用")?.clone();
    run_engine(engine, move |engine| {
        #[cfg(windows)]
        let mut service_status = service::status();
        #[cfg(windows)]
        let use_service = service_status.installed || service_status.error.is_some();
        #[cfg(not(windows))]
        let use_service = false;
        let (available, runtime, resume_error, one_click) = if use_service {
            #[cfg(windows)]
            { service::snapshot(&mut service_status) }
            #[cfg(not(windows))]
            { unreachable!() }
        } else {
            let available = engine.available();
            let runtime = if available { engine.collect()? } else {
                #[cfg(windows)]
                if engine.using_remote() { return Err("管理员后台无响应，请重新运行网络".into()); }
                Map::new()
            };
            (available, runtime, resume_error, one_click)
        };
        Ok(Snapshot {
            profiles: config::load("networks.json")?,
            favorites: config::load("servers.json")?,
            device_icons: config::load("device-icons.json")?.into_iter().next().and_then(|value| value.as_object().cloned()).unwrap_or_default(),
            runtime,
            core_available: available,
            data_directory: config::data_dir()?.display().to_string(),
            autostart: autostart_enabled(),
            auto_reconnect: reconnect_enabled()?,
            #[cfg(windows)]
            service: service_status,
            one_click,
            resume_error,
        })
    }).await
}

#[tauri::command]
async fn probe_peers(source: String, targets: Vec<String>) -> Result<Option<bool>, String> {
    #[cfg(windows)]
    {
        use std::net::Ipv4Addr;
        let source = source.parse::<Ipv4Addr>().map_err(|_| "本机虚拟 IP 无效")?;
        let targets = targets.iter().take(3).map(|target| target.parse::<Ipv4Addr>().map_err(|_| "内网设备 IP 无效"))
            .collect::<Result<Vec<_>, _>>()?;
        tauri::async_runtime::spawn_blocking(move || health::probe(source, &targets))
            .await.map_err(|error| format!("内网连通性检测任务失败：{error}"))
    }
    #[cfg(not(windows))]
    { let _ = (source, targets); Ok(None) }
}

#[tauri::command]
fn new_profile() -> Value { config::new_profile() }

#[tauri::command]
async fn save_profile(profile: Value) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || persist_profile(profile)).await.map_err(|error| error.to_string())?
}

fn persist_profile(profile: Value) -> Result<(), String> {
    let name = config::field(&profile, "instance_name");
    if name.is_empty() || config::field(&profile, "network_name").trim().is_empty() { return Err("请填写网络名称和实例 ID".into()); }
    #[cfg(windows)]
    if service::enabled()? { service::request("save", profile.clone())?; }
    let mut profiles = config::load("networks.json")?;
    if let Some(index) = profiles.iter().position(|entry| config::field(entry, "instance_name") == name) { profiles[index] = profile; }
    else { profiles.push(profile); }
    config::save("networks.json", &profiles)
}

#[tauri::command]
async fn delete_profile(state: tauri::State<'_, AppState>, instance: String) -> Result<(), String> {
    let engine = Arc::clone(&state.engine);
    let checked_instance = instance.clone();
    let active = run_engine(engine, move |engine| {
        #[cfg(windows)]
        if service::enabled()? {
            let active = service::request("instances", Value::Null)?;
            return Ok(active.as_array().is_some_and(|names| names.iter().any(|name| name.as_str() == Some(checked_instance.as_str()))));
        }
        Ok(engine.active_instances()?.contains(&checked_instance))
    }).await?;
    if active { return Err("请先停止网络，再删除配置".into()); }
    let mut profiles = config::load("networks.json")?;
    profiles.retain(|profile| config::field(profile, "instance_name") != instance);
    #[cfg(windows)]
    if service::enabled()? { service::request("delete", json!(instance))?; }
    config::save("networks.json", &profiles)?;
    remember_connection(&instance, false)
}

#[tauri::command]
async fn import_profile(contents: String) -> Result<(), String> {
    let mut profile = config::import_profile(&contents)?;
    let profiles = config::load("networks.json")?;
    if profiles.iter().any(|entry| config::field(entry, "instance_name") == config::field(&profile, "instance_name")) {
        profile["instance_name"] = config::new_profile()["instance_name"].clone();
    }
    save_profile(profile).await
}

#[tauri::command]
async fn start_profile(state: tauri::State<'_, AppState>, instance: String) -> Result<(), String> {
    let profiles = config::load("networks.json")?;
    let profile = profiles.iter().find(|entry| config::field(entry, "instance_name") == instance).cloned().ok_or("找不到网络配置")?;
    let engine = Arc::clone(&state.engine);
    let toml = config::to_toml(&profile);
    run_engine(engine, move |engine| {
        #[cfg(windows)]
        if service::enabled()? { service::request("start", profile)?; return Ok(()); }
        if engine.active_instances()?.contains(&"QtET-OneClick".to_owned()) {
            return Err("请先关闭联机房间，再运行其他网络".into());
        }
        engine.start(&toml)
    }).await?;
    remember_connection(&instance, true)?;
    *state.resume_error.lock().map_err(|_| "网络恢复状态不可用")? = None;
    Ok(())
}

async fn stop_engine(engine: Arc<Engine>, instance: String) -> Result<bool, String> {
    #[cfg(windows)]
    let stopped_all = {
        let emergency = engine.remote_abort_handle()?;
        let expected = emergency.clone();
        let stop = run_engine(Arc::clone(&engine), move |engine| engine.stop_with_expected_remote(&instance, expected));
        // Give the core time to close its TUN cleanly. A blocked status RPC
        // cannot hold the last network open until the socket timeout expires.
        let shared = engine.active_instances()?.len() > 1;
        let grace = std::time::Duration::from_millis(if shared { 3500 } else { 850 });
        match tokio::time::timeout(grace, stop).await {
            Ok(result) => {
                let stopped_all = emergency.as_ref().is_some_and(|handle| handle.has_exited());
                result?;
                stopped_all
            }
            Err(_) => {
                if let Some(handle) = emergency {
                    run_engine(engine, move |engine| {
                        handle.abort()?;
                        engine.clear_stopped_remote(&handle)
                    }).await?;
                    return Ok(true);
                }
                return Err("网络后台启动尚未完成，请稍后重试关闭".into());
            }
        }
    };
    #[cfg(not(windows))]
    let stopped_all = { run_engine(engine, move |engine| engine.stop(&instance)).await?; false };
    Ok(stopped_all)
}

#[tauri::command]
async fn stop_profile(state: tauri::State<'_, AppState>, instance: String) -> Result<bool, String> {
    #[cfg(windows)]
    let service_enabled = service::enabled()?;
    #[cfg(not(windows))]
    let service_enabled = false;
    let stopped_all = if service_enabled {
        #[cfg(windows)]
        {
            let instance = instance.clone();
            run_engine(Arc::clone(&state.engine), move |_| service::request("stop", json!(instance)).map(|value| value.as_bool().unwrap_or(false))).await?
        }
        #[cfg(not(windows))]
        { false }
    } else { stop_engine(Arc::clone(&state.engine), instance.clone()).await? };
    if stopped_all {
        forget_connections()?;
        *state.one_click.lock().map_err(|_| "联机状态不可用")? = None;
    } else { remember_connection(&instance, false)?; }
    *state.resume_error.lock().map_err(|_| "网络恢复状态不可用")? = None;
    Ok(stopped_all)
}

#[tauri::command]
fn save_favorites(favorites: Vec<Value>) -> Result<(), String> { config::save("servers.json", &favorites) }

#[tauri::command]
fn save_device_icons(icons: Map<String, Value>) -> Result<(), String> {
    let allowed = ["wifi", "phone", "desktop", "laptop", "server", "nas"];
    if icons.len() > 500 || icons.iter().any(|(key, value)| key.len() > 256 || !value.as_str().is_some_and(|icon| allowed.contains(&icon))) {
        return Err("设备图标设置无效".into());
    }
    config::save("device-icons.json", &[Value::Object(icons)])
}

#[tauri::command]
async fn start_one_click(state: tauri::State<'_, AppState>, mode: String, code: Option<String>) -> Result<Value, String> {
    let (network, secret, room_code) = if mode == "host" {
        let (network, secret, code) = connection::generate()?;
        (network, secret, code)
    } else if mode == "guest" {
        let (network, secret) = connection::decode(code.as_deref().unwrap_or_default())?;
        (network, secret, code.unwrap_or_default())
    } else { return Err("未知联机模式".into()); };
    let mut profile = config::new_profile();
    profile["instance_name"] = json!("QtET-OneClick");
    profile["network_label"] = json!(if mode == "host" { "创建一键联机房间" } else { "加入一键联机房间" });
    profile["network_name"] = json!(network);
    profile["network_secret"] = json!(secret);
    profile["hostname"] = json!(mode);
    profile["private_mode"] = json!(true);
    profile["latency_first"] = json!(true);
    profile["servers"] = json!(["tcp://us01.225284.xyz:11010", "tcp://225284.xyz:11010", "tcp://sjc1.clusters.zeabur.com:27773"]);
    let engine = Arc::clone(&state.engine);
    let toml = config::to_toml(&profile);
    run_engine(engine, move |engine| {
        #[cfg(windows)]
        if service::enabled()? { service::request("start_room", profile)?; return Ok(()); }
        if !engine.active_instances()?.is_empty() { return Err("请先停止其他网络实例，再使用联机房间".into()); }
        engine.start(&toml)
    }).await?;
    let result = json!({"mode": mode, "code": room_code, "network": network});
    *state.one_click.lock().map_err(|_| "联机状态不可用")? = Some(result.clone());
    Ok(result)
}

#[tauri::command]
async fn stop_one_click(state: tauri::State<'_, AppState>) -> Result<(), String> {
    #[cfg(windows)]
    let service_mode = service::enabled()?;
    #[cfg(not(windows))]
    let service_mode = false;
    let stopped_all = if service_mode {
        #[cfg(windows)]
        { run_engine(Arc::clone(&state.engine), |_| service::request("stop", json!("QtET-OneClick")).map(|value| value.as_bool().unwrap_or(false))).await? }
        #[cfg(not(windows))]
        { false }
    } else { stop_engine(Arc::clone(&state.engine), "QtET-OneClick".to_owned()).await? };
    if stopped_all { forget_connections()?; }
    *state.one_click.lock().map_err(|_| "联机状态不可用")? = None;
    Ok(())
}

fn js_object_to_json(raw: &str) -> Result<String, String> {
    let mut output = String::with_capacity(raw.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in raw.chars() {
        if let Some(delimiter) = quote {
            if escaped {
                if delimiter == char::from(39) && (ch == char::from(39) || ch == '"') {
                    output.pop();
                    if ch == '"' { output.push(char::from(92)); }
                }
                output.push(ch);
                escaped = false;
            } else if ch == '\\' {
                output.push(ch);
                escaped = true;
            } else if ch == delimiter {
                output.push('"');
                quote = None;
            } else if delimiter == char::from(39) && ch == '"' {
                output.push(char::from(92)); output.push('"');
            } else { output.push(ch); }
        } else if ch == char::from(39) || ch == '"' {
            quote = Some(ch);
            output.push('"');
        } else { output.push(ch); }
    }
    if quote.is_some() { return Err("公共节点数据字符串不完整".into()); }
    Ok(output)
}

#[tauri::command]
async fn public_nodes() -> Result<Vec<Value>, String> {
    tauri::async_runtime::spawn_blocking(fetch_public_nodes).await.map_err(|error| error.to_string())?
}

fn fetch_public_nodes() -> Result<Vec<Value>, String> {
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(3))
        .timeout(std::time::Duration::from_secs(7)).build().map_err(|error| error.to_string())?;
    let html = client.get("https://info.qtet.cn/uptime/status/easytier")
        .send().map_err(|error| error.to_string())?
        .text().map_err(|error| error.to_string())?;
    let marker = "window.preloadData";
    let start = html.find(marker).ok_or("公共节点页面格式无法识别")?;
    let body = &html[start..];
    let object_start = body.find('{').ok_or("公共节点数据为空")?;
    let mut depth = 0usize;
    let mut end = None;
    let mut quote = None;
    let mut escaped = false;
    for (index, ch) in body[object_start..].char_indices() {
        if let Some(delimiter) = quote {
            if escaped { escaped = false; continue; }
            if ch == '\\' { escaped = true; continue; }
            if ch == delimiter { quote = None; }
            continue;
        }
        if ch == '"' || ch == char::from(39) { quote = Some(ch); continue; }
        if ch == '{' { depth += 1; }
        if ch == '}' {
            depth -= 1;
            if depth == 0 { end = Some(object_start + index + 1); break; }
        }
    }
    let raw = &body[object_start..end.ok_or("公共节点数据不完整")?];
    let parsed: Value = serde_json::from_str(&js_object_to_json(raw)?)
        .map_err(|error| format!("公共节点数据解析失败：{error}"))?;
    let mut nodes = Vec::new();
    let pattern = regex::Regex::new(r"^([A-Za-z0-9_+.-]+://[^\s（(]+)[（(](.*?)[）)]").map_err(|error| error.to_string())?;
    for group in parsed["publicGroupList"].as_array().into_iter().flatten() {
        let group_name = group["name"].as_str().unwrap_or("");
        if group_name != "社区公共节点" && group_name != "社区公共节点[海外]" { continue; }
        for monitor in group["monitorList"].as_array().into_iter().flatten() {
            let raw_name = monitor["name"].as_str().unwrap_or("");
            let cleaned = if raw_name.starts_with('[') { raw_name.split_once(']').map(|(_, rest)| rest).unwrap_or(raw_name) } else { raw_name }.trim();
            if let Some(groups) = pattern.captures(cleaned) {
                let url = groups.get(1).unwrap().as_str();
                let description = groups.get(2).unwrap().as_str();
                if url.contains('*') || url == "tcp://183.230.36.171:11010" || monitor["id"] == 183 || raw_name.contains("重庆移动跨网") { continue; }
                nodes.push(json!({ "id": monitor["id"], "url": url, "description": description, "group": group_name, "status": null, "ping": null }));
            }
        }
    }
    if nodes.is_empty() { return Err("社区节点服务暂未返回可用节点".into()); }
    if let Ok(response) = client.get("https://info.qtet.cn/uptime/api/status-page/heartbeat/easytier").send() {
        if let Ok(body) = response.json::<Value>() {
            for node in &mut nodes {
                let id = node["id"].to_string();
                if let Some(last) = body["heartbeatList"][id.trim_matches('"')].as_array().and_then(|entries| entries.last()) {
                    node["status"] = last["status"].clone();
                    node["ping"] = last["ping"].clone();
                }
            }
        }
    }
    Ok(nodes)
}

#[tauri::command]
fn open_config_dir() -> Result<(), String> {
    let path = config::data_dir()?;
    std::process::Command::new("explorer.exe").arg(path).spawn().map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
fn open_project_site() -> Result<(), String> {
    std::process::Command::new("explorer.exe").arg("https://k.wotty.app").spawn().map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
fn open_project_repository() -> Result<(), String> {
    std::process::Command::new("explorer.exe").arg("https://github.com/wottyup/kotier").spawn().map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
fn open_community_status() -> Result<(), String> {
    std::process::Command::new("explorer.exe").arg("https://info.qtet.cn/uptime/easytier").spawn().map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
#[cfg(windows)]
fn autostart_enabled() -> bool {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run") else { return false; };
    let Ok(value) = key.get_value::<String, _>("KotierDesktopWeb") else { return false; };
    let Ok(current) = std::env::current_exe() else { return false; };
    let executable = format!("\"{}\"", current.display());
    value.eq_ignore_ascii_case(&executable) || value.eq_ignore_ascii_case(&format!("{executable} --login-start"))
}
#[cfg(not(windows))]
fn autostart_enabled() -> bool { false }

#[tauri::command]
fn set_autostart(enabled: bool) -> Result<(), String> {
    #[cfg(windows)] {
        if enabled && service::enabled()? { return Err("服务模式已负责开机组网，无需启动 GUI；请先关闭服务模式再启用此项".into()); }
        use winreg::{enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE}, RegKey};
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Run", KEY_READ | KEY_WRITE)
            .map_err(|error| error.to_string())?;
        if enabled {
            let exe = std::env::current_exe().map_err(|error| error.to_string())?;
            key.set_value("KotierDesktopWeb", &format!("\"{}\" --login-start", exe.display())).map_err(|error| error.to_string())?;
        } else {
            if key.get_value::<String, _>("KotierDesktopWeb").is_ok() {
                key.delete_value("KotierDesktopWeb").map_err(|error| error.to_string())?;
            }
        }
    }
    #[cfg(not(windows))] { let _ = enabled; }
    if !enabled { save_reconnect_enabled(false)?; }
    Ok(())
}

#[tauri::command]
async fn set_auto_reconnect(state: tauri::State<'_, AppState>, enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    if service::enabled()? { return Err("服务模式会自动恢复网络，请在网络页面启停配置".into()); }
    if enabled {
        if !autostart_enabled() { return Err("请先启用开机启动".into()); }
        // Also upgrades a legacy Run entry that did not include --login-start.
        set_autostart(true)?;
        let engine = Arc::clone(&state.engine);
        let active = run_engine(engine, |engine| engine.collect()).await?;
        let profiles = config::load("networks.json")?;
        for profile in profiles {
            let instance = config::field(&profile, "instance_name");
            if active.contains_key(instance) { remember_connection(instance, true)?; }
        }
    }
    save_reconnect_enabled(enabled)
}

#[tauri::command]
fn exit_app(app: tauri::AppHandle) { app.exit(0); }

#[tauri::command]
async fn set_service_mode(state: tauri::State<'_, AppState>, enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        service::set_mode(Arc::clone(&state.engine), enabled).await?;
        *state.one_click.lock().map_err(|_| "联机状态不可用")? = None;
        *state.resume_error.lock().map_err(|_| "网络恢复状态不可用")? = None;
        Ok(())
    }
    #[cfg(not(windows))]
    { let _ = (state, enabled); Err("服务模式仅支持 Windows".into()) }
}

#[cfg(windows)]
fn restore_saved_networks(app: tauri::AppHandle, instances: Vec<String>) {
    let result = (|| -> Result<(), String> {
        let profiles = config::load("networks.json")?;
        let state = app.state::<AppState>();
        let mut failures = Vec::new();
        for instance in instances {
            if let Some(profile) = profiles.iter().find(|entry| config::field(entry, "instance_name") == instance) {
                let toml = config::to_toml(profile);
                if let Err(error) = state.engine.start(&toml) {
                    let name = config::field(profile, "network_label");
                    let name = if name.is_empty() { config::field(profile, "network_name") } else { name };
                    failures.push(format!("{name}：{error}"));
                }
            } else { failures.push(format!("实例 {instance}：找不到网络配置")); }
        }
        if failures.is_empty() { Ok(()) } else { Err(failures.join("；")) }
    })();
    if let Err(error) = result {
        let state = app.state::<AppState>();
        if let Ok(mut message) = state.resume_error.lock() { *message = Some(error); };
    }
}

#[cfg(windows)]
fn restore_on_login(app: tauri::AppHandle) {
    let result = (|| -> Result<(), String> {
        if service::enabled()? { return Ok(()); }
        if !reconnect_enabled()? { return Ok(()); }
        let profiles = config::load("networks.json")?;
        let mut instances = Vec::new();
        for instance in saved_connections()? {
            if instances.contains(&instance) { continue; }
            if profiles.iter().any(|profile| config::field(profile, "instance_name") == instance) {
                instances.push(instance);
            }
        }
        if instances.is_empty() { return Ok(()); }
        restore_saved_networks(app.clone(), instances);
        Ok(())
    })();
    if let Err(error) = result {
        if let Ok(mut message) = app.state::<AppState>().resume_error.lock() { *message = Some(error); }
    }
}

pub fn run() {
    let launched = Instant::now();
    #[cfg(windows)]
    if let Some(code) = upgrade::installer_entry() { std::process::exit(code); }
    #[cfg(windows)]
    if let Some(result) = service::entry() {
        if let Err(error) = result { eprintln!("Kotier 网络服务：{error}"); std::process::exit(1); }
        return;
    }
    #[cfg(windows)]
    if let Some(argument) = std::env::args().find_map(|argument| argument.strip_prefix("--engine-helper=").map(str::to_owned)) {
        if let Err(error) = helper::run(&argument) { eprintln!("Kotier 管理员后台退出：{error}"); }
        return;
    }
    #[cfg(windows)]
    let activation = gui_activation();
    let _ = GUI_START.set(launched);
    // WebView2 environment variables override Tauri configuration. Never share a
    // profile inherited from another app or across Windows integrity levels.
    let webview_directory = config::data_dir().expect("找不到 Kotier 数据目录").join({
        #[cfg(windows)]
        { if is_elevated() { "webview-admin" } else { "webview-user" } }
        #[cfg(not(windows))]
        { "webview-user" }
    });
    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &webview_directory);
    #[cfg(not(debug_assertions))]
    if let Ok(args) = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS") {
        // Do not inherit the development browser's debugging port in an install.
        if args.trim().starts_with("--remote-debugging-port=") && args.split_whitespace().count() == 1 {
            std::env::remove_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS");
        }
    }
    tauri::Builder::default()
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if let Err(error) = window.set_skip_taskbar(true) { eprintln!("Kotier 从任务栏隐藏失败：{error}"); }
                if let Err(error) = window.hide() { eprintln!("Kotier 隐藏窗口失败：{error}"); }
            }
        })
        .setup(move |app| {
            let _ = WEBVIEW_SETUP.set(Instant::now());
            use tauri::{menu::{Menu, MenuItem}, tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent}};
            let packaged = app.path().resolve("easytier_ffi.dll", tauri::path::BaseDirectory::Resource).ok();
            let developer = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/easytier_ffi.dll");
            let path = packaged.filter(|path| path.exists()).unwrap_or(developer);
            app.manage(AppState { engine: Arc::new(Engine::new(path)), one_click: Mutex::new(None), resume_error: Mutex::new(None) });
            let show = MenuItem::with_id(app, "show", "显示 Kotier", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "退出 Kotier", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;
            let mut tray = TrayIconBuilder::new()
                .menu(&menu)
                .show_menu_on_left_click(false)
                .tooltip("Kotier")
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "show" => show_main_window(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if matches!(event, TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }
                        | TrayIconEvent::DoubleClick { button: MouseButton::Left, .. }) {
                        show_main_window(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() { tray = tray.icon(icon.clone()); }
            tray.build(app)?;
            // A failed frontend load must not strand an invisible process.
            let fallback = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(4)).await;
                if !FIRST_FRAME.swap(true, Ordering::AcqRel) { show_main_window(&fallback); }
            });
            #[cfg(windows)]
            {
                if let Some(event) = activation {
                    let handle = app.handle().clone();
                    let shutdown = upgrade::shutdown_event();
                    std::thread::spawn(move || {
                        use std::os::windows::io::AsRawHandle;
                        use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::{WaitForMultipleObjects, INFINITE}};
                        let mut events = vec![event.as_raw_handle()];
                        if let Some(quit) = &shutdown { events.push(quit.as_raw_handle()); }
                        loop {
                            let signaled = unsafe { WaitForMultipleObjects(events.len() as u32, events.as_ptr(), 0, INFINITE) };
                            if signaled == WAIT_OBJECT_0 {
                                if FIRST_FRAME.load(Ordering::Acquire) { show_main_window(&handle); }
                            } else {
                                if signaled == WAIT_OBJECT_0 + 1 {
                                    let _ = handle.state::<AppState>().engine.shutdown_remote();
                                    handle.exit(0);
                                }
                                break;
                            }
                        }
                    });
                }
                if std::env::args().any(|argument| argument == "--login-start") {
                    let handle = app.handle().clone();
                    std::thread::spawn(move || restore_on_login(handle));
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![window_ready, local_profiles, snapshot, probe_peers, new_profile, save_profile, delete_profile, import_profile,
            start_profile, stop_profile, save_favorites, start_one_click, stop_one_click,
            public_nodes, open_config_dir, open_project_site, open_project_repository, open_community_status,
            check_desktop_update, download_desktop_update, install_desktop_update, set_autostart, set_auto_reconnect, set_service_mode, save_device_icons, exit_app])
        .run(tauri::generate_context!())
        .expect("Kotier 启动失败");
}

fn show_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if let Err(error) = window.set_skip_taskbar(false) { eprintln!("Kotier 显示到任务栏失败：{error}"); }
        if let Err(error) = window.show() { eprintln!("Kotier 显示窗口失败：{error}"); }
        if let Err(error) = window.unminimize() { eprintln!("Kotier 恢复窗口失败：{error}"); }
        if let Err(error) = window.set_focus() { eprintln!("Kotier 激活窗口失败：{error}"); }
    }
}
