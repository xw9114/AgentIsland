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

test('chat spec: one agent is a single chat, roles only for a pipeline', () => {
  const ws = { host: 'hk', cwd: '/srv', files: ['a.rs'] };
  const one = C.chatSpec({ ...ws, agents: ['claude'], mode: 'roundtable' });
  assert.equal(one.mode, 'single');
  assert.deepEqual(one.members, [{ kind: 'claude', role: '' }]);
  const pipe = C.chatSpec({ ...ws, agents: ['claude', 'codex'], mode: 'pipeline', roles: ['规划'] });
  assert.equal(pipe.mode, 'pipeline');
  assert.deepEqual(pipe.members.map(m => m.role), ['规划', '']);
  const rt = C.chatSpec({ ...ws, agents: ['claude', 'codex'], mode: 'roundtable', roles: ['x', 'y'], rounds: 99, access: 'full' });
  assert.equal(rt.mode, 'roundtable');
  assert.deepEqual(rt.members.map(m => m.role), ['', '']);
  assert.equal(rt.max_rounds, 6);
  assert.equal(rt.access, 'full');
  assert.equal(C.chatSpec({ ...ws, agents: ['gemini'] }).access, 'edit');
});

test('chat events fold into turns: deltas join, tool results attach, end closes', () => {
  const evs = [
    { kind: 'user', chat_id: 'c', text: '做个加法' },
    { kind: 'turn_start', chat_id: 'c', turn: 1, member: 0, label: 'Claude Code', stage: '规划' },
    { kind: 'event', chat_id: 'c', turn: 1, member: 0, ev: { type: 'session', id: 's' } },
    { kind: 'event', chat_id: 'c', turn: 1, member: 0, ev: { type: 'text', text: 'Hel', delta: true } },
    { kind: 'event', chat_id: 'c', turn: 1, member: 0, ev: { type: 'text', text: 'lo', delta: true } },
    { kind: 'event', chat_id: 'c', turn: 1, member: 0, ev: { type: 'tool', name: 'Bash', detail: 'ls' } },
    { kind: 'event', chat_id: 'c', turn: 1, member: 0, ev: { type: 'tool_result', ok: false, text: 'nope' } },
    { kind: 'event', chat_id: 'c', turn: 1, member: 0, ev: { type: 'text', text: '计划好了', delta: false } },
    { kind: 'event', chat_id: 'c', turn: 1, member: 0, ev: { type: 'done', ok: true, text: null, cost_usd: 0.0123, duration_ms: 4200 } },
    { kind: 'turn_end', chat_id: 'c', turn: 1, member: 0, ok: true },
    { kind: 'turn_start', chat_id: 'c', turn: 2, member: 1, label: 'Codex', stage: '实现' },
    { kind: 'event', chat_id: 'c', turn: 2, member: 1, ev: { type: 'error', message: 'Codex is not installed on hk' } },
    { kind: 'turn_end', chat_id: 'c', turn: 2, member: 1, ok: false },
    { kind: 'chat_end', chat_id: 'c', ok: false, reason: 'stage 2 (实现) failed' },
  ];
  let s = null;
  for (const e of evs) s = C.reduceChat(s, e);
  assert.equal(s.blocks.length, 3);
  const t1 = s.blocks[1];
  assert.deepEqual(t1.items.map(i => i.type), ['text', 'tool', 'text']);
  assert.equal(t1.items[0].text, 'Hello');
  assert.deepEqual(t1.items[1].result, { ok: false, text: 'nope' });
  assert.equal(t1.ok, true);
  assert.equal(C.metaText(t1.meta), '4.2s · $0.012');
  assert.equal(s.blocks[2].items[0].type, 'error');
  assert.equal(s.running, false);
  assert.equal(C.reasonText(s.end.reason), '第 2 环节（实现）失败，流水线已停止');
});

