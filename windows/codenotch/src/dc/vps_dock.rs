//! The VPS dock: a small always-on-top window (on the right edge of the screen until the user drags
//! it elsewhere, which is remembered: `DockAnchor`) showing the starred
//! VPSes, or every VPS while none is starred (docs/agentisland/vps-agents.md 4.8). It is there from
//! the start: no star or setting is needed to see it. Folded it is a column of dots; under the cursor, or
//! pinned, it opens to one card per VPS. The page measures what it shows and asks for exactly that
//! size (`dc_vpsdock_fit`), so the whole window is "hot": no click-through, and the cursor is
//! watched from here because WebView2's mouseleave is unreliable in a window that does not take
//! focus (see main.rs, start_pointer_watchdog).

use crate::AppState;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

pub const DOCK: &str = "agentisland-vpsdock";
const POLL_MS: u64 = 80;
/// Logical size before the page has measured itself (one dot).
const FIRST_SIZE: (f64, f64) = (30.0, 44.0);
/// Released this close to a screen edge (logical px), the dock sticks to that edge.
const SNAP: f64 = 24.0;
/// How often a drag moves the window after the cursor.
const DRAG_MS: u64 = 12;
/// A drag whose end was never heard (no button state to read off Windows) stops by itself.
const DRAG_MAX: Duration = Duration::from_secs(120);

/// A rectangle in physical pixels: x, y, width, height.
pub type Rect = (i32, i32, u32, u32);

/// Where the user put the dock (physical px, virtual-screen coordinates): the edge it keeps as it
/// opens and folds — `right`: its right edge stays at `x` and it opens leftwards, else its left
/// edge stays there and it opens rightwards — and its vertical centre `cy`. None: the right edge
/// of the primary screen, centred.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockAnchor {
    pub right: bool,
    pub x: i32,
    pub cy: i32,
}

/// Where the dock goes for a logical `size` when it was never moved: flush with the right edge of
/// the work area (the screen minus the taskbar), centred vertically, never taller than the work area.
#[cfg(test)]
pub fn dock_rect(work: Rect, scale: f64, size: (f64, f64)) -> Rect {
    anchored_rect(work, physical(scale, size), None)
}

fn physical(scale: f64, size: (f64, f64)) -> (u32, u32) {
    ((size.0.max(1.0) * scale).round() as u32, (size.1.max(1.0) * scale).round() as u32)
}

/// Where a dock of physical `size` goes for `anchor`, kept inside the work area.
pub fn anchored_rect(work: Rect, size: (u32, u32), anchor: Option<DockAnchor>) -> Rect {
    let (wx, wy, ww, wh) = work;
    let w = size.0.clamp(1, ww.max(1));
    let h = size.1.clamp(1, wh.max(1));
    let (x, y) = match anchor {
        None => (wx + (ww - w) as i32, wy + ((wh - h) / 2) as i32),
        Some(a) => (if a.right { a.x - w as i32 } else { a.x }, a.cy - (h / 2) as i32),
    };
    (x.clamp(wx, wx + (ww - w) as i32), y.clamp(wy, wy + (wh - h) as i32), w, h)
}

/// The anchor of a dock let go at `rect` on a screen with work area `work`: it keeps to the side
/// of the screen it is on, so it opens towards the middle, and sticks to that edge within `snap` px.
pub fn anchor_at(work: Rect, rect: Rect, snap: i32) -> DockAnchor {
    let (wx, _, ww, _) = work;
    let (x, y, w, h) = rect;
    let (left, right) = (x, x + w as i32);
    let cy = y + (h / 2) as i32;
    if x + (w / 2) as i32 >= wx + (ww / 2) as i32 {
        let edge = wx + ww as i32;
        DockAnchor { right: true, x: if edge - right <= snap { edge } else { right.min(edge) }, cy }
    } else {
        DockAnchor { right: false, x: if left - wx <= snap { wx } else { left.max(wx) }, cy }
    }
}

