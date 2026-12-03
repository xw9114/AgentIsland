//! Tauri commands behind the console window (ui/agentisland/console.html): the VPS folder, file
//! panes and transfers (the AI work itself is t3code's, see t3_commands.rs). Registered in
//! main.rs's `generate_handler!`.

use crate::dc::vps::{self, files, ops, transfer};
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
    // Fit the screen it opens on: at 150 % a fixed 1320×820 runs under the taskbar on a 1080p panel
    let (w, h) = console_size(app.primary_monitor().ok().flatten().map(|m| {
        let s = m.scale_factor();
        let a = m.work_area().size;
        (a.width as f64 / s, a.height as f64 / s)
    }));
    tauri::WebviewWindowBuilder::new(app, CONSOLE, tauri::WebviewUrl::App("agentisland/console.html".into()))
        .title(format!("{} · 控制台", agentisland_brand::APP_NAME))
        .inner_size(w, h)
        .min_inner_size(900.0_f64.min(w), 560.0_f64.min(h))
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

/// The dock's edit card: a VPS's address, user and port (config backed up first).
#[tauri::command]
pub async fn dc_vps_edit(app: AppHandle, value: vps::EditVps) -> Result<Option<String>, String> {
    let dir = folder(&app);
    blocking(move || vps::edit(&dir, value)).await
}

#[tauri::command]
pub async fn dc_vps_probe(app: AppHandle, alias: String) -> Result<vps::Probe, String> {
    let dir = folder(&app);
    blocking(move || vps::probe(&dir, &alias)).await
}

// ----- the picked VPS: one for the whole app, so the console and the t3 window show the same one -----

static ACTIVE: Mutex<Option<String>> = Mutex::new(None);

#[derive(Clone, Serialize)]
pub struct Active {
    pub alias: String,
    /// Which window picked it ("console" / "t3"), so it does not react to its own pick.
    pub from: String,
}

/// Records the picked VPS and tells every window (`dc://vps-active`) when it changed.
pub fn set_active(app: &AppHandle, alias: &str, from: &str) -> bool {
    {
        let mut a = ACTIVE.lock().unwrap();
        if a.as_deref() == Some(alias) {
            return false;
        }
        *a = Some(alias.to_string());
    }
    let _ = app.emit("dc://vps-active", Active { alias: alias.into(), from: from.into() });
    true
}

/// A VPS was clicked in `from`: every window shows it; an open t3 window switches to it too.
#[tauri::command]
pub fn dc_vps_activate(app: AppHandle, alias: String, from: String) -> Result<bool, String> {
    if !vps::hosts(&folder(&app))?.iter().any(|h| h.alias == alias) {
        return Err(format!("{alias} is not in the VPS folder"));
    }
    if from != "t3" {
        crate::dc::t3_commands::follow(&app, &alias);
    }
    if from == "dock" {
        // The dock opens the console next; a console that is not open yet hears no event
        *FOCUS.lock().unwrap() = Some(alias.clone());
    }
    Ok(set_active(&app, &alias, &from))
}

/// A VPS the dock asked the console to show, once (a console opened by that click reads it as it
/// loads; one already open hears `dc://vps-active`).
static FOCUS: Mutex<Option<String>> = Mutex::new(None);

#[tauri::command]
pub fn dc_vps_focus_take() -> Option<String> {
    FOCUS.lock().unwrap().take()
}

// ----- stars: the VPSes the dock shows -----

#[tauri::command]
pub fn dc_vps_starred(app: AppHandle) -> Vec<String> {
    app.state::<AppState>().cfg.lock().unwrap().vps_starred.clone()
}

/// Stars a VPS (or takes its star away); every window hears the new list (`dc://vps-starred`),
/// and the dock opens with the first star and closes with the last.
#[tauri::command]
pub fn dc_vps_star_set(app: AppHandle, alias: String, on: bool) -> Result<Vec<String>, String> {
    if on && !vps::hosts(&folder(&app))?.iter().any(|h| h.alias == alias) {
        return Err(format!("{alias} is not in the VPS folder"));
    }
    let list = {
        let st = app.state::<AppState>();
        let mut cfg = st.cfg.lock().unwrap();
        let had = cfg.vps_starred.iter().any(|a| a == &alias);
        if on && !had {
            cfg.vps_starred.push(alias.clone());
        } else if !on {
            cfg.vps_starred.retain(|a| a != &alias);
        }
        crate::config::save_checked(&cfg)?;
        cfg.vps_starred.clone()
    };
    let _ = app.emit("dc://vps-starred", &list);
    crate::dc::vps_dock::sync(&app);
    Ok(list)
}

