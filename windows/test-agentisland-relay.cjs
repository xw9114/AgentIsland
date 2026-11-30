// [agentisland] Pure helpers of codenotch/ui/agentisland/relay.js (relay rings).
const assert = require('node:assert/strict');
const { test } = require('node:test');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const vm = require('node:vm');

const R = require('./codenotch/ui/agentisland/relay.js');

const pool = (healthy, total) => ({ id: 'relay:r1:anthropic', relay_id: 'r1', name: '自建 · Claude', mark: 'claude', glyph: 'C', healthy, total,
  snap: { status: 'ok', note: `healthy ${healthy}/${total} · 1 without usage data, counted as available`, fetched_at: 1, windows: [
    { id: 'pool', label: 'Pool remaining', used: 0.7, resets_at: null },
    { id: 'acct:2', label: 'main (rate limited)', used: 1, resets_at: 5 },
    { id: 'acct:1', label: 'backup', used: 0.4, resets_at: null },
  ] } });

test('the pool window heads a pool ring', () => {
  assert.equal(R.relayHeadline(pool(1, 2).snap).id, 'pool');
});

test('a key ring heads with its quota, else the tightest metered window, else the first', () => {
  assert.equal(R.relayHeadline({ windows: [{ id: 'rl_5h', used: 0.9 }, { id: 'quota', used: 0.1 }] }).id, 'quota');
  assert.equal(R.relayHeadline({ windows: [{ id: 'daily', used: 0.2 }, { id: 'weekly', used: 0.6 }] }).id, 'weekly');
  assert.equal(R.relayHeadline({ windows: [{ id: 'balance', amount: '$3.00', used: 0 }] }).id, 'balance');
  assert.equal(R.relayHeadline({ windows: [] }), null);
  assert.equal(R.relayHeadline(null), null);
});

test('health text and tone', () => {
  assert.deepEqual(R.healthText(pool(3, 3)), { text: '3/3', tone: 'good' });
  assert.deepEqual(R.healthText(pool(1, 3)), { text: '1/3', tone: 'warn' });
  assert.deepEqual(R.healthText(pool(0, 2)), { text: '0/2', tone: 'bad' });
  assert.deepEqual(R.healthText({ healthy: null, total: null }), { text: '', tone: '' }, 'key rings have no health');
  assert.deepEqual(R.healthText(null), { text: '', tone: '' });
});

test('Chinese labels and notes', () => {
  const s = R.localizeSnap(pool(1, 2).snap, 'zh');
  assert.equal(s.note, '健康 1/2 · 1 个账号无额度数据，按可用计');
  assert.deepEqual(s.windows.map(w => w.label), ['账号池剩余', 'main（限流）', 'backup']);
  assert.equal(R.zhNote('$37.50 left of $50.00'), '剩余 $37.50 / 共 $50.00');
  assert.equal(R.zhNote('unlimited key · spent $3.45'), '不限额 · 已用 $3.45');
  assert.equal(R.zhNote('balance $12.30'), '余额 $12.30');
  assert.equal(R.zhNote('HTTP 502: bad gateway'), 'HTTP 502: bad gateway', 'server messages stay as sent');
  assert.equal(R.zhLabel('acc (expired)'), 'acc（已过期）');
  assert.equal(R.zhLabel('acc (weird)'), 'acc (weird)', 'an unknown reason is left alone');
});

test('English keeps the snapshot as is', () => {
  const s = pool(1, 2).snap;
  assert.equal(R.localizeSnap(s, 'en'), s);
});

test('cell ids map back to relay ids', () => {
  assert.equal(R.relayIdOf('relay:r1a2b3c4:anthropic'), 'r1a2b3c4');
  assert.equal(R.relayIdOf('relay:r9'), 'r9');
  assert.equal(R.relayIdOf('claude'), '');
});

test('a relay becomes a provider on its own base', () => {
  const p = R.toProvider(pool(1, 2), 'zh');
  assert.equal(p.base, 'relay', 'never claude: its working spinner and sign-in copy stay Claude’s');
  assert.equal(p.mark, 'claude');
  assert.equal(p.snap.windows[0].label, '账号池剩余');
});

test('outside the app the script defines nothing global', () => {
  const src = readFileSync(join(__dirname, 'codenotch/ui/agentisland/relay.js'), 'utf8');
  const sandbox = { module: { exports: {} } };
  vm.runInNewContext(src, sandbox);
  assert.deepEqual(Object.keys(sandbox).sort(), ['module']);
});

test('the upstream globals relay.js wraps are still there', () => {
  const html = readFileSync(join(__dirname, 'codenotch/ui/notch.html'), 'utf8');
  for (const fn of ['providers', 'headlineOf', 'weeklyOf', 'glyphHtml', 'refreshRing', 'renderRing', 'turnReading', 'settle', 'renderCard', 'esc']) {
    assert.ok(html.includes(`\nfunction ${fn}(`), `${fn} is a top-level function declaration upstream`);
  }
  for (const v of ['glyphs', 'refreshing', 'PRESS_MAX', 'pill', 'card']) {
    assert.match(html, new RegExp(String.raw`\n(const|let) [^;\n]*\b` + v + String.raw`\b`), `${v} is a page-level binding`);
  }
});

test('the accounts group heading is translated too', () => {
  const s = R.localizeSnap({ note: '', windows: [{ id: 'acct:1', label: 'a', used: 0, group: 'Accounts' }] }, 'zh');
  assert.equal(s.windows[0].group, '上游账号');
});
