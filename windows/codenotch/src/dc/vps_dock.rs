//! The VPS dock: a small always-on-top window on the right edge of the screen showing the starred
//! VPSes, or every VPS while none is starred (docs/agentisland/vps-agents.md 4.8). It is there from
//! the start: no star or setting is needed to see it. Folded it is a column of dots; under the cursor, or
//! pinned, it opens to one card per VPS. The page measures what it shows and asks for exactly that
//! size (`dc_vpsdock_fit`), so the whole window is "hot": no click-through, and the cursor is
//! watched from here because WebView2's mouseleave is unreliable in a window that does not take
//! focus (see main.rs, start_pointer_watchdog).

use crate::AppState;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize};

pub const DOCK: &str = "agentisland-vpsdock";
const POLL_MS: u64 = 80;
/// Logical size before the page has measured itself (one dot).
const FIRST_SIZE: (f64, f64) = (30.0, 44.0);

/// A rectangle in physical pixels: x, y, width, height.
pub type Rect = (i32, i32, u32, u32);

/// Where the dock goes for a logical `size`: flush with the right edge of the work area (the
/// screen minus the taskbar), centred vertically, never taller than the work area.
pub fn dock_rect(work: Rect, scale: f64, size: (f64, f64)) -> Rect {
    let (wx, wy, ww, wh) = work;
    let w = ((size.0.max(1.0) * scale).round() as u32).min(ww);
    let h = ((size.1.max(1.0) * scale).round() as u32).min(wh);
    let x = wx + (ww - w) as i32;
    let y = wy + ((wh - h) / 2) as i32;
    (x, y, w, h)
}

fn work_area(app: &AppHandle) -> Option<(Rect, f64)> {
    let m = app.primary_monitor().ok().flatten()?;
    let a = m.work_area();
    Some(((a.position.x, a.position.y, a.size.width, a.size.height), m.scale_factor()))
}

/// Hidden by the dock's own × until the app starts again; only Settings turns it off for good.
static HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn wanted(app: &AppHandle) -> bool {
    app.state::<AppState>().cfg.lock().unwrap().vps_dock && !HIDDEN.load(std::sync::atomic::Ordering::Relaxed)
}

/// Opens or closes the dock to match the setting (and the × of this run). Called at start-up and
/// whenever the setting changes.
pub fn sync(app: &AppHandle) {
    let want = wanted(app);
    let open = app.get_webview_window(DOCK).is_some();
    if want == open {
        return;
    }
    let handle = app.clone();
    // Built on a later turn of the event loop, as the console is: a window built inside a
    // synchronous command or the setup hook can deadlock WebView2
    std::thread::spawn(move || {
        let app = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            if !want {
                if let Some(w) = app.get_webview_window(DOCK) {
                    let _ = w.close();
                }
                return;
            }
            if let Err(e) = open_now(&app) {
                crate::applog(&format!("vps dock: {e}"));
            }
        });
    });
}

fn open_now(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(DOCK).is_some() {
        return Ok(());
    }
    let (w, h) = FIRST_SIZE;
    let win = tauri::WebviewWindowBuilder::new(app, DOCK, tauri::WebviewUrl::App("agentisland/vpsdock.html".into()))
        .title(format!("{} · VPS", agentisland_brand::APP_NAME))
        .inner_size(w, h)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        // Shown once the page has measured itself, so it never flashes at the wrong size
        .visible(false)
        .build()
        .map_err(|e| e.to_string())?;
    if let Some((work, scale)) = work_area(app) {
        let (x, y, pw, ph) = dock_rect(work, scale, FIRST_SIZE);
        let _ = win.set_position(PhysicalPosition::new(x, y));
        let _ = win.set_size(PhysicalSize::new(pw, ph));
    }
    watch_pointer(app.clone());
    Ok(())
}

