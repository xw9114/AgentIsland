/* The VPS dock: the starred VPSes, on the screen's right edge until dragged elsewhere (docs/agentisland/vps-agents.md 4.8).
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
    const tunnels = new Set((hosts || []).filter(h => h.tunnel_only).map(h => h.alias));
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
        // SessionType none: kept for its port forwards, it runs no commands (no looks, no t3)
        tunnel: tunnels.has(alias),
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
    return rows.filter(r => r.starred && !r.tunnel && r.state !== 'down' && (r.lookedAt == null || now - r.lookedAt >= (every || LOOK_MS))).map(r => r.alias);
  }

  /** Rows shown at once before the list scrolls; half of the next one peeks out below as the hint. */
  const COMPACT_ROWS = 4;

  /**
   * Tucked into the edge strip: only a dock kept to a screen edge, and only while nothing holds it
   * out (the cursor on it, the pin, the card, the menu, a drag) and there is a VPS to show.
   */
  function shouldTuck(s) {
    return !!(s && s.edge && !s.open && !s.pinned && !s.card && !s.menu && !s.dragging && !s.empty);
  }

  /** The card's fields, checked and shaped for dc_vps_add / dc_vps_edit: {value} or {error}. */
  function cardValue(mode, f) {
    const alias = String(f.alias || '').trim();
    const hostname = String(f.hostname || '').trim();
    const user = String(f.user || '').trim() || 'root';
    const port = Number(String(f.port == null ? '' : f.port).trim() || 22);
    if (!alias) return { error: '填一个名称' };
    if (!hostname) return { error: '填 IP 或主机名' };
    if (!Number.isInteger(port) || port < 1 || port > 65535) return { error: '端口：1–65535' };
    if (mode === 'edit') return { value: { alias, hostname, user, port } };
    return { value: { alias, hostname, user, port, existing_key: String(f.key || '').trim() || null } };
  }

  const ZH = [
    [/^name: .*/, '名称只能用 1–40 个字母、数字、. _ -'],
    [/^address: .*/, 'IP / 主机名不对：填主机名或 IP 地址'],
    [/^user: .*/, '用户名不对：比如 root、ubuntu'],
    [/^port: .*/, '端口：1–65535'],
    [/^(.+) already exists; pick it as an existing key$/, '$1 已经存在，请在「密钥」里选它'],
    [/^(.+) already exists$/, '$1 已经有了，换个名称'],
    [/^(.+) shares its Host line with other names; edit the config by hand$/, '$1 和别的名字写在同一个 Host 行里，这里不能改，请手动编辑 config'],
    [/^(.+) is not in the VPS folder$/, '$1 不在 VPS 文件夹的 config 里'],
    [/^(.+) is tunnel-only \(SessionType none\): it runs no commands$/, '$1 只用来开隧道（config 里写了 SessionType none），不能在上面运行命令'],
    [/^pick a key file inside the VPS folder$/, '请选 VPS 文件夹里的密钥'],
    [/^ssh-keygen: (.*)$/, '生成密钥失败：$1'],
    [/^backup: (.*)$/, '备份 config 失败，没有改动：$1'],
  ];
  /** The backend's add/edit errors in Chinese (others as they are). */
  function zhVps(msg) {
    const m = String(msg == null ? '' : msg);
    for (const [re, to] of ZH) if (re.test(m)) return m.replace(re, to);
    return m;
  }

  const api = { dockRows, badge, factsText, lastText, dueLooks, ago, LOOK_MS, COMPACT_ROWS, shouldTuck, cardValue, zhVps };
  if (typeof module !== 'undefined' && module.exports) { module.exports = api; return; }
  if (!window.__TAURI__) return;

  // ----- the page -----
  const T = window.__TAURI__;
  const invoke = (c, a) => T.core.invoke(c, a);
  const listen = (e, f) => T.event.listen(e, f).catch(() => {});
  const $ = s => document.querySelector(s);
  const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };
  const flag = { get(k) { try { return localStorage.getItem(k) === '1'; } catch (e) { return false; } }, set(k, v) { try { localStorage.setItem(k, v ? '1' : '0'); } catch (e) { /* storage off */ } } };

  const ui = {
    starred: [], hosts: [], loaded: false, reach: {}, views: {}, chats: [], ended: {}, open: false, inside: false,
    pinned: flag.get('agentisland.dock.pinned'), menu: null,
    // Where Rust keeps it (dc_vpsdock_fit answers): not on an edge until it says so
    place: { side: 'right', edge: false },
    card: null, saving: false,
  };
  const looking = new Set();
  const CARD_DONE_MS = 2500; // a saved card says so this long, then slides back in

  function rows() { return dockRows(ui.starred, ui.hosts, ui.reach, ui.views, ui.chats, ui.ended, Date.now()); }

  function render() {
    const dock = $('#dock');
    const empty = ui.loaded && !ui.hosts.length;
    const all = rows();
    const tuck = shouldTuck({ edge: ui.place.edge, open: ui.open, pinned: ui.pinned, card: !!ui.card, menu: !!ui.menu, dragging: dragged, empty });
    // Tucked: only the strip, one segment per VPS, so their states show at a glance
    dock.hidden = tuck;
    const strip = $('#strip'); strip.hidden = !tuck; strip.textContent = '';
    if (tuck) {
      for (const r of all) { const s = el('i', 'dk-seg ' + r.state); s.title = r.alias; strip.appendChild(s); }
      fit();
      return;
    }
    const open = ui.open || ui.pinned || !!ui.card;
    dock.classList.toggle('open', open); dock.classList.toggle('pinned', ui.pinned); dock.classList.toggle('empty', empty);
    $('#add-first').hidden = !empty;
    $('#pin').setAttribute('aria-pressed', ui.pinned ? 'true' : 'false');
    $('#pin').title = ui.pinned ? '取消固定（移开鼠标后收起）' : '固定展开';
    const list = $('#rows'); list.textContent = ''; list.hidden = empty;
    $('#dock').dataset.mode = ui.starred.length ? 'starred' : 'all';
    const now = Date.now();
    for (const r of all) {
      const row = el('div', 'dk-row ' + r.state + (r.tunnel ? ' tunnel' : '')); row.dataset.alias = r.alias; row.tabIndex = 0; row.setAttribute('role', 'button');
      row.title = r.tunnel ? `${r.alias}：config 里写了 SessionType none，只用来开隧道，不能运行 t3 或读取状态。右键可以打开终端或编辑`
        : r.error ? zhVps(r.error) : `${r.alias}：点击打开它的 t3code 工作台，右键更多`;
      const dot = el('span', 'dk-dot ' + r.state);
      const b = badge(r); if (b) dot.appendChild(el('span', 'dk-badge', b));
      if (r.last && r.last.state === 'run') dot.classList.add('run');
      row.appendChild(dot);
      if (open) {
        const body = el('div', 'dk-body');
        const top = el('div', 'dk-top');
        top.append(el('span', 'dk-name', r.alias), el('span', 'dk-ms', r.tunnel ? '仅隧道' : r.state === 'down' ? '离线' : r.ms != null ? r.ms + ' ms' : ''));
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
      // A tunnel entry has no workbench: its click would only be refused
      const act = () => { if (!r.tunnel) openWorkbench(r.alias); };
      row.onclick = act;
      row.onkeydown = ev => { if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); act(); } };
      row.oncontextmenu = ev => { ev.preventDefault(); openMenu(ev.clientX, ev.clientY, r.alias); };
      list.appendChild(row);
    }
    // Compact: COMPACT_ROWS at once and half of the next peeking out, the rest a scroll away (the
    // window never outgrows the screen either)
    const first = list.firstElementChild;
    const cap = Math.max(120, screen.availHeight - 90);
    if (first && list.children.length > COMPACT_ROWS) {
      const gap = parseFloat(getComputedStyle(list).rowGap) || 0;
      list.style.maxHeight = Math.min(cap, Math.round((first.offsetHeight + gap) * (COMPACT_ROWS + 0.5))) + 'px';
    } else list.style.maxHeight = cap + 'px';
    list.style.overflowY = 'auto';
    fit();
  }

  // The window takes the page's size (Rust keeps it to its side); Rust answers with that side and
  // whether it is a screen edge, which the layout and the tucking follow
  let fitFrame = 0;
  function fit() {
    cancelAnimationFrame(fitFrame);
    fitFrame = requestAnimationFrame(() => {
      const box = $('#wrap').getBoundingClientRect();
      const menu = ui.menu ? ui.menu.getBoundingClientRect() : null;
      const w = Math.ceil(Math.max(box.right, menu ? menu.right : 0));
      const h = Math.ceil(Math.max(box.bottom, menu ? menu.bottom : 0));
      // What is drawn, as opposed to the room #wrap leaves around it for shadows: only these catch
      // the cursor (open the dock, take clicks); the rest lets clicks through to what is underneath
      const solid = ['#dock', '#strip', '#card'].map(q => $(q)).concat(ui.menu ? [ui.menu] : [])
        .filter(n => n && !n.hidden).map(n => n.getBoundingClientRect())
        .filter(r => r.width > 0 && r.height > 0).map(r => [r.left, r.top, r.width, r.height]);
      invoke('dc_vpsdock_fit', { width: w, height: h, solid }).then(p => {
        if (!p) return;
        const changed = p.side !== ui.place.side || p.edge !== ui.place.edge;
        ui.place = p;
        document.body.dataset.side = p.side;
        document.body.dataset.edge = p.edge ? 'yes' : 'no';
        if (changed) render();
      }).catch(() => {});
    });
  }

  // ----- the card: adding or editing a VPS, slid out beside the dock -----
  function cardSay(cls, text) { const m = $('#card-msg'); m.className = 'dk-card-msg ' + (cls || ''); m.textContent = text || ''; }

  async function openCard(mode, alias) {
    closeMenu();
    const f = $('#card'); const e = f.elements;
    f.reset();
    ui.card = { mode, alias: alias || null };
    $('#card-title').textContent = mode === 'edit' ? `编辑 ${alias}` : '添加 VPS';
    $('#card-save').textContent = mode === 'edit' ? '保存' : '添加';
    // The name keys stars, t3 pairings and the console's records: it is not edited here
    $('#card-alias-row').hidden = mode === 'edit';
    $('#card-key-row').hidden = mode === 'edit';
    if (mode === 'edit') {
      const h = ui.hosts.find(x => x.alias === alias) || {};
      e.hostname.value = h.hostname || ''; e.user.value = h.user || 'root'; e.port.value = h.port || 22;
    } else {
      const sel = e.key; sel.length = 1;
      try { for (const k of (await invoke('dc_vps_folder')).keys || []) sel.add(new Option(`用已有的 ${k}`, k)); } catch (err) { /* only "new key" then */ }
    }
    cardSay('', '');
    f.hidden = false; ui.open = true; render();
    // Built not to take focus: typing needs it
    invoke('dc_vpsdock_focus').catch(() => {}).finally(() => (mode === 'edit' ? e.hostname : e.alias).focus());
  }

  function closeCard() {
    if (!ui.card) return;
    ui.card = null; $('#card').hidden = true;
    if (!ui.inside) ui.open = false;
    render();
  }

  $('#card').addEventListener('submit', async ev => {
    ev.preventDefault();
    const c = ui.card;
    if (!c || ui.saving) return;
    const e = $('#card').elements;
    const v = cardValue(c.mode, { alias: c.mode === 'edit' ? c.alias : e.alias.value, hostname: e.hostname.value, user: e.user.value, port: e.port.value, key: e.key.value });
    if (v.error) { cardSay('bad', v.error); return; }
    ui.saving = true; $('#card-save').disabled = true;
    cardSay('run', c.mode === 'edit' ? '保存中…' : '添加中…');
    try {
      if (c.mode === 'edit') {
        await invoke('dc_vps_edit', { value: v.value });
        cardSay('ok', '已保存（改之前的 config 已备份）');
      } else {
        await invoke('dc_vps_add', { value: v.value });
        if (v.value.existing_key) cardSay('ok', '已添加');
        else {
          // A new key: one password, typed in the terminal this opens, puts it on the VPS
          cardSay('ok', '已添加。在弹出的终端里输一次密码，公钥就装好了');
          invoke('dc_vps_install_key', { alias: v.value.alias }).catch(err => cardSay('bad', zhVps(err)));
        }
      }
      checkReach();
      setTimeout(() => { if (ui.card === c) closeCard(); }, CARD_DONE_MS);
    } catch (err) {
      cardSay('bad', zhVps(err));
    }
    ui.saving = false; $('#card-save').disabled = false;
  });
  $('#card-close').onclick = () => closeCard();
  // Slid out: measured where it came to rest, not part-way (the solid boxes follow the drawing)
  $('#card').addEventListener('animationend', ev => { if (ev.target === $('#card')) fit(); });

  /** The tray's "添加 VPS…": taken once, whether it came before the page was there or after. */
  function takeAdd() { invoke('dc_vpsdock_take_add').then(yes => { if (yes) openCard('add'); }).catch(() => {}); }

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
    const tunnel = (ui.hosts.find(h => h.alias === alias) || {}).tunnel_only;
    if (!tunnel) item('打开 t3code 工作台', 't3', () => openWorkbench(alias));
    item('在控制台中打开（文件、状态）', 'console', () => openInConsole(alias));
    item('打开 ssh 终端', 'terminal', () => invoke('dc_vps_terminal', { alias }).catch(() => {}));
    item('编辑（IP / 用户 / 端口）…', 'edit', () => openCard('edit', alias));
    if (!tunnel) item('立即刷新', 'look', () => look(alias, true));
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
  // ----- moving it -----
  // A press that travels DRAG_PX is a drag, not a click: Rust moves the window after the cursor
  // until the button is let go (src/dc/vps_dock.rs, dc_vpsdock_drag), and the click that ends it
  // is swallowed. Buttons (star, pin, ×) never start one.
  const DRAG_PX = 5;
  let press = null;
  let dragged = false;
  $('#dock').addEventListener('pointerdown', ev => {
    dragged = false;
    press = ev.button === 0 && !ev.target.closest('button, input, select, textarea, label, .dk-menu, #card') ? { x: ev.screenX, y: ev.screenY } : null;
    if (press) ev.preventDefault(); // no text selection starting under a drag; the click still comes
  });
  window.addEventListener('pointermove', ev => {
    if (!press || dragged || Math.hypot(ev.screenX - press.x, ev.screenY - press.y) < DRAG_PX) return;
    dragged = true;
    closeMenu();
    invoke('dc_vpsdock_drag').catch(() => {});
  });
  window.addEventListener('pointerup', () => {
    // The click that ends a drag comes right after this and is swallowed while `dragged` holds;
    // then it is over, and the dock may tuck again where it was let go
    if (dragged) { invoke('dc_vpsdock_drag_end').catch(() => {}); setTimeout(() => { dragged = false; render(); }, 400); }
    press = null;
  });
  window.addEventListener('click', ev => { if (dragged) { ev.stopPropagation(); ev.preventDefault(); dragged = false; } }, true);
  $('#dock-head').addEventListener('dblclick', ev => {
    if (ev.target.closest('button')) return;
    invoke('dc_vpsdock_reset_place').catch(() => {});
  });
  $('#dock-head').title = '拖动可移到屏幕任意位置；双击回到右边缘';

  window.addEventListener('blur', closeMenu); // a click in another app reaches us only as this
  window.addEventListener('pointerdown', ev => { if (ui.menu && !ev.target.closest('.dk-menu')) closeMenu(); }, true);
  window.addEventListener('keydown', ev => { if (ev.key !== 'Escape') return; if (ui.menu) closeMenu(); else closeCard(); });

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
    else leaveTimer = setTimeout(() => { if (ui.menu || ui.card) return; ui.open = false; render(); }, 300);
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
  $('#add').onclick = () => openCard('add');
  $('#add-first').onclick = () => openCard('add');
  listen('dc://vpsdock-add', takeAdd);

  (async () => {
    await loadStars(); ui.loaded = true; await loadChats(); render();
    takeAdd();
    checkReach(); lookDue();
    setInterval(checkReach, REACH_MS);
    setInterval(lookDue, 30 * 1000); // checks which looks are due; each VPS is looked at every LOOK_MS
    setInterval(render, 60 * 1000);  // "N 分钟前" ages
  })();
})();
