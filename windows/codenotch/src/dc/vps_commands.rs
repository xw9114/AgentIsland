//! Tauri commands behind the console window (ui/agentisland/console.html): the VPS folder, file
//! panes, transfers and agent chats. Registered in main.rs's `generate_handler!`.

use crate::dc::vps::{self, chat, files, ops, transfer};
use crate::AppState;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager};

const CONSOLE: &str = "agentisland-console";

fn folder(app: &AppHandle) -> PathBuf {
    let st = app.state::<AppState>();
    let cfg = st.cfg.lock().unwrap();
    vps::vps_dir(cfg.vps_dir.as_deref())
}

fn transfers() -> &'static Arc<transfer::Transfers> {
    static T: OnceLock<Arc<transfer::Transfers>> = OnceLock::new();
    T.get_or_init(|| Arc::new(transfer::Transfers::default()))
}

fn chats() -> &'static Mutex<HashMap<String, Arc<chat::Chat>>> {
    static C: OnceLock<Mutex<HashMap<String, Arc<chat::Chat>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// ssh calls block for seconds; keep them off the async runtime's worker threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

/// Opens (or brings forward) the console window. Built on a later turn of the event loop, as
/// settings_window::open does: a window built inside a synchronous command (or the tray handler,
/// also on the main thread) can deadlock WebView2 and come up blank.
#[tauri::command]
pub fn dc_open_console(app: AppHandle) -> Result<(), String> {
    let handle = app.clone();
    std::thread::spawn(move || {
        let app = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            if let Err(e) = open_console_now(&app) {
                crate::applog(&format!("console: {e}"));
            }
        });
    });
    Ok(())
}

fn open_console_now(app: &AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(CONSOLE) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    tauri::WebviewWindowBuilder::new(app, CONSOLE, tauri::WebviewUrl::App("agentisland/console.html".into()))
        .title(format!("{} · 控制台", agentisland_brand::APP_NAME))
        .inner_size(1320.0, 820.0)
        .min_inner_size(960.0, 600.0)
        .resizable(true)
        .center()
        .focused(true)
        .build()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct FolderInfo {
    pub dir: String,
    pub config_exists: bool,
    pub custom: bool,
    /// Private keys in the folder (files with a matching .pub), for "use an existing key".
    pub keys: Vec<String>,
}

#[tauri::command]
pub fn dc_vps_folder(app: AppHandle) -> FolderInfo {
    let dir = folder(&app);
    let custom = app.state::<AppState>().cfg.lock().unwrap().vps_dir.is_some();
    let mut keys: Vec<String> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (!name.ends_with(".pub") && dir.join(format!("{name}.pub")).is_file()).then_some(name)
        })
        .collect();
    keys.sort();
    FolderInfo { dir: dir.to_string_lossy().into_owned(), config_exists: vps::config_file(&dir).is_file(), custom, keys }
}

/// Uses another folder as the VPS folder (`None` → back to ~/.ssh).
#[tauri::command]
pub fn dc_vps_set_folder(app: AppHandle, dir: Option<String>) -> Result<FolderInfo, String> {
    let dir = dir.map(|d| d.trim().to_string()).filter(|d| !d.is_empty());
    if let Some(d) = &dir {
        if !std::path::Path::new(d).is_dir() {
            return Err(format!("{d} is not a folder"));
        }
    }
    {
        let st = app.state::<AppState>();
        let mut cfg = st.cfg.lock().unwrap();
        cfg.vps_dir = dir;
        crate::config::save_checked(&cfg)?;
    }
    Ok(dc_vps_folder(app))
}

#[tauri::command]
pub fn dc_vps_open_folder(app: AppHandle) {
    let dir = folder(&app);
    let mut cmd = std::process::Command::new("explorer");
    cmd.arg(&dir);
    let _ = cmd.spawn();
}

#[tauri::command]
pub fn dc_vps_list(app: AppHandle) -> Result<Vec<vps::sshconfig::HostEntry>, String> {
    vps::hosts(&folder(&app))
}

