//! [agentisland] The t3 window: t3code's own web app, served by `t3 serve` on a VPS and reached
//! through an ssh port forward, with our VPS picker floating on its right.
//!
//! One window, two webviews. The t3 page is a remote origin with no capability, so it can call
//! none of our commands (Tauri rejects remote IPC without an explicit `remote` capability) —
//! which matters, as that origin also serves the HTML pages agents write. The picker is our own
//! local page and gets the few commands below.

use crate::dc::vps::{self, shell, t3};
use crate::AppState;
use serde::Serialize;
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager};

pub const WINDOW: &str = "agentisland-t3";
const MAIN: &str = "t3-main";
const PANEL: &str = "t3-panel";
/// The picker, open and folded (logical px); it sits below t3's own header buttons.
const PANEL_OPEN: (f64, f64) = (264.0, 430.0);
const PANEL_FOLDED: (f64, f64) = (46.0, 46.0);
const PANEL_TOP: f64 = 52.0;
const PANEL_MARGIN: f64 = 12.0;

fn folder(app: &AppHandle) -> PathBuf {
    let st = app.state::<AppState>();
    let cfg = st.cfg.lock().unwrap();
    vps::vps_dir(cfg.vps_dir.as_deref())
}

struct Tunnel {
    port: u16,
    child: Child,
}

fn tunnels() -> &'static Mutex<HashMap<String, Tunnel>> {
    static T: OnceLock<Mutex<HashMap<String, Tunnel>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(HashMap::new()))
}

fn current() -> &'static Mutex<Option<String>> {
    static C: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}

/// A VPS picked before the picker page was listening (the window was still opening).
fn pending() -> &'static Mutex<Option<String>> {
    static P: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(None))
}

fn folded() -> &'static Mutex<bool> {
    static F: OnceLock<Mutex<bool>> = OnceLock::new();
    F.get_or_init(|| Mutex::new(false))
}

/// What the picker hears while a VPS is being connected.
#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub alias: String,
    /// "starting", "tunnel", "pairing", "ready" or "error"
    pub stage: String,
    pub message: String,
}

fn tell(app: &AppHandle, alias: &str, stage: &str, message: &str) {
    let _ = app.emit("dc://t3", Progress { alias: alias.into(), stage: stage.into(), message: message.into() });
}

// ---------------------------------------------------------------- the window

/// Opens (or brings forward) the t3 window, optionally connecting a VPS right away.
#[tauri::command]
pub fn dc_t3_open(app: AppHandle, alias: Option<String>) -> Result<(), String> {
    // Built off the main thread: `add_child` waits for the main thread to build each webview
    std::thread::spawn(move || {
        if let Err(e) = open_now(&app) {
            crate::applog(&format!("t3 window: {e}"));
            return;
        }
        if let Some(a) = alias {
            *pending().lock().unwrap() = Some(a.clone());
            let _ = app.emit("dc://t3-pick", a);
        }
    });
    Ok(())
}

fn open_now(app: &AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_window(WINDOW) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    let (w, h) = (1280.0, 800.0);
    let window = tauri::window::WindowBuilder::new(app, WINDOW)
        .title(format!("{} · 多 Agent（t3code）", agentisland_brand::APP_NAME))
        .inner_size(w, h)
        .min_inner_size(760.0, 520.0)
        .center()
        .focused(true)
        .build()
        .map_err(|e| e.to_string())?;
    let size = window.inner_size().map_err(|e| e.to_string())?.to_logical::<f64>(window.scale_factor().unwrap_or(1.0));
    let app_ = app.clone();
    window
        .add_child(
            tauri::webview::WebviewBuilder::new(MAIN, tauri::WebviewUrl::App("agentisland/t3home.html".into()))
                .auto_resize()
                .on_new_window(move |url, _| {
                    open_from_t3(&app_, url);
                    tauri::webview::NewWindowResponse::Deny
                }),
            LogicalPosition::new(0.0, 0.0),
            size,
        )
        .map_err(|e| e.to_string())?;
    let (pos, psize) = panel_rect(size.width, size.height, false);
    window
        .add_child(
            // Transparent: the open panel's rounded corners and the folded ghost button sit on
            // t3's own page, not on a square of the webview's default background
            tauri::webview::WebviewBuilder::new(PANEL, tauri::WebviewUrl::App("agentisland/t3panel.html".into())).transparent(true),
            pos,
            psize,
        )
        .map_err(|e| e.to_string())?;
    *folded().lock().unwrap() = false;
    let app2 = app.clone();
    window.on_window_event(move |e| match e {
        tauri::WindowEvent::Resized(_) => place_panel(&app2),
        tauri::WindowEvent::Destroyed => {
            close_tunnels();
            *current().lock().unwrap() = None;
        }
        _ => {}
    });
    Ok(())
}