fn primary_work_area(app: &AppHandle) -> Option<(Rect, f64)> {
    let m = app.primary_monitor().ok().flatten()?;
    let a = m.work_area();
    Some(((a.position.x, a.position.y, a.size.width, a.size.height), m.scale_factor()))
}

/// The work area of the screen holding the physical point, else the primary one (that screen was
/// unplugged since the dock was put there).
fn work_area_at(app: &AppHandle, point: Option<(i32, i32)>) -> Option<(Rect, f64)> {
    if let Some((px, py)) = point {
        for m in app.available_monitors().unwrap_or_default() {
            let (p, s) = (m.position(), m.size());
            if px >= p.x && py >= p.y && px < p.x + s.width as i32 && py < p.y + s.height as i32 {
                let a = m.work_area();
                return Some(((a.position.x, a.position.y, a.size.width, a.size.height), m.scale_factor()));
            }
        }
    }
    primary_work_area(app)
}

fn saved_anchor(app: &AppHandle) -> Option<DockAnchor> {
    app.state::<AppState>().cfg.lock().unwrap().vps_dock_anchor
}

fn save_anchor(app: &AppHandle, anchor: Option<DockAnchor>) -> Result<(), String> {
    let st = app.state::<AppState>();
    let mut cfg = st.cfg.lock().unwrap();
    cfg.vps_dock_anchor = anchor;
    crate::config::save_checked(&cfg)
}

/// Puts the dock where its anchor says, at physical `size`.
fn place(app: &AppHandle, win: &WebviewWindow, size: (u32, u32)) -> Result<(), String> {
    let anchor = saved_anchor(app);
    let point = anchor.map(|a| (if a.right { a.x - 1 } else { a.x }, a.cy));
    let (work, _) = work_area_at(app, point).ok_or("no screen")?;
    let (x, y, w, h) = anchored_rect(work, size, anchor);
    // Size before position when growing leftwards would briefly overhang the edge; the other way
    // round it would briefly cover the screen's middle. Position first reads better.
    win.set_position(PhysicalPosition::new(x, y)).map_err(|e| e.to_string())?;
    win.set_size(PhysicalSize::new(w, h)).map_err(|e| e.to_string())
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
    let _ = place(app, &win, physical(win.scale_factor().unwrap_or(1.0), FIRST_SIZE));
    watch_pointer(app.clone());
    Ok(())
}

/// What the page lays itself out by: the side it keeps to (it opens, and slides its cards out,
/// towards the other one) and whether that side is a screen edge (then it tucks into a strip).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DockPlace {
    pub side: &'static str,
    pub edge: bool,
}

/// The place for `anchor` on a screen with work area `work`. Never moved: the right edge.
pub fn place_of(work: Rect, anchor: Option<DockAnchor>) -> DockPlace {
    let (wx, _, ww, _) = work;
    match anchor {
        None => DockPlace { side: "right", edge: true },
        Some(a) if a.right => DockPlace { side: "right", edge: a.x >= wx + ww as i32 },
        Some(a) => DockPlace { side: "left", edge: a.x <= wx },
    }
}

/// The parts of the window the page actually draws (the dock, its strip, the card, the menu), in
/// physical px from the window's corner. The rest is the transparent room its shadows need: the
/// cursor there neither opens the dock nor stops at it (clicks go through to what is underneath).
/// Empty: the whole window counts, as before the page says otherwise.
static SOLID: std::sync::Mutex<Vec<Rect>> = std::sync::Mutex::new(Vec::new());

/// Whether the cursor `cur` (physical, screen) is on a solid part of a window at `pos` of `size`.
pub fn on_solid(solid: &[Rect], pos: (i32, i32), size: (u32, u32), cur: (f64, f64)) -> bool {
    let within = |(x, y, w, h): Rect| {
        let (l, t) = ((pos.0 + x) as f64, (pos.1 + y) as f64);
        cur.0 >= l && cur.1 >= t && cur.0 < l + w as f64 && cur.1 < t + h as f64
    };
    if solid.is_empty() {
        within((0, 0, size.0, size.1))
    } else {
        solid.iter().any(|&r| within(r))
    }
}

