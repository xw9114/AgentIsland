/* AgentIsland additions to the notch page (island-mvp Requirements 3–6).
 *
 * Loaded after notch.html's own script, so it can reach that script's globals (invoke, listen, card,
 * pill, stateSnap, renderCard, hideCard, foldAllowed, unfold, showCard, placeCard, reportHot,
 * paintPillContour, pillContour, contourStroke, esc). It wraps a few of upstream's functions instead
 * of editing them, so notch.html only gains the two lines that load this file and its stylesheet.
 *
 * The pure helpers at the top are exported for node --test (test-agentisland-island.cjs); nothing
 * below them runs outside the app.
 */
(function () {
  'use strict';

  // ---------- pure helpers ----------

  const ISLAND_STATES = ['idle', 'running', 'error', 'attention'];

  /** The pill state, defensively: anything unknown is idle. */
  function islandState(snap) {
    const s = snap && snap.island;
    return ISLAND_STATES.includes(s) ? s : 'idle';
  }

  /** Corner badge text: '' hides it, '!' marks an error with nothing unread, '9+' caps the count. */
  function badgeText(unread, island) {
    const n = Number.isFinite(unread) ? Math.max(0, Math.floor(unread)) : 0;
    if (n > 9) return '9+';
    if (n > 0) return String(n);
    return island === 'error' ? '!' : '';
  }

  /** `#RRGGBB` only; anything else falls back (the value lands in CSS). */
  function safeColor(value, fallback) {
    return /^#[0-9a-fA-F]{6}$/.test(String(value || '')) ? value : fallback;
  }

  const DEFAULT_COLORS = { idle: '#8E8E93', running: '#0A84FF', error: '#FF453A', attention: '#FF9F0A' };

  function colorVars(colors) {
    const c = colors || {};
    const out = {};
    for (const k of ISLAND_STATES) out['--ai-' + k] = safeColor(c[k], DEFAULT_COLORS[k]);
    return out;
  }

  const TEXT = {
    zh: {
      pending: (i, n) => `待审批 ${i}/${n}`,
      allow: '允许', remember: '始终允许', deny: '拒绝', reasons: '理由',
      detail: '查看完整参数', danger: '可能有破坏性',
      left: s => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')} 后回到终端审批`,
      presets: ['换个方式', '先不要执行', '这一步不需要'], custom: '自定义…',
      gone: '该请求已在别处处理或已超时', failed: '发送失败',
      error: kind => `出错：${kind}`,
      onb: {
        tag: '第一步', title: '连接 Claude Code',
        body: '连接后，岛上会显示 Claude Code 在不在干活，权限请求也能直接在这里点允许或拒绝。会在 ~/.claude/settings.json 里加上 AgentIsland 自己的 hook（先自动备份），随时可以在 设置 → 账号 里关掉。',
        connect: '连接', dismiss: '不再提示',
        done: '已连接，新开的 Claude Code 会话生效', failed: m => `连接失败：${m}`,
      },
    },
    en: {
      pending: (i, n) => `Approval ${i}/${n}`,
      allow: 'Allow', remember: 'Always allow', deny: 'Deny', reasons: 'Reason',
      detail: 'Full input', danger: 'Possibly destructive',
      left: s => `Back to the terminal in ${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`,
      presets: ['Try another way', 'Not now', 'Not needed'], custom: 'Custom…',
      gone: 'Already answered elsewhere or timed out', failed: 'Could not send',
      error: kind => `Error: ${kind}`,
      onb: {
        tag: 'Get started', title: 'Connect Claude Code',
        body: 'Once connected, the island shows whether Claude Code is working, and its permission requests can be answered right here. AgentIsland adds its own hooks to ~/.claude/settings.json (backed up first); turn them off any time in Settings → Accounts.',
        connect: 'Connect', dismiss: "Don't ask again",
        done: 'Connected. New Claude Code sessions pick it up', failed: m => `Could not connect: ${m}`,
      },
    },
  };

  function langOf(resolved) {
    return /^zh/i.test(String(resolved || '')) ? 'zh' : 'en';
  }

  function secondsLeft(expiresMs, nowMs) {
    return Math.max(0, Math.ceil((Number(expiresMs) - Number(nowMs)) / 1000));
  }

  /** What the approval section shows: the oldest request first, with its position. */
  function approvalModel(approvals, nowMs) {
    const list = Array.isArray(approvals) ? approvals : [];
    if (!list.length) return null;
    const a = list[0];
    return {
      id: String(a.id || ''),
      index: 1,
      total: list.length,
      title: String(a.title || ''),
      tool: String(a.tool_name || '?'),
      summary: String(a.summary || ''),
      subtitle: String(a.subtitle || ''),
      detail: String(a.detail || ''),
      danger: !!a.danger,
      canRemember: !!a.can_remember,
      secondsLeft: secondsLeft(a.expires_ms, nowMs),
    };
  }

  /** Which corner of the pill carries the badge: the one away from the screen edge. */
  function badgeCorner(edge) {
    switch (edge) {
      case 'top': return { x: 'right', y: 'bottom' };
      case 'bottom': return { x: 'right', y: 'top' };
      case 'left': return { x: 'right', y: 'top' };
      default: return { x: 'left', y: 'top' };
    }
  }

  /** The card has been read once it stayed open this long. */
  const SEEN_AFTER_MS = 1500;

  function needsSeen(snap) {
    return !!snap && ((snap.unread || 0) > 0 || snap.island === 'error');
  }

  /**
   * The same badge, per AI ring: {providerBase: text}. Sessions come from Claude Code (its hooks and
   * the transcript watcher), so today they all belong to the Claude ring; a session that names its
   * `provider` goes to that ring instead, which is how other agents will join once they report
   * finished turns. A ring gets the count of its unread sessions, or "!" when one ended on an error.
   */
  function ringBadges(state) {
    // No prototype: a session's provider is data, and `__proto__` must stay just a name
    const per = Object.create(null);
    for (const s of (state && Array.isArray(state.sessions)) ? state.sessions : []) {
      const p = String(s.provider || 'claude');
      const e = per[p] || (per[p] = { unread: 0, error: false });
      if (s.unread) e.unread += 1;
      if (s.state === 'error') e.error = true;
    }
    const out = {};
    for (const p in per) {
      if (p === '__proto__') continue;
      const text = badgeText(per[p].unread, per[p].error ? 'error' : 'idle');
      if (text) out[p] = text;
    }
    return out;
  }

  /** The ring a provider's badge sits on: its first cell (a second Claude account is `claude@work`). */
  function badgeCellFor(list, base) {
    const items = (Array.isArray(list) ? list : []).filter(Boolean);
    const own = items.find(x => x.base === base);
    if (own) return own.id;
    // No ring of its own (Codex used through a relay, say): the relay ring marked as that AI, else
    // the relay pool ring of its upstream platform
    const marked = items.find(x => typeof x.id === 'string' && x.id.startsWith('relay:') && x.mark === base);
    if (marked) return marked.id;
    const platform = RELAY_PLATFORM[base];
    const pool = platform && items.find(x => typeof x.id === 'string' && x.id.startsWith('relay:') && x.id.endsWith(':' + platform));
    return pool ? pool.id : null;
  }
  /** sub2api's platform names for the AIs that have rings. */
  const RELAY_PLATFORM = { claude: 'anthropic', codex: 'openai', gemini: 'gemini' };

  /**
   * Whether the card carries the first-run "connect Claude Code" section: only while the app offers
   * it (dc_onboarding) and no approval is waiting, which always comes first.
   */
  function showOnboarding(onboarding, approvals) {
    return !!(onboarding && onboarding.claude_hooks === true) && !(Array.isArray(approvals) && approvals.length);
  }

  /** How long a first-run card opened on its own stays up when the pointer never comes to it. */
  const ONBOARDING_AUTO_HIDE_MS = 15000;

  const api = { islandState, badgeText, safeColor, colorVars, langOf, approvalModel, secondsLeft, badgeCorner, needsSeen, ringBadges, badgeCellFor, showOnboarding, TEXT, DEFAULT_COLORS, SEEN_AFTER_MS, ONBOARDING_AUTO_HIDE_MS };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  if (typeof window === 'undefined' || !window.__TAURI__ || typeof card === 'undefined') return;

  // ---------- in the app ----------

  const root = document.getElementById('root');
  let snap = { island: 'idle', unread: 0, approvals: [] };
  const t = () => TEXT[langOf(snap.lang_resolved)];
  const hasApprovals = () => Array.isArray(snap.approvals) && snap.approvals.length > 0;

  // Badge: a sibling of the pill, placed on the pill's outer corner whenever the contour is painted
  const badge = document.createElement('div');
  badge.id = 'aiBadge';
  badge.setAttribute('aria-hidden', 'true');
  root.appendChild(badge);

  function placeBadge() {
    const text = badgeText(snap.unread, islandState(snap));
    badge.textContent = text;
    badge.classList.toggle('show', text !== '');
    badge.classList.toggle('alert', text === '!');
    if (!text) return;
    const folded = document.body.classList.contains('folded');
    const el = document.getElementById(folded ? 'rest' : 'pill');
    if (!el) return;
    const z = parseFloat(document.documentElement.style.zoom) || 1;
    const r = el.getBoundingClientRect();
    const corner = badgeCorner(document.body.dataset.edge || 'right');
    const x = (corner.x === 'right' ? r.right : r.left) / z;
    const y = (corner.y === 'bottom' ? r.bottom : r.top) / z;
    badge.style.left = `${x}px`;
    badge.style.top = `${y}px`;
  }

  // Snake border: our own path laid over upstream's contour stroke, so upstream's anti-aliasing
  // filters on #pillContourStroke are never fought over
  let snake = null;
  function syncSnake() {
    if (typeof pillContour === 'undefined' || !pillContour || !contourStroke) return;
    if (!snake) {
      snake = document.createElementNS(pillContour.namespaceURI, 'path');
      snake.id = 'aiSnake';
      snake.setAttribute('pathLength', '100');
      pillContour.appendChild(snake);
    }
    snake.setAttribute('d', contourStroke.getAttribute('d') || '');
    snake.setAttribute('transform', contourStroke.getAttribute('transform') || '');
  }

  // The badge again, above the AI it is about: top-right of that AI's ring
  function paintRingBadges() {
    // upstream's state listener updates stateSnap before it re-renders the rings, so read that one
    const s = (typeof stateSnap !== 'undefined' && stateSnap) || snap;
    const want = ringBadges(s);
    const list = providers();
    const targets = Object.create(null);
    for (const base in want) {
      const id = badgeCellFor(list, base);
      if (id) targets[id] = want[base];
    }
    pill.querySelectorAll('.cell').forEach(cell => {
      const wrap = cell.querySelector('.ringwrap');
      if (!wrap) return;
      const text = targets[cell.dataset.p] || '';
      let b = wrap.querySelector('.ai-ring-badge');
      if (!text) { if (b) b.remove(); return; }
      if (!b) { b = document.createElement('div'); b.className = 'ai-ring-badge'; b.setAttribute('aria-hidden', 'true'); wrap.appendChild(b); }
      b.textContent = text;
      b.classList.toggle('alert', text === '!');
    });
  }

  // A cosmetic extra: whatever goes wrong here must not stop the approval UI around it
  function safePaintRingBadges() {
    try { paintRingBadges(); } catch (e) { console.warn('[agentisland] ring badges', e); }
  }

  function applyState() {
    const island = islandState(snap);
    document.body.dataset.island = island;
    document.body.classList.toggle('ai-approval', hasApprovals() || island === 'attention');
    syncSnake();
    placeBadge();
    safePaintRingBadges();
  }

  function applyColors(colors) {
    const vars = colorVars(colors);
    for (const k in vars) document.documentElement.style.setProperty(k, vars[k]);
  }

  // ----- approval section inside the card -----

  function approvalHtml(m) {
    const tx = t();
    const reasons = tx.presets.map((p, i) => `<button class="ai-chip" data-reason="${i}">${esc(p)}</button>`).join('')
      + `<button class="ai-chip" data-reason="custom">${esc(tx.custom)}</button>`;
    return `<div class="ai-appr${m.danger ? ' danger' : ''}" data-id="${esc(m.id)}">`
      + `<div class="ai-appr-head"><span class="ai-appr-count">${esc(tx.pending(m.index, m.total))}</span>`
      + `<span class="ai-appr-title">${esc(m.title)}</span></div>`
      + `<div class="ai-appr-tool">${esc(m.tool)}${m.danger ? ` · <b>${esc(tx.danger)}</b>` : ''}</div>`
      + `<pre class="ai-appr-sum">${esc(m.summary)}</pre>`
      + (m.subtitle ? `<div class="ai-appr-sub">${esc(m.subtitle)}</div>` : '')
      + `<details class="ai-appr-detail"><summary>${esc(tx.detail)}</summary><pre>${esc(m.detail)}</pre></details>`
      + `<div class="ai-appr-btns">`
      + `<button class="ai-btn allow" data-act="allow">${esc(tx.allow)}</button>`
      + (m.canRemember ? `<button class="ai-btn remember" data-act="allow_remember">${esc(tx.remember)}</button>` : '')
      + `<button class="ai-btn deny" data-act="deny">${esc(tx.deny)}</button>`
      + `<button class="ai-btn more" data-act="reasons" title="${esc(tx.reasons)}">▾</button></div>`
      + `<div class="ai-appr-reasons">${reasons}</div>`
      + `<div class="ai-appr-left">${esc(tx.left(m.secondsLeft))}</div>`
      + `<div class="ai-appr-msg"></div></div>`;
  }

  function decide(section, action, message) {
    const id = section.dataset.id;
    section.querySelectorAll('button').forEach(b => { b.disabled = true; });
    invoke('dc_approval_decide', { id, action, message: message || null })
      .then(ok => { if (!ok) section.querySelector('.ai-appr-msg').textContent = t().gone; })
      .catch(() => {
        section.querySelector('.ai-appr-msg').textContent = t().failed;
        section.querySelectorAll('button').forEach(b => { b.disabled = false; });
      });
  }

  function wireApproval(section) {
    section.addEventListener('click', e => {
      const b = e.target.closest('button');
      if (!b || b.disabled) return;
      e.stopPropagation();
      if (b.dataset.act === 'reasons') { section.classList.toggle('reasons-open'); placeCard(); reportHot(); return; }
      if (b.dataset.act) { decide(section, b.dataset.act); return; }
      if (b.dataset.reason === 'custom') { invoke('dc_approval_reason_window', { id: section.dataset.id }).catch(() => {}); return; }
      if (b.dataset.reason !== undefined) decide(section, 'deny', t().presets[Number(b.dataset.reason)]);
    });
    // Opening the details changes the card's height: re-place it and its hot rectangle
    const d = section.querySelector('details');
    if (d) d.addEventListener('toggle', () => { placeCard(); reportHot(); });
  }

  function injectApproval() {
    const c = document.getElementById('card');
    // [data-id]: the first-run section borrows .ai-appr for its look but is not an approval
    const old = c.querySelector('.ai-appr[data-id]');
    if (old) old.remove();
    const m = approvalModel(snap.approvals, Date.now());
    if (!m) return;
    const tmp = document.createElement('div');
    tmp.innerHTML = approvalHtml(m);
    const section = tmp.firstElementChild;
    c.insertBefore(section, c.firstChild);
    wireApproval(section);
  }

  // ----- first run: offer to connect Claude Code -----

  let onboarding = { claude_hooks: false };
  let onboardingTimer = null;

  function onboardingHtml() {
    const o = t().onb;
    return `<div class="ai-appr ai-onb">`
      + `<div class="ai-appr-head"><span class="ai-appr-count">${esc(o.tag)}</span></div>`
      + `<div class="ai-appr-tool">${esc(o.title)}</div>`
      + `<div class="ai-appr-sub">${esc(o.body)}</div>`
      + `<div class="ai-appr-btns">`
      + `<button class="ai-btn allow" data-onb="connect">${esc(o.connect)}</button>`
      + `<button class="ai-btn ai-onb-dismiss" data-onb="dismiss">${esc(o.dismiss)}</button></div>`
      + `<div class="ai-appr-msg"></div></div>`;
  }

  function dropOnboarding() {
    onboarding = { claude_hooks: false };
    clearTimeout(onboardingTimer);
    const el = document.querySelector('#card .ai-onb');
    if (el) el.remove();
    placeCard();
    reportHot();
  }

  function answerOnboarding(section, connect) {
    const msg = section.querySelector('.ai-appr-msg');
    section.querySelectorAll('button').forEach(b => { b.disabled = true; });
    invoke('dc_onboarding_hooks', { connect })
      .then(() => {
        if (!connect) { dropOnboarding(); return; }
        msg.classList.add('ok');
        msg.textContent = t().onb.done;
        setTimeout(dropOnboarding, 2500);
      })
      .catch(e => {
        msg.textContent = t().onb.failed(String(e));
        section.querySelectorAll('button').forEach(b => { b.disabled = false; });
      });
  }

  function injectOnboarding() {
    const c = document.getElementById('card');
    const old = c.querySelector('.ai-onb');
    if (old) old.remove();
    if (!showOnboarding(onboarding, snap.approvals)) return;
    const tmp = document.createElement('div');
    tmp.innerHTML = onboardingHtml();
    const section = tmp.firstElementChild;
    c.insertBefore(section, c.firstChild);
    section.addEventListener('click', e => {
      const b = e.target.closest('button[data-onb]');
      if (!b || b.disabled) return;
      e.stopPropagation();
      answerOnboarding(section, b.dataset.onb === 'connect');
    });
  }

  // Countdown: rewritten in place once a second while a card is up, never re-rendering the card
  setInterval(() => {
    const el = document.querySelector('#card .ai-appr-left');
    const m = approvalModel(snap.approvals, Date.now());
    if (el && m) el.textContent = t().left(m.secondsLeft);
  }, 1000);

  // ----- wrapping upstream -----

  // Rings are rebuilt when providers come and go: put the per-ring badges back every time
  const origRenderRing = renderRing;
  renderRing = function () {
    origRenderRing.apply(this, arguments);
    safePaintRingBadges();
  };

  const origRenderCard = renderCard;
  renderCard = function () {
    origRenderCard.apply(this, arguments);
    injectApproval();
    injectOnboarding();
    if (hasApprovals() || showOnboarding(onboarding, snap.approvals)) { placeCard(); reportHot(); }
  };

  // While a request waits, the card stays open and the notch stays unfolded
  const origHideCard = hideCard;
  hideCard = function () {
    if (hasApprovals()) return;
    clearTimeout(seenTimer);
    origHideCard.apply(this, arguments);
  };
  const origFoldAllowed = foldAllowed;
  foldAllowed = function () {
    return !hasApprovals() && origFoldAllowed.apply(this, arguments);
  };

  const origPaint = paintPillContour;
  paintPillContour = function () {
    origPaint.apply(this, arguments);
    syncSnake();
    placeBadge();
  };

  // Seen: the card stayed open SEEN_AFTER_MS
  let seenTimer = null;
  const origShowCard = showCard;
  showCard = function () {
    origShowCard.apply(this, arguments);
    clearTimeout(seenTimer);
    seenTimer = setTimeout(() => {
      if (card.classList.contains('show') && needsSeen(snap)) invoke('dc_island_seen').catch(() => {});
    }, SEEN_AFTER_MS);
  };

  let lastIds = '';
  function onState(s) {
    if (!s) return;
    snap = s;
    applyState();
    const ids = (s.approvals || []).map(a => a.id).join(',');
    const arrived = ids && ids !== lastIds && (s.approvals || []).some(a => !lastIds.includes(a.id));
    lastIds = ids;
    if (arrived) {
      // A new request: open the notch and its card, as if the pointer had come to it
      unfold();
      showCard();
    } else if (card.classList.contains('show')) {
      injectApproval();
      injectOnboarding();
      placeCard();
      reportHot();
    } else if (!hasApprovals()) {
      scheduleFold();
    }
  }

  listen('state', e => onState(e.payload)).catch(() => {});
  invoke('get_state').then(onState).catch(() => {});
  // First run: open the card once, a moment after launch, so the offer is seen without hunting for it.
  // It folds away again on its own if the pointer never comes to it.
  invoke('dc_onboarding').then(v => {
    onboarding = v || onboarding;
    if (!showOnboarding(onboarding, snap.approvals)) return;
    if (card.classList.contains('show')) { injectOnboarding(); placeCard(); reportHot(); return; }
    setTimeout(() => {
      if (!showOnboarding(onboarding, snap.approvals) || card.classList.contains('show')) return;
      unfold();
      showCard();
      onboardingTimer = setTimeout(() => {
        if (card.classList.contains('show') && !card.matches(':hover') && !hasApprovals()) { hideCard(); scheduleFold(); }
      }, ONBOARDING_AUTO_HIDE_MS);
    }, 2500);
  }).catch(() => {});
  invoke('dc_get_island_settings').then(v => applyColors(v && v.island_colors)).catch(() => applyColors(null));
  listen('dc://island/settings', e => applyColors(e.payload && e.payload.island_colors)).catch(() => {});
  window.addEventListener('resize', placeBadge);
})();
