mod afk;
mod automation_state;
mod framing;
mod optimizer;
mod parking;
mod perf;
mod vault;
mod watchdog_rejoin;

use automation_state::{AutomationConfig, JoinTarget, SharedAutomation};
use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
use vault::{load_vault, save_vault, SecretAccount};

struct AppBehaviorState {
    minimize_to_tray: AtomicBool,
}

#[derive(Serialize)]
pub struct RobloxAccount {
    id: u64,
    username: String,
    display_name: String,
    avatar_url: String,
}

#[derive(Serialize)]
pub struct GameInfo {
    universe_id: u64,
    name: String,
    description: String,
    creator: String,
    banner_url: String,
}

#[derive(Serialize)]
pub struct CatalogGame {
    pub universe_id: u64,
    pub place_id: u64,
    pub name: String,
    pub creator: String,
    pub playing: u64,
    pub thumbnail_url: String,
}

#[derive(Serialize)]
pub struct RobloxVersionInfo {
    version: String,
    client_version_upload: String,
}

#[derive(Serialize)]
pub struct PublicServer {
    id: String,
    playing: u32,
    max_players: u32,
    ping: u32,
    fps: f64,
}

#[derive(Serialize, Clone)]
struct LoginCapturedPayload {
    account_key: String,
    username: Option<String>,
    password: Option<String>,
    cookie: String,
}

fn is_pid_alive(pid: u32) -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == 259 // STILL_ACTIVE
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = pid;
        false
    }
}

fn open_protocol_uri(uri: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", "", uri])
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = uri;
        Err("Protocol launch is Windows-only".to_string())
    }
}

fn get_app_launcher_dir() -> Result<PathBuf, String> {
    let exe_path = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_dir = exe_path
        .parent()
        .ok_or_else(|| "Could not determine app directory".to_string())?;
    let launcher_dir = exe_dir.join("roblox-launcher");
    std::fs::create_dir_all(&launcher_dir).map_err(|e| e.to_string())?;
    Ok(launcher_dir)
}