/// The picker's place: top right, below t3's header; folded to a button when asked.
fn panel_rect(win_w: f64, win_h: f64, folded: bool) -> (LogicalPosition<f64>, LogicalSize<f64>) {
    let (w, h) = if folded { PANEL_FOLDED } else { PANEL_OPEN };
    let h = h.min((win_h - PANEL_TOP - PANEL_MARGIN).max(PANEL_FOLDED.1));
    let x = (win_w - w - PANEL_MARGIN).max(0.0);
    (LogicalPosition::new(x, PANEL_TOP), LogicalSize::new(w, h))
}

fn place_panel(app: &AppHandle) {
    let (Some(window), Some(panel)) = (app.get_window(WINDOW), app.get_webview(PANEL)) else { return };
    let Ok(size) = window.inner_size() else { return };
    let size = size.to_logical::<f64>(window.scale_factor().unwrap_or(1.0));
    let (pos, psize) = panel_rect(size.width, size.height, *folded().lock().unwrap());
    let _ = panel.set_position(pos);
    let _ = panel.set_size(psize);
}

/// Folds the picker to a button (or opens it again).
#[tauri::command]
pub fn dc_t3_fold(app: AppHandle, folded_now: bool) {
    *folded().lock().unwrap() = folded_now;
    place_panel(&app);
}

// ---------------------------------------------------------------- connecting a VPS

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// The VPS on screen.
    pub current: Option<String>,
    /// VPSes with a live forward.
    pub linked: Vec<String>,
    /// VPSes this machine has paired with.
    pub paired: Vec<String>,
    /// A VPS someone asked to open (from the console), once.
    pub pick: Option<String>,
    /// The VPS shown last time.
    pub last: Option<String>,
}

#[tauri::command]
pub fn dc_t3_status() -> Status {
    let mut map = tunnels().lock().unwrap();
    map.retain(|_, t| matches!(t.child.try_wait(), Ok(None)));
    let links = t3::load(&t3::links_file());
    Status {
        current: current().lock().unwrap().clone(),
        linked: map.keys().cloned().collect(),
        paired: links.hosts.iter().filter(|(_, h)| h.paired).map(|(a, _)| a.clone()).collect(),
        pick: pending().lock().unwrap().take(),
        last: links.last.clone(),
    }
}

/// Shows `alias`'s t3 in the window: starts `t3 serve` there if needed, forwards its port, pairs
/// the first time (or when `repair` is asked for), then loads it.
#[tauri::command]
pub async fn dc_t3_connect(app: AppHandle, alias: String, repair: bool) -> Result<(), String> {
    let a = app.clone();
    let al = alias.clone();
    let r = tauri::async_runtime::spawn_blocking(move || connect(&a, &al, repair)).await.map_err(|e| e.to_string())?;
    if let Err(e) = &r {
        tell(&app, &alias, "error", e);
    }
    r
}