/// The VPS picked last in this run of the app, for a window that opens later.
#[tauri::command]
pub fn dc_vps_active() -> Option<String> {
    ACTIVE.lock().unwrap().clone()
}

/// Whether a VPS borrows this machine's proxy for GitHub (dc/github_proxy.rs), the local proxy
/// that would carry it (none when the system proxy is off or not on this machine), whether it
/// does right now (its t3 window is connected) and why the last try failed.
#[derive(Debug, Clone, Serialize)]
pub struct GithubProxy {
    pub on: bool,
    pub local_port: Option<u16>,
    pub live: bool,
    pub error: Option<String>,
}

fn github_proxy(app: &AppHandle, alias: &str) -> GithubProxy {
    let on = app.state::<AppState>().cfg.lock().unwrap().vps_github_proxy.iter().any(|a| a == alias);
    let (live, error) = crate::dc::github_proxy::state(alias);
    GithubProxy { on, local_port: vps::tunnel::system_proxy_port(), live: on && live.is_some(), error: error.filter(|_| on) }
}

/// Turns a VPS's GitHub-through-this-machine on or off. On: starts at once when its t3 window is
/// connected, else with the next connect. Off: ends the forward and takes our line out of the
/// VPS's ~/.gitconfig, which needs the VPS to answer (the setting is off either way).
#[tauri::command]
pub async fn dc_vps_github_proxy_set(app: AppHandle, alias: String, on: bool) -> Result<GithubProxy, String> {
    let dir = folder(&app);
    let a = alias.clone();
    // Run over ssh: a tunnel-only entry cannot carry it
    let dir2 = dir.clone();
    blocking(move || vps::command_host(&dir2, &a).map(|_| ())).await?;
    {
        let st = app.state::<AppState>();
        let mut cfg = st.cfg.lock().unwrap();
        cfg.vps_github_proxy.retain(|a| a != &alias);
        if on {
            cfg.vps_github_proxy.push(alias.clone());
        }
        crate::config::save_checked(&cfg)?;
    }
    let config = vps::config_file(&dir);
    let a = alias.clone();
    blocking(move || {
        if !on {
            return crate::dc::github_proxy::down(&config, &a, true).map_err(|e| format!("the line in the VPS's ~/.gitconfig stays: {e}"));
        }
        if crate::dc::t3_commands::tunnel_up(&a) {
            let _ = crate::dc::github_proxy::up(&config, &a); // its error shows on the card
        }
        Ok(())
    })
    .await?;
    Ok(github_proxy(&app, &alias))
}

/// What the console shows for a picked VPS: one look over ssh, plus what this machine knows.
#[derive(Clone, Serialize)]
pub struct VpsView {
    #[serde(flatten)]
    pub snapshot: vps::snapshot::Snapshot,
    /// This VPS's t3 link here (local port, paired), once its t3 was opened.
    pub t3_link: Option<vps::t3::HostLink>,
    pub github_proxy: GithubProxy,
}

#[tauri::command]
pub async fn dc_vps_snapshot(app: AppHandle, alias: String) -> Result<VpsView, String> {
    let dir = folder(&app);
    let gp = github_proxy(&app, &alias);
    // The console's card and the dock look at the same VPS: a look this fresh serves both, so
    // they do not log in twice in a row
    if let Some(v) = fresh_look(&alias) {
        return Ok(VpsView { github_proxy: gp, ..v });
    }
    let view = blocking(move || {
        let snapshot = vps::snapshot::take(&dir, &alias)?;
        let t3_link = vps::t3::load(&vps::t3::links_file()).hosts.get(&alias).cloned();
        Ok(VpsView { snapshot, t3_link, github_proxy: gp })
    })
    .await?;
    LOOKS.get_or_init(Default::default).lock().unwrap().insert(view.snapshot.alias.clone(), (std::time::Instant::now(), view.clone()));
    Ok(view)
}

const LOOK_FRESH: std::time::Duration = std::time::Duration::from_secs(10);
static LOOKS: OnceLock<Mutex<HashMap<String, (std::time::Instant, VpsView)>>> = OnceLock::new();

