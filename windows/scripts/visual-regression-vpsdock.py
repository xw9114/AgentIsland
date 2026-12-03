#!/usr/bin/env python3
"""[agentisland] Playwright visual & DOM regression suite for the Moody Status Badges VPS dock
(vpsdock.html) and Settings -> Accounts -> VPS dock toggle (#ai-vps-dock).

Always rebuilds ui-dist first (or fails if ui-dist is older than ui/ when --no-rebrand is passed),
mocks window.__TAURI__ using RFC 5737 reserved IPs only, overlays vpsdock.html over realistic
dark-terminal and light-webpage desktop backdrops, and verifies:
  - zero-state (#dock.empty + #add-first rounded + button) and clicking + to slide out #card
  - floating collapsed pastel badge column & expanded single-line minimalist moody pills
  - all 4 pastel mood palettes (#DCFCE7/#166534, #FEF9C3/#854D0E, #F8D7DA/#B91C1C, #F3F4F6/#4B5563)
  - 6-host compact 4-row scroll viewport (COMPACT_ROWS = 4)
  - context menu (6 actions) and edge-tucked 4px #strip
  - #dock sizing invariant (never stretches to viewport, no width/height/padding transition)
  - 0 console/page errors

Usage (from windows/):
    python scripts/visual-regression-vpsdock.py --out <screenshot-dir>
"""

import argparse
import http.server
import socketserver
import subprocess
import sys
import threading
from pathlib import Path
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent.parent
UI_SRC = ROOT / "codenotch" / "ui"
UI_DIST = ROOT / "codenotch" / "ui-dist"


def newest_mtime(folder: Path) -> float:
    return max((p.stat().st_mtime for p in folder.rglob("*") if p.is_file()), default=0.0)


def ensure_fresh_ui_dist(rebuild: bool) -> None:
    if rebuild:
        r = subprocess.run(
            ["cargo", "run", "--locked", "-p", "agentisland-rebrand"],
            cwd=str(ROOT),
            check=False,
        )
        if r.returncode != 0:
            raise SystemExit(f"agentisland-rebrand failed with exit code {r.returncode}")
    if not (UI_DIST / "agentisland" / "vpsdock.html").is_file():
        raise SystemExit("ui-dist/agentisland/vpsdock.html missing — run `cargo run --locked -p agentisland-rebrand`")
    if newest_mtime(UI_SRC) > newest_mtime(UI_DIST) + 0.5:
        raise SystemExit("ui-dist/ is older than ui/ — rebuild with `cargo run --locked -p agentisland-rebrand`")


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(UI_DIST), **kwargs)

    def log_message(self, format, *args):
        pass


def start_server():
    httpd = socketserver.TCPServer(("127.0.0.1", 0), QuietHandler)
    port = httpd.server_address[1]
    t = threading.Thread(target=httpd.serve_forever, daemon=True)
    t.start()
    return httpd, port