fn connect(app: &AppHandle, alias: &str, repair: bool) -> Result<(), String> {
    let dir = folder(app);
    vps::command_host(&dir, alias)?;
    let config = vps::config_file(&dir);
    let links_path = t3::links_file();
    let mut links = t3::load(&links_path);
    let ours: Vec<u16> = tunnels().lock().unwrap().values().map(|t| t.port).collect();
    let port = t3::port_for(&links, alias, |p| !ours.contains(&p) && t3::local_port_free(p)).ok_or("no free port for t3")?;

    tell(app, alias, "starting", "");
    let o = with_retry(|| shell::run(&shell::ssh_exe(), &shell::ssh_args(&config, alias, "sh -s"), Some(t3::start_script(port).as_bytes()), Duration::from_secs(90)))?;
    if o.stdout.is_empty() && !o.ok() {
        return Err(o.error_line());
    }
    // A server that already ran there keeps its own port, and the window must use that one
    let port = t3::parse_start(&String::from_utf8_lossy(&o.stdout))?;

    tell(app, alias, "tunnel", "");
    forward(&config, alias, port)?;
    // GitHub through this machine, when this VPS has it on: beside the tunnel, never holding up
    // the window (its outcome shows on the console's card)
    if lends_github(app, alias) {
        let (c, a) = (config.clone(), alias.to_string());
        std::thread::spawn(move || {
            if let Err(e) = crate::dc::github_proxy::up(&c, &a) {
                crate::applog(&format!("github proxy for t3: {e}"));
            }
        });
    }

    // Signed in on this origin before, and still the same origin
    let paired = links.hosts.get(alias).map(|h| h.paired && h.port == port).unwrap_or(false);
    if !paired || repair {
        // Another VPS on the same port shares the origin: its sign-in is about to be replaced
        for (other, h) in links.hosts.iter_mut() {
            if other != alias && h.port == port {
                h.paired = false;
            }
        }
    }
    let url = if paired && !repair {
        t3::app_url(port)
    } else {
        tell(app, alias, "pairing", "");
        let o = with_retry(|| shell::run(&shell::ssh_exe(), &shell::ssh_args(&config, alias, "sh -s"), Some(t3::pair_script().as_bytes()), Duration::from_secs(40)))?;
        t3::parse_pairing(&String::from_utf8_lossy(&o.stdout), port)?
    };
    links.hosts.insert(alias.to_string(), t3::HostLink { port, paired: true });
    links.last = Some(alias.to_string());
    t3::save(&links_path, &links)?;

    let main = app.get_webview(MAIN).ok_or("the t3 window is closed")?;
    main.navigate(url.parse().map_err(|e| format!("{e}"))?).map_err(|e| e.to_string())?;
    *current().lock().unwrap() = Some(alias.to_string());
    tell(app, alias, "ready", "");
    // Picked here: the console follows
    crate::dc::vps_commands::set_active(app, alias, "t3");
    Ok(())
}

/// The VPS picked elsewhere (the console): an open t3 window switches to it. Nothing when the
/// window is closed, or already shows that VPS — opening it is the user's call, not a click's.
pub fn follow(app: &AppHandle, alias: &str) {
    if app.get_window(WINDOW).is_none() || current().lock().unwrap().as_deref() == Some(alias) {
        return;
    }
    *pending().lock().unwrap() = Some(alias.to_string());
    let _ = app.emit("dc://t3-pick", alias);
}

fn lends_github(app: &AppHandle, alias: &str) -> bool {
    app.state::<AppState>().cfg.lock().unwrap().vps_github_proxy.iter().any(|a| a == alias)
}

/// Whether this VPS's t3 forward runs now (the GitHub switch starts its own forward only then).
pub fn tunnel_up(alias: &str) -> bool {
    tunnels().lock().unwrap().get_mut(alias).map(|t| matches!(t.child.try_wait(), Ok(None))).unwrap_or(false)
}

/// Makes sure 127.0.0.1:`port` here reaches the VPS's t3: reuses a live forward, else starts one.
fn forward(config: &std::path::Path, alias: &str, port: u16) -> Result<(), String> {
    {
        let mut map = tunnels().lock().unwrap();
        if let Some(t) = map.get_mut(alias) {
            if t.port == port && matches!(t.child.try_wait(), Ok(None)) && t3::local_port_open(port) {
                return Ok(());
            }
            let _ = t.child.kill();
            let _ = t.child.wait();
            map.remove(alias);
        }
        // Two VPSes whose servers share a port: the one on screen gets it (one shows at a time)
        let clash: Vec<String> = map.iter().filter(|(_, t)| t.port == port).map(|(a, _)| a.clone()).collect();
        for a in clash {
            if let Some(mut t) = map.remove(&a) {
                let _ = t.child.kill();
                let _ = t.child.wait();
            }
        }
    }
    if !t3::local_port_free(port) {
        return Err(format!("port {port} is in use on this machine"));
    }
    let child = spawn_forward(config, alias, port)?;
    tunnels().lock().unwrap().insert(alias.to_string(), Tunnel { port, child });
    Ok(())
}