fn fresh_look(alias: &str) -> Option<VpsView> {
    let looks = LOOKS.get_or_init(Default::default).lock().unwrap();
    looks.get(alias).filter(|(at, _)| at.elapsed() < LOOK_FRESH).map(|(_, v)| v.clone())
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

/// The console's first size in logical pixels: 1320×820 when it fits, else 92 % of the work area
/// (title bar and borders come on top of the inner size).
fn console_size(work_area: Option<(f64, f64)>) -> (f64, f64) {
    const W: f64 = 1320.0;
    const H: f64 = 820.0;
    match work_area {
        Some((aw, ah)) if aw > 0.0 && ah > 0.0 => (W.min(aw * 0.92), H.min(ah * 0.92 - 40.0)),
        _ => (W, H),
    }
}

#[cfg(test)]
mod tests {
    use super::console_size;

    #[test]
    fn console_fits_the_work_area() {
        assert_eq!(console_size(None), (1320.0, 820.0));
        assert_eq!(console_size(Some((2560.0, 1400.0))), (1320.0, 820.0), "big screens get the full size");
        // 1920×1080 at 150 %: 1280×(1080-48)/1.5 = 1280×688 logical
        let (w, h) = console_size(Some((1280.0, 688.0)));
        assert!(w <= 1280.0 * 0.92 && h + 40.0 <= 688.0, "{w}×{h}");
    }
}

/// Which VPSes answer on their ssh port right now (no login).
#[tauri::command]
pub async fn dc_vps_reach(app: AppHandle) -> Result<Vec<vps::Reach>, String> {
    let dir = folder(&app);
    blocking(move || vps::reach_all(&dir)).await
}

/// The public key of a host's IdentityFile (`<key>.pub`), `~` meaning the user's folder.
fn host_public_key(entry: &vps::sshconfig::HostEntry) -> Result<String, String> {
    let id = entry.identity_file.as_deref().ok_or("this host has no IdentityFile in the config")?;
    let path = match id.strip_prefix("~/").or_else(|| id.strip_prefix("~\\")) {
        Some(rest) => dirs::home_dir().ok_or("no home folder")?.join(rest),
        None => std::path::PathBuf::from(id),
    };
    let text = std::fs::read_to_string(format!("{}.pub", path.display())).map_err(|e| format!("{}.pub: {e}", path.display()))?;
    let key = text.lines().next().unwrap_or("").trim().to_string();
    if !(key.starts_with("ssh-") || key.starts_with("ecdsa-") || key.starts_with("sk-")) {
        return Err("the .pub file does not hold an OpenSSH public key".into());
    }
    Ok(key)
}

/// Opens a terminal that logs in with the password once and installs the host's public key in
/// ~/.ssh/authorized_keys, so the user never has to paste the command themselves.
#[tauri::command]
pub fn dc_vps_install_key(app: AppHandle, alias: String) -> Result<(), String> {
    let dir = folder(&app);
    let entry = vps::hosts(&dir)?.into_iter().find(|h| h.alias == alias).ok_or_else(|| format!("{alias} is not in the VPS folder"))?;
    let key = host_public_key(&entry)?;
    let remote = format!(
        "{}; echo; echo 'AgentIsland: public key installed, this window can be closed.'; sleep 6",
        vps::sshconfig::install_command(&key)
    );
    let mut cmd = std::process::Command::new(vps::shell::ssh_exe());
    // A password is what this is for: the key is not there yet
    cmd.arg("-F").arg(vps::config_file(&dir)).arg("-o").arg("PreferredAuthentications=keyboard-interactive,password").arg("-t").arg("--").arg(&alias).arg(remote);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0000_0010); // CREATE_NEW_CONSOLE
    }
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}


#[cfg(test)]
mod key_tests {
    use super::host_public_key;
    use crate::dc::vps::sshconfig::HostEntry;

    fn entry(identity: Option<String>) -> HostEntry {
        HostEntry { alias: "hk".into(), hostname: None, user: None, port: None, identity_file: identity, proxied: false, tunnel_only: false }
    }

    #[test]
    fn reads_the_public_half_of_the_identity() {
        let d = std::env::temp_dir().join(format!("agentisland-key-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let key = d.join("hk_ed25519");
        std::fs::write(d.join("hk_ed25519.pub"), "ssh-ed25519 AAAAC3Nz agentisland-hk\n").unwrap();
        assert_eq!(host_public_key(&entry(Some(key.to_string_lossy().into_owned()))).unwrap(), "ssh-ed25519 AAAAC3Nz agentisland-hk");
        std::fs::write(d.join("bad.pub"), "-----BEGIN OPENSSH PRIVATE KEY-----\n").unwrap();
        assert!(host_public_key(&entry(Some(d.join("bad").to_string_lossy().into_owned()))).is_err(), "never a private key");
        assert!(host_public_key(&entry(None)).is_err());
        assert!(host_public_key(&entry(Some(d.join("missing").to_string_lossy().into_owned()))).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
