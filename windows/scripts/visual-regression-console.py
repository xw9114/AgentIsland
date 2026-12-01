#!/usr/bin/env python3
"""[agentisland] Playwright visual & DOM regression suite for the VPS console (#vps-view, .star, .vv-net).

Always rebuilds ui-dist first (or fails if ui-dist is older than ui/ when --no-rebrand is passed),
mocks window.__TAURI__ using RFC 5737 reserved IPv4 addresses only (matching src/dc/vps/snapshot.rs
and test-agentisland-console.cjs), and verifies:
  - 4 card states (loading, error, no-ai, rich with .ours + external)
  - folded card + #history .hscope
  - .host .star (starred & unstarred)
  - .vv-net GitHub proxy 3 states (off, on without local proxy, active)
across both dark and light color schemes, asserting 0 console/page errors.

Usage (from windows/):
    python scripts/visual-regression-console.py --out <screenshot-dir>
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
    if not (UI_DIST / "agentisland" / "console.html").is_file():
        raise SystemExit("ui-dist/agentisland/console.html missing — run `cargo run --locked -p agentisland-rebrand`")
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


MOCK_TEMPLATE = r"""
window.__TAURI_LISTENERS__ = {};
window.__STARRED__ = ['hk-prod', 'tokyo-gpu'];
window.__TAURI__ = {
  core: {
    invoke: (cmd, args) => {
      const now = Date.now();
      const mode = window.__CARD_SCENARIO__ || 'rich';
      const proxyMode = window.__PROXY_MODE__ || 'off';
      const proxyObj = proxyMode === 'active'
        ? { on: true, local_port: 7897 }
        : proxyMode === 'no-proxy'
          ? { on: true, local_port: null }
          : { on: false, local_port: 7897 };
      switch (cmd) {
        case 'dc_vps_folder':
          return Promise.resolve({ dir: 'C:\\Users\\dev\\.ssh', config_exists: true, keys: ['id_ed25519'] });
        case 'dc_vps_starred':
          return Promise.resolve(window.__STARRED__.slice());
        case 'dc_vps_star_set':
          if (args.on) {
            if (!window.__STARRED__.includes(args.alias)) window.__STARRED__.push(args.alias);
          } else {
            window.__STARRED__ = window.__STARRED__.filter(a => a !== args.alias);
          }
          return Promise.resolve(window.__STARRED__.slice());
        case 'dc_vps_github_proxy_set':
          return Promise.resolve({ on: !!args.on, local_port: proxyMode === 'no-proxy' ? null : 7897 });
        case 'dc_vps_list':
          return Promise.resolve([
            { alias: 'hk-prod', hostname: '203.0.113.10', user: 'ubuntu', port: 22 },
            { alias: 'tokyo-gpu', hostname: '203.0.113.20', user: 'root', port: 2222 },
            { alias: 'sg-bare', hostname: '192.0.2.30', user: 'dev', port: 22 },
            { alias: 'us-down', hostname: '198.51.100.7', user: 'root', port: 22 },
          ]);
        case 'dc_vps_reach':
          return Promise.resolve([
            { alias: 'hk-prod', state: 'up', ms: 26 },
            { alias: 'tokyo-gpu', state: 'up', ms: 61 },
            { alias: 'sg-bare', state: 'up', ms: 44 },
            { alias: 'us-down', state: 'down', ms: null },
          ]);
        case 'dc_vps_active':
          return Promise.resolve(mode === 'error' ? 'us-down' : mode === 'no-ai' ? 'sg-bare' : 'hk-prod');
        case 'dc_vps_activate':
          return Promise.resolve(null);
        case 'dc_vps_probe':
          if (args.alias === 'us-down') return Promise.reject('Connection refused');
          if (args.alias === 'sg-bare') return Promise.resolve({ system: 'Debian 12 x86_64', agents: [] });
          return Promise.resolve({ system: 'Linux 6.8.0 x86_64', agents: ['claude', 'codex', 'gemini'] });
        case 'dc_vps_snapshot':
          if (mode === 'loading') return new Promise(() => {});
          if (mode === 'error' || args.alias === 'us-down') {
            return Promise.reject('root@198.51.100.7: Permission denied (publickey).');
          }
          if (mode === 'no-ai' || args.alias === 'sg-bare') {
            return Promise.resolve({
              alias: 'sg-bare',
              taken_ms: now - 15000,
              system: 'Linux 6.1.0-25 x86_64',
              home: '/home/dev',
              uptime_s: 432600,
              load: [0.08, 0.12, 0.10],
              mem: { total_kb: 2 * 1024 * 1024, used_kb: 620 * 1024 },
              disk: { total_kb: 40 * 1024 * 1024, used_kb: 11 * 1024 * 1024 },
              clis: [],
              procs: [],
              more_procs: 0,
              t3_link: null,
              github_proxy: proxyObj,
            });
          }
          return Promise.resolve({
            alias: 'hk-prod',
            taken_ms: now - 25000,
            system: 'Linux 6.8.0-45 x86_64',
            home: '/home/ubuntu',
            uptime_s: 93784,
            load: [0.42, 0.30, 0.25],
            mem: { total_kb: 4 * 1024 * 1024, used_kb: 1024 * 1024 },
            disk: { total_kb: 50 * 1024 * 1024, used_kb: 18 * 1024 * 1024 },
            clis: [
              { name: 'claude', version: '1.0.120 (Claude Code)' },
              { name: 'codex', version: 'codex-cli 0.42.0' },
              { name: 'gemini', version: 'gemini 0.14.2' },
              { name: 't3', version: 't3 v0.1.13' },
            ],
            procs: [
              { pid: 4201, kind: 'claude', elapsed_s: 185, cwd: '/srv/agent-api', cmd: 'claude -p --output-format stream-json', run: 'chat-demot1', chat: 'chat-demo', port: null },
              { pid: 4218, kind: 'codex', elapsed_s: 34, cwd: '/srv/worker', cmd: 'codex exec --json -', run: 'chat-oldert2', chat: 'chat-older', port: null },
              { pid: 3890, kind: 'gemini', elapsed_s: 740, cwd: '/home/ubuntu/notes', cmd: 'gemini --approval-mode auto_edit', run: null, chat: null, port: null },
              { pid: 1920, kind: 't3', elapsed_s: 14400, cwd: '/home/ubuntu', cmd: '/home/ubuntu/.local/bin/t3 serve --host 127.0.0.1 --port 3773 --no-browser', run: null, chat: null, port: 3773 },
            ],
            more_procs: 2,
            t3_link: { port: 3773, paired: true },
            github_proxy: proxyObj,
          });
        case 'dc_vps_ls':
          if (!args.host) {
            return Promise.resolve({
              path: 'D:\\ai_deskcontrol',
              entries: [
                { name: 'docs', kind: 'dir', size: 0, modified: now - 1800e3 },
                { name: 'windows', kind: 'dir', size: 0, modified: now - 600e3 },
                { name: 'AGENTS.md', kind: 'file', size: 4680, modified: now - 300e3 },
              ],
            });
          }
          return Promise.resolve({
            path: '/srv/agent-api',
            entries: [
              { name: 'src', kind: 'dir', size: 0, modified: now - 1200e3 },
              { name: 'Cargo.toml', kind: 'file', size: 2840, modified: now - 400e3 },
              { name: 'docker-compose.yml', kind: 'file', size: 1620, modified: now - 7200e3 },
            ],
          });
        case 'dc_transfer_list':
          return Promise.resolve([]);
        case 'dc_chat_roles':
          return Promise.resolve(['规划', '实现', '审查'].slice(0, args.n || 2));
        case 'dc_chat_focus_take':
          return Promise.resolve(null);
        case 'dc_chat_list':
          if (mode === 'no-ai') return Promise.resolve([]);
          return Promise.resolve([
            {
              id: 'chat-demo',
              title: '优化 WebSocket 心跳重连与退避策略',
              busy: true,
              created_ms: now - 180000,
              spec: {
                host: 'hk-prod',
                cwd: '/srv/agent-api',
                files: ['src/ws.rs'],
                mode: 'pipeline',
                members: [{ kind: 'claude', role: '规划' }, { kind: 'codex', role: '实现' }],
              },
            },
            {
              id: 'chat-tokyo',
              title: '排查 GPU 推理显存泄漏',
              busy: false,
              created_ms: now - 7200000,
              spec: {
                host: 'tokyo-gpu',
                cwd: '/opt/infer',
                files: [],
                mode: 'single',
                members: [{ kind: 'claude', role: '' }],
              },
            },
          ]);
        case 'dc_chat_events':
          return Promise.resolve([
            { kind: 'user', chat_id: 'chat-demo', text: '把心跳超时改为 15 秒并补单测。' },
            { kind: 'turn_start', chat_id: 'chat-demo', turn: 1, member: 0, label: 'Claude Code', stage: '规划', at: now - 120000 },
            { kind: 'event', chat_id: 'chat-demo', turn: 1, member: 0, ev: { type: 'text', delta: false, text: '已确认 `src/ws.rs` 超时常量位置，准备切到 15s 并补充退避单测。' } },
            { kind: 'event', chat_id: 'chat-demo', turn: 1, member: 0, ev: { type: 'done', ok: true, cost_usd: 0.012, duration_ms: 4800 } },
            { kind: 'turn_end', chat_id: 'chat-demo', turn: 1, member: 0, ok: true },
          ]);
        default:
          return Promise.resolve(null);
      }
    },
  },
  event: {
    listen: async (ev, cb) => { window.__TAURI_LISTENERS__[ev] = cb; return () => {}; },
  },
  webview: {
    getCurrentWebview: () => ({ onDragDropEvent: () => {} }),
  },
};
"""


def assert_dom(page, scenario, proxy_mode):
    card = page.locator("#vps-view")
    assert card.is_visible(), f"[{scenario}] #vps-view should be visible"
    active = page.locator('#hosts .host.cur[aria-current="true"]')
    assert active.count() == 1, f"[{scenario}] expected exactly one active host with aria-current=true"
    assert page.locator('#hosts .host .star.on[aria-pressed="true"]').count() == 2, "expected 2 starred hosts"
    assert page.locator('#hosts .host .star:not(.on)[aria-pressed="false"]').count() == 2, "expected 2 unstarred hosts"

    if scenario == "loading":
        assert "run" in (card.get_attribute("class") or ""), "loading card must have .run"
        assert "读取中" in card.locator(".vv-at").inner_text()
        assert card.locator("> .empty").is_visible()
    elif scenario == "error":
        assert card.locator("> .empty.bad").is_visible()
        assert card.locator('button[data-act="terminal"]').is_visible()
    elif scenario == "no-ai":
        assert card.locator("dl.vv-facts dt").count() == 5
        assert card.locator(".vv-clis .chip:not([data-cli])").inner_text() == "还没装 AI CLI"
        assert "没有 AI" in card.locator(".vv-procs .vv-sub").inner_text()
        assert "未安装" in card.locator(".vv-t3").inner_text()
    elif scenario == "rich":
        assert card.locator("dl.vv-facts dt").count() == 5
        assert card.locator(".vv-clis .chip[data-cli]").count() == 4
        assert card.locator(".vv-proc.ours").count() == 2
        assert card.locator(".vv-proc:not(.ours)").count() == 2
        assert card.locator('.vv-proc.ours button[data-act="open-chat"]').count() == 1
        assert card.locator(".vv-proc:not(.ours) .vv-src", has_text="外部").count() == 1
        assert card.locator(".vv-procs > .empty", has_text="另有 2 个未列出").is_visible()
        net = card.locator(".vv-net")
        assert net.is_visible(), "expected .vv-net GitHub proxy row"
        if proxy_mode == "off":
            assert net.get_attribute("data-on") == "0"
            assert "只在对话进行时" in net.locator(".vv-note").inner_text()
        elif proxy_mode == "no-proxy":
            assert net.get_attribute("data-on") == "1"
            assert "暂不生效" in net.locator(".vv-note").inner_text()
        elif proxy_mode == "active":
            assert net.get_attribute("data-on") == "1"
            assert "127.0.0.1:7897" in net.locator(".vv-note").inner_text()
        box = card.bounding_box()
        assert box and box["height"] <= 430, f"rich card too tall: {box}"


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
            cases = [
                ("loading", "off", "loading"),
                ("error", "off", "error"),
                ("no-ai", "off", "no-ai"),
                ("rich", "off", "rich-proxy-off"),
                ("rich", "no-proxy", "rich-proxy-noproxy"),
                ("rich", "active", "rich-proxy-active"),
            ]
            for scheme in ("dark", "light"):
                for sc, pm, tag in cases:
                    ctx = browser.new_context(viewport={"width": 1320, "height": 820}, color_scheme=scheme, device_scale_factor=2)
                    page = ctx.new_page()
                    errs = []
                    page.on("pageerror", lambda e: errs.append(f"pageerror: {e}"))
                    page.on("console", lambda m: errs.append(f"console.{m.type}: {m.text}") if m.type == "error" else None)
                    page.add_init_script(f"window.__CARD_SCENARIO__ = '{sc}'; window.__PROXY_MODE__ = '{pm}';\n" + MOCK_TEMPLATE)
                    page.goto(base + "/agentisland/console.html", wait_until="networkidle")
                    page.wait_for_timeout(450)
                    # Hover an unstarred host on the active proxy view to show ☆ + >_ together
                    if tag == "rich-proxy-active":
                        page.locator('#hosts .host[data-alias="sg-bare"]').hover()
                        page.wait_for_timeout(120)
                    try:
                        assert_dom(page, sc, pm)
                    except AssertionError as ex:
                        failures.append((f"{tag}-{scheme}", str(ex)))
                    out_png = args.out / f"vps-card-{tag}-{scheme}.png"
                    page.screenshot(path=str(out_png))
                    print(f"CAPTURED: {out_png.name} (errors={len(errs)})")
                    for e in errs:
                        print("  ERR:", e)
                        failures.append((f"{tag}-{scheme}", e))

                    if tag == "rich-proxy-active":
                        page.locator('#vps-view button[data-act="fold"]').click()
                        page.wait_for_timeout(120)
                        assert "folded" in (page.locator("#vps-view").get_attribute("class") or "")
                        assert page.locator("#vps-view dl.vv-facts").count() == 0
                        page.locator("#history-btn").click()
                        page.wait_for_timeout(150)
                        assert page.locator("#history .hscope").is_visible()
                        assert page.locator('#history .hscope button[data-act="history-scope"]').is_visible()
                        out_fold = args.out / f"vps-card-folded-history-{scheme}.png"
                        page.screenshot(path=str(out_fold))
                        print(f"CAPTURED: {out_fold.name} (errors={len(errs)})")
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