/// Runs ssh-keygen, so off the main thread (sync commands run there and would freeze the windows).
#[tauri::command]
pub async fn dc_vps_add(app: AppHandle, value: vps::NewVps) -> Result<vps::Added, String> {
    let dir = folder(&app);
    blocking(move || vps::add(&dir, value)).await
}

#[tauri::command]
pub async fn dc_vps_probe(app: AppHandle, alias: String) -> Result<vps::Probe, String> {
    let dir = folder(&app);
    blocking(move || vps::probe(&dir, &alias)).await
}

/// A folder listing: `host` empty for this machine (`path` empty → the drives).
#[tauri::command]
pub async fn dc_vps_ls(app: AppHandle, host: String, path: String) -> Result<files::Listing, String> {
    let dir = folder(&app);
    blocking(move || if host.is_empty() { files::local_list(&path) } else { vps::list_remote(&dir, &host, &path) }).await
}

/// Copies `src` into the folder `dst` (drag and drop between panes, or from Explorer).
#[tauri::command]
pub fn dc_transfer_start(app: AppHandle, src: transfer::Place, dst: transfer::Place) -> Result<transfer::Job, String> {
    let dir = folder(&app);
    for p in [&src, &dst] {
        if !p.host.is_empty() {
            vps::hosts(&dir)?.iter().find(|h| h.alias == p.host).ok_or_else(|| format!("{} is not in the VPS folder", p.host))?;
        }
    }
    let a = app.clone();
    transfers().start(vps::config_file(&dir), src, dst, Arc::new(move |j: &transfer::Job| {
        let _ = a.emit("dc://transfer", j);
    }))
}

#[tauri::command]
pub fn dc_transfer_list() -> Vec<transfer::Job> {
    transfers().list()
}

#[tauri::command]
pub fn dc_transfer_cancel(app: AppHandle, id: u64) -> bool {
    let ok = transfers().cancel(id);
    if let Some(j) = transfers().list().into_iter().find(|j| j.id == id) {
        let _ = app.emit("dc://transfer", &j);
    }
    ok
}

fn new_chat_id() -> String {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 6];
    let _ = ring::rand::SystemRandom::new().fill(&mut b);
    format!("c{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>())
}

/// Creates a chat (nothing runs until the first message).
#[tauri::command]
pub fn dc_chat_start(app: AppHandle, spec: chat::ChatSpec) -> Result<String, String> {
    chat::validate(&spec)?;
    let dir = folder(&app);
    if !vps::hosts(&dir)?.iter().any(|h| h.alias == spec.host) {
        return Err(format!("{} is not in the VPS folder", spec.host));
    }
    let id = new_chat_id();
    chats().lock().unwrap().insert(id.clone(), Arc::new(chat::Chat::new(id.clone(), spec)));
    Ok(id)
}

/// Sends a message (the task, for a group); the turns run in the background and stream
/// `dc://chat` events.
#[tauri::command]
pub fn dc_chat_send(app: AppHandle, chat_id: String, message: String) -> Result<(), String> {
    let message = message.trim().to_string();
    if message.is_empty() {
        return Err("empty message".into());
    }
    if message.chars().count() > 20_000 {
        return Err("message too long".into());
    }
    let c = chats().lock().unwrap().get(&chat_id).cloned().ok_or("no such chat")?;
    if c.is_busy() {
        return Err("still running".into());
    }
    let runner = vps::runner::SshRunner::new(vps::config_file(&folder(&app)));
    let a = app.clone();
    let emit: chat::Emit = Arc::new(move |e: chat::ChatEvent| {
        let _ = a.emit("dc://chat", &e);
        // Agent runs take minutes: flash the console in the taskbar when one ends out of sight
        if matches!(e, chat::ChatEvent::ChatEnd { .. }) {
            if let Some(w) = a.get_webview_window(CONSOLE) {
                if !w.is_focused().unwrap_or(true) {
                    let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational));
                }
            }
        }
    });
    std::thread::spawn(move || {
        let _ = c.send(&runner, &emit, &message);
    });
    Ok(())
}

