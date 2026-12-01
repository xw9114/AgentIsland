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
