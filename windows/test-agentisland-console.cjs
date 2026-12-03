// [agentisland] Pure helpers of codenotch/ui/agentisland/console.js (VPS console).
const assert = require('node:assert/strict');
const { test } = require('node:test');

const C = require('./codenotch/ui/agentisland/console.js');

test('sizes read like a file manager', () => {
  assert.equal(C.formatSize(0), '0 B');
  assert.equal(C.formatSize(1536), '1.5 KB');
  assert.equal(C.formatSize(50 * 1024 * 1024), '50 MB');
  assert.equal(C.formatSize(-1), '');
});

test('paths join and climb on both sides', () => {
  assert.equal(C.joinPath('hk', '/root', 'a b'), '/root/a b');
  assert.equal(C.joinPath('hk', '/', 'etc'), '/etc');
  assert.equal(C.joinPath('', 'C:\\', 'Users'), 'C:\\Users');
  assert.equal(C.joinPath('', 'C:\\Users', 'me'), 'C:\\Users\\me');
  assert.equal(C.joinPath('', '', 'D:\\'), 'D:\\', 'from the drive list');
  assert.equal(C.parentPath('hk', '/root/app'), '/root');
  assert.equal(C.parentPath('hk', '/root'), '/');
  assert.equal(C.parentPath('hk', '/'), '/');
  assert.equal(C.parentPath('', 'C:\\Users\\me'), 'C:\\Users');
  assert.equal(C.parentPath('', 'C:\\Users'), 'C:\\');
  assert.equal(C.parentPath('', 'C:\\'), '', 'a drive root goes back to the drive list');
});

test('breadcrumbs', () => {
  assert.deepEqual(C.crumbs('hk', '/srv/app'), [{ label: '/', path: '/' }, { label: 'srv', path: '/srv' }, { label: 'app', path: '/srv/app' }]);
  assert.deepEqual(C.crumbs('', 'D:\\work\\x').map(c => c.path), ['', 'D:\\', 'D:\\work', 'D:\\work\\x']);
  assert.deepEqual(C.crumbs('', ''), [{ label: '此电脑', path: '' }]);
});

test('backend errors read in Chinese, unknown ones pass through', () => {
  assert.equal(C.zhError('Codex is not installed on hk (or not on the login PATH)'), 'hk 上没有安装 Codex（或不在登录 shell 的 PATH 里）');
  assert.equal(C.zhError('folder /srv/app not found on hk'), 'hk 上找不到文件夹 /srv/app');
  assert.equal(C.zhError('it is already in that folder'), '它已经在这个文件夹里了');
  assert.match(C.zhError('root@1.2.3.4: Permission denied (publickey).'), /^公钥认证失败.*Permission denied/);
  assert.equal(C.zhError('something new'), 'something new');
  assert.equal(C.zhError(null), '');
});

test('elapsed times are short', () => {
  assert.equal(C.elapsedText(8200), '8s');
  assert.equal(C.elapsedText(125000), '2m05s');
  assert.equal(C.elapsedText(3780000), '1h03m');
  assert.equal(C.elapsedText(-1), '');
});

test('a finished copy reloads only the pane showing its destination', () => {
  assert.equal(C.jobLandsIn({ to: 'hk:/root/app/' }, 'hk', '/root/app'), true);
  assert.equal(C.jobLandsIn({ to: 'hk:/root/app/' }, 'sg', '/root/app'), false, 'same path on another VPS');
  assert.equal(C.jobLandsIn({ to: 'hk:/' }, 'hk', '/'), true, 'the root');
  assert.equal(C.jobLandsIn({ to: 'hk:/root/app/src/' }, 'hk', '/root/app'), false, 'a subfolder');
  assert.equal(C.jobLandsIn({ to: 'D:\\in\\' }, '', 'D:\\in'), true);
  assert.equal(C.jobLandsIn({ to: 'D:\\' }, '', 'd:\\'), true, 'drive letters ignore case');
  assert.equal(C.jobLandsIn({ to: 'hk:/in/' }, '', 'D:\\in'), false);
  assert.equal(C.jobLandsIn(null, 'hk', '/'), false);
});