#[tauri::command]
pub fn dc_chat_stop(chat_id: String) -> bool {
    match chats().lock().unwrap().get(&chat_id) {
        Some(c) => {
            c.stop();
            true
        }
        None => false,
    }
}

#[tauri::command]
pub fn dc_chat_close(chat_id: String) -> bool {
    let c = chats().lock().unwrap().remove(&chat_id);
    if let Some(c) = &c {
        c.stop();
    }
    c.is_some()
}

#[tauri::command]
pub fn dc_chat_roles(n: usize) -> Vec<String> {
    chat::default_roles(n.clamp(1, chat::MAX_MEMBERS))
}

#[derive(Serialize)]
pub struct ChatInfo {
    pub id: String,
    pub spec: chat::ChatSpec,
    pub busy: bool,
    pub created_ms: u64,
}

/// Chats still open (they keep running while the console window is closed), newest first.
#[tauri::command]
pub fn dc_chat_list() -> Vec<ChatInfo> {
    let mut out: Vec<ChatInfo> = chats().lock().unwrap().values().map(|c| ChatInfo { id: c.id.clone(), spec: c.spec.clone(), busy: c.is_busy(), created_ms: c.created_ms }).collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.created_ms));
    out
}

/// What a chat has said so far, for a console that was closed meanwhile.
#[tauri::command]
pub fn dc_chat_events(chat_id: String) -> Result<Vec<chat::ChatEvent>, String> {
    chats().lock().unwrap().get(&chat_id).map(|c| c.events()).ok_or_else(|| "no such chat".into())
}

/// An interactive ssh session to a VPS in its own console window (to install or log in to an
/// agent CLI, say). ssh is started directly, not through a shell, so nothing here is re-parsed.
#[tauri::command]
pub fn dc_vps_terminal(app: AppHandle, alias: String) -> Result<(), String> {
    let dir = folder(&app);
    if !vps::hosts(&dir)?.iter().any(|h| h.alias == alias) {
        return Err(format!("{alias} is not in the VPS folder"));
    }
    let config = vps::config_file(&dir);
    let mut cmd = std::process::Command::new(vps::shell::ssh_exe());
    cmd.arg("-F").arg(&config).arg("--").arg(&alias);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0000_0010); // CREATE_NEW_CONSOLE
    }
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- file operations

/// A new folder `name` inside `dir` (`host` empty: this machine).
#[tauri::command]
pub async fn dc_fs_mkdir(app: AppHandle, host: String, dir: String, name: String) -> Result<(), String> {
    let vdir = folder(&app);
    blocking(move || if host.is_empty() { ops::local_mkdir(&dir, &name) } else { vps::remote_op(&vdir, &host, &ops::mkdir_cmd(&dir, &name)?).map(|_| ()) }).await
}

/// Renames `path` to `name` in the same folder.
#[tauri::command]
pub async fn dc_fs_rename(app: AppHandle, host: String, path: String, name: String) -> Result<(), String> {
    let vdir = folder(&app);
    blocking(move || if host.is_empty() { ops::local_rename(&path, &name) } else { vps::remote_op(&vdir, &host, &ops::rename_cmd(&path, &name)?).map(|_| ()) }).await
}

/// Deletes a file or folder on a VPS for good. This machine's files go to Explorer's recycle bin
/// instead, so there is no local delete here.
#[tauri::command]
pub async fn dc_fs_remove(app: AppHandle, host: String, path: String) -> Result<(), String> {
    if host.is_empty() {
        return Err("delete files on this machine in Explorer".into());
    }
    let vdir = folder(&app);
    blocking(move || vps::remote_op(&vdir, &host, &ops::remove_cmd(&path)?).map(|_| ())).await
}

/// The first 64 KB of a text file, for the preview.
#[tauri::command]
pub async fn dc_fs_read(app: AppHandle, host: String, path: String) -> Result<ops::Preview, String> {
    let vdir = folder(&app);
    blocking(move || if host.is_empty() { ops::local_read(&path) } else { vps::remote_op(&vdir, &host, &ops::read_cmd(&path)?).map(|b| ops::preview_from(&b)) }).await
}
