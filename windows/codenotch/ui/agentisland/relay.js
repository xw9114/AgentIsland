/* AgentIsland relay rings: a relay's key balance, or one ring per upstream platform of one's own
 * sub2api showing the account pool's real remaining capacity (healthy/total inside the ring on hover).
 *
 * Loaded after notch.html's script and island.js. Like island.js it wraps upstream globals rather
 * than editing them: providers() gains the relay rings, headlineOf/weeklyOf/glyphHtml learn the
 * 'relay' base, refreshRing() sends relay clicks to dc_relay_refresh, and renderRing() is followed
 * by the health overlay. Pure helpers are exported for node --test (test-agentisland-relay.cjs).
 */
(function () {
  'use strict';

  // ---------- pure helpers ----------

  const ZH_LABELS = {
    'Pool remaining': '账号池剩余', 'Quota': '额度', 'Spent': '已用', 'Balance': '余额',
    'Daily': '每日', 'Weekly': '每周', 'Monthly': '每月', 'Unmetered': '不限额', 'Accounts': '上游账号',
    '5h limit': '5 小时限额', '1d limit': '1 天限额', '7d limit': '7 天限额',
  };
  const ZH_REASONS = {
    'rate limited': '限流', 'error': '错误', 'disabled': '停用', 'overloaded': '过载', 'paused': '暂停调度',
    'expired': '已过期', 'not schedulable': '不可调度', 'inactive': '未激活', 'no usage data': '无额度数据',
  };
  const ZH_NOTES = [
    [/^healthy (\d+)\/(\d+)/, (m, h, t) => `健康 ${h}/${t}`],
    [/ · (\d+) without usage data, counted as available/, (m, n) => ` · ${n} 个账号无额度数据，按可用计`],
    [/^(\S+) left of (\S+)/, (m, a, b) => `剩余 ${a} / 共 ${b}`],
    [/^unlimited key · spent (\S+)/, (m, a) => `不限额 · 已用 ${a}`],
    [/^balance (\S+)/, (m, a) => `余额 ${a}`],
    [/^no key saved$/, () => '未保存密钥'],
    [/^no upstream accounts$/, () => '没有上游账号'],
  ];

  function zhLabel(label) {
    const s = String(label || '');
    if (ZH_LABELS[s]) return ZH_LABELS[s];
    // "account (reason)" rows of a pool card
    return s.replace(/ \(([a-z ]+)\)$/, (m, r) => (ZH_REASONS[r] ? `（${ZH_REASONS[r]}）` : m));
  }

  function zhNote(note) {
    let s = String(note || '');
    for (const [re, f] of ZH_NOTES) s = s.replace(re, f);
    return s;
  }

  /** A copy of a relay snapshot in the UI language (Rust writes English). */
  function localizeSnap(snap, lang) {
    if (!snap || lang !== 'zh') return snap;
    return Object.assign({}, snap, {
      note: zhNote(snap.note),
      windows: (snap.windows || []).map(w => Object.assign({}, w, { label: zhLabel(w.label) }, w.group ? { group: zhLabel(w.group) } : {})),
    });
  }

  /** The window a relay ring shows: the pool, else the key quota, else the tightest metered one. */
  function relayHeadline(snap) {
    const ws = (snap && snap.windows) || [];
    if (!ws.length) return null;
    const by = id => ws.find(w => w.id === id);
    const metered = ws.filter(w => w.count == null && w.amount == null);
    return by('pool') || by('quota') || metered.reduce((a, b) => (!a || b.used > a.used ? b : a), null) || ws[0];
  }

  /** "healthy/total" for a pool ring, '' for a key ring; the tone says how worried to be. */
  function healthText(ring) {
    if (!ring || ring.healthy == null || ring.total == null) return { text: '', tone: '' };
    const tone = ring.healthy === 0 ? 'bad' : ring.healthy < ring.total ? 'warn' : 'good';
    return { text: `${ring.healthy}/${ring.total}`, tone };
  }

  /** Ring cell id → relay id ('relay:r1a2b3c4:anthropic' → 'r1a2b3c4'). */
  function relayIdOf(cellId) {
    const m = /^relay:([^:]+)/.exec(String(cellId || ''));
    return m ? m[1] : '';
  }

  function toProvider(ring, lang) {
    return {
      id: ring.id, base: 'relay', name: ring.name, glyph: ring.glyph || 'R', mark: ring.mark || '',
      snap: localizeSnap(ring.snap, lang), relay: ring,
    };
  }

  const api = { localizeSnap, relayHeadline, healthText, relayIdOf, toProvider, zhLabel, zhNote };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  if (typeof window === 'undefined' || !window.__TAURI__ || typeof providers === 'undefined') return;

  // ---------- in the app ----------

  let rings = [];
  const lang = () => (/^zh/i.test(String((typeof stateSnap !== 'undefined' && stateSnap.lang_resolved) || '')) ? 'zh' : 'en');

  const origProviders = providers;
  providers = function () {
    return origProviders.apply(this, arguments).concat(rings.map(r => toProvider(r, lang())));
  };

  const origHeadline = headlineOf;
  headlineOf = function (snap, id) {
    return id === 'relay' ? relayHeadline(snap) : origHeadline.apply(this, arguments);
  };

  const origWeekly = weeklyOf;
  weeklyOf = function (snap, id) {
    return id === 'relay' ? null : origWeekly.apply(this, arguments);
  };

  // A relay ring borrows a provider's mark (claude, codex, gemini…) or shows its letter
  const origGlyph = glyphHtml;
  glyphHtml = function (p, small) {
    if (p && p.base === 'relay') {
      if (p.mark && glyphs[p.mark]) return origGlyph.call(this, Object.assign({}, p, { base: p.mark }), small);
      return small ? '' : esc(p.glyph);
    }
    return origGlyph.apply(this, arguments);
  };

  // A click on a relay ring re-reads that relay; the press settles when its rings come back
  const origRefresh = refreshRing;
  refreshRing = function (id) {
    if (!String(id).startsWith('relay:')) return origRefresh.apply(this, arguments);
    if (refreshing[id]) return;
    refreshing[id] = { at: Date.now(), timer: setTimeout(() => settle(id), PRESS_MAX) };
    renderRing();
    turnReading(id);
    invoke('dc_relay_refresh', { id: relayIdOf(id) }).then(started => { if (!started) settle(id); }).catch(() => settle(id));
  };

  // Healthy/total inside a pool ring, shown while the pointer is on the ring
  function paintHealth() {
    for (const r of rings) {
      const cell = pill.querySelector(`.cell[data-p="${CSS.escape(r.id)}"] .ringwrap`);
      if (!cell) continue;
      const h = healthText(r);
      let el = cell.querySelector('.ai-health');
      if (!h.text) { if (el) el.remove(); continue; }
      if (!el) { el = document.createElement('div'); el.className = 'ai-health'; cell.appendChild(el); }
      el.textContent = h.text;
      el.dataset.tone = h.tone;
      el.title = lang() === 'zh' ? `健康账号 ${h.text}` : `healthy accounts ${h.text}`;
    }
  }
  const origRender = renderRing;
  renderRing = function () {
    origRender.apply(this, arguments);
    paintHealth();
  };

  function onRings(list) {
    rings = Array.isArray(list) ? list : [];
    for (const r of rings) if (refreshing[r.id]) settle(r.id);
    renderRing();
    if (card.classList.contains('show')) renderCard();
  }

  listen('dc://relays', e => onRings(e.payload)).catch(() => {});
  invoke('dc_relay_rings').then(onRings).catch(() => {});
})();