def make_dock_mock(mode: str = "four", edge: bool = False) -> str:
    if mode == "empty":
        hosts_js = "[]"
        starred_js = "[]"
        reach_js = "[]"
        chats_js = "[]"
    elif mode == "six":
        hosts_js = """[
          { alias: 'hk-prod', hostname: '203.0.113.10', user: 'ubuntu', port: 22 },
          { alias: 'tokyo-gpu', hostname: '203.0.113.20', user: 'root', port: 2222 },
          { alias: 'eu-auth', hostname: '198.51.100.50', user: 'ops', port: 22 },
          { alias: 'us-backup', hostname: '192.0.2.40', user: 'root', port: 22 },
          { alias: 'sg-edge', hostname: '198.51.100.30', user: 'dev', port: 22 },
          { alias: 'jp-build', hostname: '203.0.113.60', user: 'ci', port: 22 },
        ]"""
        starred_js = "['hk-prod', 'tokyo-gpu', 'eu-auth', 'us-backup', 'sg-edge', 'jp-build']"
        reach_js = """[
          { alias: 'hk-prod', state: 'up', ms: 24 },
          { alias: 'tokyo-gpu', state: 'up', ms: 58 },
          { alias: 'eu-auth', state: 'up', ms: 79 },
          { alias: 'us-backup', state: 'down', ms: null },
          { alias: 'sg-edge', state: 'unknown', ms: null },
          { alias: 'jp-build', state: 'up', ms: 46 },
        ]"""
        chats_js = "[{ id: 'c1', title: '优化心跳退避', busy: true, spec: { host: 'tokyo-gpu' } }]"
    else:
        # Four visible rows showing up, run, err (SSH read failure), and down (offline) side-by-side:
        #   hk-prod   -> up (mint green + smile)
        #   tokyo-gpu -> up + .run (warm yellow + winking/thinking)
        #   eu-auth   -> err (coral pink + X-eyes + 异常)
        #   us-backup -> down (muted slate + dashed rim + sad face + 离线)
        hosts_js = """[
          { alias: 'hk-prod', hostname: '203.0.113.10', user: 'ubuntu', port: 22 },
          { alias: 'tokyo-gpu', hostname: '203.0.113.20', user: 'root', port: 2222 },
          { alias: 'eu-auth', hostname: '198.51.100.50', user: 'ops', port: 22 },
          { alias: 'us-backup', hostname: '192.0.2.40', user: 'root', port: 22 },
        ]"""
        starred_js = "['hk-prod', 'tokyo-gpu', 'eu-auth', 'us-backup']"
        reach_js = """[
          { alias: 'hk-prod', state: 'up', ms: 26 },
          { alias: 'tokyo-gpu', state: 'up', ms: 61 },
          { alias: 'eu-auth', state: 'up', ms: 79 },
          { alias: 'us-backup', state: 'down', ms: null },
        ]"""
        chats_js = "[{ id: 'c1', title: '运行 AI 任务', busy: true, spec: { host: 'tokyo-gpu' } }]"

    edge_js = "true" if edge else "false"
    return f"""
window.__TAURI_LISTENERS__ = {{}};
window.__DOCK_FITS__ = [];
window.__TAURI__ = {{
  core: {{
    invoke: (cmd, args) => {{
      const now = Date.now();
      switch (cmd) {{
        case 'dc_vps_starred': return Promise.resolve({starred_js});
        case 'dc_vps_list': return Promise.resolve({hosts_js});
        case 'dc_vps_reach': return Promise.resolve({reach_js});
        case 'dc_vps_folder': return Promise.resolve({{ dir: 'C:\\\\Users\\\\dev\\\\.ssh', keys: ['id_ed25519'] }});
        case 'dc_vps_snapshot':
          if (args.alias === 'hk-prod') {{
            return Promise.resolve({{
              alias: 'hk-prod', taken_ms: now - 12000,
              load: [0.42, 0.30, 0.25], mem: {{ total_kb: 4000000, used_kb: 2000000 }},
              disk: {{ total_kb: 100000, used_kb: 52000 }}, procs: [],
            }});
          }}
          if (args.alias === 'tokyo-gpu') {{
            return Promise.resolve({{
              alias: 'tokyo-gpu', taken_ms: now - 8000,
              load: [1.82, 1.40, 1.15], mem: {{ total_kb: 8000000, used_kb: 5600000 }},
              disk: {{ total_kb: 200000, used_kb: 98000 }}, procs: [{{ kind: 'codex' }}, {{ kind: 'claude' }}],
            }});
          }}
          if (args.alias === 'eu-auth') {{
            return Promise.reject('Permission denied (publickey)');
          }}
          if (args.alias === 'sg-edge' || args.alias === 'jp-build') {{
            return Promise.resolve({{ alias: args.alias, taken_ms: now - 30000, procs: [] }});
          }}
          return Promise.reject('unreachable');
        case 'dc_chat_list': return Promise.resolve({chats_js});
        case 'dc_vpsdock_fit':
          window.__DOCK_FITS__.push(args);
          return Promise.resolve({{ side: 'right', edge: {edge_js} }});
        case 'dc_vpsdock_take_add': return Promise.resolve(false);
        case 'dc_vpsdock_focus':
        case 'dc_vps_activate':
        case 'dc_open_console':
        case 'dc_vps_terminal':
        case 'dc_t3_open':
        case 'dc_vps_star_set':
        case 'dc_vpsdock_hide':
          return Promise.resolve(null);
        default:
          return Promise.resolve(null);
      }}
    }},
  }},
  event: {{
    listen: async (ev, cb) => {{ window.__TAURI_LISTENERS__[ev] = cb; return () => {{}}; }},
  }},
}};
"""