/// Logical page boxes `[x, y, width, height]` as physical window rects (outward, never a gap).
fn solid_rects(scale: f64, boxes: &[[f64; 4]]) -> Vec<Rect> {
    boxes
        .iter()
        .filter(|b| b[2] > 0.0 && b[3] > 0.0)
        .map(|b| {
            let (l, t) = ((b[0] * scale).floor(), (b[1] * scale).floor());
            let (r, bt) = (((b[0] + b[2]) * scale).ceil(), ((b[1] + b[3]) * scale).ceil());
            (l as i32, t as i32, (r - l) as u32, (bt - t) as u32)
        })
        .collect()
}

/// The page's measured size (logical px): the window takes it, keeps to its anchor, and shows.
/// `solid`: the boxes it draws in (see SOLID); left out, the whole window counts.
#[tauri::command]
pub fn dc_vpsdock_fit(app: AppHandle, width: f64, height: f64, solid: Option<Vec<[f64; 4]>>) -> Result<DockPlace, String> {
    let win = app.get_webview_window(DOCK).ok_or("the VPS dock is closed")?;
    let scale = win.scale_factor().unwrap_or(1.0);
    *SOLID.lock().unwrap() = solid_rects(scale, solid.as_deref().unwrap_or(&[]));
    let size = physical(scale, (width, height));
    let anchor = saved_anchor(&app);
    let point = anchor.map(|a| (if a.right { a.x - 1 } else { a.x }, a.cy));
    let (work, _) = work_area_at(&app, point).ok_or("no screen")?;
    if DRAGGING.load(Ordering::SeqCst) {
        // In the hand: it opens or folds where it is, and finds its anchor when let go
        win.set_size(PhysicalSize::new(size.0, size.1)).map_err(|e| e.to_string())?;
        return Ok(DockPlace { edge: false, ..place_of(work, anchor) });
    }
    place(&app, &win, size)?;
    if !win.is_visible().unwrap_or(true) {
        let _ = win.show();
    }
    Ok(place_of(work, anchor))
}

/// "Add a VPS" asked for (tray) before the page could hear it: taken once by the page as it starts.
static ADD_PENDING: AtomicBool = AtomicBool::new(false);

/// The tray's way back: the dock shown again (after its ×, or switched off in Settings), and with
/// `add` its add-a-VPS card open.
pub fn show(app: &AppHandle, add: bool) {
    if add {
        ADD_PENDING.store(true, Ordering::SeqCst);
    }
    let on = app.state::<AppState>().cfg.lock().unwrap().vps_dock;
    if on {
        HIDDEN.store(false, Ordering::SeqCst);
        sync(app);
    } else if let Err(e) = set_enabled(app, true) {
        crate::applog(&format!("vps dock: {e}"));
    }
    if let Some(w) = app.get_webview_window(DOCK) {
        if add {
            let _ = w.set_focus();
            let _ = app.emit_to(DOCK, "dc://vpsdock-add", ());
        }
    }
}

/// The page, starting: whether the tray asked for the add card before it was there.
#[tauri::command]
pub fn dc_vpsdock_take_add() -> bool {
    ADD_PENDING.swap(false, Ordering::SeqCst)
}

/// A card with fields opened: the dock is built not to take focus, and typing needs it.
#[tauri::command]
pub fn dc_vpsdock_focus(app: AppHandle) -> Result<(), String> {
    app.get_webview_window(DOCK).ok_or("the VPS dock is closed")?.set_focus().map_err(|e| e.to_string())
}

static DRAGGING: AtomicBool = AtomicBool::new(false);
static DRAG_END: AtomicBool = AtomicBool::new(false);