test('host dots: a login probe outranks a port check', () => {
  assert.equal(C.hostDot({ agents: [] }, { state: 'down' }), 'ok');
  assert.equal(C.hostDot({ error: 'x' }, { state: 'up' }), 'bad');
  assert.equal(C.hostDot(null, { state: 'up', ms: 30 }), 'up');
  assert.equal(C.hostDot(null, { state: 'down' }), 'down');
  assert.equal(C.hostDot(null, { state: 'unknown' }), '');
  assert.equal(C.hostDot(null, null), '');
  assert.equal(C.reachSummary([{ state: 'up' }, { state: 'down' }, { state: 'unknown' }]), '在线 1/3');
  assert.equal(C.reachSummary([]), '');
  assert.match(C.reachTip({ state: 'up', ms: 42 }), /42 ms/);
});

test('dotfiles hide unless asked for', () => {
  const es = [{ name: '.bashrc' }, { name: 'app' }, { name: '.ssh' }];
  assert.deepEqual(C.visibleEntries(es, false).map(e => e.name), ['app']);
  assert.equal(C.visibleEntries(es, true).length, 3);
  const win = [{ name: 'AppData', hidden: true }, { name: 'Desktop', hidden: false }];
  assert.deepEqual(C.visibleEntries(win, false).map(e => e.name), ['Desktop'], 'Windows hidden attribute too');
});

test('type-ahead finds, continues and cycles like Explorer', () => {
  const names = ['Cargo.toml', 'README.md', 'src', 'scripts', 'tests'];
  assert.equal(C.typeAhead(names, 's', -1), 2, 'first s');
  assert.equal(C.typeAhead(names, 's', 2), 3, 'next s');
  assert.equal(C.typeAhead(names, 'ss', 3), 2, 'repeating a letter cycles and wraps');
  assert.equal(C.typeAhead(names, 'sc', 2), 3, 'a longer prefix keeps the current match if it fits');
  assert.equal(C.typeAhead(names, 'readme', 0), 1, 'case-insensitive');
  assert.equal(C.typeAhead(names, 'zzz', 0), -1);
  assert.equal(C.typeAhead([], 'a', -1), -1);
});

test('host filter matches alias, address and user words', () => {
  const h = { alias: 'vps-a', hostname: '1.2.3.4', user: 'root' };
  assert.ok(C.matchHost(h, ''));
  assert.ok(C.matchHost(h, 'VPS'));
  assert.ok(C.matchHost(h, 'root 1.2'));
  assert.ok(!C.matchHost(h, 'ubuntu'));
});

test('history times read naturally', () => {
  const now = Date.UTC(2026, 11, 1, 12, 0, 0);
  assert.equal(C.timeAgo(now - 20e3, now), '刚刚');
  assert.equal(C.timeAgo(now - 5 * 60e3, now), '5 分钟前');
  assert.equal(C.timeAgo(now - 3 * 3600e3, now), '3 小时前');
  assert.equal(C.timeAgo(now - 2 * 86400e3, now), '2 天前');
  assert.match(C.timeAgo(now - 30 * 86400e3, now), /^\d+月\d+日$/);
});

test('file times fit a narrow column', () => {
  const now = new Date(2026, 11, 1, 12, 0).getTime();
  assert.equal(C.shortTime(new Date(2026, 10, 26, 22, 49).getTime(), now), '11/26 22:49');
  assert.equal(C.shortTime(new Date(2025, 2, 1, 8, 5).getTime(), now), '2025/3/1');
  assert.equal(C.shortTime(0, now), '');
});

test('hosts: online first, unknown next, offline last, config order kept', () => {
  const hosts = ['a', 'b', 'c', 'd', 'e'].map(alias => ({ alias }));
  const reach = { a: { state: 'down' }, b: { state: 'up' }, c: { state: 'unknown' }, d: { state: 'up' } };
  const probes = { e: { error: 'refused' } };
  assert.deepEqual(C.sortHosts(hosts, probes, reach).map(h => h.alias), ['b', 'd', 'c', 'a', 'e']);
  assert.deepEqual(C.sortHosts(hosts, {}, {}).map(h => h.alias), ['a', 'b', 'c', 'd', 'e'], 'nothing known: config order');
  assert.deepEqual(C.sortHosts(hosts, { a: { agents: [] } }, reach).map(h => h.alias)[0], 'a', 'a working login outranks a port check');
});

