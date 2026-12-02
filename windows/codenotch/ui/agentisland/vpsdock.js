/* The VPS dock: the starred VPSes on the screen's right edge (docs/agentisland/vps-agents.md 4.8).
 * Folded it is a column of dots; under the cursor, or pinned, one card per VPS. Window size and
 * hover come from Rust (src/dc/vps_dock.rs): the page measures itself and asks for that size.
 * Pure helpers first (tested by test-agentisland-vpsdock.cjs), the page after.
 */
(function () {
  'use strict';

  const REACH_MS = 60 * 1000;     // port check (no login) of the starred VPSes
  const LOOK_MS = 5 * 60 * 1000;  // one ssh look per starred VPS (load, memory, disk, agents)
  const RECENT_MS = 30 * 60 * 1000; // a chat that ended this long ago still shows its outcome

  function pct(u) { return u && u.total_kb ? Math.round((u.used_kb / u.total_kb) * 100) : null; }

  /** "刚刚", "5 分钟前", "3 小时前". */
  function ago(ms, now) {
    const s = Math.max(0, (now - ms) / 1000);
    if (s < 60) return '刚刚';
    if (s < 3600) return Math.floor(s / 60) + ' 分钟前';
    if (s < 86400) return Math.floor(s / 3600) + ' 小时前';
    return Math.floor(s / 86400) + ' 天前';
  }

  /**
   * One row per starred VPS still in the config, in star order — or, while none is starred, one per
   * VPS in config order, so the dock is useful before any setup. `starred` on each row: only those
   * get the 5-minute ssh look; the rest show what a port check tells. Reachability, the last look
   * (load, memory, disk, agents running there), and this app's chats there (running, or how the
   * latest one ended if that was recent). `ended`: chat id → {ok, at} heard from dc://chat.
   */
  function dockRows(starred, hosts, reach, views, chats, ended, now) {
    const known = new Set((hosts || []).map(h => h.alias));
    const stars = (starred || []).filter(a => known.has(a));
    const shown = stars.length ? stars : (hosts || []).map(h => h.alias);
    return shown.map(alias => {
      const r = (reach || {})[alias];
      const v = (views || {})[alias];
      const look = v && v.data ? v.data : null;
      const mine = (chats || []).filter(c => c.spec && c.spec.host === alias);
      const running = mine.filter(c => c.busy);
      let last = null;
      if (running.length) last = { state: 'run', title: running[0].title || '（还没发消息）' };
      else {
        const done = mine.map(c => ({ c, e: (ended || {})[c.id] })).filter(x => x.e && now - x.e.at < RECENT_MS).sort((a, b) => b.e.at - a.e.at)[0];
        if (done) last = { state: done.e.ok ? 'ok' : 'bad', title: done.c.title || '（还没发消息）', at: done.e.at };
      }
      // Offline only when the port check says so; a failed look on an open port is "error"
      const state = r && r.state === 'down' ? 'down' : v && v.error ? 'err' : r && r.state === 'up' ? 'up' : 'unknown';
      return {
        alias, starred: stars.includes(alias), state, ms: r && r.ms != null ? r.ms : null,
        facts: look ? { load: look.load && look.load.length ? look.load[0] : null, mem: pct(look.mem), disk: pct(look.disk) } : null,
        agents: look ? (look.procs || []).filter(p => p.kind !== 't3').length : null,
        running: running.length,
        last,
        lookedAt: v ? v.at : null,
        error: v && v.error ? String(v.error) : '',
      };
    });
  }

  /** The folded dot's badge: agents busy there (our running chats, else agents the last look saw). */
  function badge(row) {
    const n = Math.max(row.running || 0, row.agents || 0);
    return n > 0 ? String(n) : '';
  }

  /** The card's second line: "负载 0.42 · 内存 65% · 盘 76%". */
  function factsText(f) {
    if (!f) return '';
    return [f.load != null ? `负载 ${Number(f.load).toFixed(2)}` : '', f.mem != null ? `内存 ${f.mem}%` : '', f.disk != null ? `盘 ${f.disk}%` : ''].filter(Boolean).join(' · ');
  }

  /** The card's third line: the chat running there, how the latest one ended, or the agents seen. */
  function lastText(row, now) {
    if (row.last && row.last.state === 'run') return `运行中：${row.last.title}`;
    if (row.last) return `${row.last.state === 'ok' ? '✓' : '✗'} ${row.last.title} · ${ago(row.last.at, now)}`;
    if (row.agents) return `${row.agents} 个 AI 在运行`;
    return '';
  }

  /** Which starred VPSes are due a look (the others are never logged into from here). */
  function dueLooks(rows, now, every) {
    return rows.filter(r => r.starred && r.state !== 'down' && (r.lookedAt == null || now - r.lookedAt >= (every || LOOK_MS))).map(r => r.alias);
  }

  const api = { dockRows, badge, factsText, lastText, dueLooks, ago, LOOK_MS };
  if (typeof module !== 'undefined' && module.exports) { module.exports = api; return; }
  if (!window.__TAURI__) return;

  // ----- the page -----
  const T = window.__TAURI__;
  const invoke = (c, a) => T.core.invoke(c, a);
  const listen = (e, f) => T.event.listen(e, f).catch(() => {});
  const $ = s => document.querySelector(s);
  const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };
  const flag = { get(k) { try { return localStorage.getItem(k) === '1'; } catch (e) { return false; } }, set(k, v) { try { localStorage.setItem(k, v ? '1' : '0'); } catch (e) { /* storage off */ } } };

  const ui = { starred: [], hosts: [], reach: {}, views: {}, chats: [], ended: {}, open: false, inside: false, pinned: flag.get('agentisland.dock.pinned'), menu: null };
  const looking = new Set();

  function rows() { return dockRows(ui.starred, ui.hosts, ui.reach, ui.views, ui.chats, ui.ended, Date.now()); }

  function render() {
    const dock = $('#dock');
    const open = ui.open || ui.pinned;
    dock.classList.toggle('open', open); dock.classList.toggle('pinned', ui.pinned);
    $('#pin').setAttribute('aria-pressed', ui.pinned ? 'true' : 'false');
    $('#pin').title = ui.pinned ? '取消固定（移开鼠标后收起）' : '固定展开';
    const list = $('#rows'); list.textContent = '';
    // Many VPSes: the list scrolls rather than outgrowing the screen (the window cannot)
    list.style.maxHeight = Math.max(120, screen.availHeight - 90) + 'px'; list.style.overflowY = 'auto';
    $('#dock').dataset.mode = ui.starred.length ? 'starred' : 'all';
    const now = Date.now();
    for (const r of rows()) {
      const row = el('div', 'dk-row ' + r.state); row.dataset.alias = r.alias; row.tabIndex = 0; row.setAttribute('role', 'button');
      row.title = r.error ? r.error : `${r.alias}：点击打开它的 t3code 工作台，右键更多`;
      const dot = el('span', 'dk-dot ' + r.state);
      const b = badge(r); if (b) dot.appendChild(el('span', 'dk-badge', b));
      if (r.last && r.last.state === 'run') dot.classList.add('run');
      row.appendChild(dot);
      if (open) {
        const body = el('div', 'dk-body');
        const top = el('div', 'dk-top');
        top.append(el('span', 'dk-name', r.alias), el('span', 'dk-ms', r.state === 'down' ? '离线' : r.ms != null ? r.ms + ' ms' : ''));
        body.appendChild(top);
        const f = factsText(r.facts); if (f) body.appendChild(el('div', 'dk-facts', f));
        const l = lastText(r, now); if (l) body.appendChild(el('div', 'dk-last ' + (r.last ? r.last.state : ''), l));
        if (r.error && r.state === 'err') body.appendChild(el('div', 'dk-last bad', '读取失败'));
        row.appendChild(body);
        // Starred right here, without the console
        const star = el('button', 'dk-star' + (r.starred ? ' on' : ''), r.starred ? '★' : '☆'); star.dataset.act = 'star';
        star.setAttribute('aria-pressed', r.starred ? 'true' : 'false');
        star.title = r.starred ? '取消加星' : '加星：只显示加星的 VPS，并每 5 分钟读一次负载等详情';
        star.onclick = ev => { ev.stopPropagation(); invoke('dc_vps_star_set', { alias: r.alias, on: !r.starred }).catch(() => {}); };
        row.appendChild(star);
      }
      row.onclick = () => openWorkbench(r.alias);
      row.onkeydown = ev => { if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); openWorkbench(r.alias); } };
      row.oncontextmenu = ev => { ev.preventDefault(); openMenu(ev.clientX, ev.clientY, r.alias); };
      list.appendChild(row);
    }
    fit();
  }

  // The window takes the page's size (Rust keeps it on the right edge)
  let fitFrame = 0;
  function fit() {
    cancelAnimationFrame(fitFrame);
    fitFrame = requestAnimationFrame(() => {
      const box = $('#dock').getBoundingClientRect();
      const menu = ui.menu ? ui.menu.getBoundingClientRect() : null;
      const w = Math.ceil(Math.max(box.right, menu ? menu.right : 0));
      const h = Math.ceil(Math.max(box.bottom, menu ? menu.bottom : 0));
      invoke('dc_vpsdock_fit', { width: w, height: h }).catch(() => {});
    });
  }

  /** The VPS's AI workbench: t3code's own app from it, in the t3 window (its side panel switches VPS). */
  function openWorkbench(alias) {
    closeMenu();
    invoke('dc_t3_open', { alias }).catch(e => console.error(e));
  }

  function openInConsole(alias) {
    closeMenu();
    invoke('dc_vps_activate', { alias, from: 'dock' }).then(() => invoke('dc_open_console')).catch(e => console.error(e));
  }

  function openMenu(x, y, alias) {
    closeMenu();
    const m = el('div', 'dk-menu'); m.setAttribute('role', 'menu'); m.dataset.alias = alias;
    const item = (label, act, fn) => { const b = el('button', null, label); b.dataset.act = act; b.onclick = () => { closeMenu(); fn(); }; m.appendChild(b); };
    item('打开 t3code 工作台', 't3', () => openWorkbench(alias));
    item('在控制台中打开（文件、状态）', 'console', () => openInConsole(alias));
    item('打开 ssh 终端', 'terminal', () => invoke('dc_vps_terminal', { alias }).catch(() => {}));
    item('立即刷新', 'look', () => look(alias, true));
    const starred = ui.starred.includes(alias);
    item(starred ? '取消加星' : '加星', starred ? 'unstar' : 'star', () => invoke('dc_vps_star_set', { alias, on: !starred }).catch(() => {}));
    m.style.left = '4px'; m.style.top = Math.max(4, y - 8) + 'px';
    document.body.appendChild(m); ui.menu = m; fit();
  }
  function closeMenu() {
    if (!ui.menu) return;
    ui.menu.remove(); ui.menu = null;
    // The menu kept it open; with the cursor already gone it folds now
    if (!ui.inside && ui.open) { ui.open = false; render(); } else fit();
  }
  window.addEventListener('blur', closeMenu); // a click in another app reaches us only as this
  window.addEventListener('pointerdown', ev => { if (ui.menu && !ev.target.closest('.dk-menu')) closeMenu(); }, true);
  window.addEventListener('keydown', ev => { if (ev.key === 'Escape') closeMenu(); });

  // ----- data -----
  async function loadStars() {
    try { ui.starred = await invoke('dc_vps_starred'); } catch (e) { ui.starred = []; }
    try { ui.hosts = await invoke('dc_vps_list'); } catch (e) { /* keep the last list */ }
  }
  async function loadChats() { try { ui.chats = await invoke('dc_chat_list'); } catch (e) { /* keep */ } }
  async function checkReach() {
    // The dock runs for days: a VPS added to (or removed from) the config shows up on the next round
    await loadStars();
    try { for (const r of await invoke('dc_vps_reach')) ui.reach[r.alias] = r; } catch (e) { /* keep */ }
    render();
  }
  async function look(alias, force) {
    if (looking.has(alias)) return;
    const v = ui.views[alias];
    if (!force && v && v.data && Date.now() - v.at < LOOK_MS) return;
    looking.add(alias);
    try { ui.views[alias] = { at: Date.now(), data: await invoke('dc_vps_snapshot', { alias }) }; }
    catch (e) { ui.views[alias] = { at: Date.now(), error: String(e) }; }
    looking.delete(alias); render();
  }
  // One at a time: a dock of starred VPSes should not open a burst of ssh logins
  async function lookDue() {
    for (const a of dueLooks(rows(), Date.now())) await look(a);
  }

  // ----- events -----
  let leaveTimer = 0;
  listen('dc://vpsdock-pointer', ev => {
    clearTimeout(leaveTimer);
    ui.inside = !!ev.payload;
    if (ev.payload) { if (!ui.open) { ui.open = true; render(); } }
    // A short grace, so passing over the edge does not flap it
    else leaveTimer = setTimeout(() => { if (ui.menu) return; ui.open = false; render(); }, 300);
  });
  listen('dc://vps-starred', async ev => { ui.starred = ev.payload || []; await loadStars(); render(); lookDue(); });
  listen('dc://chat', ev => {
    const e = ev.payload || {};
    if (e.kind === 'chat_end') { ui.ended[e.chat_id] = { ok: !!e.ok, at: Date.now() }; loadChats().then(render); }
    else if (e.kind === 'user') loadChats().then(render);
  });

  $('#pin').onclick = () => { ui.pinned = !ui.pinned; flag.set('agentisland.dock.pinned', ui.pinned); render(); };
  $('#refresh').onclick = () => { checkReach(); for (const a of ui.starred) look(a, true); };
  $('#hide').onclick = () => invoke('dc_vpsdock_hide').catch(() => {});

  (async () => {
    await loadStars(); await loadChats(); render();
    checkReach(); lookDue();
    setInterval(checkReach, REACH_MS);
    setInterval(lookDue, 30 * 1000); // checks which looks are due; each VPS is looked at every LOOK_MS
    setInterval(render, 60 * 1000);  // "N 分钟前" ages
  })();
})();