SETTINGS_MOCK = r"""
window.__TAURI_LISTENERS__ = {};
window.__TAURI__ = {
  core: {
    invoke: (cmd) => {
      switch (cmd) {
        case 'get_theme_resolved': return Promise.resolve(window.__MOCK_THEME__ || 'dark');
        case 'get_lang_resolved': return Promise.resolve('zh');
        case 'dc_vpsdock_get': return Promise.resolve(true);
        case 'dc_vpsdock_set': return Promise.resolve(null);
        case 'dc_relay_list': return Promise.resolve([]);
        case 'dc_get_island_settings': return Promise.resolve({ approval_in_island: true, approval_timeout_secs: 120, island_colors: { idle: '#8E8E93', running: '#0A84FF', error: '#FF453A', attention: '#FF9F0A' } });
        case 'get_hooks_status': return Promise.resolve('installed');
        case 'get_state': return Promise.resolve({ providers: [], lang_resolved: 'zh', theme_resolved: window.__MOCK_THEME__ || 'dark' });
        case 'get_config': return Promise.resolve({ theme: window.__MOCK_THEME__ || 'dark', lang: 'zh', providers: {} });
        default: return Promise.resolve(null);
      }
    },
  },
  event: {
    listen: async (ev, cb) => { window.__TAURI_LISTENERS__[ev] = cb; return () => {}; },
  },
  window: { getCurrentWindow: () => ({ close: () => {} }) },
};
"""


def paint_desktop_backdrop(page, scheme: str) -> None:
    """Paint a realistic dark-terminal or light-webpage desktop behind the transparent dock."""
    bg = "#0d1117" if scheme == "dark" else "#eef2f6"
    page.evaluate(f"document.documentElement.style.background = {bg!r}; document.body.style.background = {bg!r};")


