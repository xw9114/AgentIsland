#!/usr/bin/env python3
"""[agentisland] Playwright visual & DOM regression suite for the t3code VPS picker (t3panel.html).

Always rebuilds ui-dist first (or fails if ui-dist is older than ui/ when --no-rebrand is passed),
overlays ui-dist/agentisland/t3panel.html inside a neutral t3code-styled host shell at exact Rust
geometry (264x430 expanded, 46x46 folded, top: 52px, right: 12px), mocks window.__TAURI__ using
RFC 5737 reserved IPv4 addresses only, and verifies:
  - expanded (default with .cur, online & offline sections)
  - folded (46x46 ghost button at rest + hover + green #fdot)
  - connecting (.tag.run + #msg.run + .spin)
  - error (#msg.bad + #acts ghost buttons)
  - not-installed (#msg.bad + #help #install-btn + #install + #acts)
across both dark and light neutral color schemes, asserting 0 console/page errors.

Usage (from windows/):
    python scripts/visual-regression-t3panel.py --out <screenshot-dir>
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

HOSTS_JS = """[
  { alias: 'hk-prod', hostname: '203.0.113.10', user: 'ubuntu', port: 22 },
  { alias: 'tokyo-gpu', hostname: '203.0.113.20', user: 'root', port: 2222 },
  { alias: 'sg-edge', hostname: '198.51.100.30', user: 'dev', port: 22 },
  { alias: 'us-backup', hostname: '192.0.2.40', user: 'root', port: 22 },
]"""

REACH_JS = """[
  { alias: 'hk-prod', state: 'up', ms: 24 },
  { alias: 'tokyo-gpu', state: 'up', ms: 58 },
  { alias: 'sg-edge', state: 'up', ms: 41 },
  { alias: 'us-backup', state: 'down', ms: null },
]"""

# Neutral t3code-like backdrop so the floating panel can be inspected in context (dark & light).
HOST_HTML = """<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>t3code host mock</title>
<style>
  :root {
    color-scheme: dark light;
    --bg: #0a0a0b;
    --side: #0e0e10;
    --bar: #0a0a0b;
    --card: #161618;
    --hover: rgba(255,255,255,0.055);
    --line: rgba(255,255,255,0.075);
    --fg: #ececed;
    --sub: #9b9ba2;
    --muted: #66666d;
    --run: #7da4ff;
    --ok: #34c77b;
    font-family: "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif;
  }
  @media (prefers-color-scheme: light) {
    :root {
      --bg: #ffffff;
      --side: #f4f4f5;
      --bar: #ffffff;
      --card: #f4f4f5;
      --hover: rgba(0,0,0,0.045);
      --line: rgba(0,0,0,0.08);
      --fg: #18181b;
      --sub: #52525b;
      --muted: #71717a;
      --run: #2563eb;
      --ok: #16a34a;
    }
  }
  * { box-sizing: border-box; margin: 0; padding: 0; }
  html, body { width: 100%; height: 100%; overflow: hidden; background: var(--bg); color: var(--fg); font-size: 13px; }
  .shell { display: flex; width: 100%; height: 100%; }
  .side { width: 224px; background: var(--side); border-right: 1px solid var(--line); display: flex; flex-direction: column; padding: 12px 10px; gap: 10px; }
  .brand { display: flex; align-items: center; gap: 8px; padding: 2px 6px; font-weight: 500; font-size: 13px; }
  .search { color: var(--muted); padding: 6px 8px; font-size: 12px; display: flex; justify-content: space-between; }
  .item { padding: 7px 8px; border-radius: 8px; display: flex; flex-direction: column; gap: 2px; }
  .item.act { background: var(--hover); }
  .item .t { font-size: 12.5px; color: var(--fg); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .item .m { font-size: 11px; color: var(--muted); }
  .main { flex: 1; display: flex; flex-direction: column; position: relative; }
  .topbar { height: 44px; border-bottom: 1px solid var(--line); display: flex; align-items: center; justify-content: space-between; padding: 0 14px; background: var(--bar); }
  .crumb { font-size: 12.5px; color: var(--sub); }
  .crumb strong { color: var(--fg); font-weight: 500; margin-left: 6px; }
  .tb-icons { display: flex; gap: 6px; color: var(--muted); }
  .tb-btn { width: 26px; height: 26px; border-radius: 6px; display: grid; place-items: center; }
  .stage { flex: 1; padding: 28px 40px; display: flex; flex-direction: column; gap: 18px; }
  .prompt { align-self: center; margin-left: 40px; background: var(--card); border: 1px solid var(--line); border-radius: 10px; padding: 9px 14px; font-size: 12.5px; }
  .status { font-size: 12px; color: var(--muted); }
  .sub { font-size: 12px; color: var(--run); margin-top: 2px; }
  .reply { font-size: 13px; color: var(--fg); }
  .composer { margin-top: auto; width: 520px; background: var(--card); border: 1px solid var(--line); border-radius: 12px; padding: 12px 14px; color: var(--muted); font-size: 12.5px; }
  /* Exact Rust geometry from t3_commands.rs: PANEL_TOP = 52, PANEL_MARGIN = 12 */
  #panel-frame {
    position: fixed;
    top: 52px;
    right: 12px;
    width: 264px;
    height: 430px;
    border: 0;
    background: transparent;
    color-scheme: dark light;
  }
  #panel-frame.folded {
    width: 46px;
    height: 46px;
  }