test('the reducer never mutates the state it was given', () => {
  const s0 = C.reduceChat(null, { kind: 'turn_start', turn: 1, member: 0, label: 'A' });
  const snapshot = JSON.stringify(s0);
  C.reduceChat(s0, { kind: 'event', turn: 1, member: 0, ev: { type: 'text', text: 'x', delta: true } });
  assert.equal(JSON.stringify(s0), snapshot);
  assert.equal(C.reduceChat(s0, { kind: 'event', turn: 9, ev: { type: 'text', text: 'x' } }), s0, 'unknown turn: unchanged');
});

test('end reasons are translated, unknown ones pass through', () => {
  assert.equal(C.reasonText('everyone marked [DONE] in round 2'), '第 2 轮所有 AI 都表示完成');
  assert.equal(C.reasonText('reached the round limit (3)'), '已达到轮数上限（3 轮）');
  assert.equal(C.reasonText('Codex #2 failed in round 1'), 'Codex #2 在第 1 轮失败');
  assert.equal(C.reasonText('stopped'), '已停止');
  assert.equal(C.reasonText('something new'), 'something new');
});

test('member colours cycle', () => {
  assert.equal(C.memberColor(0), C.memberColor(6));
  assert.notEqual(C.memberColor(0), C.memberColor(1));
});

test('markdown: escaped first, then a safe subset', () => {
  const html = C.renderMarkdown('# 标题\n\n用 `npm test` 跑 **全部** 测试：\n\n- 一\n- 二\n\n1. 甲\n2. 乙\n\n```rust\nfn main() { println!("<b>"); }\n```\n> 引用\n\n<script>alert(1)</script>');
  assert.match(html, /<h3>标题<\/h3>/);
  assert.match(html, /<code>npm test<\/code>/);
  assert.match(html, /<b>全部<\/b>/);
  assert.match(html, /<ul><li>一<\/li><li>二<\/li><\/ul>/);
  assert.match(html, /<ol><li>甲<\/li><li>乙<\/li><\/ol>/);
  assert.match(html, /<pre class="code" data-lang="rust"><code>fn main\(\) \{ println!\(&quot;&lt;b&gt;&quot;\); \}<\/code><\/pre>/);
  assert.match(html, /<blockquote>引用<\/blockquote>/);
  assert.ok(!html.includes('<script>'), 'raw HTML never survives');
  assert.match(html, /&lt;script&gt;/);
});

test('markdown: a code fence still streaming in renders what it has', () => {
  assert.equal(C.renderMarkdown('```\nlet a = 1;'), '<pre class="code"><code>let a = 1;</code></pre>');
  assert.equal(C.renderMarkdown('a\nb'), '<p>a<br>b</p>');
  assert.equal(C.renderMarkdown(''), '');
  assert.equal(C.renderMarkdown('2 * 3 * 4'), '<p>2 * 3 * 4</p>', 'arithmetic is not italics');
  assert.ok(!C.renderMarkdown('```"><img src=x onerror=1>\nx\n```').includes('<img'), 'a hostile fence language is escaped');
});

