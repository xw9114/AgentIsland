// [agentisland] Pure helpers of codenotch/ui/agentisland/island.js (island-mvp Requirements 3, 5, 6).
const assert = require('node:assert/strict');
const { test } = require('node:test');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const vm = require('node:vm');

const I = require('./codenotch/ui/agentisland/island.js');

test('island state is one of four, unknown is idle', () => {
  for (const s of ['idle', 'running', 'error', 'attention']) assert.equal(I.islandState({ island: s }), s);
  assert.equal(I.islandState({ island: 'done' }), 'idle');
  assert.equal(I.islandState(null), 'idle');
  assert.equal(I.islandState({}), 'idle');
});

test('badge shows counts, caps at 9+, and ! for an error with nothing unread', () => {
  assert.equal(I.badgeText(0, 'idle'), '');
  assert.equal(I.badgeText(1, 'idle'), '1');
  assert.equal(I.badgeText(9, 'running'), '9');
  assert.equal(I.badgeText(10, 'idle'), '9+');
  assert.equal(I.badgeText(250, 'idle'), '9+');
  assert.equal(I.badgeText(0, 'error'), '!');
  assert.equal(I.badgeText(2, 'error'), '2', 'a count wins over the error mark');
  assert.equal(I.badgeText(-3, 'idle'), '');
  assert.equal(I.badgeText(NaN, 'idle'), '');
  assert.equal(I.badgeText(undefined, 'error'), '!');
});

test('colours accept #RRGGBB only and fall back per state', () => {
  assert.equal(I.safeColor('#0a84ff', '#000000'), '#0a84ff');
  for (const bad of ['red', '#fff', '#12345g', '#0A84FF;}body{x', '', null, undefined]) {
    assert.equal(I.safeColor(bad, '#000000'), '#000000', String(bad));
  }
  const v = I.colorVars({ running: '#123456', error: 'nope' });
  assert.equal(v['--ai-running'], '#123456');
  assert.equal(v['--ai-error'], I.DEFAULT_COLORS.error);
  assert.equal(v['--ai-idle'], I.DEFAULT_COLORS.idle);
  assert.deepEqual(Object.keys(I.colorVars(null)).sort(), ['--ai-attention', '--ai-error', '--ai-idle', '--ai-running']);
});

test('language: any zh variant is Chinese, everything else English', () => {
  for (const l of ['zh', 'zh-Hant', 'zh-CN', 'ZH']) assert.equal(I.langOf(l), 'zh');
  for (const l of ['en', 'ja', '', null, undefined]) assert.equal(I.langOf(l), 'en');
  assert.deepEqual(Object.keys(I.TEXT.zh).sort(), Object.keys(I.TEXT.en).sort(), 'both languages have every string');
  assert.equal(I.TEXT.zh.presets.length, I.TEXT.en.presets.length);
});

test('approval model: oldest first, position, countdown, defaults', () => {
  assert.equal(I.approvalModel([], 0), null);
  assert.equal(I.approvalModel(null, 0), null);
  const m = I.approvalModel([
    { id: 'a', title: 'proj · 1234', tool_name: 'Bash', summary: 'npm test', subtitle: 'Run tests', detail: '{}', danger: false, can_remember: true, expires_ms: 61_500 },
    { id: 'b', tool_name: 'Edit', expires_ms: 99_000 },
  ], 0);
  assert.equal(m.id, 'a');
  assert.equal(m.index, 1);
  assert.equal(m.total, 2);
  assert.equal(m.secondsLeft, 62);
  assert.equal(m.canRemember, true);
  const bare = I.approvalModel([{ expires_ms: 0 }], 5_000);
  assert.equal(bare.tool, '?');
  assert.equal(bare.secondsLeft, 0, 'never negative');
  assert.equal(bare.danger, false);
});

test('countdown text reads m:ss', () => {
  assert.match(I.TEXT.zh.left(125), /2:05/);
  assert.match(I.TEXT.en.left(9), /0:09/);
});

