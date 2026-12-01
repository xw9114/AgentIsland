//! Tauri commands for the island script (`ui/agentisland/island.js`) and the settings extension.
//! Registered in main.rs's `generate_handler!` (one `[agentisland]` line per command).

use crate::dc::approval::{self, Decision};
use crate::dc::settings::{self, IslandColors};
use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

/// Answers one pending approval. `action` is `allow`, `allow_remember` or `deny`; `message` is the
/// optional deny reason. False when the request is gone (timed out, answered in the terminal).
#[tauri::command]
pub fn dc_approval_decide(app: AppHandle, id: String, action: String, message: Option<String>) -> Result<bool, String> {
    if !is_approval_id(&id) {
        return Err("invalid approval id".into());
    }
    let decision = Decision::parse(&action, message).ok_or("invalid action")?;
    let ok = approval::queue().decide(&id, &decision);
    crate::broadcast(&app);
    Ok(ok)
}

#[tauri::command]
pub fn dc_approval_list() -> Vec<approval::ApprovalView> {
    approval::queue().views()
}

/// The island card stayed open long enough to be read: clear unread badges and errors.
#[tauri::command]
pub fn dc_island_seen(app: AppHandle) -> bool {
    let changed = {
        let st = app.state::<AppState>();
        let mut store = st.store.lock().unwrap();
        store.ack_all()
    };
    if changed {
        crate::broadcast(&app);
    }
    changed
}

const REASON_WINDOW: &str = "agentisland-reason";

/// The approval the reason window answers. Kept here rather than in the window's URL: an app URL is a
/// path, and a query string in it is not guaranteed to survive.
static REASON_TARGET: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn is_approval_id(id: &str) -> bool {
    id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit())
}

/// Opens the small focusable window for typing a deny reason (the notch window cannot take keys).
/// An already open one is retargeted and reloaded instead of being closed and rebuilt, which would
/// race the asynchronous close on the window label.
#[tauri::command]
pub fn dc_approval_reason_window(app: AppHandle, id: String) -> Result<(), String> {
    if !is_approval_id(&id) {
        return Err("invalid approval id".into());
    }
    *REASON_TARGET.lock().unwrap() = id;
    // Built on a later turn of the event loop, as settings_window::open does: a window built inside
    // a synchronous command (these run on the main thread) can deadlock WebView2 and come up blank.
    let handle = app.clone();
    std::thread::spawn(move || {
        let app = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            if let Err(e) = open_reason_window_now(&app) {
                crate::applog(&format!("reason window: {e}"));
            }
        });
    });
    Ok(())
}