/// Starts `ssh -N -L 127.0.0.1:port:127.0.0.1:port` to the VPS and waits until it listens here.
fn spawn_forward(config: &std::path::Path, alias: &str, port: u16) -> Result<Child, String> {
    let mut cmd = Command::new(shell::ssh_exe());
    cmd.args(t3::tunnel_args(config, alias, port)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("cannot start ssh: {e}"))?;
    bind_to_app(&child);
    let start = Instant::now();
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = e.read_to_string(&mut err);
            }
            return Err(err.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("the port forward ended").to_string());
        }
        if t3::local_port_open(port) {
            break;
        }
        if start.elapsed() > Duration::from_secs(20) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("timed out after 20s".into());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    // ssh says little once forwarding; drain it so a chatty one never blocks
    if let Some(mut e) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = e.read_to_end(&mut sink);
        });
    }
    Ok(child)
}

/// How long the forward for a sign-in's last redirect stays up: time enough to sign in.
const CALLBACK_TTL: Duration = Duration::from_secs(600);

/// The forward for the sign-in in progress (one at a time).
fn callback() -> &'static Mutex<Option<Child>> {
    static C: OnceLock<Mutex<Option<Child>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}

fn stop_callback() {
    if let Some(mut c) = callback().lock().ok().and_then(|mut c| c.take()) {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// The loopback port a sign-in page sends the browser back to (`redirect_uri=http://127.0.0.1:<port>/…`):
/// t3 on the VPS listens there for the end of an OAuth sign-in (Antigravity, Codex). Ports below
/// 1024 are never one of those.
fn loopback_redirect_port(url: &tauri::Url) -> Option<u16> {
    let (_, r) = url.query_pairs().find(|(k, _)| k == "redirect_uri")?;
    let r = tauri::Url::parse(&r).ok()?;
    let loopback = r.scheme() == "http" && matches!(r.host_str(), Some("127.0.0.1" | "localhost"));
    r.port().filter(|p| loopback && *p >= 1024)
}

/// Forwards `port` here to the same port on the VPS on screen, for CALLBACK_TTL, so the browser's
/// last redirect of a sign-in reaches t3 there.
fn forward_callback(app: &AppHandle, port: u16) -> Result<(), String> {
    let alias = current().lock().unwrap().clone().ok_or("no VPS on screen")?;
    stop_callback();
    if !t3::local_port_free(port) {
        return Err(format!("port {port} is in use on this machine"));
    }
    let child = spawn_forward(&vps::config_file(&folder(app)), &alias, port)?;
    let id = child.id();
    *callback().lock().unwrap() = Some(child);
    std::thread::spawn(move || {
        std::thread::sleep(CALLBACK_TTL);
        // Only this sign-in's forward: a later one replaced it and keeps its own time
        if callback().lock().unwrap().as_ref().map(Child::id) == Some(id) {
            stop_callback();
        }
    });
    Ok(())
}

/// A page the t3 app opens (`window.open`: a provider's sign-in link, a link in a chat) goes to
/// the system browser. Without a handler the webview drops it, and Google refuses sign-in inside
/// an embedded webview anyway. A sign-in that ends on a loopback port of the VPS gets that port
/// forwarded first, so it completes on its own; if that fails, t3's own "paste the final
/// localhost URL" box still works.
fn open_from_t3(app: &AppHandle, url: tauri::Url) {
    if !matches!(url.scheme(), "http" | "https") {
        return; // window.open("") reserving a tab, or a scheme the browser should not get from a remote page
    }
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(port) = loopback_redirect_port(&url) {
            if let Err(e) = forward_callback(&app, port) {
                crate::applog(&format!("t3 sign-in: forwarding port {port}: {e}"));
            }
        }
        open_in_browser(url.as_str());
    });
}

fn open_in_browser(url: &str) {
    // Not `cmd /C start`: cmd splits an OAuth link at its `&`s
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("rundll32.exe");
        c.args(["url.dll,FileProtocolHandler", url]).creation_flags(0x0800_0000);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    if let Err(e) = cmd.spawn() {
        crate::applog(&format!("t3: cannot open the browser: {e}"));
    }
}

// ---------------------------------------------------------------- installing t3 on a VPS

fn installing() -> &'static Mutex<std::collections::HashSet<String>> {
    static I: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    I.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