fn find_local_roblox_exe(launcher_dir: &PathBuf) -> Option<PathBuf> {
    let direct = launcher_dir.join("RobloxPlayerBeta.exe");
    if direct.exists() {
        return Some(direct);
    }

    let versions_dir = launcher_dir.join("Versions");
    if let Ok(entries) = std::fs::read_dir(&versions_dir) {
        for entry in entries.flatten() {
            let candidate = entry.path().join("RobloxPlayerBeta.exe");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }

    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let sys_versions = PathBuf::from(local_app_data)
            .join("Roblox")
            .join("Versions");
        if let Ok(entries) = std::fs::read_dir(&sys_versions) {
            for entry in entries.flatten() {
                let candidate = entry.path().join("RobloxPlayerBeta.exe");
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
    }

    None
}

#[tauri::command]
fn set_minimize_to_tray(state: tauri::State<AppBehaviorState>, enabled: bool) {
    state.minimize_to_tray.store(enabled, Ordering::Relaxed);
}

#[tauri::command]
fn apply_resource_optimization(enabled: bool) -> Result<optimizer::OptimizationReport, String> {
    optimizer::optimize_roblox_processes(enabled)
}

#[tauri::command]
async fn check_latest_roblox_version() -> Result<RobloxVersionInfo, String> {
    let client = reqwest::Client::new();
    let resp: Value = client
        .get("https://clientsettings.roblox.com/v2/client-version/WindowsPlayer")
        .send()
        .await
        .map_err(|e| format!("Failed to reach clientsettings: {}", e))?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let version = resp["version"].as_str().unwrap_or("").to_string();
    let client_version_upload = resp["clientVersionUpload"]
        .as_str()
        .ok_or_else(|| "Missing clientVersionUpload in response".to_string())?
        .to_string();

    Ok(RobloxVersionInfo {
        version,
        client_version_upload,
    })
}

#[tauri::command]
async fn download_and_run_roblox_installer() -> Result<String, String> {
    let launcher_dir = get_app_launcher_dir()?;
    let installer_path = launcher_dir.join("RobloxPlayerInstaller.exe");

    let client = reqwest::Client::new();
    let bytes = client
        .get("https://www.roblox.com/download/client")
        .send()
        .await
        .map_err(|e| format!("Download failed: {}", e))?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;

    std::fs::write(&installer_path, &bytes).map_err(|e| e.to_string())?;

    Command::new(&installer_path)
        .spawn()
        .map_err(|e| format!("Failed to launch installer: {}", e))?;

    Ok(installer_path.to_string_lossy().to_string())
}

#[tauri::command]
async fn search_roblox_games(query: String, limit: Option<u32>) -> Result<Vec<CatalogGame>, String> {
    let client = reqwest::Client::new();
    let lim = limit.unwrap_or(20);
    let q = if query.trim().is_empty() {
        "simulator"
    } else {
        query.trim()
    };

    let search_url = format!(
        "https://apis.roblox.com/search-api/omni-search?searchQuery={}&sessionId=rofarm&pageType=all&maxRows={}",
        q.replace(' ', "%20"),
        lim
    );

    let resp: Value = client
        .get(&search_url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let mut games: Vec<CatalogGame> = Vec::new();
    let mut universe_ids: Vec<String> = Vec::new();

    if let Some(groups) = resp["searchResults"].as_array() {
        for group in groups {
            if group["contentGroupType"].as_str() != Some("Game") {
                continue;
            }
            if let Some(contents) = group["contents"].as_array() {
                for g in contents {
                    let uid = g["universeId"].as_u64().unwrap_or(0);
                    let pid = g["rootPlaceId"].as_u64().unwrap_or(0);
                    if uid == 0 || pid == 0 {
                        continue;
                    }
                    universe_ids.push(uid.to_string());
                    games.push(CatalogGame {
                        universe_id: uid,
                        place_id: pid,
                        name: g["name"].as_str().unwrap_or("Unknown").to_string(),
                        creator: g["creatorName"].as_str().unwrap_or("Roblox").to_string(),
                        playing: g["playerCount"].as_u64().unwrap_or(0),
                        thumbnail_url: String::new(),
                    });
                }
            }
        }
    }

    if !universe_ids.is_empty() {
        let thumb_url = format!(
            "https://thumbnails.roblox.com/v1/games/icons?universeIds={}&size=256x256&format=Png&isCircular=false",
            universe_ids.join(",")
        );
        if let Ok(r) = client.get(&thumb_url).send().await {
            if let Ok(tv) = r.json::<Value>().await {
                if let Some(data) = tv["data"].as_array() {
                    for item in data {
                        let tid = item["targetId"].as_u64().unwrap_or(0);
                        let url = item["imageUrl"].as_str().unwrap_or("").to_string();
                        if let Some(game) = games.iter_mut().find(|g| g.universe_id == tid) {
                            game.thumbnail_url = url;
                        }
                    }
                }
            }
        }
    }

    Ok(games)
}

#[tauri::command]
async fn get_public_servers(
    place_id: u64,
    sort_order: String,
    limit: Option<u32>,
) -> Result<Vec<PublicServer>, String> {
    let order = if sort_order.eq_ignore_ascii_case("asc") {
        "Asc"
    } else {
        "Desc"
    };
    let lim = limit.unwrap_or(100);
    let url = format!(
        "https://games.roblox.com/v1/games/{}/servers/Public?sortOrder={}&limit={}",
        place_id, order, lim
    );

    let client = reqwest::Client::new();
    let resp: Value = client
        .get(&url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let mut servers = Vec::new();
    if let Some(arr) = resp["data"].as_array() {
        for s in arr {
            servers.push(PublicServer {
                id: s["id"].as_str().unwrap_or("").to_string(),
                playing: s["playing"].as_u64().unwrap_or(0) as u32,
                max_players: s["maxPlayers"].as_u64().unwrap_or(0) as u32,
                ping: s["ping"].as_u64().unwrap_or(0) as u32,
                fps: s["fps"].as_f64().unwrap_or(0.0),
            });
        }
    }
    Ok(servers)
}

#[tauri::command]
async fn launch_account_to_server(
    app: AppHandle,
    state: tauri::State<'_, SharedAutomation>,
    account_id: u64,
    place_id: u64,
    job_id: Option<String>,
    custom_launcher: Option<String>,
) -> Result<String, String> {
    let vault = load_vault(&app)?;
    let acc = vault
        .get(&account_id)
        .ok_or_else(|| "Account credentials not found in vault".to_string())?;

    let cookie = acc.cookie.trim().trim_start_matches(".ROBLOSECURITY=");
    if cookie.is_empty() {
        return Err("No .ROBLOSECURITY cookie saved for this account".to_string());
    }

    let launcher_dir = get_app_launcher_dir()?;

    let target_exe = if let Some(custom) = custom_launcher.filter(|s| !s.trim().is_empty()) {
        let p = PathBuf::from(custom);
        if p.exists() {
            Some(p)
        } else {
            None
        }
    } else {
        find_local_roblox_exe(&launcher_dir)
    };

    let exe_to_run = match target_exe {
        Some(p) => p,
        None => {
            let path = download_and_run_roblox_installer().await?;
            return Err(format!(
                "Roblox not found. Downloaded installer to {} — finish installing, then click Join again.",
                path
            ));
        }
    };

    let client = reqwest::Client::new();

    // 1. Get X-CSRF-TOKEN
    let csrf_resp = client
        .post("https://auth.roblox.com/v1/authentication-ticket")
        .header("Cookie", format!(".ROBLOSECURITY={}", cookie))
        .header("Origin", "https://www.roblox.com")
        .header("Referer", "https://www.roblox.com/")
        .header("Content-Type", "application/json")
        .body("{}")
        .send()
        .await
        .map_err(|e| e.to_string())?;

    let csrf = csrf_resp
        .headers()
        .get("x-csrf-token")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| "Failed to get CSRF token (cookie may be expired)".to_string())?
        .to_string();

    // 2. Request Authentication Ticket
    let ticket_resp = client
        .post("https://auth.roblox.com/v1/authentication-ticket")
        .header("Cookie", format!(".ROBLOSECURITY={}", cookie))
        .header("X-CSRF-TOKEN", csrf)
        .header("Origin", "https://www.roblox.com")
        .header("Referer", "https://www.roblox.com/")
        .header("Content-Type", "application/json")
        .body("{}")
        .send()
        .await
        .map_err(|e| e.to_string())?;

    let status = ticket_resp.status();
    let ticket = match ticket_resp
        .headers()
        .get("rbx-authentication-ticket")
        .and_then(|v| v.to_str().ok())
    {
        Some(t) => t.to_string(),
        None => {
            let body = ticket_resp.text().await.unwrap_or_default();
            return Err(format!(
                "Failed to get auth ticket (HTTP {}): {}",
                status, body
            ));
        }
    };

    // 3. Build PlaceLauncher URL
    let launcher_url = match job_id.as_deref().filter(|j| !j.trim().is_empty()) {
        Some(jid) => format!(
            "https://assetgame.roblox.com/game/PlaceLauncher.ashx?request=RequestGameJob&placeId={}&gameId={}",
            place_id, jid
        ),
        None => format!(
            "https://assetgame.roblox.com/game/PlaceLauncher.ashx?request=RequestGame&placeId={}",
            place_id
        ),
    };

    // 4. Launch RobloxPlayerBeta.exe directly & bind PID -> JoinTarget
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();

    let child = Command::new(&exe_to_run)
        .args([
            "--app",
            "-t",
            &ticket,
            "-j",
            &launcher_url,
            "-b",
            &now_ms.as_millis().to_string(),
        ])
        .spawn()
        .map_err(|e| format!("Failed to start {}: {}", exe_to_run.display(), e))?;

    if let Ok(mut targets) = state.targets.lock() {
        targets.insert(
            child.id(),
            JoinTarget {
                account_id,
                place_id,
                job_id,
                private_link_code: None,
                launch_mode: "ticket".to_string(),
                last_joined_at: now_ms.as_secs(),
                stable_since: None,
            },
        );
    }

    Ok(format!(
        "Launched @{} into Place {} (PID {})",
        acc.username,
        place_id,
        child.id()
    ))
}

#[tauri::command]
async fn get_roblox_accounts(user_ids: Vec<u64>) -> Result<Vec<RobloxAccount>, String> {
    let client = reqwest::Client::new();
    let mut results = Vec::new();

    for id in &user_ids {
        let user_url = format!("https://users.roblox.com/v1/users/{}", id);
        let resp = client
            .get(&user_url)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            continue;
        }
        let u: Value = resp.json().await.map_err(|e| e.to_string())?;
        let username = u["name"].as_str().unwrap_or("Unknown").to_string();
        let display_name = u["displayName"].as_str().unwrap_or(&username).to_string();

        let thumb_url = format!(
            "https://thumbnails.roblox.com/v1/users/avatar?userIds={}&size=420x420&format=Png&isCircular=false",
            id
        );
        let avatar_url = match client.get(&thumb_url).send().await {
            Ok(r) => r
                .json::<Value>()
                .await
                .ok()
                .and_then(|v| v["data"][0]["imageUrl"].as_str().map(|s| s.to_string()))
                .unwrap_or_default(),
            Err(_) => String::new(),
        };

        results.push(RobloxAccount {
            id: *id,
            username,
            display_name,
            avatar_url,
        });
    }

    Ok(results)
}

#[tauri::command]
async fn get_game_thumbnail(place_id: u64) -> Result<GameInfo, String> {
    let client = reqwest::Client::new();

    let universe_url = format!(
        "https://apis.roblox.com/universes/v1/places/{}/universe",
        place_id
    );
    let universe_resp: Value = client
        .get(&universe_url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let universe_id = universe_resp["universeId"]
        .as_u64()
        .ok_or_else(|| "Could not find universeId for that PlaceId".to_string())?;

    let game_url = format!(
        "https://games.roblox.com/v1/games?universeIds={}",
        universe_id
    );
    let (game_name, game_desc, creator_name) = match client.get(&game_url).send().await {
        Ok(resp) => {
            if let Ok(v) = resp.json::<Value>().await {
                let d = &v["data"][0];
                (
                    d["name"]
                        .as_str()
                        .unwrap_or(&format!("Place {}", place_id))
                        .to_string(),
                    d["description"].as_str().unwrap_or("").to_string(),
                    d["creator"]["name"]
                        .as_str()
                        .unwrap_or("Unknown")
                        .to_string(),
                )
            } else {
                (
                    format!("Place {}", place_id),
                    String::new(),
                    "Unknown".to_string(),
                )
            }
        }
        Err(_) => (
            format!("Place {}", place_id),
            String::new(),
            "Unknown".to_string(),
        ),
    };

    let thumb_url = format!(
        "https://thumbnails.roblox.com/v1/games/icons?universeIds={}&size=512x512&format=Png&isCircular=false",
        universe_id
    );
    let thumb_resp: Value = client
        .get(&thumb_url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let banner_url = thumb_resp["data"][0]["imageUrl"]
        .as_str()
        .unwrap_or("")
        .to_string();

    Ok(GameInfo {
        universe_id,
        name: game_name,
        description: game_desc,
        creator: creator_name,
        banner_url,
    })
}

#[tauri::command]
async fn login_with_cookie(cookie: String) -> Result<RobloxAccount, String> {
    let clean_cookie = cookie
        .trim()
        .trim_start_matches(".ROBLOSECURITY=")
        .to_string();

    if clean_cookie.is_empty() {
        return Err("Cookie cannot be empty".to_string());
    }

    let client = reqwest::Client::new();
    let resp = client
        .get("https://users.roblox.com/v1/users/authenticated")
        .header("Cookie", format!(".ROBLOSECURITY={}", clean_cookie))
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        return Err("Invalid or expired .ROBLOSECURITY cookie".to_string());
    }

    let data: Value = resp.json().await.map_err(|e| e.to_string())?;
    let id = data["id"]
        .as_u64()
        .ok_or_else(|| "Missing user ID in response".to_string())?;
    let username = data["name"]
        .as_str()
        .ok_or_else(|| "Missing username in response".to_string())?
        .to_string();
    let display_name = data["displayName"]
        .as_str()
        .unwrap_or(&username)
        .to_string();

    let thumb_url = format!(
        "https://thumbnails.roblox.com/v1/users/avatar?userIds={}&size=420x420&format=Png&isCircular=false",
        id
    );
    let thumb_resp: Value = client
        .get(&thumb_url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let avatar_url = thumb_resp["data"][0]["imageUrl"]
        .as_str()
        .unwrap_or("")
        .to_string();

    Ok(RobloxAccount {
        id,
        username,
        display_name,
        avatar_url,
    })
}

#[tauri::command]
async fn open_account_profile_window(
    app: AppHandle,
    account_key: String,
    username: Option<String>,
    password: Option<String>,
) -> Result<String, String> {
    let label = format!("login_{}", account_key);

    if let Some(existing) = app.get_webview_window(&label) {
        let _ = existing.set_focus();
        return Ok(format!("Focused profile {}", account_key));
    }

    let base_dir: PathBuf = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("profiles")
        .join(&account_key);

    std::fs::create_dir_all(&base_dir).map_err(|e| e.to_string())?;

    let url = WebviewUrl::External("https://www.roblox.com/login".parse().unwrap());

    let mut builder = WebviewWindowBuilder::new(&app, &label, url)
        .title(format!("Roblox Login — {}", account_key))
        .inner_size(520.0, 680.0)
        .center()
        .data_directory(base_dir);

    if let (Some(u), Some(p)) = (&username, &password) {
        if !u.is_empty() && !p.is_empty() {
            let u_json = serde_json::to_string(u).unwrap_or_else(|_| "\"\"".to_string());
            let p_json = serde_json::to_string(p).unwrap_or_else(|_| "\"\"".to_string());

            let script = format!(
                r#"
                (function() {{
                  if (!location.href.includes('/login')) return;
                  const USER = {u_json};
                  const PASS = {p_json};
                  let attempts = 0;

                  const setNativeValue = (el, val) => {{
                    const setter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value').set;
                    el.focus();
                    setter.call(el, val);
                    el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                    el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                  }};

                  const timer = setInterval(() => {{
                    attempts++;
                    const userInput = document.querySelector('#login-username, input[name="username"]');
                    const passInput = document.querySelector('#login-password, input[name="password"]');
                    const loginBtn = document.querySelector('#login-button');

                    if (userInput && passInput && loginBtn) {{
                      clearInterval(timer);
                      setNativeValue(userInput, USER);
                      setNativeValue(passInput, PASS);

                      setTimeout(() => {{
                        loginBtn.click();
                      }}, 1000);
                    }} else if (attempts > 40) {{
                      clearInterval(timer);
                    }}
                  }}, 250);
                }})();
                "#
            );

            builder = builder.initialization_script(&script);
        }
    }

    let _win = builder.build().map_err(|e| e.to_string())?;

    let app_clone = app.clone();
    let label_clone = label.clone();
    let key_clone = account_key.clone();
    let user_clone = username.clone();
    let pass_clone = password.clone();

    tokio::spawn(async move {
        let roblox_url: tauri::Url = "https://www.roblox.com".parse().unwrap();

        for _ in 0..300 {
            tokio::time::sleep(Duration::from_secs(1)).await;

            let Some(w) = app_clone.get_webview_window(&label_clone) else {
                break;
            };

            let current_url = match w.url() {
                Ok(u) => u.to_string(),
                Err(_) => continue,
            };

            if current_url.contains("roblox.com") && !current_url.contains("/login") {
                if let Ok(cookies) = w.cookies_for_url(roblox_url.clone()) {
                    if let Some(c) = cookies.iter().find(|c| c.name() == ".ROBLOSECURITY") {
                        let payload = LoginCapturedPayload {
                            account_key: key_clone,
                            username: user_clone,
                            password: pass_clone,
                            cookie: c.value().to_string(),
                        };
                        let _ = app_clone.emit("account-logged-in", payload);
                        let _ = w.close();
                        break;
                    }
                }
            }
        }
    });

    Ok(format!("Opened isolated profile for {}", account_key))
}

#[tauri::command]
async fn refresh_account_profiles(
    app: AppHandle,
    account_keys: Vec<String>,
) -> Result<(), String> {
    let base_profiles_dir: PathBuf = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("profiles");

    for key in account_keys {
        let profile_dir = base_profiles_dir.join(&key);
        if !profile_dir.exists() {
            continue;
        }

        let label = format!("bg_refresh_{}", key);
        let url = WebviewUrl::External("https://www.roblox.com/home".parse().unwrap());

        if let Ok(win) = WebviewWindowBuilder::new(&app, &label, url)
            .visible(false)
            .data_directory(profile_dir)
            .build()
        {
            tokio::time::sleep(Duration::from_secs(4)).await;
            let _ = app.emit("profile-refreshed", &key);
            let _ = win.close();
        }
    }

    Ok(())
}

#[tauri::command]
fn save_account_credentials(
    app: AppHandle,
    id: u64,
    username: String,
    password: String,
    cookie: String,
) -> Result<(), String> {
    let mut map = load_vault(&app)?;
    map.insert(
        id,
        SecretAccount {
            id,
            username,
            password,
            cookie,
        },
    );
    save_vault(&app, &map)
}

#[tauri::command]
fn get_account_credentials(
    app: AppHandle,
    id: u64,
) -> Result<Option<SecretAccount>, String> {
    let map = load_vault(&app)?;
    Ok(map.get(&id).cloned())
}

#[tauri::command]
fn delete_account_credentials(app: AppHandle, id: u64) -> Result<(), String> {
    let mut map = load_vault(&app)?;
    map.remove(&id);
    save_vault(&app, &map)
}

#[tauri::command]
fn get_automation_config(state: tauri::State<SharedAutomation>) -> Result<AutomationConfig, String> {
    state
        .config
        .read()
        .map(|cfg| cfg.clone())
        .map_err(|_| "Failed to read automation config".to_string())
}

#[tauri::command]
fn update_automation_config(
    app: AppHandle,
    state: tauri::State<SharedAutomation>,
    config: AutomationConfig,
) -> Result<(), String> {
    let mut guard = state
        .config
        .write()
        .map_err(|_| "Failed to write automation config".to_string())?;
    *guard = config;
    let _ = app.emit("perf:updated", &*guard);
    Ok(())
}

#[tauri::command]
fn bind_join_target(
    app: AppHandle,
    state: tauri::State<SharedAutomation>,
    pid: u32,
    target: JoinTarget,
) -> Result<(), String> {
    let mut targets = state
        .targets
        .lock()
        .map_err(|_| "Failed to lock targets registry".to_string())?;
    targets.insert(pid, target.clone());
    let _ = app.emit("watchdog:rejoined", &target);
    Ok(())
}

#[tauri::command]
fn set_window_parked(
    state: tauri::State<SharedAutomation>,
    hwnd: isize,
    park: bool,
) -> Result<bool, String> {
    let _lock = state
        .win_lock
        .lock()
        .map_err(|_| "Failed to acquire win_lock".to_string())?;
    if park {
        Ok(parking::park_window(hwnd, &state.parked, &state.popped))
    } else {
        Ok(parking::unpark_window(hwnd, 40, 40, &state.parked, &state.popped))
    }
}

#[tauri::command]
fn set_title_bar_hidden(
    app: AppHandle,
    state: tauri::State<SharedAutomation>,
    hwnd: isize,
    hidden: bool,
) -> Result<(), String> {
    let _lock = state
        .win_lock
        .lock()
        .map_err(|_| "Failed to acquire win_lock".to_string())?;
    if framing::should_skip_resize(&state.resize_backoff, hwnd) {
        let _ = app.emit("framing:backoff", hwnd);
        return Ok(());
    }
    if hidden {
        framing::strip_title_bar(hwnd, &state.original_frames);
    } else {
        framing::restore_frame(hwnd, &state.original_frames);
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let automation = SharedAutomation::new(AutomationConfig::default());
    let _parking_guard = parking::ParkingRestoreGuard {
        parked: automation.parked.clone(),
        popped: automation.popped.clone(),
    };
    let _frame_guard = framing::FrameRestoreGuard {
        originals: automation.original_frames.clone(),
    };

    tauri::Builder::default()
        .manage(AppBehaviorState {
            minimize_to_tray: AtomicBool::new(true),
        })
        .manage(automation)
        .setup(|app| {
            let show_i = MenuItem::with_id(app, "show", "Show RoFarm", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_i, &quit_i])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .show_menu_on_left_click(false)
                .tooltip("RoFarm — Roblox Account Manager")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(win) = app.get_webview_window("main") {
                            let _ = win.unminimize();
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(win) = app.get_webview_window("main") {
                            let _ = win.unminimize();
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }

            tray_builder.build(app)?;

            // Spawn background supervisor loop
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut supervisor = watchdog_rejoin::RejoinSupervisor::default();
                let mut last_afk = std::time::Instant::now();
                let mut last_perf = std::time::Instant::now();

                loop {
                    tokio::time::sleep(Duration::from_secs(2)).await;

                    let state = handle.state::<SharedAutomation>();
                    let cfg = match state.config.read() {
                        Ok(c) => c.clone(),
                        Err(_) => continue,
                    };

                    // 1. Perf tick every 10s
                    if last_perf.elapsed() >= Duration::from_secs(10) {
                        last_perf = std::time::Instant::now();
                        if cfg.perf_eco_qos_enabled
                            || cfg.perf_hard_cpu_cap_enabled
                            || cfg.perf_ram_trim_enabled
                        {
                            let _ = optimizer::optimize_roblox_processes(cfg.perf_eco_qos_enabled);
                            let _ = handle.emit("perf:updated", &cfg);
                        }
                    }

                    // 2. Anti-AFK pass
                    if cfg.afk_enabled
                        && last_afk.elapsed()
                            >= Duration::from_secs(cfg.afk_interval_min.max(1) * 60)
                    {
                        last_afk = std::time::Instant::now();
                        let _lock = match state.win_lock.lock() {
                            Ok(l) => l,
                            Err(_) => continue,
                        };
                        let _ = handle.emit("afk:pass_started", cfg.afk_anchor);

                        #[cfg(target_os = "windows")]
                        let _input_guard = afk::BlockInputGuard::engage(cfg.afk_block_input);

                        let hwnds: Vec<isize> = state
                            .parked
                            .lock()
                            .map(|s| s.iter().copied().collect())
                            .unwrap_or_default();

                        for hwnd in hwnds {
                            #[cfg(target_os = "windows")]
                            {
                                parking::unpark_window(hwnd, 40, 40, &state.parked, &state.popped);
                                std::thread::sleep(Duration::from_millis(250));
                                if cfg.parking_enabled {
                                    parking::park_window(hwnd, &state.parked, &state.popped);
                                }
                            }
                            #[cfg(not(target_os = "windows"))]
                            let _ = hwnd;
                        }

                        let _ = handle.emit("afk:pass_completed", ());
                    }

                    // 3. Watchdog / Rejoin check
                    if cfg.watchdog_enabled {
                        let targets_snapshot: Vec<(u32, JoinTarget)> = state
                            .targets
                            .lock()
                            .map(|m| m.iter().map(|(&pid, t)| (pid, t.clone())).collect())
                            .unwrap_or_default();

                        let now = std::time::Instant::now();
                        for (pid, target) in targets_snapshot {
                            let alive = is_pid_alive(pid);
                            let snap = watchdog_rejoin::ClientSnapshot {
                                pid,
                                hwnd: 0,
                                has_window: alive,
                                in_game: alive,
                                error_matched: !alive,
                                last_error_code: None,
                            };

                            if supervisor.record_snapshot(
                                &snap,
                                target.account_id,
                                cfg.watchdog_confirm_hits,
                            ) {
                                let _ = handle.emit("watchdog:kick_detected", &snap);
                                if let Some(delay) =
                                    supervisor.try_begin_rejoin(target.account_id, now)
                                {
                                    let _ = handle.emit(
                                        "watchdog:rejoin_scheduled",
                                        (target.account_id, delay.as_secs()),
                                    );
                                    let uri = watchdog_rejoin::build_protocol_uri(&target);
                                    if let Err(e) = open_protocol_uri(&uri) {
                                        let _ = handle.emit(
                                            "watchdog:rejoin_failed",
                                            (target.account_id, e),
                                        );
                                    } else {
                                        let _ = handle.emit("watchdog:rejoined", &target);
                                    }
                                    supervisor.finish_rejoin(target.account_id);
                                }
                            }
                        }
                    }
                }
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    let state = window.state::<AppBehaviorState>();
                    if state.minimize_to_tray.load(Ordering::Relaxed) {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_automation_config,
            update_automation_config,
            bind_join_target,
            set_window_parked,
            set_title_bar_hidden,
            set_minimize_to_tray,
            apply_resource_optimization,
            check_latest_roblox_version,
            download_and_run_roblox_installer,
            search_roblox_games,
            get_public_servers,
            launch_account_to_server,
            get_roblox_accounts,
            get_game_thumbnail,
            login_with_cookie,
            open_account_profile_window,
            refresh_account_profiles,
            save_account_credentials,
            get_account_credentials,
            delete_account_credentials
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
