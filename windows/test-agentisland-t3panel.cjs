// [agentisland] Pure helpers of codenotch/ui/agentisland/t3panel.js (the t3 window's VPS picker).
const assert = require('node:assert/strict');
const { test } = require('node:test');

const P = require('./codenotch/ui/agentisland/t3panel.js');

test('errors read in Chinese', () => {
  assert.equal(P.zhT3('t3 is not installed'), '这台 VPS 还没装 t3');
  assert.equal(P.zhT3('t3 did not start: Error: port in use'), 't3 没能启动：Error: port in use');
  assert.equal(P.zhT3('port 3774 is in use on this machine'), '本机端口 3774 被别的程序占用了');
  assert.equal(P.zhT3('timed out after 20s'), '20 秒内没有响应');
  assert.match(P.zhT3('ubuntu@x: Permission denied (publickey).'), /^公钥认证失败/);
  assert.equal(P.zhT3('something else'), 'something else');
  assert.equal(P.zhT3(null), '');
});

test('online VPSes come first, config order kept', () => {
  const hosts = ['a', 'b', 'c', 'd'].map(alias => ({ alias }));
  const reach = { a: { state: 'down' }, b: { state: 'up' }, c: { state: 'unknown' } };
  assert.deepEqual(P.sortHosts(hosts, reach).map(h => h.alias), ['b', 'c', 'd', 'a']);
});

test('row tags: connecting beats current beats linked beats paired', () => {
  const status = { current: 'a', linked: ['a', 'b'], paired: ['a', 'b', 'c'] };
  assert.deepEqual(P.rowTag('a', status, 'a'), { text: '连接中…', cls: 'run' });
  assert.deepEqual(P.rowTag('a', status, null), { text: '当前', cls: 'cur' });
  assert.deepEqual(P.rowTag('b', status, null), { text: '已连接', cls: '' });
  assert.deepEqual(P.rowTag('c', status, null), { text: '已配对', cls: '' });
  assert.equal(P.rowTag('d', status, null), null);
  assert.equal(P.rowTag('d', null, null), null);
});

test('the filter looks at name, address and user', () => {
  const h = { alias: 'dev-box', hostname: '10.0.0.5', user: 'ubuntu' };
  assert.ok(P.matches(h, ''));
  assert.ok(P.matches(h, 'DEV-B'));
  assert.ok(P.matches(h, '10.0'));
  assert.ok(P.matches(h, 'ubu'));
  assert.ok(!P.matches(h, 'tencent'));
});

test('a second server on the same T3 home is explained', () => {
  assert.match(P.zhT3('t3 did not start: [17:57:33.508] ERROR (#2): ServerAlreadyRunningError: A T3 Code server already owns /home/u/.t3/userdata.'), /已经有一个 t3 在运行/);
});

test('install errors read in Chinese', () => {
  assert.equal(P.zhT3('t3 0.1.13 has no build for linux-armv7'), 't3 0.1.13 没有 linux-armv7 的版本');
  assert.equal(P.zhT3('t3 has no build for FreeBSD'), 't3 没有 FreeBSD 的版本');
  assert.equal(P.zhT3('the download does not match the release checksum'), '下载的文件和官方校验值不一致，已丢弃');
  assert.match(P.zhT3('GitHub: Network Error: timed out'), /^访问 GitHub 失败：/);
  assert.equal(P.zhT3('already installing'), '正在安装中，请稍候');
  assert.ok(P.STAGES['install-download']);
});

test('the window reopens on the VPS of last time, unless told otherwise', () => {
  const hosts = [{ alias: 'a' }, { alias: 'b' }];
  assert.equal(P.autoPick({ last: 'a' }, hosts, {}), 'a');
  assert.equal(P.autoPick({ last: 'a', pick: 'b' }, hosts, {}), 'b', 'the console asked for b');
  assert.equal(P.autoPick({ last: 'a', current: 'a' }, hosts, {}), null, 'already on screen');
  assert.equal(P.autoPick({ last: 'a' }, hosts, { a: { state: 'down' } }), null, 'offline: wait for a click');
  assert.equal(P.autoPick({ last: 'gone' }, hosts, {}), null, 'removed from the config');
  assert.equal(P.autoPick({}, hosts, {}), null);
  assert.equal(P.autoPick(null, hosts, {}), null);
});

test('tunnel-only entries (SessionType none) sort last and are never reopened', () => {
  const hosts = [{ alias: 'tun', tunnel_only: true }, { alias: 'a' }, { alias: 'b' }];
  const reach = { tun: { state: 'up' }, a: { state: 'down' }, b: { state: 'up' } };
  assert.deepEqual(P.sortHosts(hosts, reach).map(h => h.alias), ['b', 'a', 'tun'], 'below even the offline ones');
  assert.equal(P.autoPick({ last: 'tun' }, hosts, reach), null);
  assert.equal(P.autoPick({ last: 'b' }, hosts, reach), 'b');
  assert.equal(P.zhT3('tun is tunnel-only (SessionType none): it runs no commands'), 'tun 只用来开隧道（config 里写了 SessionType none），不能在上面运行命令');
});