test('badge corner is the one away from the screen edge', () => {
  assert.deepEqual(I.badgeCorner('top'), { x: 'right', y: 'bottom' });
  assert.deepEqual(I.badgeCorner('bottom'), { x: 'right', y: 'top' });
  assert.deepEqual(I.badgeCorner('left'), { x: 'right', y: 'top' });
  assert.deepEqual(I.badgeCorner('right'), { x: 'left', y: 'top' });
  assert.deepEqual(I.badgeCorner(undefined), { x: 'left', y: 'top' });
});

test('seen is only reported when there is something to clear', () => {
  assert.equal(I.needsSeen({ unread: 0, island: 'idle' }), false);
  assert.equal(I.needsSeen({ unread: 2, island: 'idle' }), true);
  assert.equal(I.needsSeen({ unread: 0, island: 'error' }), true);
  assert.equal(I.needsSeen(null), false);
});

test('outside the app the script defines nothing global and touches no DOM', () => {
  const src = readFileSync(join(__dirname, 'codenotch/ui/agentisland/island.js'), 'utf8');
  const sandbox = { module: { exports: {} } };
  vm.runInNewContext(src, sandbox);
  assert.equal(typeof sandbox.module.exports.badgeText, 'function');
  assert.deepEqual(Object.keys(sandbox).sort(), ['module']);
});

test('upstream pages stay untouched; the build injects our files', () => {
  const html = readFileSync(join(__dirname, 'codenotch/ui/notch.html'), 'utf8');
  assert.ok(!html.includes('agentisland/'), 'ui/notch.html is byte-identical to upstream');
  const rebrand = readFileSync(join(__dirname, 'codenotch/build/rebrand.rs'), 'utf8');
  for (const f of ['agentisland/island.js', 'agentisland/island.css', 'agentisland/settings-ext.js', 'agentisland/settings-relay.js', 'agentisland/settings-vps.js']) {
    assert.ok(rebrand.includes(f), `build/rebrand.rs injects ${f}`);
  }
});

test('the upstream globals island.js wraps are still there', () => {
  const html = readFileSync(join(__dirname, 'codenotch/ui/notch.html'), 'utf8');
  // Re-assignable from a later classic script: top-level function declarations
  for (const fn of ['renderRing', 'providers', 'renderCard', 'hideCard', 'showCard', 'foldAllowed', 'paintPillContour', 'placeCard', 'reportHot', 'unfold', 'scheduleFold', 'esc']) {
    assert.ok(html.includes(`\nfunction ${fn}(`), `${fn} is a top-level function declaration upstream`);
  }
  for (const v of ['card', 'stateSnap', 'pillContour', 'contourStroke']) {
    assert.match(html, new RegExp('\\n(const|let) [^;\\n]*\\b' + v + '\\b'), `${v} is a page-level binding`);
  }
});

