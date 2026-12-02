// [agentisland] Pure helpers of codenotch/ui/agentisland/vpsdock.js (the VPS dock on the right edge).
const assert = require('node:assert/strict');
const { test } = require('node:test');

const D = require('./codenotch/ui/agentisland/vpsdock.js');

const NOW = 1_800_000_000_000;
const hosts = [{ alias: 'cn' }, { alias: 'sg' }, { alias: 'jp' }, { alias: 'us' }];
const look = (over) => ({ at: NOW - 60_000, data: { alias: 'x', load: [0.42, 0.3, 0.2], mem: { total_kb: 4000, used_kb: 2600 }, disk: { total_kb: 100, used_kb: 76 }, procs: [], ...over } });

test('rows follow the stars, skipping VPSes gone from the config', () => {
  const rows = D.dockRows(['sg', 'gone', 'cn'], hosts, {}, {});
  assert.deepEqual(rows.map(r => r.alias), ['sg', 'cn'], 'star order, not config order');
  assert.ok(rows.every(r => r.starred));
});

test('with nothing starred the dock shows every VPS, so it is useful before any setup', () => {
  for (const none of [[], null, ['gone']]) {
    const rows = D.dockRows(none, hosts, {}, {});
    assert.deepEqual(rows.map(r => r.alias), ['cn', 'sg', 'jp', 'us'], 'config order');
    assert.ok(rows.every(r => !r.starred));
  }
  assert.deepEqual(D.dueLooks(D.dockRows([], hosts, {}, {}), NOW), [], 'no ssh look for a VPS nobody starred');
});

test('a row reads reachability and the last look', () => {
  const reach = { cn: { state: 'up', ms: 35 }, sg: { state: 'down' }, jp: { state: 'up', ms: 80 }, us: { state: 'unknown' } };
  const views = {
    cn: look({ procs: [{ kind: 'codex' }, { kind: 'claude' }, { kind: 't3' }] }),
    jp: { at: NOW - 1000, error: 'Permission denied (publickey)' },
  };
  const [cn, sg, jp, us] = D.dockRows(['cn', 'sg', 'jp', 'us'], hosts, reach, views);

  assert.deepEqual([cn.state, cn.ms, cn.facts, cn.agents], ['up', 35, { load: 0.42, mem: 65, disk: 76 }, 2], 't3 serve is not counted as an agent');
  assert.equal(D.badge(cn), '2');
  assert.equal(D.factsText(cn.facts), '负载 0.42 · 内存 65% · 盘 76%');
  assert.equal(D.lastText(cn), '2 个 AI 在运行');

  assert.deepEqual([sg.state, sg.facts, D.badge(sg), D.lastText(sg)], ['down', null, '', ''], 'offline, never looked at');
  assert.equal(jp.state, 'err', 'the port answers but the look failed');
  assert.match(jp.error, /publickey/);

  assert.equal(us.state, 'unknown');
});

test('a look tells how many agents run there', () => {
  const [r] = D.dockRows(['cn'], hosts, {}, { cn: look({ procs: [{ kind: 'claude' }] }) });
  assert.equal(D.lastText(r), '1 个 AI 在运行');
  assert.equal(D.badge(r), '1');
});

test('looks fall due every five minutes, never for an offline VPS', () => {
  const rows = [
    { alias: 'a', starred: true, state: 'up', lookedAt: null },
    { alias: 'b', starred: true, state: 'up', lookedAt: NOW - D.LOOK_MS },
    { alias: 'c', starred: true, state: 'up', lookedAt: NOW - 60_000 },
    { alias: 'd', starred: true, state: 'down', lookedAt: null },
    { alias: 'e', starred: true, state: 'err', lookedAt: NOW - D.LOOK_MS - 1 },
    { alias: 'f', starred: false, state: 'up', lookedAt: null },
  ];
  assert.deepEqual(D.dueLooks(rows, NOW), ['a', 'b', 'e'], 'unstarred f is never looked at');
});

test('small texts', () => {
  assert.equal(D.factsText(null), '');
  assert.equal(D.factsText({ load: null, mem: 10, disk: null }), '内存 10%');
  assert.equal(D.lastText({ agents: 0 }), '');
});

test('the dock tucks into its edge strip only when kept to an edge and nothing holds it out', () => {
  const at = { edge: true };
  assert.equal(D.shouldTuck(at), true);
  for (const k of ['open', 'pinned', 'card', 'menu', 'dragging', 'empty']) {
    assert.equal(D.shouldTuck({ ...at, [k]: true }), false, `${k} keeps it out`);
  }
  assert.equal(D.shouldTuck({ edge: false }), false, 'a floating dock folds to its dots instead');
  assert.equal(D.shouldTuck(null), false);
  assert.equal(D.COMPACT_ROWS, 4);
});

test('the add / edit card checks and shapes its fields', () => {
  assert.deepEqual(D.cardValue('add', { alias: ' sg ', hostname: ' 192.0.2.7 ', user: '', port: '', key: '' }),
    { value: { alias: 'sg', hostname: '192.0.2.7', user: 'root', port: 22, existing_key: null } }, 'root and 22 by default');
  assert.deepEqual(D.cardValue('add', { alias: 'sg', hostname: 'h', user: 'ubuntu', port: '2222', key: 'id_ed25519' }).value.existing_key, 'id_ed25519');
  assert.deepEqual(D.cardValue('edit', { alias: 'sg', hostname: 'h', user: 'u', port: 23, key: 'ignored' }),
    { value: { alias: 'sg', hostname: 'h', user: 'u', port: 23 } }, 'an edit never sends a key');
  assert.equal(D.cardValue('edit', { alias: 'sg', hostname: 'h', user: ' ', port: 22 }).value.user, null, 'an edit with no user keeps the entry\'s User');
  assert.equal(D.cardValue('add', { alias: '', hostname: 'h' }).error, '填一个名称');
  assert.equal(D.cardValue('add', { alias: 'a', hostname: ' ' }).error, '填 IP 或主机名');
  for (const port of ['0', '70000', '2.5', 'x']) assert.equal(D.cardValue('add', { alias: 'a', hostname: 'h', port }).error, '端口：1–65535', port);
});

test('add / edit errors read in Chinese', () => {
  assert.equal(D.zhVps('sg already exists'), 'sg 已经有了，换个名称');
  assert.equal(D.zhVps('C:/k/sg_ed25519 already exists; pick it as an existing key'), 'C:/k/sg_ed25519 已经存在，请在「密钥」里选它');
  assert.match(D.zhVps('sg shares its Host line with other names; edit the config by hand'), /同一个 Host 行/);
  assert.match(D.zhVps('address: a host name or an IP address'), /IP \/ 主机名不对/);
  assert.equal(D.zhVps('something else'), 'something else');
});

test('a tunnel-only VPS in the dock is marked and never looked at', () => {
  const hosts = [{ alias: 'tun', tunnel_only: true }, { alias: 'box' }];
  const reach = { tun: { state: 'up', ms: 20 }, box: { state: 'up', ms: 30 } };
  const rows = D.dockRows(['tun', 'box'], hosts, reach, {});
  assert.deepEqual(rows.map(r => [r.alias, r.tunnel]), [['tun', true], ['box', false]]);
  assert.deepEqual(D.dueLooks(rows, 0), ['box'], 'no ssh login that would only wait out its timeout');
  assert.match(D.zhVps('tun is tunnel-only (SessionType none): it runs no commands'), /只用来开隧道/);
});
