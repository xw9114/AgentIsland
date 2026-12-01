#!/usr/bin/env python3
"""[agentisland] Playwright visual & DOM regression suite for the floating VPS dock (vpsdock.html)
and the Settings -> Accounts -> VPS dock toggle (#ai-vps-dock).

Always rebuilds ui-dist first (or fails if ui-dist is older than ui/ when --no-rebrand is passed),
mocks window.__TAURI__ using RFC 5737 reserved IPs only, and verifies:
  - collapsed / expanded / pinned / context-menu states across dark and light schemes
  - rows covering up (.run + badge), err, unknown (recent outcome), down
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


DOCK_MOCK = r"""
window.__TAURI_LISTENERS__ = {};
window.__DOCK_FITS__ = [];
window.__TAURI__ = {
  core: {
    invoke: (cmd, args) => {
      const now = Date.now();
      switch (cmd) {
        case 'dc_vps_starred':
          return Promise.resolve(['hk-prod', 'tokyo-gpu', 'sg-edge', 'us-backup']);
        case 'dc_vps_list':
          return Promise.resolve([
            { alias: 'hk-prod', hostname: '203.0.113.10', user: 'ubuntu', port: 22 },
            { alias: 'tokyo-gpu', hostname: '203.0.113.20', user: 'root', port: 2222 },
            { alias: 'sg-edge', hostname: '198.51.100.30', user: 'dev', port: 22 },
            { alias: 'us-backup', hostname: '192.0.2.40', user: 'root', port: 22 },
          ]);
        case 'dc_vps_reach':
          return Promise.resolve([
            { alias: 'hk-prod', state: 'up', ms: 26 },
            { alias: 'tokyo-gpu', state: 'up', ms: 78 },
            { alias: 'sg-edge', state: 'unknown', ms: null },
            { alias: 'us-backup', state: 'down', ms: null },
          ]);
        case 'dc_vps_snapshot':
          if (args.alias === 'hk-prod') {
            return Promise.resolve({
              alias: 'hk-prod',
              taken_ms: now - 12000,
              load: [0.42, 0.30, 0.25],
              mem: { total_kb: 4000000, used_kb: 2600000 },
              disk: { total_kb: 100000, used_kb: 76000 },
              procs: [{ kind: 'codex' }, { kind: 'claude' }, { kind: 't3' }],
            });
          }
          if (args.alias === 'tokyo-gpu') {
            return Promise.reject('Permission denied (publickey)');
          }
          if (args.alias === 'sg-edge') {
            return Promise.resolve({
              alias: 'sg-edge',
              taken_ms: now - 30000,
              load: [0.11, 0.09, 0.08],
              mem: { total_kb: 2000000, used_kb: 740000 },
              disk: { total_kb: 100000, used_kb: 41000 },
              procs: [{ kind: 'gemini' }],
            });
          }
          return Promise.reject('unreachable');
        case 'dc_chat_list':
          return Promise.resolve([
            { id: 'c1', title: '优化心跳退避与单测', busy: true, spec: { host: 'hk-prod' } },
            { id: 'c2', title: '同步配置文件', busy: false, spec: { host: 'sg-edge' } },
          ]);
        case 'dc_vpsdock_fit':
          window.__DOCK_FITS__.push(args);
          return Promise.resolve(null);
        case 'dc_vps_activate':
        case 'dc_open_console':
        case 'dc_vps_terminal':
        case 'dc_t3_open':
        case 'dc_vps_star_set':
        case 'dc_vpsdock_hide':
          return Promise.resolve(null);
        default:
          return Promise.resolve(null);
      }
    },
  },
  event: {
    listen: async (ev, cb) => { window.__TAURI_LISTENERS__[ev] = cb; return () => {}; },
  },
};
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