test('ring spacing: wider up to five rings, upstream 14 px from six on', () => {
  const css = readFileSync(join(__dirname, 'codenotch/ui/agentisland/island.css'), 'utf8');
  assert.match(css, /#pill\{gap:24px\}/, 'up to five rings are 24 px apart');
  // six .cell siblings in a chain: only ring cells count, other children of the pill do not
  assert.match(css, /#pill:has\(> \.cell ~ \.cell ~ \.cell ~ \.cell ~ \.cell ~ \.cell\)\{gap:14px\}/,
    'six or more fall back to upstream spacing so the row fits the 650 px window');
  // The budget the comment promises: five 44 px cells, 24 px gaps, 18 px padding each side,
  // 38.7 px fillets at both ends and the 28.5 px settings orb must fit the flat window.
  const five = 5 * 44 + 4 * 24 + 2 * 18 + 2 * 38.7 + 28.5;
  assert.ok(five <= 650, `five rings need ${five} px`);
});

test('per-ring badges: Claude sessions badge the Claude ring', () => {
  const s = st => ({ sessions: st });
  assert.deepEqual(I.ringBadges(s([])), {});
  assert.deepEqual(I.ringBadges(s([{ state: 'idle', unread: true }, { state: 'running', unread: true }])), { claude: '2' });
  assert.deepEqual(I.ringBadges(s([{ state: 'error', unread: false }])), { claude: '!' });
  assert.deepEqual(I.ringBadges(s([{ state: 'error', unread: true }])), { claude: '1' }, 'a count wins over the error mark');
  assert.deepEqual(I.ringBadges(s(Array.from({ length: 12 }, () => ({ state: 'done', unread: true })))), { claude: '9+' });
  assert.deepEqual(I.ringBadges(s([{ state: 'running', unread: false }])), {}, 'nothing to see: no badge');
  // a session that names its agent badges that agent's ring
  assert.deepEqual(I.ringBadges(s([{ provider: 'codex', state: 'done', unread: true }, { state: 'done', unread: true }])), { codex: '1', claude: '1' });
  assert.deepEqual(I.ringBadges(null), {});
});

test('the badge sits on the first ring of that AI', () => {
  const list = [{ id: 'codex', base: 'codex' }, { id: 'claude', base: 'claude' }, { id: 'claude@work', base: 'claude' }, { id: 'relay:r1:anthropic', base: 'relay' }];
  assert.equal(I.badgeCellFor(list, 'claude'), 'claude');
  assert.equal(I.badgeCellFor([{ id: 'claude@home', base: 'claude' }], 'claude'), 'claude@home', 'whatever the first Claude account is called');
  assert.equal(I.badgeCellFor(list, 'gemini'), null, 'no ring and no relay for it: no badge');
  assert.equal(I.badgeCellFor(null, 'claude'), null);
  // No ring of its own: a relay ring takes the badge
  const relays = [{ id: 'claude', base: 'claude' }, { id: 'relay:r1', base: 'relay', mark: 'codex' }, { id: 'relay:r2:openai', base: 'relay' }, { id: 'relay:r2:gemini', base: 'relay' }];
  assert.equal(I.badgeCellFor(relays, 'codex'), 'relay:r1', 'the relay marked Codex first');
  assert.equal(I.badgeCellFor(relays.filter(x => x.id !== 'relay:r1'), 'codex'), 'relay:r2:openai', 'else the OpenAI pool');
  assert.equal(I.badgeCellFor(relays, 'gemini'), 'relay:r2:gemini');
  assert.equal(I.badgeCellFor(relays, 'claude'), 'claude', 'an own ring always wins');
  assert.equal(I.badgeCellFor([{ id: 'relay:r3:openai', base: 'relay' }], 'grok'), null);
});

test('a provider named __proto__ cannot pollute Object.prototype', () => {
  const out = I.ringBadges({ sessions: [{ provider: '__proto__', unread: true }, { provider: 'constructor', unread: true }] });
  assert.equal(({}).unread, undefined);
  assert.equal(Object.prototype.hasOwnProperty.call(out, '__proto__'), false);
  assert.equal(out.constructor, '1');
});

test('the first-run "connect Claude Code" section shows only while offered and nothing waits for approval', () => {
  assert.equal(I.showOnboarding({ claude_hooks: true }, []), true);
  assert.equal(I.showOnboarding({ claude_hooks: true }, null), true);
  assert.equal(I.showOnboarding({ claude_hooks: false }, []), false);
  assert.equal(I.showOnboarding(null, []), false, 'before dc_onboarding answers');
  assert.equal(I.showOnboarding({ claude_hooks: 'yes' }, []), false, 'only a real true');
  assert.equal(I.showOnboarding({ claude_hooks: true }, [{ id: 'a1' }]), false, 'an approval always comes first');
});

test('the first-run section is written in both languages, with the same keys', () => {
  const zh = I.TEXT.zh.onb, en = I.TEXT.en.onb;
  assert.deepEqual(Object.keys(zh).sort(), Object.keys(en).sort());
  for (const o of [zh, en]) {
    for (const k of ['tag', 'title', 'body', 'connect', 'dismiss', 'done']) assert.ok(typeof o[k] === 'string' && o[k].length, k);
    assert.match(o.failed('boom'), /boom/);
  }
  assert.ok(I.ONBOARDING_AUTO_HIDE_MS >= 5000, 'long enough to read');
});