test('the VPS card: facts, CLIs, running agents, t3', () => {
  const view = {
    alias: 'hk', system: 'Linux 6.8 x86_64', uptime_s: 93784, load: [0.42, 0.3, 0.25],
    mem: { total_kb: 4 * 1024 * 1024, used_kb: 1024 * 1024 }, disk: null,
    clis: [{ name: 'claude', version: '1.0.120' }, { name: 't3', version: 't3 v0.1.13' }],
    procs: [
      { pid: 42, kind: 'claude', elapsed_s: 65, cwd: '/srv/app', cmd: 'claude -p', port: null },
      { pid: 43, kind: 'codex', elapsed_s: 5, cwd: '', cmd: 'codex exec -', port: null },
      { pid: 50, kind: 't3', elapsed_s: 3600, cwd: '', cmd: 't3 serve --port 3773', port: 3773 },
      { pid: 60, kind: 'gemini', elapsed_s: 10, cwd: '/home/u', cmd: 'gemini', port: null },
    ],
    more_procs: 2, t3_link: { port: 3773, paired: true },
  };
  const o = C.vpsOverview(view);
  assert.deepEqual(o.facts, [['系统', 'Linux 6.8 x86_64'], ['已运行', '1 天 2 小时'], ['负载', '0.42 / 0.30 / 0.25'], ['内存', '1.0 GB / 4.0 GB（25%）']]);
  assert.deepEqual(o.clis.map(c => c.label), ['Claude Code', 't3code']);
  assert.deepEqual(o.procs.map(p => [p.pid, p.label, p.cwd, p.port]), [[42, 'Claude Code', '/srv/app', null], [43, 'Codex', '', null], [50, 't3code', '', 3773], [60, 'Gemini CLI', '/home/u', null]]);
  assert.equal(o.procs[0].elapsed, '1 分钟');
  assert.equal(o.more, 2);
  assert.deepEqual(o.t3, { installed: true, port: 3773, paired: true });
  const bare = C.vpsOverview({ alias: 'sg' });
  assert.deepEqual([bare.facts, bare.clis, bare.procs, bare.t3.installed], [[], [], [], false]);
});

test('durations and usage read short', () => {
  assert.equal(C.durationText(40), '40 秒');
  assert.equal(C.durationText(720), '12 分钟');
  assert.equal(C.durationText(3 * 3600), '3 小时');
  assert.equal(C.durationText(5 * 3600 + 180), '5 小时 3 分');
  assert.equal(C.durationText(2 * 86400), '2 天');
  assert.equal(C.durationText(undefined), '0 秒');
  assert.equal(C.usageText(null), '');
  assert.equal(C.usageText({ total_kb: 0, used_kb: 0 }), '');
});

test('the GitHub-through-this-machine switch says what it does', () => {
  assert.match(C.githubProxyNote({ on: false, local_port: 7897 }), /t3 工作台连着这台 VPS 时.*借本机代理访问 GitHub.*关掉即删除/);
  assert.equal(C.githubProxyNote({ on: true, local_port: null, live: false }), '本机没有开启系统代理（或不在本机），暂不生效');
  assert.equal(C.githubProxyNote({ on: true, local_port: 7897, live: true }), '生效中：git → github.com 经本机 127.0.0.1:7897');
  assert.match(C.githubProxyNote({ on: true, local_port: 7897, live: false }), /^已开启：打开这台 VPS 的 t3 工作台后生效/, 'on, waiting for t3');
  assert.equal(C.githubProxyNote({ on: true, local_port: 7897, live: false, error: 'git there already has a proxy for GitHub (http://192.0.2.10:3128); it is left as it is' }),
    '没有生效：这台 VPS 的 git 已经给 GitHub 设了代理（http://192.0.2.10:3128），没有改动它', 'the user\'s own proxy is named, not replaced');
  assert.equal(C.githubProxyNote({ on: true, local_port: 7897, error: 'git is not installed on the VPS' }), '没有生效：这台 VPS 上没有安装 git');
  assert.equal(C.zhError("the line in the VPS's ~/.gitconfig stays: timed out after 30s"), 'VPS 的 ~/.gitconfig 里那一行没能删掉（开关已关）：timed out after 30s');
  assert.equal(C.githubProxyNote(null), '');
});