fn open_reason_window_now(app: &AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(REASON_WINDOW) {
        let _ = w.eval("location.reload()");
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    let url = tauri::WebviewUrl::App("agentisland/reason.html".into());
    tauri::WebviewWindowBuilder::new(app, REASON_WINDOW, url)
        .title(agentisland_brand::APP_NAME)
        .inner_size(380.0, 220.0)
        .resizable(false)
        .always_on_top(true)
        .center()
        .focused(true)
        .build()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The approval id the reason window was opened for (empty when none).
#[tauri::command]
pub fn dc_approval_reason_target() -> String {
    REASON_TARGET.lock().unwrap().clone()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IslandSettings {
    pub approval_in_island: bool,
    pub approval_timeout_secs: u32,
    pub island_colors: IslandColors,
}

#[tauri::command]
pub fn dc_get_island_settings(app: AppHandle) -> IslandSettings {
    let st = app.state::<AppState>();
    let cfg = st.cfg.lock().unwrap();
    IslandSettings {
        approval_in_island: cfg.approval_in_island,
        approval_timeout_secs: cfg.approval_timeout_secs,
        island_colors: cfg.island_colors.clone(),
    }
}

/// Saves island settings; returns what was stored after validation. Changing the approval switch or
/// timeout leaves installed hooks stale until reinstalled (`dc_hooks_status` reports `needs_update`).
#[tauri::command]
pub fn dc_set_island_settings(app: AppHandle, value: IslandSettings) -> Result<IslandSettings, String> {
    let stored = {
        let st = app.state::<AppState>();
        let mut cfg = st.cfg.lock().unwrap();
        cfg.approval_in_island = value.approval_in_island;
        cfg.approval_timeout_secs = settings::clamp_approval_timeout(value.approval_timeout_secs);
        cfg.island_colors = value.island_colors;
        cfg.island_colors.sanitize();
        crate::config::save_checked(&cfg)?;
        IslandSettings {
            approval_in_island: cfg.approval_in_island,
            approval_timeout_secs: cfg.approval_timeout_secs,
            island_colors: cfg.island_colors.clone(),
        }
    };
    let _ = app.emit("dc://island/settings", &stored);
    Ok(stored)
}

#[tauri::command]
pub fn dc_hooks_status() -> crate::hooks_install::HookStatus {
    crate::hooks_install::status()
}

/// Opens the upstream project (Settings' credit line). The URL is fixed here, never taken from the page.
#[tauri::command]
pub fn dc_open_upstream() {
    let mut cmd = std::process::Command::new("cmd");
    cmd.args(["/C", "start", "", "https://github.com/vinzdg/codenotch"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let _ = cmd.spawn();
}

// ---------------------------------------------------------------- relay balances

use crate::dc::relay::{self, RelayInput, RelayRing, RelayView};
use crate::dc::secrets;

/// Relays as Settings lists them. Keys are never returned, only whether one is saved.
#[tauri::command]
pub fn dc_relay_list(app: AppHandle) -> Vec<RelayView> {
    let st = app.state::<AppState>();
    let cfg = st.cfg.lock().unwrap();
    cfg.relays.iter().map(|r| relay::view(r, secrets::store())).collect()
}

/// Adds (no `id`) or edits a relay. A key typed in goes to the Credential Manager; leaving the key
/// empty while editing keeps the saved one. Reads the relay right after saving.
#[tauri::command]
pub fn dc_relay_save(app: AppHandle, value: RelayInput) -> Result<RelayView, String> {
    let view = {
        let st = app.state::<AppState>();
        let mut cfg = st.cfg.lock().unwrap();
        let mut list = cfg.relays.clone();
        let saved = relay::apply_input(&mut list, value, secrets::store())?;
        cfg.relays = list;
        crate::config::save_checked(&cfg)?;
        relay::view(&saved, secrets::store())
    };
    relay::refresh(None);
    Ok(view)
}

#[tauri::command]
pub fn dc_relay_delete(app: AppHandle, id: String) -> Result<(), String> {
    {
        let st = app.state::<AppState>();
        let mut cfg = st.cfg.lock().unwrap();
        let mut list = cfg.relays.clone();
        relay::remove(&mut list, &id, secrets::store())?;
        cfg.relays = list;
        crate::config::save_checked(&cfg)?;
    }
    relay::forget(&app, &id);
    Ok(())
}

/// Re-reads one relay (a ring click) or all of them. False when it was read under 30 s ago.
#[tauri::command]
pub fn dc_relay_refresh(id: Option<String>) -> bool {
    relay::refresh(id.as_deref())
}

#[tauri::command]
pub fn dc_relay_rings() -> Vec<RelayRing> {
    relay::rings()
}

/// Settings' "Test": reads a relay once with what is in the form (the typed key, or the saved one
/// when editing) without saving anything, and says what it found.
#[tauri::command]
pub async fn dc_relay_test(app: AppHandle, value: RelayInput) -> Result<String, String> {
    let saved_secret = value.id.as_deref().and_then(|id| secrets::store().get(&relay::secret_target(id)));
    let secret = value.secret.clone().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).or(saved_secret).ok_or("enter the key first")?;
    let base = relay::fetch::normalize_base(&value.base_url)?;
    let unit = value.unit.clone().filter(|u| !u.trim().is_empty()).unwrap_or_else(|| "$".into());
    let kind = value.kind;
    let _ = app; // reads nothing from app state: the form is the whole input
    tauri::async_runtime::spawn_blocking(move || match kind {
        relay::RelayKind::Sub2apiAdmin => {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
            relay::fetch::fetch_pools(&base, &secret, now).map(|pools| {
                if pools.is_empty() {
                    return "connected · no upstream accounts".to_string();
                }
                pools.iter().map(|p| format!("{} {}/{} healthy, {:.0}% left", relay::parse::platform_face(&p.platform).0, p.healthy, p.total, (1.0 - p.used) * 100.0)).collect::<Vec<_>>().join(" · ")
            })
        }
        k => relay::fetch::fetch_key(&base, &secret, k, &unit).map(|(r, detected)| {
            let kind = match detected {
                relay::RelayKind::Sub2apiKey => "sub2api",
                _ => "new-api",
            };
            if r.note.is_empty() { format!("connected · {kind}") } else { format!("connected · {kind} · {}", r.note) }
        }),
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.message())
}