def verify_dock_scheme(browser, base, scheme, out_dir, failures):
    # --- A. Zero-state (+ button) & Add VPS card ---
    ctx = browser.new_context(viewport={"width": 420, "height": 420}, color_scheme=scheme, device_scale_factor=2)
    page = ctx.new_page()
    errs = []
    page.on("pageerror", lambda e: errs.append(f"pageerror: {e}"))
    page.on("console", lambda m: errs.append(f"console.{m.type}: {m.text}") if m.type == "error" else None)
    page.add_init_script(make_dock_mock("empty", edge=False))
    page.goto(base + "/agentisland/vpsdock.html", wait_until="networkidle")
    page.wait_for_timeout(350)
    paint_desktop_backdrop(page, scheme)

    if not page.locator("#add-first").is_visible():
        failures.append((f"empty-{scheme}", "#add-first must be visible when no VPSes exist"))
    if page.locator("#dock-head").is_visible():
        failures.append((f"empty-{scheme}", "#dock-head must be hidden in zero-state"))
    page.screenshot(path=str(out_dir / f"vpsdock-empty-{scheme}.png"))
    print(f"CAPTURED: vpsdock-empty-{scheme}.png (errors={len(errs)})")

    page.locator("#add-first").click()
    page.wait_for_timeout(240)
    if not page.locator("#card").is_visible():
        failures.append((f"empty-card-{scheme}", "clicking #add-first must open #card"))
    if page.locator("#dock-head").is_visible():
        failures.append((f"empty-card-{scheme}", "#dock-head must stay hidden in zero-state even when #card is open"))
    page.screenshot(path=str(out_dir / f"vpsdock-add-card-{scheme}.png"))
    print(f"CAPTURED: vpsdock-add-card-{scheme}.png (errors={len(errs)})")
    for e in errs:
        failures.append((f"empty-{scheme}", e))
    ctx.close()

    # --- B. 4 Moody Status Badges: collapsed, expanded, hover, pinned, menu ---
    ctx = browser.new_context(viewport={"width": 320, "height": 340}, color_scheme=scheme, device_scale_factor=2)
    page = ctx.new_page()
    errs = []
    page.on("pageerror", lambda e: errs.append(f"pageerror: {e}"))
    page.on("console", lambda m: errs.append(f"console.{m.type}: {m.text}") if m.type == "error" else None)
    page.add_init_script(make_dock_mock("four", edge=False))
    page.goto(base + "/agentisland/vpsdock.html", wait_until="networkidle")
    page.wait_for_timeout(450)
    paint_desktop_backdrop(page, scheme)

    trans = page.evaluate("(() => { const s = getComputedStyle(document.getElementById('dock')); return { prop: s.transitionProperty, dur: s.transitionDuration }; })()")
    if trans["dur"] not in ("0s", "0ms", ""):
        for forbidden in ("width", "height", "padding", "all"):
            if forbidden in (trans["prop"] or ""):
                failures.append((f"dock-{scheme}", f"#dock must not transition {forbidden} (got: {trans})"))

    dock = page.locator("#dock")
    box_collapsed = dock.bounding_box()
    if not box_collapsed or box_collapsed["width"] >= 70:
        failures.append((f"collapsed-{scheme}", f"collapsed #dock too wide: {box_collapsed}"))
    page.screenshot(path=str(out_dir / f"vpsdock-collapsed-{scheme}.png"))
    print(f"CAPTURED: vpsdock-collapsed-{scheme}.png (box={int(box_collapsed['width'])}x{int(box_collapsed['height'])}, errors={len(errs)})")

    # Expand dock
    page.evaluate("window.__TAURI_LISTENERS__['dc://vpsdock-pointer']({ payload: true })")
    page.wait_for_timeout(320)
    if "open" not in (dock.get_attribute("class") or ""):
        failures.append((f"expanded-{scheme}", "#dock should have .open"))

    # Verify distinct Moody palettes (up, run, err, down), 14px radius, 20x20 icon & hidden secondary lines
    mood_check = page.evaluate("""() => {
        const read = alias => {
          const r = document.querySelector(`.dk-row[data-alias="${alias}"]`);
          const cs = getComputedStyle(r);
          const dot = getComputedStyle(r.querySelector('.dk-dot'));
          const face = getComputedStyle(r.querySelector('.dk-dot'), '::before');
          const facts = r.querySelector('.dk-facts');
          return {
            bg: cs.backgroundColor,
            fg: cs.color,
            rad: cs.borderTopLeftRadius,
            borderStyle: cs.borderTopStyle,
            trans: cs.transitionProperty,
            dotW: dot.width,
            dotH: dot.height,
            mask: face.webkitMaskImage || face.maskImage || '',
            factsDisp: facts ? getComputedStyle(facts).display : 'none',
          };
        };
        return {
          up: read('hk-prod'),
          run: read('tokyo-gpu'),
          err: read('eu-auth'),
          down: read('us-backup'),
        };
    }""")
    expected_colors = {
        "up": ("rgb(220, 252, 231)", "rgb(22, 101, 52)", "solid"),
        "run": ("rgb(254, 249, 195)", "rgb(133, 77, 14)", "solid"),
        "err": ("rgb(248, 215, 218)", "rgb(185, 28, 28)", "solid"),
        "down": ("rgb(226, 232, 240)", "rgb(71, 85, 105)", "dashed"),
    }
    for k, (ebg, efg, ebs) in expected_colors.items():
        got = mood_check[k]
        if got["bg"] != ebg or got["fg"] != efg:
            failures.append((f"mood-{k}-{scheme}", f"expected ({ebg}, {efg}), got ({got['bg']}, {got['fg']})"))
        if got["borderStyle"] != ebs:
            failures.append((f"mood-{k}-{scheme}", f"expected border-style {ebs}, got {got['borderStyle']}"))
        if got["rad"] != "14px":
            failures.append((f"mood-{k}-{scheme}", f"expected 14px pill radius, got {got['rad']}"))
        if got["dotW"] != "20px" or got["dotH"] != "20px":
            failures.append((f"mood-{k}-{scheme}", f"expected 20x20 face icon, got {got['dotW']}x{got['dotH']}"))
        if got["factsDisp"] != "none":
            failures.append((f"mood-{k}-{scheme}", f"single-line mode must hide .dk-facts, got {got['factsDisp']}"))
        if "background-color" not in got["trans"] or "color" not in got["trans"]:
            failures.append((f"mood-{k}-{scheme}", f"missing smooth color transition: {got['trans']}"))
    if mood_check["err"]["mask"] == mood_check["down"]["mask"]:
        failures.append((f"err-vs-down-{scheme}", "err and down must use distinct facial expression SVGs"))

    ring_check = page.evaluate("""() => {
        const readRing = alias => {
          const d = document.querySelector(`.dk-row[data-alias="${alias}"] .dk-dot`);
          const after = getComputedStyle(d, '::after');
          return { content: after.content, anim: after.animationName };
        };
        return {
          upIdle: readRing('hk-prod'),
          aiWorking: readRing('tokyo-gpu'),
          downIdle: readRing('us-backup'),
        };
    }""")
    if ring_check["aiWorking"]["anim"] != "dk-ring-orbit":
        failures.append((f"progress-ring-{scheme}", f"AI-working row must render rotating progress ring: {ring_check}"))
    if ring_check["upIdle"]["content"] not in ("none", "") or ring_check["downIdle"]["content"] not in ("none", ""):
        failures.append((f"progress-ring-{scheme}", f"idle/offline rows must not render progress ring: {ring_check}"))

    badge_bgs = page.evaluate("Array.from(document.querySelectorAll('.dk-badge')).map(b => getComputedStyle(b).backgroundColor)")
    if not badge_bgs or any(bg == "rgb(255, 255, 255)" for bg in badge_bgs):
        failures.append((f"badge-{scheme}", f".dk-badge must use row foreground color, not white: {badge_bgs}"))

    # Verify header icons stay hidden at rest (only quiet grab bar shows) and appear on #dock-head hover
    head_rest = page.evaluate("getComputedStyle(document.querySelector('#dock-head .dk-icon')).opacity")
    if head_rest != "0":
        failures.append((f"head-rest-{scheme}", f"#dock-head icons should stay hidden at rest, got opacity={head_rest}"))

    box_open = dock.bounding_box()
    page.screenshot(path=str(out_dir / f"vpsdock-expanded-{scheme}.png"))
    print(f"CAPTURED: vpsdock-expanded-{scheme}.png (box={int(box_open['width'])}x{int(box_open['height'])}, errors={len(errs)})")

    page.locator("#dock-head").hover()
    page.wait_for_timeout(180)
    head_hov = page.evaluate("getComputedStyle(document.querySelector('#dock-head .dk-icon')).opacity")
    if head_hov != "1":
        failures.append((f"head-hover-{scheme}", f"#dock-head icons should fade in on hover, got opacity={head_hov}"))
    page.screenshot(path=str(out_dir / f"vpsdock-head-hover-{scheme}.png"))
    print(f"CAPTURED: vpsdock-head-hover-{scheme}.png (errors={len(errs)})")

    # Context menu (2fd4f40 adds 'edit' -> 6 items)
    page.locator('.dk-row[data-alias="hk-prod"]').click(button="right")
    page.wait_for_timeout(160)
    if not page.locator(".dk-menu").is_visible() or page.locator(".dk-menu button[data-act]").count() != 6:
        failures.append((f"menu-{scheme}", f"expected .dk-menu with 6 actions, got {page.locator('.dk-menu button[data-act]').count()}"))
    page.screenshot(path=str(out_dir / f"vpsdock-menu-{scheme}.png"))
    print(f"CAPTURED: vpsdock-menu-{scheme}.png (errors={len(errs)})")
    for e in errs:
        failures.append((f"dock-{scheme}", e))
    ctx.close()

    # --- C. 6 hosts: compact 4-row scroll viewport ---
    ctx = browser.new_context(viewport={"width": 320, "height": 340}, color_scheme=scheme, device_scale_factor=2)
    page = ctx.new_page()
    errs = []
    page.on("pageerror", lambda e: errs.append(f"pageerror: {e}"))
    page.on("console", lambda m: errs.append(f"console.{m.type}: {m.text}") if m.type == "error" else None)
    page.add_init_script(make_dock_mock("six", edge=False))
    page.goto(base + "/agentisland/vpsdock.html", wait_until="networkidle")
    page.wait_for_timeout(350)
    paint_desktop_backdrop(page, scheme)
    page.evaluate("window.__TAURI_LISTENERS__['dc://vpsdock-pointer']({ payload: true })")
    page.wait_for_timeout(260)
    scroll_info = page.evaluate("(() => { const el = document.getElementById('rows'); return { sh: el.scrollHeight, ch: el.clientHeight, count: el.children.length }; })()")
    if scroll_info["count"] != 6 or scroll_info["sh"] <= scroll_info["ch"]:
        failures.append((f"scroll-{scheme}", f"expected 6 rows to scroll inside 4-row cap, got {scroll_info}"))
    page.locator("#rows").hover()
    page.wait_for_timeout(120)
    page.screenshot(path=str(out_dir / f"vpsdock-scroll6-{scheme}.png"))
    print(f"CAPTURED: vpsdock-scroll6-{scheme}.png (rows={scroll_info}, errors={len(errs)})")
    for e in errs:
        failures.append((f"scroll-{scheme}", e))
    ctx.close()

    # --- D. Edge-tucked 4px #strip (verify err red vs down hollow slate) ---
    ctx = browser.new_context(viewport={"width": 60, "height": 120}, color_scheme=scheme, device_scale_factor=2)
    page = ctx.new_page()
    page.add_init_script(make_dock_mock("four", edge=True))
    page.goto(base + "/agentisland/vpsdock.html", wait_until="networkidle")
    page.wait_for_timeout(420)
    paint_desktop_backdrop(page, scheme)
    if not page.locator("#strip").is_visible() or page.locator("#strip .dk-seg").count() != 4:
        failures.append((f"tucked-{scheme}", "expected 4px #strip with 4 .dk-seg bars"))
    else:
        seg_styles = page.evaluate("""() => ({
            err: getComputedStyle(document.querySelector('#strip .dk-seg.err')).backgroundColor,
            down: getComputedStyle(document.querySelector('#strip .dk-seg.down')).backgroundColor,
        })""")
        if seg_styles["err"] == seg_styles["down"] or seg_styles["err"] != "rgb(239, 68, 68)":
            failures.append((f"tucked-{scheme}", f"#strip .dk-seg.err and .down must look distinct: {seg_styles}"))
        page.screenshot(path=str(out_dir / f"vpsdock-tucked-{scheme}.png"))
        print(f"CAPTURED: vpsdock-tucked-{scheme}.png (segs={seg_styles})")
    ctx.close()