</style>
</head>
<body>
<div class="shell">
  <aside class="side">
    <div class="brand">T3 Code</div>
    <div class="search"><span>Search</span><span>&#9776;</span></div>
    <div class="item act"><span class="t">Add Expiring Draft Share Links</span><span class="m">example/share-links</span></div>
    <div class="item"><span class="t">Built-in Screenshot Cropping</span><span class="m">t3/screenshot-tool</span></div>
    <div class="item"><span class="t">Dark Mode Dashboard Polish</span><span class="m">main</span></div>
    <div class="item"><span class="t">Disk and RAM check</span><span class="m" style="color:var(--ok)">Done</span></div>
  </aside>
  <main class="main">
    <div class="topbar">
      <div class="crumb">workspace / <strong>Add Expiring Draft Share Links</strong></div>
      <div class="tb-icons">
        <div class="tb-btn">&#9776;</div>
        <div class="tb-btn">&#9633;</div>
        <div class="tb-btn">&#9704;</div>
      </div>
    </div>
    <div class="stage">
      <div class="prompt">Add expiring share links to drafts with 4 subagents</div>
      <div>
        <div class="status">Worked for 20s &rsaquo;</div>
        <div class="sub">4 working</div>
      </div>
      <div class="reply">Okay, opening Claude, Codex, and Gemini.</div>
      <div class="composer">Ask anything. @ files, $ skills, / commands</div>
    </div>
  </main>
</div>
<iframe id="panel-frame" allowtransparency="true" src="/agentisland/t3panel.html"></iframe>
</body>
</html>
"""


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
    if not (UI_DIST / "agentisland" / "t3panel.html").is_file():
        raise SystemExit("ui-dist/agentisland/t3panel.html missing — run `cargo run --locked -p agentisland-rebrand`")
    if newest_mtime(UI_SRC) > newest_mtime(UI_DIST) + 0.5:
        raise SystemExit("ui-dist/ is older than ui/ — rebuild with `cargo run --locked -p agentisland-rebrand`")


class MockHostHandler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(UI_DIST), **kwargs)

    def do_GET(self):
        if self.path == "/__t3host__.html":
            body = HOST_HTML.encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        super().do_GET()

    def log_message(self, format, *args):
        pass


def start_server():
    httpd = socketserver.TCPServer(("127.0.0.1", 0), MockHostHandler)
    port = httpd.server_address[1]
    t = threading.Thread(target=httpd.serve_forever, daemon=True)
    t.start()
    return httpd, port


def make_mock_script(scenario: str) -> str:
    return f"""