test('backend errors read in Chinese, unknown ones pass through', () => {
  assert.equal(C.zhError('Codex is not installed on hk (or not on the login PATH)'), 'hk 上没有安装 Codex（或不在登录 shell 的 PATH 里）');
  assert.equal(C.zhError('folder /srv/app not found on hk'), 'hk 上找不到文件夹 /srv/app');
  assert.equal(C.zhError('it is already in that folder'), '它已经在这个文件夹里了');
  assert.equal(C.zhError('at most 6 agents'), '最多选择 6 个 AI');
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

test('member labels match the backend (twins numbered)', () => {
  assert.deepEqual(C.memberLabels(['codex', 'claude', 'codex']), ['Codex #1', 'Claude Code', 'Codex #2']);
  assert.deepEqual(C.memberLabels(['claude']), ['Claude Code']);
  const spec = C.chatSpec({ host: 'hk', cwd: '/', agents: ['claude', 'claude'], mode: 'pipeline', roles: ['写代码', '审查'] });
  assert.deepEqual(spec.members, [{ kind: 'claude', role: '写代码' }, { kind: 'claude', role: '审查' }]);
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

test('totals and the Markdown export', () => {
  let s = null;
  for (const e of [
    { kind: 'user', text: '做个加法' },
    { kind: 'turn_start', turn: 1, member: 0, label: 'Claude Code', stage: '规划' },
    { kind: 'event', turn: 1, ev: { type: 'tool', name: 'Bash', detail: 'ls `x`' } },
    { kind: 'event', turn: 1, ev: { type: 'tool_result', ok: true, text: '' } },
    { kind: 'event', turn: 1, ev: { type: 'text', text: '计划好了', delta: false } },
    { kind: 'event', turn: 1, ev: { type: 'done', ok: true, cost_usd: 0.01, duration_ms: 3000 } },
    { kind: 'turn_end', turn: 1, ok: true },
    { kind: 'turn_start', turn: 2, member: 1, label: 'Gemini CLI', stage: '审查' },
    { kind: 'event', turn: 2, ev: { type: 'done', ok: false, cost_usd: null, duration_ms: 1000 } },
    { kind: 'turn_end', turn: 2, ok: false },
    { kind: 'chat_end', ok: false, reason: 'stage 2 (审查) failed' },
  ]) s = C.reduceChat(s, e);
  assert.deepEqual(C.chatTotals(s), { cost: 0.01, ms: 4000 });
  assert.deepEqual(C.chatTotals(null), { cost: null, ms: 0 });
  const md = C.transcriptMarkdown(s, { host: 'hk', cwd: '/srv', mode: 'pipeline' });
  assert.match(md, /^# hk:\/srv\n\n模式：分工\n/);
  assert.match(md, /## 我\n\n做个加法/);
  assert.match(md, /- 🔧 Bash · `ls 'x'` ✓/, 'backticks inside a detail do not break the code span');
  assert.match(md, /## Gemini CLI（审查） ✗/);
  assert.match(md, /第 2 环节（审查）失败，流水线已停止\n$/);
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

test('files dragged into the message box become paths', () => {
  assert.equal(C.mentionText('hk', '/srv/app', ['a.rs', 'b.rs']), '/srv/app/a.rs /srv/app/b.rs');
  assert.equal(C.mentionText('hk', '/srv/my app', ['x.md']), '"/srv/my app/x.md"', 'spaces get quotes');
  assert.equal(C.mentionText('hk', '/', ['etc']), '/etc');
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

test('a turn remembers when it started, for the running timer', () => {
  const s = C.reduceChat(null, { kind: 'turn_start', turn: 1, member: 0, label: 'Codex', at: 12345 });
  assert.equal(s.blocks[0].at, 12345);
  assert.equal(C.reduceChat(null, { kind: 'turn_start', turn: 1, member: 0, label: 'Codex' }).blocks[0].at, 0, 'replayed events have no time');
});

test('@member addresses one member, as chat.rs reads it', () => {
  const kinds = ['claude', 'codex', 'codex', 'gemini'];
  assert.deepEqual(C.addressedTo(kinds, '@Claude Code 看看日志'), { member: 0, label: 'Claude Code', rest: '看看日志' });
  assert.deepEqual(C.addressedTo(kinds, '@claude，看看日志').member, 0);
  assert.deepEqual(C.addressedTo(kinds, '  ＠gemini: 写文档'), { member: 3, label: 'Gemini CLI', rest: '写文档' });
  assert.equal(C.addressedTo(kinds, '@Codex #2 修测试').member, 2);
  assert.equal(C.addressedTo(kinds, '@codex1 修测试').member, 1);
  assert.equal(C.addressedTo(kinds, '@Codex 修测试'), null, 'two Codex: say which');
  assert.equal(C.addressedTo(kinds, '@gemini'), null, 'nothing to say');
  assert.equal(C.addressedTo(kinds, '请 @gemini 写文档'), null);
  assert.equal(C.addressedTo(['claude'], '@claude hi'), null, 'a single chat has nobody to pick');
});

test('@ completion and the members strip', () => {
  const kinds = ['claude', 'codex', 'gemini'];
  assert.deepEqual(C.mentionMatches(kinds, '').map(m => m.label), ['Claude Code', 'Codex', 'Gemini CLI']);
  assert.deepEqual(C.mentionMatches(kinds, 'c').map(m => m.member), [0, 1]);
  assert.deepEqual(C.mentionMatches(kinds, 'claudec').map(m => m.member), [0]);
  assert.deepEqual(C.mentionMatches(kinds, 'x'), []);
  const labels = ['Claude Code', 'Codex'];
  assert.equal(C.withMention('修测试', 'Codex', labels), '@Codex 修测试');
  assert.equal(C.withMention('@Claude Code 修测试', 'Codex', labels), '@Codex 修测试', 'replaces the earlier name');
  assert.equal(C.withMention('', 'Codex', labels), '@Codex ');
  let s = null;
  for (const e of [{ kind: 'user', text: 't' }, { kind: 'turn_start', turn: 1, member: 0, label: 'A' }, { kind: 'turn_end', turn: 1, member: 0, ok: true }, { kind: 'turn_start', turn: 2, member: 1, label: 'B' }]) s = C.reduceChat(s, e);
  assert.deepEqual(C.memberStates(s, 3), ['ok', 'run', '']);
  s = C.reduceChat(s, { kind: 'turn_end', turn: 2, member: 1, ok: false });
  s = C.reduceChat(s, { kind: 'chat_end', ok: false, reason: 'Codex failed' });
  assert.deepEqual(C.memberStates(s, 3), ['ok', 'bad', '']);
  assert.equal(C.reasonText('Codex failed'), 'Codex 失败');
});

test('a pipeline waiting at a review gate', () => {
  let s = null;
  for (const e of [{ kind: 'user', text: 't' }, { kind: 'turn_start', turn: 1, member: 0, label: 'A', stage: '规划' }, { kind: 'turn_end', turn: 1, member: 0, ok: true }, { kind: 'gate', stage: 0, done: '规划', next: '实现（Codex）' }]) s = C.reduceChat(s, e);
  assert.deepEqual(s.gate, { stage: 0, done: '规划', next: '实现（Codex）' });
  assert.equal(s.running, true, 'still running while it waits');
  assert.equal(C.reduceChat(s, { kind: 'turn_start', turn: 2, member: 1, label: 'B' }).gate, null, 'the next stage clears it');
  assert.equal(C.reduceChat(s, { kind: 'chat_end', ok: true, reason: 'held after stage 1' }).gate, null);
  assert.equal(C.reasonText('held after stage 1'), '第 1 环节后按你的决定停下');
  assert.equal(C.zhError('not waiting for you'), '它现在没有在等你确认');
  const base = { host: 'hk', cwd: '/srv', agents: ['claude', 'codex'], review: true };
  assert.equal(C.chatSpec(Object.assign({ mode: 'pipeline' }, base)).review, true);
  assert.equal(C.chatSpec(Object.assign({ mode: 'roundtable' }, base)).review, false, 'only a pipeline has stages to stop between');
  assert.equal(C.chatSpec({ host: 'hk', cwd: '/srv', agents: ['claude'], review: true }).review, false);
});

test('a picked VPS brings up its own chat: the one on screen, else running, else newest', () => {
  const list = [
    { id: 'c1', spec: { host: 'hk' }, busy: false, created_ms: 100 },
    { id: 'c2', spec: { host: 'hk' }, busy: false, created_ms: 300 },
    { id: 'c3', spec: { host: 'hk' }, busy: true, created_ms: 200 },
    { id: 'c4', spec: { host: 'sg' }, busy: false, created_ms: 400 },
  ];
  assert.deepEqual(C.chatToFollow({ host: 'hk' }, list, 'hk'), { stay: true });
  assert.equal(C.chatToFollow({ host: 'sg' }, list, 'hk').open.id, 'c3', 'running first');
  assert.equal(C.chatToFollow(null, list.filter(c => !c.busy), 'hk').open.id, 'c2', 'else newest');
  assert.deepEqual(C.chatToFollow({ host: 'hk' }, list, 'jp'), { fresh: true });
  assert.deepEqual(C.chatsOn(list, 'hk').map(c => c.id), ['c3', 'c2', 'c1']);
  assert.deepEqual(C.chatsOn(null, 'hk'), []);
});

test('history shows the picked VPS unless all are asked for', () => {
  const list = [{ id: 'a', spec: { host: 'hk' } }, { id: 'b', spec: { host: 'sg' } }];
  assert.deepEqual(C.historyFor(list, 'hk', false).map(c => c.id), ['a']);
  assert.equal(C.historyFor(list, 'hk', true).length, 2);
  assert.equal(C.historyFor(list, null, false).length, 2, 'nothing picked: everything');
});

test('the VPS card: facts, CLIs, running agents linked to chats, t3', () => {
  const view = {
    alias: 'hk', system: 'Linux 6.8 x86_64', uptime_s: 93784, load: [0.42, 0.3, 0.25],
    mem: { total_kb: 4 * 1024 * 1024, used_kb: 1024 * 1024 }, disk: null,
    clis: [{ name: 'claude', version: '1.0.120' }, { name: 't3', version: 't3 v0.1.13' }],
    procs: [
      { pid: 42, kind: 'claude', elapsed_s: 65, cwd: '/srv/app', cmd: 'claude -p', run: 'cabct1', chat: 'cabc', port: null },
      { pid: 43, kind: 'codex', elapsed_s: 5, cwd: '', cmd: 'codex exec -', run: 'cgonet2', chat: 'cgone', port: null },
      { pid: 50, kind: 't3', elapsed_s: 3600, cwd: '', cmd: 't3 serve --port 3773', run: null, chat: null, port: 3773 },
      { pid: 60, kind: 'gemini', elapsed_s: 10, cwd: '/home/u', cmd: 'gemini', run: null, chat: null, port: null },
    ],
    more_procs: 2, t3_link: { port: 3773, paired: true },
  };
  const chats = [{ id: 'cabc', title: '修复登录', spec: { host: 'hk' }, busy: true, created_ms: 1 }, { id: 'x', title: '', spec: { host: 'sg' }, busy: false, created_ms: 2 }];
  const o = C.vpsOverview(view, chats);
  assert.deepEqual(o.facts, [['系统', 'Linux 6.8 x86_64'], ['已运行', '1 天 2 小时'], ['负载', '0.42 / 0.30 / 0.25'], ['内存', '1.0 GB / 4.0 GB（25%）']]);
  assert.deepEqual(o.clis.map(c => c.label), ['Claude Code', 't3code']);
  assert.deepEqual(o.procs.map(p => [p.pid, p.ours, p.chatId, p.chatTitle]), [[42, true, 'cabc', '修复登录'], [43, true, null, null], [50, false, null, null], [60, false, null, null]], 'a deleted chat links nowhere');
  assert.equal(o.procs[0].elapsed, '1 分钟');
  assert.equal(o.more, 2);
  assert.deepEqual(o.t3, { installed: true, port: 3773, paired: true });
  assert.deepEqual(o.chats, { total: 1, busy: 1 });
  const bare = C.vpsOverview({ alias: 'sg' }, []);
  assert.deepEqual([bare.facts, bare.clis, bare.procs, bare.t3.installed, bare.chats.total], [[], [], [], false, 0]);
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
  assert.match(C.githubProxyNote({ on: false, local_port: 7897 }), /只在对话进行时/);
  assert.equal(C.githubProxyNote({ on: true, local_port: null }), '本机没有开启系统代理（或不在本机），暂不生效');
  assert.match(C.githubProxyNote({ on: true, local_port: 7897 }), /127\.0\.0\.1:7897.*Codex「可改文件」档位同时允许命令联网/);
  assert.equal(C.githubProxyNote(null), '');
});