def verify_settings_switch(browser, base, scheme, out_dir, failures):
    ctx = browser.new_context(viewport={"width": 740, "height": 620}, color_scheme=scheme, device_scale_factor=2)
    page = ctx.new_page()
    errs = []
    page.on("pageerror", lambda e: errs.append(f"pageerror: {e}"))
    page.on("console", lambda m: errs.append(f"console.{m.type}: {m.text}") if m.type == "error" else None)
    page.add_init_script(f"window.__MOCK_THEME__ = '{scheme}';\n" + SETTINGS_MOCK)
    page.goto(base + "/settings.html", wait_until="networkidle")
    page.wait_for_timeout(350)
    page.evaluate(f"document.documentElement.dataset.theme = '{scheme}'; document.body.classList.add('solid');")
    acc_tab = page.locator('[data-tab="accounts"], .row[data-p="accounts"], #nav-accounts').first
    if acc_tab.count() > 0:
        acc_tab.click()
        page.wait_for_timeout(150)
    sw = page.locator('#ai-vps-dock button.switch[data-act="vps-dock"]')
    if sw.count() != 1:
        failures.append((f"settings-{scheme}", "missing #ai-vps-dock switch"))
    else:
        page.locator("#ai-vps").scroll_into_view_if_needed()
        page.wait_for_timeout(100)
        page.locator("#ai-vps").screenshot(path=str(out_dir / f"settings-vps-dock-{scheme}.png"))
        print(f"CAPTURED: settings-vps-dock-{scheme}.png (errors={len(errs)})")
    for e in errs:
        failures.append((f"settings-{scheme}", e))
    ctx.close()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", type=Path, required=True, help="Directory to save rendered PNG screenshots")
    ap.add_argument("--no-rebrand", action="store_true", help="Skip cargo rebrand (fails if ui-dist is stale)")
    args = ap.parse_args()

    ensure_fresh_ui_dist(rebuild=not args.no_rebrand)
    args.out.mkdir(parents=True, exist_ok=True)

    httpd, port = start_server()
    base = f"http://127.0.0.1:{port}"
    failures = []

    try:
        with sync_playwright() as p:
            browser = p.chromium.launch()
            for scheme in ("dark", "light"):
                verify_dock_scheme(browser, base, scheme, args.out, failures)
                verify_settings_switch(browser, base, scheme, args.out, failures)
            browser.close()
    finally:
        httpd.shutdown()

    print(f"TOTAL_FAILURES={len(failures)}")
    for k, msg in failures:
        print(f"FAIL [{k}]: {msg}", file=sys.stderr)
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