/// Installs t3 on `alias` from this machine (see `t3`'s notes): checks the VPS, downloads the
/// newest stable release here (kept for the next VPS), copies it over and sets it up there.
#[tauri::command]
pub async fn dc_t3_install(app: AppHandle, alias: String) -> Result<(), String> {
    let a = app.clone();
    let al = alias.clone();
    let r = tauri::async_runtime::spawn_blocking(move || install(&a, &al)).await.map_err(|e| e.to_string())?;
    if let Err(e) = &r {
        tell(&app, &alias, "error", e);
    }
    r
}

fn install(app: &AppHandle, alias: &str) -> Result<(), String> {
    struct Busy(String);
    impl Drop for Busy {
        fn drop(&mut self) {
            installing().lock().unwrap().remove(&self.0);
        }
    }
    if !installing().lock().unwrap().insert(alias.to_string()) {
        return Err("already installing".into());
    }
    let _busy = Busy(alias.to_string());
    let dir = folder(app);
    vps::command_host(&dir, alias)?;
    install_on(&vps::config_file(&dir), alias, &|stage: &str, msg: &str| tell(app, alias, stage, msg))
}

/// The install itself, telling `say(stage, message)` how far it is: the picker, or a live test.
fn install_on(config: &std::path::Path, alias: &str, say: &dyn Fn(&str, &str)) -> Result<(), String> {
    let remote = |cmd: &str, stdin: Option<&str>, secs: u64| with_retry(|| shell::run(&shell::ssh_exe(), &shell::ssh_args(config, alias, cmd), stdin.map(str::as_bytes), Duration::from_secs(secs)));

    say("install-check", "");
    let o = remote("sh -s", Some(t3::PREFLIGHT), 30)?;
    if o.stdout.is_empty() && !o.ok() {
        return Err(o.error_line());
    }
    let platform = t3::parse_preflight(&String::from_utf8_lossy(&o.stdout))?;

    say("install-download", "");
    let http = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(60)).build();
    let latest = http.get(&format!("{}/latest", t3::RELEASES)).set("Accept", "application/json").call().map_err(|e| format!("GitHub: {e}"))?;
    let version = t3::parse_latest(&latest.into_string().map_err(|e| e.to_string())?)?;
    let archive = t3::archive_name(&version, &platform);
    let cache = dirs::cache_dir().ok_or("no cache folder")?.join("AgentIsland").join("t3").join(&version);
    std::fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let base = format!("{}/download/v{version}", t3::RELEASES);
    let sums = http.get(&format!("{base}/SHA256SUMS")).call().map_err(|e| format!("GitHub: {e}"))?.into_string().map_err(|e| e.to_string())?;
    let want = t3::expected_sum(&sums, &archive).ok_or_else(|| format!("t3 {version} has no build for {platform}"))?;
    std::fs::write(cache.join("SHA256SUMS"), &sums).map_err(|e| e.to_string())?;
    let file = cache.join(&archive);
    if sha256_of(&file).as_deref() != Some(want.as_str()) {
        download(say, &http, &format!("{base}/{archive}"), &file, &want)?;
    }
    let script = http.get(t3::INSTALL_SH).call().map_err(|e| format!("t3.codes: {e}"))?.into_string().map_err(|e| e.to_string())?;
    if !script.starts_with("#!/bin/sh") {
        return Err("unexpected install script from t3.codes".into());
    }
    let setup = t3::place_script(&version, &archive, &sums, &script)?;

    // The archive goes through ssh's stdin, so the picker can show how far it is
    say("install-upload", "");
    let mut tries = 0;
    loop {
        match upload(say, alias, config, &file, &archive) {
            Err(e) if t3::retryable(&e) && tries < 2 => {
                tries += 1;
                std::thread::sleep(Duration::from_secs(3 * tries));
            }
            r => break r?,
        }
    }

    say("install-setup", "");
    let o = remote("sh -s", Some(&setup), 300)?;
    if o.stdout.is_empty() && !o.ok() {
        return Err(format!("t3 setup: {}", o.error_line()));
    }
    t3::parse_place(&String::from_utf8_lossy(&o.stdout), &version)?;
    say("installed", &version);
    Ok(())
}