/// The page saw a press move (not a click): the window follows the cursor until the button is
/// let go, then keeps to the side of the screen it is on (an edge within SNAP), remembered.
#[tauri::command]
pub fn dc_vpsdock_drag(app: AppHandle) -> Result<(), String> {
    let win = app.get_webview_window(DOCK).ok_or("the VPS dock is closed")?;
    if DRAGGING.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    DRAG_END.store(false, Ordering::SeqCst);
    let (Ok(cur), Ok(pos)) = (app.cursor_position(), win.outer_position()) else {
        DRAGGING.store(false, Ordering::SeqCst);
        return Err("cannot read the cursor".into());
    };
    std::thread::spawn(move || {
        let started = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(DRAG_MS));
            if DRAG_END.load(Ordering::SeqCst) || !primary_button_down() || started.elapsed() > DRAG_MAX {
                break;
            }
            if let Ok(c) = app.cursor_position() {
                let _ = win.set_position(PhysicalPosition::new(pos.x + (c.x - cur.x).round() as i32, pos.y + (c.y - cur.y).round() as i32));
            }
        }
        if let Err(e) = settle(&app, &win) {
            crate::applog(&format!("vps dock: {e}"));
        }
        DRAGGING.store(false, Ordering::SeqCst);
    });
    Ok(())
}

/// The page heard the button go up (the only end a drag has off Windows).
#[tauri::command]
pub fn dc_vpsdock_drag_end() {
    DRAG_END.store(true, Ordering::SeqCst);
}

/// Back to where it starts: the right edge of the primary screen, centred.
#[tauri::command]
pub fn dc_vpsdock_reset_place(app: AppHandle) -> Result<(), String> {
    save_anchor(&app, None)?;
    let win = app.get_webview_window(DOCK).ok_or("the VPS dock is closed")?;
    let s = win.outer_size().map_err(|e| e.to_string())?;
    place(&app, &win, (s.width, s.height))
}

/// Let go: the anchor from where it is, saved, and the window on it (an edge within SNAP).
fn settle(app: &AppHandle, win: &WebviewWindow) -> Result<(), String> {
    let (p, s) = (win.outer_position().map_err(|e| e.to_string())?, win.outer_size().map_err(|e| e.to_string())?);
    let rect = (p.x, p.y, s.width, s.height);
    let centre = (p.x + (s.width / 2) as i32, p.y + (s.height / 2) as i32);
    let (work, scale) = work_area_at(app, Some(centre)).ok_or("no screen")?;
    save_anchor(app, Some(anchor_at(work, rect, (SNAP * scale).round() as i32)))?;
    place(app, win, (s.width, s.height))
}