def verify_dock_scheme(browser, base, scheme, out_dir, failures):
    ctx = browser.new_context(viewport={"width": 320, "height": 420}, color_scheme=scheme, device_scale_factor=2)
    page = ctx.new_page()
    errs = []
    page.on("pageerror", lambda e: errs.append(f"pageerror: {e}"))
    page.on("console", lambda m: errs.append(f"console.{m.type}: {m.text}") if m.type == "error" else None)
    page.add_init_script(DOCK_MOCK)
    page.goto(base + "/agentisland/vpsdock.html", wait_until="networkidle")
    page.wait_for_timeout(450)

    # Emit a recent finished chat event for sg-edge so .dk-last.ok is exercised too
    page.evaluate("window.__TAURI_LISTENERS__['dc://chat'] && window.__TAURI_LISTENERS__['dc://chat']({ payload: { kind: 'chat_end', chat_id: 'c2', ok: true } })")
    page.wait_for_timeout(200)

    # Check #dock sizing & transition invariants (initial transitionProperty is 'all' with '0s' duration)
    trans = page.evaluate("(() => { const s = getComputedStyle(document.getElementById('dock')); return { prop: s.transitionProperty, dur: s.transitionDuration }; })()")
    if trans["dur"] not in ("0s", "0ms", ""):
        for forbidden in ("width", "height", "padding", "all"):
            if forbidden in (trans["prop"] or ""):
                failures.append((f"dock-{scheme}", f"#dock must not transition {forbidden} (got: {trans})"))

    # 1. Collapsed state
    dock = page.locator("#dock")
    box_collapsed = dock.bounding_box()
    if not box_collapsed or box_collapsed["width"] >= 70:
        failures.append((f"collapsed-{scheme}", f"collapsed #dock too wide: {box_collapsed}"))
    if page.locator(".dk-row").count() != 4:
        failures.append((f"collapsed-{scheme}", f"expected 4 rows, got {page.locator('.dk-row').count()}"))
    for cls in ("up", "err", "unknown", "down"):
        if page.locator(f".dk-row.{cls}").count() != 1:
            failures.append((f"collapsed-{scheme}", f"missing .dk-row.{cls}"))
    if page.locator(".dk-dot.run").count() != 1:
        failures.append((f"collapsed-{scheme}", "missing .dk-dot.run"))
    if page.locator(".dk-badge").count() < 2:
        failures.append((f"collapsed-{scheme}", "expected running/agent badges"))
    page.screenshot(path=str(out_dir / f"vpsdock-collapsed-{scheme}.png"))
    print(f"CAPTURED: vpsdock-collapsed-{scheme}.png (box={int(box_collapsed['width'])}x{int(box_collapsed['height'])}, errors={len(errs)})")

    # 2. Expanded state (pointer enter)
    page.evaluate("window.__TAURI_LISTENERS__['dc://vpsdock-pointer']({ payload: true })")
    page.wait_for_timeout(220)
    if "open" not in (dock.get_attribute("class") or ""):
        failures.append((f"expanded-{scheme}", "#dock should have .open"))
    if page.locator(".dk-last.run").count() != 1 or page.locator(".dk-last.bad").count() != 1 or page.locator(".dk-last.ok").count() != 1:
        failures.append((f"expanded-{scheme}", "expected .dk-last.run, .dk-last.ok, .dk-last.bad"))
    box_open = dock.bounding_box()
    page.screenshot(path=str(out_dir / f"vpsdock-expanded-{scheme}.png"))
    print(f"CAPTURED: vpsdock-expanded-{scheme}.png (box={int(box_open['width'])}x{int(box_open['height'])}, errors={len(errs)})")

    # 3. Pinned state
    page.locator("#pin").click()
    page.wait_for_timeout(150)
    if "pinned" not in (dock.get_attribute("class") or "") or page.locator("#pin").get_attribute("aria-pressed") != "true":
        failures.append((f"pinned-{scheme}", "expected #dock.pinned and #pin[aria-pressed=true]"))
    page.screenshot(path=str(out_dir / f"vpsdock-pinned-{scheme}.png"))
    print(f"CAPTURED: vpsdock-pinned-{scheme}.png (errors={len(errs)})")

    # 4. Context menu
    page.locator('.dk-row[data-alias="hk-prod"]').click(button="right")
    page.wait_for_timeout(150)
    if not page.locator(".dk-menu").is_visible() or page.locator(".dk-menu button[data-act]").count() != 5:
        failures.append((f"menu-{scheme}", "expected .dk-menu with 5 action buttons"))
    page.screenshot(path=str(out_dir / f"vpsdock-menu-{scheme}.png"))
    print(f"CAPTURED: vpsdock-menu-{scheme}.png (errors={len(errs)})")

    for e in errs:
        print("  ERR:", e)
        failures.append((f"dock-{scheme}", e))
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
    # Switch to Accounts tab where #ai-vps-dock lives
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
        print("  ERR:", e)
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