/// Sends `file` to the VPS's upload folder through `ssh … cat > …`, telling the picker the
/// percentage as the bytes go out (scp says nothing without a terminal).
fn upload(say: &dyn Fn(&str, &str), alias: &str, config: &std::path::Path, file: &std::path::Path, archive: &str) -> Result<(), String> {
    use std::io::Write;
    let total = std::fs::metadata(file).map_err(|e| e.to_string())?.len().max(1);
    let mut cmd = Command::new(shell::ssh_exe());
    cmd.args(shell::ssh_args(config, alias, &t3::upload_cmd(archive))).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("cannot start ssh: {e}"))?;
    bind_to_app(&child);
    let mut err_pipe = child.stderr.take();
    let stderr = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = err_pipe.as_mut() {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    let mut input = child.stdin.take().ok_or("ssh has no input")?;
    let mut src = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 1 << 18];
    let (mut sent, mut shown) = (0u64, Instant::now());
    let mut broke = false;
    loop {
        let n = src.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        // A write fails when ssh has gone (refused, dropped): its stderr says why
        if input.write_all(&buf[..n]).is_err() {
            broke = true;
            break;
        }
        sent += n as u64;
        if shown.elapsed() > Duration::from_millis(700) {
            shown = Instant::now();
            say("install-upload", &format!("{}%", sent * 100 / total));
        }
    }
    drop(input); // EOF: the remote cat finishes and ssh exits
    let status = child.wait().map_err(|e| e.to_string())?;
    let err = stderr.join().unwrap_or_default();
    if broke || !status.success() {
        return Err(err.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("the upload ended early").to_string());
    }
    Ok(())
}

/// Runs an ssh/scp call again (after 3 s, then 6 s) when the VPS closed the door before it ran.
fn with_retry(mut f: impl FnMut() -> Result<shell::Output, String>) -> Result<shell::Output, String> {
    let mut last = Err("no attempt".to_string());
    for pause in [0u64, 3, 6] {
        if pause > 0 {
            std::thread::sleep(Duration::from_secs(pause));
        }
        last = f();
        let again = match &last {
            Ok(o) => !o.ok() && t3::retryable(&o.stderr),
            Err(e) => t3::retryable(e),
        };
        if !again {
            break;
        }
    }
    last
}