#[cfg(windows)]
fn primary_button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
    // GetAsyncKeyState reads the physical buttons: swapped, the primary one is the right
    let vk = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 { VK_RBUTTON } else { VK_LBUTTON };
    unsafe { (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0 }
}
#[cfg(not(windows))]
fn primary_button_down() -> bool {
    true // the page's dc_vpsdock_drag_end ends it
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

/// Tells the page when the cursor comes onto or leaves the dock's solid parts
/// (`dc://vpsdock-pointer`), lets clicks through the transparent rest, and ends with the window.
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
            // In the hand it is all solid: the drag must not lose the cursor to what is underneath
            let inside = DRAGGING.load(Ordering::SeqCst) || on_solid(&SOLID.lock().unwrap(), (pos.x, pos.y), (size.width, size.height), (cur.x, cur.y));
            if last != Some(inside) {
                last = Some(inside);
                let _ = w.set_ignore_cursor_events(!inside);
                let _ = app.emit_to(DOCK, "dc://vpsdock-pointer", inside);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_dock_draws_catches_the_cursor() {
        // A 300x200 window at (1000, 100); the dock drawn 14 px in from its left, nothing else
        let solid = solid_rects(1.0, &[[14.0, 10.0, 232.0, 170.0]]);
        let at = |x: f64, y: f64| on_solid(&solid, (1000, 100), (300, 200), (x, y));
        assert!(at(1014.0, 110.0) && at(1245.0, 279.0), "on the dock");
        assert!(!at(1005.0, 150.0), "the shadow room on its left");
        assert!(!at(1100.0, 285.0), "the shadow room below");
        assert!(!at(990.0, 150.0), "off the window");
        // Nothing said yet: the whole window, as before
        assert!(on_solid(&[], (1000, 100), (300, 200), (1005.0, 150.0)));
    }

    #[test]
    fn solid_boxes_scale_outwards() {
        assert_eq!(solid_rects(1.5, &[[0.5, 1.0, 10.0, 4.0], [0.0, 0.0, 0.0, 9.0]]), vec![(0, 1, 16, 7)]);
    }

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

    const WORK: Rect = (0, 0, 1920, 1040);

    #[test]
    fn a_moved_dock_keeps_its_edge_as_it_opens() {
        // Right half: its right edge stays, it opens leftwards
        let a = Some(DockAnchor { right: true, x: 1500, cy: 300 });
        assert_eq!(anchored_rect(WORK, (45, 150), a), (1455, 225, 45, 150));
        assert_eq!(anchored_rect(WORK, (420, 150), a), (1080, 225, 420, 150));
        // Left half: its left edge stays, it opens rightwards
        let a = Some(DockAnchor { right: false, x: 0, cy: 520 });
        assert_eq!(anchored_rect(WORK, (420, 300), a), (0, 370, 420, 300));
    }

    #[test]
    fn a_moved_dock_stays_on_the_screen() {
        // Near the bottom and opened taller than the room below: pushed up, not over the taskbar
        let a = Some(DockAnchor { right: true, x: 1920, cy: 1000 });
        assert_eq!(anchored_rect(WORK, (420, 300), a), (1500, 740, 420, 300));
        // An anchor from a bigger screen than this one now (resolution changed)
        let a = Some(DockAnchor { right: false, x: 3000, cy: -50 });
        assert_eq!(anchored_rect(WORK, (45, 150), a), (1875, 0, 45, 150));
    }

    #[test]
    fn only_a_dock_on_a_screen_edge_tucks_away() {
        assert_eq!(place_of(WORK, None), DockPlace { side: "right", edge: true });
        assert_eq!(place_of(WORK, Some(DockAnchor { right: true, x: 1920, cy: 400 })), DockPlace { side: "right", edge: true });
        assert_eq!(place_of(WORK, Some(DockAnchor { right: true, x: 1445, cy: 400 })), DockPlace { side: "right", edge: false });
        assert_eq!(place_of(WORK, Some(DockAnchor { right: false, x: 0, cy: 400 })), DockPlace { side: "left", edge: true });
        assert_eq!(place_of(WORK, Some(DockAnchor { right: false, x: 300, cy: 400 })), DockPlace { side: "left", edge: false });
    }

    #[test]
    fn letting_go_picks_the_side_and_sticks_to_a_near_edge() {
        // Right half, 10 px short of the edge: sticks to it
        assert_eq!(anchor_at(WORK, (1865, 400, 45, 150), 36), DockAnchor { right: true, x: 1920, cy: 475 });
        // Right half, well inside: stays where it was let go
        assert_eq!(anchor_at(WORK, (1400, 100, 45, 150), 36), DockAnchor { right: true, x: 1445, cy: 175 });
        // Left half: anchored by its left edge, stuck to the left edge when near it
        assert_eq!(anchor_at(WORK, (20, 600, 45, 150), 36), DockAnchor { right: false, x: 0, cy: 675 });
        assert_eq!(anchor_at(WORK, (300, 600, 45, 150), 36), DockAnchor { right: false, x: 300, cy: 675 });
        // Dragged partly off the screen: back on it
        assert_eq!(anchor_at(WORK, (1900, 400, 45, 150), 36).x, 1920);
        assert_eq!(anchor_at((-1920, 0, 1920, 1040), (-1950, 400, 45, 150), 36), DockAnchor { right: false, x: -1920, cy: 475 });
    }
}