/// The page's measured size (logical px): the window takes it, keeps to the right edge, and shows.
#[tauri::command]
pub fn dc_vpsdock_fit(app: AppHandle, width: f64, height: f64) -> Result<(), String> {
    let win = app.get_webview_window(DOCK).ok_or("the VPS dock is closed")?;
    let (work, scale) = work_area(&app).ok_or("no screen")?;
    let (x, y, w, h) = dock_rect(work, scale, (width, height));
    // Size before position when growing leftwards would briefly overhang the edge; the other way
    // round it would briefly cover the screen's middle. Position first reads better.
    win.set_position(PhysicalPosition::new(x, y)).map_err(|e| e.to_string())?;
    win.set_size(PhysicalSize::new(w, h)).map_err(|e| e.to_string())?;
    if !win.is_visible().unwrap_or(true) {
        let _ = win.show();
    }
    Ok(())
}

/// The dock's own × : out of the way until the app starts again (Settings turns it off for good).
#[tauri::command]
pub fn dc_vpsdock_hide(app: AppHandle) {
    HIDDEN.store(true, std::sync::atomic::Ordering::Relaxed);
    sync(&app);
}

/// Settings → VPS & AI: the dock on or off.
#[tauri::command]
pub fn dc_vpsdock_set(app: AppHandle, on: bool) -> Result<(), String> {
    set_enabled(&app, on)
}

#[tauri::command]
pub fn dc_vpsdock_get(app: AppHandle) -> bool {
    app.state::<AppState>().cfg.lock().unwrap().vps_dock
}

fn set_enabled(app: &AppHandle, on: bool) -> Result<(), String> {
    // Switching it on in Settings brings it back now, even after a × this run
    HIDDEN.store(false, std::sync::atomic::Ordering::Relaxed);
    {
        let st = app.state::<AppState>();
        let mut cfg = st.cfg.lock().unwrap();
        cfg.vps_dock = on;
        crate::config::save_checked(&cfg)?;
    }
    sync(app);
    Ok(())
}

/// Tells the page when the cursor comes onto or leaves the dock (`dc://vpsdock-pointer`), and
/// ends with the window.
fn watch_pointer(app: AppHandle) {
    std::thread::spawn(move || {
        let mut last: Option<bool> = None;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(POLL_MS));
            let Some(w) = app.get_webview_window(DOCK) else { return };
            if !w.is_visible().unwrap_or(false) {
                continue;
            }
            let (Ok(pos), Ok(size), Ok(cur)) = (w.outer_position(), w.outer_size(), app.cursor_position()) else { continue };
            let inside = cur.x >= pos.x as f64 && cur.y >= pos.y as f64 && cur.x < pos.x as f64 + size.width as f64 && cur.y < pos.y as f64 + size.height as f64;
            if last != Some(inside) {
                last = Some(inside);
                let _ = app.emit_to(DOCK, "dc://vpsdock-pointer", inside);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dock_keeps_to_the_right_edge_and_the_middle() {
        // 1920×1040 work area (taskbar below), 150 %
        let work = (0, 0, 1920, 1040);
        assert_eq!(dock_rect(work, 1.5, (30.0, 100.0)), (1875, 445, 45, 150));
        // Opening grows leftwards from the same edge
        assert_eq!(dock_rect(work, 1.5, (280.0, 100.0)), (1500, 445, 420, 150));
        // A second screen to the left of the primary one has a negative origin; the taskbar may sit on top
        assert_eq!(dock_rect((-2560, 40, 2560, 1400), 1.0, (280.0, 300.0)), (-280, 590, 280, 300));
    }

    #[test]
    fn the_dock_never_outgrows_the_screen() {
        assert_eq!(dock_rect((0, 0, 1280, 680), 1.0, (280.0, 5000.0)), (1000, 0, 280, 680));
        assert_eq!(dock_rect((0, 0, 1280, 680), 1.0, (0.0, 0.0)), (1279, 339, 1, 1), "a page that measured nothing still gets a pixel");
    }
}