window.__T3_SCENARIO__ = {scenario!r};
window.__TAURI_LISTENERS__ = {{}};
window.__TAURI__ = {{
  core: {{
    invoke: (cmd, args) => {{
      const sc = window.__T3_SCENARIO__;
      switch (cmd) {{
        case 'dc_vps_list':
          return Promise.resolve({HOSTS_JS});
        case 'dc_vps_reach':
          return Promise.resolve({REACH_JS});
        case 'dc_t3_status':
          return Promise.resolve({{
            current: 'hk-prod',
            last: 'hk-prod',
            pick: null,
            linked: ['hk-prod', 'tokyo-gpu'],
            paired: ['hk-prod', 'tokyo-gpu', 'sg-edge'],
          }});
        case 'dc_t3_fold':
          if (window.parent && window.parent.document) {{
            const fr = window.parent.document.getElementById('panel-frame');
            if (fr) fr.classList.toggle('folded', !!(args && args.foldedNow));
          }}
          return Promise.resolve(null);
        case 'dc_t3_connect':
          if (sc === 'connecting') {{
            setTimeout(() => {{
              const cb = window.__TAURI_LISTENERS__['dc://t3'];
              if (cb) cb({{ payload: {{ alias: args.alias, stage: 'tunnel', message: '127.0.0.1:3773' }} }});
            }}, 80);
            return new Promise(() => {{}});
          }}
          if (sc === 'error') {{
            return Promise.reject('t3 did not start: Error: port 3773 already in use');
          }}
          if (sc === 'not-installed') {{
            return Promise.reject('t3 is not installed');
          }}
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


def assert_style_invariants(frame, scenario: str, scheme: str) -> None:
    if scenario == "folded":
        folded = frame.locator("#folded")
        assert folded.is_visible(), f"[{scenario}-{scheme}] #folded must be visible"
        assert frame.locator("#fdot").is_visible(), f"[{scenario}-{scheme}] #fdot must be visible"
        box = folded.bounding_box()
        assert box and box["width"] <= 46.5 and box["height"] <= 46.5, f"folded box overflow: {box}"
        styles = frame.evaluate("""() => {
            const b = document.querySelector('#folded');
            const cs = getComputedStyle(b);
            return { bg: cs.backgroundColor, bw: cs.borderTopWidth, shadow: cs.boxShadow };
        }""")
        assert styles["bg"] == "rgba(0, 0, 0, 0)", f"#folded must be transparent at rest, got {styles['bg']}"
        assert styles["bw"] == "0px", f"#folded must be borderless, got {styles['bw']}"
        return

    open_el = frame.locator("#open")
    assert open_el.is_visible(), f"[{scenario}-{scheme}] #open must be visible"
    box = open_el.bounding_box()
    assert box and box["width"] <= 264.5 and box["height"] <= 430.5, f"#open box overflow: {box}"

    checks = frame.evaluate("""() => {
        const panel = getComputedStyle(document.querySelector('#open'));
        const filter = getComputedStyle(document.querySelector('#filter'));
        const sum = getComputedStyle(document.querySelector('#sum'));
        const cur = document.querySelector('.row.cur');
        const curStyle = cur ? getComputedStyle(cur) : null;
        const curBefore = cur ? getComputedStyle(cur, '::before') : null;
        const hEl = document.querySelector('.row .h');
        const hStyle = hEl ? getComputedStyle(hEl) : null;
        const curTag = document.querySelector('.row .tag.cur');
        const curTagStyle = curTag ? getComputedStyle(curTag) : null;
        const maxWeight = Math.max(
          ...Array.from(document.querySelectorAll('#open, #open *'))
            .map(el => parseInt(getComputedStyle(el).fontWeight, 10) || 400)
        );
        return {
          panelBg: panel.backgroundColor,
          panelRadius: panel.borderTopLeftRadius,
          filterBw: filter.borderTopWidth,
          sumBg: sum.backgroundColor,
          sumBw: sum.borderTopWidth,
          curBg: curStyle ? curStyle.backgroundColor : null,
          curBw: curStyle ? curStyle.borderTopWidth : null,
          curBeforeContent: curBefore ? curBefore.content : null,
          hFont: hStyle ? hStyle.fontFamily : null,
          hSize: hStyle ? hStyle.fontSize : null,
          curTagBg: curTagStyle ? curTagStyle.backgroundColor : null,
          curTagBw: curTagStyle ? curTagStyle.borderTopWidth : null,
          maxWeight,
        };
    }""")

    assert checks["panelRadius"] == "12px", f"expected 12px radius, got {checks['panelRadius']}"
    assert checks["filterBw"] == "0px", f"#filter must have no border, got {checks['filterBw']}"
    assert checks["sumBg"] == "rgba(0, 0, 0, 0)" and checks["sumBw"] == "0px", f"#sum must not be a pill: {checks}"
    assert checks["curBw"] == "0px", f".row.cur must have no border: {checks}"
    assert checks["curBeforeContent"] in (None, "none"), f".row.cur must have no ::before stripe: {checks}"
    assert checks["hSize"] == "11px", f".row .h must be 11px, got {checks['hSize']}"
    assert "mono" not in (checks["hFont"] or "").lower() and "consolas" not in (checks["hFont"] or "").lower(), (
        f".row .h must be sans-serif, got {checks['hFont']}"
    )
    if checks["curTagBg"] is not None:
        assert checks["curTagBg"] == "rgba(0, 0, 0, 0)" and checks["curTagBw"] == "0px", (
            f".tag.cur must not be a bordered pill: {checks}"
        )
    assert checks["maxWeight"] <= 500, f"font-weight must not exceed 500, got {checks['maxWeight']}"
    if scheme == "dark":
        assert checks["panelBg"] == "rgb(22, 22, 23)", f"expected #161617 dark panel, got {checks['panelBg']}"
        assert checks["curBg"] == "rgb(34, 34, 37)", f"expected #222225 dark .cur, got {checks['curBg']}"

    if scenario == "connecting":
        assert frame.locator(".row .tag.run").is_visible(), "expected .tag.run"
        assert frame.locator("#msg.run .spin").is_visible(), "expected #msg.run .spin"
    elif scenario == "error":
        assert frame.locator("#msg.bad").is_visible(), "expected #msg.bad"
        assert frame.locator("#acts").is_visible(), "expected #acts"
        assert frame.locator("#repair").is_visible() and frame.locator("#retry").is_visible()
    elif scenario == "not-installed":
        assert frame.locator("#msg.bad").is_visible(), "expected #msg.bad"
        assert frame.locator("#help").is_visible(), "expected #help"
        assert frame.locator("#install-btn").is_visible() and frame.locator("#install").is_visible()
        assert frame.locator("#acts").is_visible() and frame.locator("#retry").is_visible()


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
            scenarios = ["open", "folded", "connecting", "error", "not-installed"]
            for scheme in ("dark", "light"):
                for sc in scenarios:
                    ctx = browser.new_context(
                        viewport={"width": 1060, "height": 620},
                        color_scheme=scheme,
                        device_scale_factor=2,
                    )
                    page = ctx.new_page()
                    errs = []
                    page.on("pageerror", lambda e: errs.append(f"pageerror: {e}"))
                    page.on("console", lambda m: errs.append(f"console.{m.type}: {m.text}") if m.type == "error" else None)
                    ctx.add_init_script(make_mock_script(sc))
                    page.goto(base + "/__t3host__.html", wait_until="networkidle")
                    page.wait_for_timeout(320)

                    frame = page.frame_locator("#panel-frame")
                    real_frame = page.frame(url=f"{base}/agentisland/t3panel.html")
                    assert real_frame is not None, "t3panel iframe did not load"

                    if sc == "folded":
                        frame.locator("#fold").click()
                        page.mouse.move(10, 10)
                        page.wait_for_timeout(140)
                        try:
                            assert_style_invariants(real_frame, sc, scheme)
                        except AssertionError as ex:
                            failures.append((f"{sc}-{scheme}", str(ex)))
                        out_png = args.out / f"t3panel-folded-{scheme}.png"
                        page.screenshot(path=str(out_png))
                        print(f"CAPTURED: {out_png.name} (errors={len(errs)})")

                        # Also capture folded hover state so subtle hover fill is verified visually
                        frame.locator("#folded").hover()
                        page.wait_for_timeout(120)
                        out_hover = args.out / f"t3panel-folded-hover-{scheme}.png"
                        page.screenshot(path=str(out_hover))
                        print(f"CAPTURED: {out_hover.name} (errors={len(errs)})")
                    else:
                        if sc == "connecting":
                            frame.locator(".row", has_text="tokyo-gpu").click()
                            page.wait_for_timeout(200)
                        elif sc in ("error", "not-installed"):
                            frame.locator(".row", has_text="sg-edge").click()
                            page.wait_for_timeout(200)
                        elif sc == "open":
                            frame.locator(".row", has_text="tokyo-gpu").hover()
                            page.wait_for_timeout(120)

                        try:
                            assert_style_invariants(real_frame, sc, scheme)
                        except AssertionError as ex:
                            failures.append((f"{sc}-{scheme}", str(ex)))
                        out_png = args.out / f"t3panel-{sc}-{scheme}.png"
                        page.screenshot(path=str(out_png))
                        print(f"CAPTURED: {out_png.name} (errors={len(errs)})")

                    for e in errs:
                        print("  ERR:", e)
                        failures.append((f"{sc}-{scheme}", e))
                    ctx.close()
            browser.close()
    finally:
        httpd.shutdown()

    print(f"TOTAL_FAILURES={len(failures)}")
    for k, msg in failures:
        print(f"FAIL [{k}]: {msg}", file=sys.stderr)
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