/// SHA-256 of a file as lowercase hex, or None when it cannot be read.
fn sha256_of(path: &std::path::Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
    }
    Some(hex(ctx.finish().as_ref()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads `url` to `dest` (through a .part file), telling the picker the percentage, and keeps
/// it only when its SHA-256 is `want`.
fn download(say: &dyn Fn(&str, &str), http: &ureq::Agent, url: &str, dest: &std::path::Path, want: &str) -> Result<(), String> {
    use std::io::Write;
    let resp = http.get(url).call().map_err(|e| format!("GitHub: {e}"))?;
    let total: u64 = resp.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let part = dest.with_extension("part");
    let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut reader = resp.into_reader();
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0u8; 1 << 16];
    let (mut got, mut shown) = (0u64, Instant::now());
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("download: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        ctx.update(&buf[..n]);
        got += n as u64;
        if shown.elapsed() > Duration::from_millis(700) {
            shown = Instant::now();
            let msg = match (got * 100).checked_div(total) {
                Some(pct) => format!("{pct}%"),
                None => format!("{} MB", got >> 20), // no Content-Length
            };
            say("install-download", &msg);
        }
    }
    drop(out);
    if hex(ctx.finish().as_ref()) != want {
        let _ = std::fs::remove_file(&part);
        return Err("the download does not match the release checksum".into());
    }
    std::fs::rename(&part, dest).map_err(|e| e.to_string())
}

/// Ties a forward to this process: it goes into a job that kills what it holds when its last
/// handle closes, which Windows does when the app ends — also by a crash or from Task Manager,
/// when `close_tunnels` never runs (seen: a killed app left its ssh forward behind).
#[cfg(windows)]
pub(crate) fn bind_to_app(child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    // Never closed on purpose: the handle lives as long as the app
    static JOB: OnceLock<Option<isize>> = OnceLock::new();
    let job = JOB.get_or_init(|| unsafe {
        let h = CreateJobObjectW(None, windows::core::PCWSTR::null()).ok()?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(h, JobObjectExtendedLimitInformation, &limits as *const _ as *const _, std::mem::size_of_val(&limits) as u32).ok()?;
        Some(h.0 as isize)
    });
    if let Some(h) = job {
        unsafe {
            if let Err(e) = AssignProcessToJobObject(HANDLE(*h as *mut _), HANDLE(child.as_raw_handle() as *mut _)) {
                crate::applog(&format!("t3 forward job: {e}"));
            }
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn bind_to_app(_child: &Child) {}

/// Ends every forward (the window closed, or the app quits), GitHub's too. `t3 serve` keeps
/// running on the VPS, with its threads, until it is stopped there.
pub fn close_tunnels() {
    stop_callback();
    crate::dc::github_proxy::close_all();
    let Some(map) = tunnels().lock().ok().map(|mut m| std::mem::take(&mut *m)) else { return };
    for (_, mut t) in map {
        let _ = t.child.kill();
        let _ = t.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real VPS: t3 installed from here as the picker's button does it (download here, copy over,
    /// check and unpack there). Installs, or reinstalls the latest over itself.
    #[test]
    #[ignore = "installs t3 on a real VPS; set AGENTISLAND_LIVE_VPS"]
    fn live_install_from_here() {
        let alias = std::env::var("AGENTISLAND_LIVE_VPS").expect("set AGENTISLAND_LIVE_VPS=<alias>");
        let config = vps::config_file(&vps::vps_dir(None));
        let started = Instant::now();
        let last = Mutex::new(String::new());
        let r = install_on(&config, &alias, &|stage: &str, msg: &str| {
            let line = format!("{stage} {msg}");
            let mut l = last.lock().unwrap();
            // Percentages every 0.7 s: only the stages and every tenth step
            if !line.starts_with(l.split(' ').next().unwrap_or("")) || msg.ends_with("0%") {
                println!("{:>6.1}s {line}", started.elapsed().as_secs_f32());
            }
            *l = line;
        });
        println!("took {:?}", started.elapsed());
        assert_eq!(r, Ok(()));
    }

    #[test]
    fn the_picker_stays_inside_the_window() {
        let (p, s) = panel_rect(1280.0, 800.0, false);
        assert_eq!((p.x, p.y, s.width, s.height), (1280.0 - 264.0 - 12.0, 52.0, 264.0, 430.0));
        let (p, s) = panel_rect(1280.0, 300.0, false);
        assert_eq!(s.height, 300.0 - 52.0 - 12.0, "a short window shortens it");
        assert!(p.y + s.height <= 300.0);
        let (p, s) = panel_rect(800.0, 600.0, true);
        assert_eq!((p.x, s.width, s.height), (800.0 - 46.0 - 12.0, 46.0, 46.0));
    }

    fn port_of(url: &str) -> Option<u16> {
        loopback_redirect_port(&tauri::Url::parse(url).unwrap())
    }

    #[test]
    fn a_sign_in_that_ends_on_the_vps_loopback_gets_its_port() {
        // Antigravity (Google) and Codex: the redirect comes back to t3 on 127.0.0.1:<random>
        let google = "https://accounts.google.com/o/oauth2/v2/auth?client_id=x&response_type=code\
                      &redirect_uri=http%3A%2F%2F127.0.0.1%3A43117%2Fauth%2Fcallback&state=s";
        assert_eq!(port_of(google), Some(43117));
        assert_eq!(port_of("https://auth.example.com/authorize?redirect_uri=http://localhost:1455/auth/callback"), Some(1455));
    }

    #[test]
    fn other_links_forward_nothing() {
        assert_eq!(port_of("https://example.com/docs"), None, "no redirect");
        assert_eq!(port_of("https://auth.example.com/a?redirect_uri=https%3A%2F%2Fexample.com%2Fcb"), None, "a web redirect");
        assert_eq!(port_of("https://auth.example.com/a?redirect_uri=http%3A%2F%2F192.0.2.7%3A8080%2Fcb"), None, "not loopback");
        assert_eq!(port_of("https://auth.example.com/a?redirect_uri=http%3A%2F%2F127.0.0.1%3A443%2Fcb"), None, "a system port");
        assert_eq!(port_of("https://auth.example.com/a?redirect_uri=http%3A%2F%2F127.0.0.1%2Fcb"), None, "no port");
        assert_eq!(port_of("https://auth.example.com/a?redirect_uri=not%20a%20url"), None);
    }
}
