// [agentisland] Design-system & DOM contract regression checks for AgentIsland UI pages.
const assert = require('node:assert/strict');
const { test } = require('node:test');
const { readFileSync, existsSync } = require('node:fs');
const { join } = require('node:path');

const UI = join(__dirname, 'codenotch', 'ui', 'agentisland');
const read = name => readFileSync(join(UI, name), 'utf8');

test('shared tokens.css exists and covers dark, light and reduced-motion', () => {
  assert.ok(existsSync(join(UI, 'tokens.css')));
  const css = read('tokens.css');
  assert.match(css, /--surface-canvas:/);
  assert.match(css, /--ink-primary:/);
  assert.match(css, /--border-subtle:/);
  assert.match(css, /@media\s*\(prefers-color-scheme:\s*light\)/);
  assert.match(css, /@media\s*\(prefers-reduced-motion:\s*reduce\)/);
});

test('all AgentIsland standalone pages load tokens.css and keep their JS anchors', () => {
  const checks = [
    ['console.html', ['tokens.css', 'console.css', 'console.js'],
      ['app', 'side', 'folder-path', 'host-filter', 'hosts', 'add-btn', 'pane0', 'pane1', 'jobs-wrap', 'split', 'chat', 'chat-top', 't3-btn', 'add', 'ask', 'preview', 'menu', 'toast']],
    ['t3panel.html', ['tokens.css', 't3panel.css', 't3panel.js'],
      ['open', 'sum', 'reload', 'fold', 'filter', 'list', 'msg', 'help', 'install-btn', 'install', 'acts', 'repair', 'retry', 'folded', 'fdot']],
    ['vpsdock.html', ['tokens.css', 'vpsdock.css', 'vpsdock-layout.css', 'vpsdock.js'],
      ['wrap', 'dock', 'dock-head', 'add', 'refresh', 'pin', 'hide', 'rows', 'add-first', 'strip', 'card', 'card-title', 'card-close', 'card-save']],
    ['t3home.html', ['tokens.css'], ['state']],
    ['reason.html', ['tokens.css'], ['title', 'what', 'reason', 'msg', 'count', 'cancel', 'send']],
  ];
  for (const [file, refs, ids] of checks) {
    const html = read(file);
    for (const r of refs) assert.ok(html.includes(r), `${file} references ${r}`);
    for (const id of ids) assert.match(html, new RegExp(`id="${id}"`), `${file} preserves #${id}`);
  }
});

test('island.css keeps anti-aliasing guardrails, light theme and reduced-motion', () => {
  const css = read('island.css');
  assert.match(css, /:root\[data-theme="light"\]/);
  assert.match(css, /#pillContour/);
  assert.match(css, /prefers-reduced-motion:\s*reduce/);
  assert.match(css, /#pill\{gap:24px\}/);
  assert.match(css, /#pill:has\(> \.cell ~ \.cell ~ \.cell ~ \.cell ~ \.cell ~ \.cell\)\{gap:14px\}/);
});

test('console.css covers #vps-view card, .host.cur[aria-current], .star, .vv-net, .ours and #history .hscope', () => {
  const css = read('console.css');
  for (const sel of [
    /#hosts \.host\.cur\[aria-current="true"\]/,
    /\.host \.star\b/,
    /\.host \.star\.on\b/,
    /#vps-view\b/,
    /#vps-view\.folded\b/,
    /#vps-view\.run\b/,
    /#vps-view dl\.vv-facts\b/,
    /#vps-view \.vv-clis\b/,
    /#vps-view \.vv-proc\.ours\b/,
    /#vps-view \.vv-t3\b/,
    /#vps-view \.vv-net\b/,
    /#vps-view \.vv-net\[data-on="1"\]/,
    /#vps-view \.vv-chats\b/,
    /#history \.hscope\b/,
  ]) {
    assert.match(css, sel, `console.css must style ${sel}`);
  }
});

test('vpsdock.css covers moody pastel badges, zero-state +, card, strip, reduced-motion and no sizing transitions on #dock', () => {
  const css = read('vpsdock.css');
  for (const sel of [
    /#dock\b/,
    /#dock\.open\b/,
    /#dock\.pinned\b/,
    /#dock\.empty\b/,
    /#add-first\b/,
    /#card\.dk-card\b/,
    /#strip\b/,
    /#pin\[aria-pressed="true"\]/,
    /\.dk-dot\.up\b/,
    /\.dk-dot\.down\b/,
    /\.dk-dot\.err\b/,
    /\.dk-dot\.unknown\b/,
    /\.dk-dot\.run\b/,
    /\.dk-badge\b/,
    /\.dk-last\.run\b/,
    /\.dk-last\.ok\b/,
    /\.dk-last\.bad\b/,
    /\.dk-menu\b/,
    /#DCFCE7/i,
    /#166534/i,
    /#FEF9C3/i,
    /#854D0E/i,
    /#F8D7DA/i,
    /#B91C1C/i,
    /#E2E8F0/i,
    /#475569/i,
    /#F3F4F6/i,
    /#4B5563/i,
    /--face-err:/,
    /--face-progress-ring:/,
    /dk-ring-orbit/,
    /\.dk-row\.err\b/,
    /\.dk-row\.down\b/,
    /border-style:\s*dashed/,
    /cubic-bezier\(0\.34,\s*1\.56,\s*0\.64,\s*1\)/,
    /prefers-reduced-motion:\s*reduce/,
  ]) {
    assert.match(css, sel, `vpsdock.css must cover ${sel}`);
  }
  const dockRule = css.match(/#dock\s*\{[^}]*\}/);
  assert.ok(dockRule, '#dock rule present');
  assert.doesNotMatch(dockRule[0], /\btransition\s*:/, '#dock must not animate its measured box size');
});

test('t3panel.css uses local neutral t3code palette, borderless rows/filter and <=500 weight', () => {
  const css = read('t3panel.css');
  for (const sel of [
    /:root\s*\{/,
    /@media\s*\(prefers-color-scheme:\s*light\)/,
    /#open\b/,
    /#folded\b/,
    /#folded \.dot\b/,
    /header \.sum\b/,
    /#filter\b/,
    /#list\b/,
    /\.row\b/,
    /\.row\.cur\b/,
    /\.row\.off\b/,
    /\.row \.h\b/,
    /\.row \.tag\.cur\b/,
    /\.row \.tag\.run\b/,
    /#msg\.ok\b/,
    /#msg\.bad\b/,
    /\.spin\b/,
    /#help\b/,
    /#install-btn\b/,
    /\.acts\b/,
    /prefers-reduced-motion:\s*reduce/,
  ]) {
    assert.match(css, sel, `t3panel.css must cover ${sel}`);
  }
  assert.doesNotMatch(css, /\.row\.cur::before\b/, 't3panel.css must not draw a left accent bar on .row.cur');
  assert.doesNotMatch(css, /font-weight:\s*(600|700|bold)\b/, 't3panel.css font-weight must not exceed 500');
});
