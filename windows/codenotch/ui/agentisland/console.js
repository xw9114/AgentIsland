/* AgentIsland console: VPS list, two file panes (drag to transfer), and agent chats in the folder
 * you are looking at. Pure helpers at the top are exported for node --test
 * (test-agentisland-console.cjs); the UI below only runs inside the app.
 */
(function () {
  'use strict';

  // ---------- pure helpers ----------

  function formatSize(n) {
    if (!Number.isFinite(n) || n < 0) return '';
    const u = ['B', 'KB', 'MB', 'GB', 'TB'];
    let i = 0; let v = n;
    while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
    return (i === 0 ? String(v) : v.toFixed(v < 10 ? 1 : 0)) + ' ' + u[i];
  }

  /** Paths on a VPS are POSIX; on this machine Windows. '' on this machine is the drive list. */
  function joinPath(host, dir, name) {
    if (host) return (dir === '/' ? '' : dir.replace(/\/+$/, '')) + '/' + name;
    if (!dir) return name; // a drive ("C:\")
    return dir.replace(/[\\/]+$/, '') + '\\' + name;
  }

  function parentPath(host, path) {
    if (host) {
      if (!path || path === '/') return '/';
      const p = path.replace(/\/+$/, '');
      const i = p.lastIndexOf('/');
      return i <= 0 ? '/' : p.slice(0, i);
    }
    const p = (path || '').replace(/[\\/]+$/, '');
    if (/^[A-Za-z]:$/.test(p)) return ''; // a drive root → the drive list
    const i = p.lastIndexOf('\\');
    return i < 0 ? '' : (i === 2 ? p.slice(0, 3) : p.slice(0, i));
  }

  /** Breadcrumb segments [{label, path}] for a location. */
  function crumbs(host, path) {
    if (host) {
      const out = [{ label: '/', path: '/' }];
      let acc = '';
      for (const part of (path || '').split('/').filter(Boolean)) { acc += '/' + part; out.push({ label: part, path: acc }); }
      return out;
    }
    const out = [{ label: '此电脑', path: '' }];
    if (!path) return out;
    const parts = path.split('\\').filter(Boolean);
    let acc = '';
    parts.forEach((part, i) => { acc = i === 0 ? part + '\\' : acc.replace(/\\$/, '') + '\\' + part; out.push({ label: part, path: acc }); });
    return out;
  }

  const COLORS = ['#D97757', '#10A37F', '#4285F4', '#B45CFF', '#E8B10E', '#00A3C4'];
  function memberColor(i) { return COLORS[((i % COLORS.length) + COLORS.length) % COLORS.length]; }

  const AGENTS = {
    claude: { label: 'Claude Code', install: 'npm i -g @anthropic-ai/claude-code' },
    codex: { label: 'Codex', install: 'npm i -g @openai/codex' },
    gemini: { label: 'Gemini CLI', install: 'npm i -g @google/gemini-cli' },
  };

  /** Folds one dc://chat event into the transcript model {blocks, running, end}. Pure. */
  function reduceChat(state, e) {
    const s = state || { blocks: [], running: false, end: null };
    const blocks = s.blocks.slice();
    const turnAt = turn => { for (let i = blocks.length - 1; i >= 0; i--) if (blocks[i].kind === 'turn' && blocks[i].turn === turn) return i; return -1; };
    switch (e && e.kind) {
      case 'user':
        blocks.push({ kind: 'user', text: e.text });
        return { blocks, running: true, end: null };
      case 'turn_start':
        blocks.push({ kind: 'turn', turn: e.turn, member: e.member, label: e.label, stage: e.stage || '', items: [], ok: null, meta: null });
        return Object.assign({}, s, { blocks });
      case 'event': {
        const i = turnAt(e.turn);
        if (i < 0 || !e.ev) return s;
        const t = Object.assign({}, blocks[i], { items: blocks[i].items.slice() });
        const items = t.items;
        const last = items[items.length - 1];
        const ev = e.ev;
        if (ev.type === 'text') {
          if (ev.delta && last && last.type === 'text') items[items.length - 1] = Object.assign({}, last, { text: last.text + ev.text });
          else items.push({ type: 'text', text: ev.text });
        } else if (ev.type === 'tool') {
          items.push({ type: 'tool', name: ev.name, detail: ev.detail, result: null });
        } else if (ev.type === 'tool_result') {
          let j = items.length - 1;
          while (j >= 0 && !(items[j].type === 'tool' && items[j].result === null)) j--;
          if (j >= 0) items[j] = Object.assign({}, items[j], { result: { ok: ev.ok, text: ev.text } });
          else items.push({ type: 'tool', name: '?', detail: '', result: { ok: ev.ok, text: ev.text } });
        } else if (ev.type === 'error') {
          items.push({ type: 'error', text: ev.message });
        } else if (ev.type === 'done') {
          t.meta = { ok: ev.ok, cost: ev.cost_usd, ms: ev.duration_ms };
        } else {
          return s; // session ids are the backend's business
        }
        blocks[i] = t;
        return Object.assign({}, s, { blocks });
      }
      case 'turn_end': {
        const i = turnAt(e.turn);
        if (i >= 0) blocks[i] = Object.assign({}, blocks[i], { ok: e.ok });
        return Object.assign({}, s, { blocks });
      }
      case 'chat_end':
        return Object.assign({}, s, { blocks, running: false, end: { ok: e.ok, reason: e.reason } });
      default:
        return s;
    }
  }

  const REASONS = [
    [/^done$/, '完成'], [/^failed$/, '失败'], [/^stopped$/, '已停止'], [/^pipeline complete$/, '流水线全部完成'],
    [/^stage (\d+) \((.+)\) failed$/, '第 $1 环节（$2）失败，流水线已停止'],
    [/^everyone marked \[DONE\] in round (\d+)$/, '第 $1 轮所有 AI 都表示完成'],
    [/^reached the round limit \((\d+)\)$/, '已达到轮数上限（$1 轮）'],
    [/^(.+) failed in round (\d+)$/, '$1 在第 $2 轮失败'],
  ];
  function reasonText(r) {
    for (const [re, to] of REASONS) if (re.test(r)) return String(r).replace(re, to);
    return String(r || '');
  }

  function metaText(meta) {
    if (!meta) return '';
    const parts = [];
    if (Number.isFinite(meta.ms)) parts.push((meta.ms / 1000).toFixed(1) + 's');
    if (Number.isFinite(meta.cost)) parts.push('$' + meta.cost.toFixed(3));
    return parts.join(' · ');
  }

  /** The chat spec the backend wants, from what the panel shows. */
  function chatSpec(sel) {
    const kinds = sel.agents || [];
    const mode = kinds.length <= 1 ? 'single' : (sel.mode === 'roundtable' ? 'roundtable' : 'pipeline');
    return {
      host: sel.host, cwd: sel.cwd, files: (sel.files || []).slice(0, 50), access: sel.access || 'edit',
      members: kinds.map((k, i) => ({ kind: k, role: mode === 'pipeline' ? String((sel.roles || [])[i] || '') : '' })),
      mode, max_rounds: Math.min(6, Math.max(1, Number(sel.rounds) || 3)),
    };
  }

  const ESC = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
  function escHtml(t) { return String(t).replace(/[&<>"']/g, c => ESC[c]); }

  /** Inline markdown on already-escaped text: `code`, **bold**, *italic*. Links stay text. */
  function inlineMd(escaped) {
    const parts = escaped.split(/(`[^`\n]+`)/g);
    return parts.map((p, i) => i % 2
      ? '<code>' + p.slice(1, -1) + '</code>'
      : p.replace(/\*\*([^*\n]+)\*\*/g, '<b>$1</b>').replace(/(^|[^*\w])\*(\S(?:[^*\n]*\S)?)\*(?!\w)/g, '$1<i>$2</i>')).join('');
  }

  /**
   * The markdown agents write, as safe HTML: everything is escaped first, then a small subset is
   * turned back into tags (fenced code, headings, lists, quotes, paragraphs, inline code/bold).
   */
  function renderMarkdown(text) {
    const lines = String(text || '').replace(/\r\n?/g, '\n').split('\n');
    const out = [];
    let i = 0;
    let para = [];
    const flush = () => { if (para.length) { out.push('<p>' + para.map(l => inlineMd(escHtml(l))).join('<br>') + '</p>'); para = []; } };
    while (i < lines.length) {
      const line = lines[i];
      const fence = /^\s*```\s*([\w+-]*)\s*$/.exec(line);
      if (fence) {
        flush();
        const body = [];
        i++;
        while (i < lines.length && !/^\s*```\s*$/.test(lines[i])) body.push(lines[i++]);
        i++; // closing fence (or end of a still-streaming block)
        out.push('<pre class="code"' + (fence[1] ? ' data-lang="' + escHtml(fence[1]) + '"' : '') + '><code>' + escHtml(body.join('\n')) + '</code></pre>');
        continue;
      }
      const h = /^(#{1,4})\s+(.+)$/.exec(line);
      if (h) { flush(); out.push('<h' + (h[1].length + 2) + '>' + inlineMd(escHtml(h[2])) + '</h' + (h[1].length + 2) + '>'); i++; continue; }
      const li = /^\s*([-*+]|\d+[.)])\s+/.exec(line);
      if (li) {
        flush();
        const ordered = /\d/.test(li[1]);
        const items = [];
        while (i < lines.length) {
          const m = /^\s*([-*+]|\d+[.)])\s+(.*)$/.exec(lines[i]);
          if (!m || /\d/.test(m[1]) !== ordered) break;
          items.push('<li>' + inlineMd(escHtml(m[2])) + '</li>');
          i++;
        }
        out.push((ordered ? '<ol>' : '<ul>') + items.join('') + (ordered ? '</ol>' : '</ul>'));
        continue;
      }
      if (/^\s*>\s?/.test(line)) {
        flush();
        const q = [];
        while (i < lines.length && /^\s*>\s?/.test(lines[i])) q.push(lines[i++].replace(/^\s*>\s?/, ''));
        out.push('<blockquote>' + q.map(l => inlineMd(escHtml(l))).join('<br>') + '</blockquote>');
        continue;
      }
      if (/^\s*([-*_])\1{2,}\s*$/.test(line)) { flush(); out.push('<hr>'); i++; continue; }
      if (!line.trim()) { flush(); i++; continue; }
      para.push(line);
      i++;
    }
    flush();
    return out.join('');
  }

  /** The backend speaks English; the console speaks Chinese. Unknown messages pass through. */
  const ZH_ERRORS = [
    [/^(.+) is not installed on (.+) \(or not on the login PATH\)$/, '$2 上没有安装 $1（或不在登录 shell 的 PATH 里）'],
    [/^folder (.+) not found on (.+)$/, '$2 上找不到文件夹 $1'],
    [/^(.+) is not in the VPS folder$/, '$1 不在 VPS 文件夹的 config 里'],
    [/^(.+) is not a folder$/, '$1 不是文件夹'],
    [/^(.+) already exists; pick it as an existing key$/, '$1 已存在，请在「密钥」里选择使用已有的'],
    [/^(.+) already exists$/, '$1 已存在'],
    [/^timed out after (\d+)s$/, '$1 秒内没有响应'],
    [/^at most (\d+) agents$/, '最多选择 $1 个 AI'],
    [/^still running$/, '还在运行中，请等它结束或先停止'],
    [/^stopped$/, '已停止'],
    [/^empty message$/, '消息是空的'],
    [/^message too long$/, '消息太长了'],
    [/^pick at least one agent$/, '请至少选择一个 AI'],
    [/^a group needs at least two agents$/, '群聊至少需要两个 AI'],
    [/^a single chat has one agent$/, '单聊只能选一个 AI'],
    [/^pick a folder on a VPS$/, '请先在 VPS 上打开一个文件夹'],
    [/^at most 50 focus files$/, '重点文件最多 50 个'],
    [/^both sides are this machine: use Explorer$/, '两边都是本机，请用资源管理器'],
    [/^cannot copy a folder into itself$/, '不能把文件夹复制到它自己里面'],
    [/^it is already in that folder$/, '它已经在这个文件夹里了'],
    [/^paths may not start with '-'$/, "路径不能以 '-' 开头"],
    [/^both sides need a path$/, '源和目标都需要路径'],
    [/^no such chat$/, '这个对话已经关闭'],
    [/^name: 1–40.*$/, '名称：1–40 个字母、数字或 . _ -'],
    [/^name: pick a file or folder name$/, '请输入文件或文件夹名'],
    [/^name: no slashes.*$/, '名字里不能有斜杠或换行，最长 255 字节'],
    [/^name: no leading or trailing spaces$/, '名字首尾不能有空格'],
    [/^already exists$/, '同名的文件或文件夹已经存在'],
    [/^not a regular file$/, '不是普通文件，无法预览'],
    [/^refusing to delete a top-level folder$/, '为了安全，不能删除 / 或顶层目录（如 /root、/etc）'],
    [/^refusing to rename a drive$/, '不能重命名整个磁盘'],
    [/^delete files on this machine in Explorer$/, '本机文件请在资源管理器里删除（有回收站）'],
    [/^path: .*$/, '路径不合法'],
    [/^address: .*$/, '地址：填主机名或 IP'],
    [/^user: .*$/, '用户：Linux 用户名，比如 root 或 ubuntu'],
    [/^port: .*$/, '端口：1–65535'],
    [/^pick a key file inside the VPS folder$/, '请选择 VPS 文件夹里的密钥文件'],
    [/^.*Connection refused.*$/, '连接被拒绝（端口没开或 sshd 没运行）：$&'],
    [/^.*Permission denied \(publickey.*$/, '公钥认证失败（公钥还没放进 VPS 的 authorized_keys？）：$&'],
    [/^.*Could not resolve hostname.*$/, '解析不了主机名：$&'],
    [/^.*(?:Connection timed out|Operation timed out).*$/, '连接超时：$&'],
    [/^.*(?:root\/sudo privileges|as root).*$/i, '这个 AI 在 root 用户下拒绝「完全放行」，请改用「可改文件」或换成非 root 用户：$&'],
    [/^.*Host key verification failed.*$/, '主机密钥校验失败（VPS 可能重装过，需要清理 known_hosts）：$&'],
  ];
  function zhError(msg) {
    const m = String(msg == null ? '' : msg);
    for (const [re, to] of ZH_ERRORS) if (re.test(m)) return m.replace(re, to);
    return m;
  }

  /** "8s", "2m05s", "1h03m" */
  function elapsedText(ms) {
    if (!Number.isFinite(ms) || ms < 0) return '';
    const t = Math.round(ms / 1000);
    if (t < 60) return t + 's';
    if (t < 3600) return Math.floor(t / 60) + 'm' + String(t % 60).padStart(2, '0') + 's';
    return Math.floor(t / 3600) + 'h' + String(Math.floor(t / 60) % 60).padStart(2, '0') + 'm';
  }

  const MAX_MEMBERS = 6;
  /** Display names as the backend gives them: "Codex #1", "Codex #2" when a CLI appears twice. */
  function memberLabels(kinds) {
    return kinds.map((k, i) => {
      const label = AGENTS[k] ? AGENTS[k].label : k;
      const same = kinds.filter(x => x === k).length;
      return same > 1 ? `${label} #${kinds.slice(0, i + 1).filter(x => x === k).length}` : label;
    });
  }

  /** Whether a finished copy landed in the folder a pane shows (so that pane reloads). */
  function jobLandsIn(job, host, dir) {
    if (!job || typeof job.to !== 'string' || dir == null) return false;
    if (host) {
      const want = host + ':' + (dir === '/' ? '/' : String(dir).replace(/\/+$/, '') + '/');
      return job.to === want;
    }
    if (/^[A-Za-z]:/.test(job.to) === false) return false;
    return job.to.replace(/[\\/]+$/, '').toLowerCase() === String(dir).replace(/[\\/]+$/, '').toLowerCase();
  }

  /** Total cost and time of the turns so far (only what the CLIs reported). */
  function chatTotals(state) {
    let cost = 0; let ms = 0; let costs = 0;
    for (const b of (state && state.blocks) || []) {
      if (b.kind !== 'turn' || !b.meta) continue;
      if (Number.isFinite(b.meta.cost)) { cost += b.meta.cost; costs++; }
      if (Number.isFinite(b.meta.ms)) ms += b.meta.ms;
    }
    return { cost: costs ? cost : null, ms };
  }

  /** The conversation as Markdown, for the clipboard. */
  function transcriptMarkdown(state, spec) {
    const out = [];
    if (spec) out.push(`# ${spec.host}:${spec.cwd}`, '', `模式：${{ single: '单聊', pipeline: '分工', roundtable: '一起做' }[spec.mode] || spec.mode}`, '');
    for (const b of (state && state.blocks) || []) {
      if (b.kind === 'user') { out.push('## 我', '', b.text, ''); continue; }
      out.push(`## ${b.label}${b.stage ? `（${b.stage}）` : ''}${b.ok === false ? ' ✗' : ''}`, '');
      for (const it of b.items) {
        if (it.type === 'text') out.push(it.text, '');
        else if (it.type === 'error') out.push(`> 错误：${it.text}`, '');
        else out.push(`- 🔧 ${it.name}${it.detail ? ' · `' + it.detail.replace(/`/g, "'") + '`' : ''}${it.result ? (it.result.ok ? ' ✓' : ' ✗') : ''}`, '');
      }
    }
    if (state && state.end) out.push(`---`, '', reasonText(state.end.reason));
    return out.join('\n').replace(/\n{3,}/g, '\n\n').trim() + '\n';
  }

  const api = { chatTotals, transcriptMarkdown, jobLandsIn, memberLabels, elapsedText, zhError, escHtml, renderMarkdown, formatSize, joinPath, parentPath, crumbs, memberColor, reduceChat, reasonText, metaText, chatSpec, AGENTS };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  if (typeof window === 'undefined' || !window.__TAURI__) return;

  // ---------- in the app ----------

  const invoke = window.__TAURI__.core.invoke;
  const listen = window.__TAURI__.event.listen;
  const $ = s => document.querySelector(s);
  const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };

  const ui = {
    folder: null, hosts: [], probes: {},
    panes: [{ host: '', path: '', listing: null, sel: new Set(), err: '' }, { host: '', path: '', listing: null, sel: new Set(), err: '' }],
    focusPane: 1,
    chat: { id: null, state: null, agents: [], mode: 'pipeline', roles: [], rounds: 3, access: 'edit', spec: null },
    jobs: new Map(),
  };

  function toast(text, bad) {
    const t = $('#toast');
    t.textContent = bad ? zhError(text) : text; t.className = 'show' + (bad ? ' bad' : '');
    clearTimeout(toast.t); toast.t = setTimeout(() => { t.className = ''; }, 3200);
  }

  // ----- VPS list -----

  async function loadFolder() {
    ui.folder = await invoke('dc_vps_folder');
    ui.hosts = await invoke('dc_vps_list').catch(e => { toast(String(e), true); return []; });
    renderSide();
    // The second pane starts on the first VPS
    if (!ui.panes[1].host && ui.hosts.length) { ui.panes[1].host = ui.hosts[0].alias; ui.panes[1].path = '~'; }
    renderPaneHeads(); loadPane(0); loadPane(1);
  }

  function renderSide() {
    $('#folder-path').textContent = ui.folder ? ui.folder.dir : '';
    $('#folder-path').title = ui.folder ? ui.folder.dir : '';
    const list = $('#hosts'); list.textContent = '';
    if (!ui.hosts.length) list.appendChild(el('div', 'empty', ui.folder && ui.folder.config_exists ? 'config 里还没有具体的 Host。' : '这个文件夹里还没有 config。点下面「添加 VPS」。'));
    for (const h of ui.hosts) {
      const row = el('div', 'host'); row.dataset.alias = h.alias; row.tabIndex = 0; row.setAttribute('role', 'button');
      const p = ui.probes[h.alias];
      const dot = el('span', 'dot ' + (p ? (p.error ? 'bad' : 'ok') : ''));
      const name = el('span', 'name', h.alias);
      const sub = el('span', 'sub', `${h.user ? h.user + '@' : ''}${h.hostname || h.alias}${h.port && h.port !== 22 ? ':' + h.port : ''}`);
      const ag = el('span', 'agents');
      if (p && p.agents) for (const a of p.agents) ag.appendChild(el('span', 'chip', AGENTS[a] ? AGENTS[a].label : a));
      if (p && p.error) ag.appendChild(el('span', 'chip bad', '连接失败'));
      row.append(dot, el('span', 'txt', null)); row.lastChild.append(name, sub, ag);
      row.title = p && p.error ? zhError(p.error) : (p ? p.system : '点击浏览它的文件夹');
      row.onclick = () => { const i = ui.focusPane; ui.panes[i].host = h.alias; ui.panes[i].path = '~'; ui.panes[i].sel.clear(); renderPaneHeads(); loadPane(i); probe(h.alias); };
      row.onkeydown = ev => { if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); row.onclick(); } };
      const term = el('button', 'term', '>_'); term.title = '打开 ssh 终端';
      term.onclick = ev => { ev.stopPropagation(); openTerminal(h.alias); };
      row.appendChild(term);
      list.appendChild(row);
    }
  }

  function openTerminal(alias) {
    invoke('dc_vps_terminal', { alias }).catch(e => toast('打不开终端：' + e, true));
  }

  // One probe per VPS at a time: renders ask for it freely
  const probing = new Map();
  function probe(alias, force) {
    if (ui.probes[alias] && !force && !ui.probes[alias].error) return Promise.resolve(ui.probes[alias]);
    if (probing.has(alias)) return probing.get(alias);
    if (force) { delete ui.probes[alias]; renderSide(); renderChatSetup(); }
    const p = invoke('dc_vps_probe', { alias })
      .then(r => { ui.probes[alias] = r; }, e => { ui.probes[alias] = { error: String(e), agents: [] }; })
      .then(() => { probing.delete(alias); renderSide(); renderChatSetup(); return ui.probes[alias]; });
    probing.set(alias, p);
    return p;
  }

  // ----- add VPS -----

  function openAdd() {
    const dlg = $('#add'); const f = $('#add-form'); f.reset(); $('#add-result').hidden = true; f.hidden = false;
    const keySel = $('#add-key'); keySel.textContent = '';
    keySel.appendChild(new Option('生成新的 ed25519 密钥（推荐）', ''));
    for (const k of (ui.folder && ui.folder.keys) || []) keySel.appendChild(new Option('使用已有：' + k, k));
    dlg.showModal();
  }

  async function submitAdd(ev) {
    ev.preventDefault();
    const v = { alias: $('#add-alias').value.trim(), hostname: $('#add-host').value.trim(), user: $('#add-user').value.trim() || 'root', port: Number($('#add-port').value) || 22, existing_key: $('#add-key').value || null };
    $('#add-err').textContent = '';
    try {
      const r = await invoke('dc_vps_add', { value: v });
      $('#add-form').hidden = true; $('#add-result').hidden = false;
      $('#add-pub').textContent = r.public_key || '（未找到公钥文件）';
      $('#add-cmd').textContent = r.install_command || '';
      $('#add-backup').textContent = r.backup ? '原 config 已备份为 ' + r.backup : '';
      await loadFolder();
    } catch (e) { $('#add-err').textContent = zhError(e); }
  }

  // ----- panes -----

  function locations() { return [{ value: '', label: '本机' }].concat(ui.hosts.map(h => ({ value: h.alias, label: h.alias }))); }

  function renderPaneHeads() {
    ui.panes.forEach((p, i) => {
      const sel = $(`#pane${i} .loc`); sel.textContent = '';
      for (const l of locations()) sel.appendChild(new Option(l.label, l.value));
      sel.value = p.host;
      let kind = $(`#pane${i} .kind`);
      if (!kind) { kind = el('span', 'kind'); sel.after(kind); }
      kind.textContent = p.host ? 'VPS' : '本机'; kind.className = 'kind' + (p.host ? ' vps' : '');
      const cr = $(`#pane${i} .crumbs`); cr.textContent = '';
      const shownPath = p.listing ? p.listing.path : p.path;
      crumbs(p.host, shownPath === '~' ? '' : shownPath).forEach((c, k, all) => {
        const b = el('button', 'crumb', c.label); b.onclick = () => { p.path = c.path; p.sel.clear(); loadPane(i); };
        cr.appendChild(b); if (k < all.length - 1 && c.label !== '/') cr.appendChild(el('span', 'sep', p.host ? '/' : '›'));
      });
      $(`#pane${i}`).classList.toggle('focus', ui.focusPane === i);
    });
    const cur = ui.panes[ui.focusPane].host;
    document.querySelectorAll('.host').forEach(h => h.classList.toggle('cur', h.dataset.alias === cur));
  }

  // ----- keyboard in a pane: ↑↓ move, Enter opens, Backspace goes up, F5 reloads, Ctrl+A all -----
  function paneKey(i, ev) {
    const p = ui.panes[i];
    if (!p.listing) return;
    const names = p.listing.entries.map(e => e.name);
    const cur = [...p.sel].pop();
    const at = names.indexOf(cur);
    if (ev.key === 'ArrowDown' || ev.key === 'ArrowUp') {
      ev.preventDefault();
      if (!names.length) return;
      const next = at < 0 ? 0 : Math.min(names.length - 1, Math.max(0, at + (ev.key === 'ArrowDown' ? 1 : -1)));
      select(i, names[next], ev.shiftKey ? { shiftKey: true } : null);
      const row = $(`#pane${i} .row[data-name="${CSS.escape(names[next])}"]`); if (row) row.scrollIntoView({ block: 'nearest' });
    } else if (ev.key === 'Enter' && at >= 0) {
      openEntry(i, p.listing.entries[at]);
    } else if (ev.key === 'F2' && at >= 0) {
      ev.preventDefault(); renameEntry(i, p.listing.entries[at]);
    } else if (ev.key === 'Delete' && at >= 0 && p.host) {
      ev.preventDefault(); const r = $(`#pane${i} .row[data-name="${CSS.escape(cur)}"]`);
      const b = r ? r.getBoundingClientRect() : { left: 200, bottom: 200 };
      openMenu(b.left + 40, b.bottom, i, p.listing.entries[at]);
    } else if (ev.key === 'Backspace') {
      ev.preventDefault(); p.path = parentPath(p.host, p.listing.path); p.sel.clear(); loadPane(i);
    } else if (ev.key === 'F5') {
      ev.preventDefault(); loadPane(i);
    } else if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === 'a') {
      ev.preventDefault(); p.sel = new Set(names); renderRows(i); renderChatSetup();
    }
  }

  // ----- resizable chat column, remembered per viewer -----
  function initSplit() {
    const split = $('#split'); const app = $('#app');
    const apply = w => app.style.setProperty('--chat-w', Math.round(w) + 'px');
    try { const w = Number(localStorage.getItem('agentisland.chatWidth')); if (w > 300) apply(w); } catch (e) { /* storage off */ }
    split.addEventListener('pointerdown', ev => {
      ev.preventDefault(); split.setPointerCapture(ev.pointerId); split.classList.add('drag');
      const move = e => apply(Math.min(window.innerWidth - 230 - 420, Math.max(340, window.innerWidth - e.clientX)));
      const up = () => {
        split.classList.remove('drag'); split.removeEventListener('pointermove', move); split.removeEventListener('pointerup', up);
        try { localStorage.setItem('agentisland.chatWidth', String(parseFloat(getComputedStyle(app).getPropertyValue('--chat-w')) || '')); } catch (e) { /* storage off */ }
      };
      split.addEventListener('pointermove', move); split.addEventListener('pointerup', up);
    });
  }

  async function loadPane(i) {
    const p = ui.panes[i];
    // Only the newest request for a pane may land: a slow VPS must not overwrite a later folder
    const seq = p.seq = (p.seq || 0) + 1;
    const body = $(`#pane${i} .rows`); body.textContent = ''; body.appendChild(el('div', 'empty', '加载中…'));
    let listing = null; let err = '';
    try { listing = await invoke('dc_vps_ls', { host: p.host, path: p.path }); }
    catch (e) { err = zhError(e); }
    if (seq !== p.seq) return;
    p.listing = listing; p.err = err;
    if (listing) p.path = listing.path;
    renderPaneHeads(); renderRows(i); renderChatSetup();
  }

  function renderRows(i) {
    const p = ui.panes[i]; const body = $(`#pane${i} .rows`); body.textContent = '';
    if (p.err) { body.appendChild(el('div', 'empty bad', p.err)); return; }
    if (!p.listing) return;
    if (!p.listing.entries.length) body.appendChild(el('div', 'empty', '空文件夹'));
    for (const e of p.listing.entries) {
      const r = el('div', 'row ' + e.kind); r.dataset.name = e.name;
      if (p.sel.has(e.name)) r.classList.add('sel');
      r.append(el('span', 'ico', e.kind === 'dir' ? '📁' : e.kind === 'link' ? '🔗' : '📄'), el('span', 'nm', e.name), el('span', 'sz', e.kind === 'dir' ? '' : formatSize(e.size)), el('span', 'tm', e.modified ? new Date(e.modified).toLocaleString() : ''));
      r.onclick = ev => { select(i, e.name, ev); };
      r.ondblclick = () => openEntry(i, e);
      r.oncontextmenu = ev => { ev.preventDefault(); ev.stopPropagation(); if (!p.sel.has(e.name)) select(i, e.name); openMenu(ev.clientX, ev.clientY, i, e); };
      r.onpointerdown = ev => startDrag(ev, i, e.name);
      body.appendChild(r);
    }
    if (p.listing.truncated) body.appendChild(el('div', 'empty', '只显示前 2000 项'));
  }

  function select(i, name, ev) {
    ui.focusPane = i;
    const rowsEl = $(`#pane${i} .rows`); if (document.activeElement !== rowsEl) rowsEl.focus({ preventScroll: true });
    const p = ui.panes[i];
    if (ev && (ev.ctrlKey || ev.metaKey)) { if (p.sel.has(name)) p.sel.delete(name); else p.sel.add(name); }
    else if (ev && ev.shiftKey && p.sel.size) {
      const names = p.listing.entries.map(e => e.name); const last = [...p.sel].pop();
      const [a, b] = [names.indexOf(last), names.indexOf(name)].sort((x, y) => x - y);
      for (let k = a; k <= b; k++) p.sel.add(names[k]);
    } else { p.sel.clear(); p.sel.add(name); }
    renderPaneHeads(); renderRows(i); renderChatSetup();
  }

  // ----- open, preview, context menu, new folder / rename / delete -----

  function openEntry(i, e) {
    const p = ui.panes[i];
    if (e.kind === 'file') { previewEntry(i, e); return; }
    p.path = joinPath(p.host, p.listing.path, e.name); p.sel.clear(); loadPane(i);
  }

  /** A small in-page text prompt (WebView2 here has no window.prompt). Resolves null on cancel. */
  function askText(title, note, value, placeholder) {
    return new Promise(resolve => {
      const dlg = $('#ask'); const inp = $('#ask-input');
      $('#ask-title').textContent = title; $('#ask-note').textContent = note || ''; $('#ask-err').textContent = '';
      inp.value = value || ''; inp.placeholder = placeholder || '';
      let done = false;
      const finish = v => { if (done) return; done = true; if (dlg.open) dlg.close(); resolve(v); };
      $('#ask-form').onsubmit = ev => { ev.preventDefault(); finish(inp.value.trim()); };
      $('#ask-cancel').onclick = () => finish(null);
      dlg.onclose = () => finish(null);
      dlg.showModal();
      inp.focus();
      // Select the name without its extension, as Explorer does
      const dot = inp.value.lastIndexOf('.');
      inp.setSelectionRange(0, dot > 0 ? dot : inp.value.length);
    });
  }

  async function previewEntry(i, e) {
    const p = ui.panes[i];
    const path = joinPath(p.host, p.listing.path, e.name);
    const dlg = $('#preview'); const body = $('#preview-body');
    $('#preview-title').textContent = e.name;
    $('#preview-sub').textContent = `${p.host ? p.host + ':' : ''}${path} · ${formatSize(e.size)}`;
    body.textContent = '读取中…'; body.className = 'note';
    dlg.showModal();
    try {
      const r = await invoke('dc_fs_read', { host: p.host, path });
      if (r.binary) { body.textContent = '这是二进制文件，无法预览。'; return; }
      body.className = '';
      body.textContent = r.text + (r.truncated ? '\n\n…（只显示前 64 KB）' : '');
    } catch (err) { body.textContent = zhError(err); body.className = 'note bad'; }
  }

  async function newFolder(i) {
    const p = ui.panes[i];
    if (!p.listing || (!p.host && !p.listing.path)) return;
    const name = await askText('新建文件夹', `在 ${p.host ? p.host + ':' : ''}${p.listing.path} 里`, '新建文件夹');
    if (!name) return;
    try { await invoke('dc_fs_mkdir', { host: p.host, dir: p.listing.path, name }); p.sel = new Set([name]); loadPane(i); }
    catch (err) { toast(err, true); }
  }

  async function renameEntry(i, e) {
    const p = ui.panes[i];
    const name = await askText('重命名', e.name, e.name);
    if (!name || name === e.name) return;
    try { await invoke('dc_fs_rename', { host: p.host, path: joinPath(p.host, p.listing.path, e.name), name }); p.sel = new Set([name]); loadPane(i); }
    catch (err) { toast(err, true); }
  }

  async function removeSelected(i) {
    const p = ui.panes[i];
    const names = [...p.sel];
    for (const name of names) {
      try { await invoke('dc_fs_remove', { host: p.host, path: joinPath(p.host, p.listing.path, name) }); }
      catch (err) { toast(`删除 ${name} 失败：${zhError(err)}`, true); break; }
    }
    p.sel.clear(); loadPane(i);
  }

  function closeMenu() { const m = $('#menu'); m.hidden = true; m.textContent = ''; }
  window.addEventListener('pointerdown', ev => { if (!ev.target.closest('#menu')) closeMenu(); }, true);
  window.addEventListener('keydown', ev => { if (ev.key === 'Escape') closeMenu(); });
  window.addEventListener('blur', closeMenu);

  /** Right-click menu on a row (`e`) or on the empty part of a pane (`e` null). */
  function openMenu(x, y, i, e) {
    const p = ui.panes[i]; const m = $('#menu'); m.textContent = '';
    ui.focusPane = i;
    const item = (label, fn) => { const b = el('button', 'mi', label); b.onclick = () => { closeMenu(); fn(); }; m.appendChild(b); return b; };
    const sep = () => m.appendChild(el('div', 'msep'));
    const many = e && p.sel.size > 1;
    if (e && !many) {
      item(e.kind === 'file' ? '预览' : '打开', () => openEntry(i, e));
      item('复制路径', () => navigator.clipboard.writeText((p.host ? p.host + ':' : '') + joinPath(p.host, p.listing.path, e.name)).then(() => toast('已复制路径')));
      item('重命名…  F2', () => renameEntry(i, e));
    }
    if (p.listing && (p.host || p.listing.path)) { if (e) sep(); item('新建文件夹…', () => newFolder(i)); }
    item('刷新  F5', () => loadPane(i));
    if (e && p.host) {
      sep();
      const label = many ? `删除 ${p.sel.size} 项…` : '删除…';
      // Two steps instead of confirm(): the first click arms the button
      const b = el('button', 'mi danger', label);
      b.onclick = () => {
        if (!b.classList.contains('armed')) { b.classList.add('armed'); b.textContent = many ? `确认永久删除 ${p.sel.size} 项？` : `确认永久删除「${e.name}」？`; return; }
        closeMenu(); removeSelected(i);
      };
      m.appendChild(b);
    }
    m.hidden = false;
    const r = m.getBoundingClientRect();
    m.style.left = Math.max(4, Math.min(x, window.innerWidth - r.width - 6)) + 'px';
    m.style.top = Math.max(4, Math.min(y, window.innerHeight - r.height - 6)) + 'px';
  }

  // ----- drag between panes (pointer events: Tauri's OS drop handler disables HTML5 dnd) -----

  let drag = null;
  function startDrag(ev, i, name) {
    if (ev.button !== 0) return;
    drag = { i, name, x: ev.clientX, y: ev.clientY, ghost: null };
  }
  window.addEventListener('pointermove', ev => {
    if (!drag) return;
    if (!drag.ghost) {
      if (Math.hypot(ev.clientX - drag.x, ev.clientY - drag.y) < 6) return;
      const p = ui.panes[drag.i];
      if (!p.sel.has(drag.name)) { p.sel.clear(); p.sel.add(drag.name); renderRows(drag.i); }
      drag.ghost = el('div', 'ghost', p.sel.size === 1 ? [...p.sel][0] : `${p.sel.size} 个项目`);
      document.body.appendChild(drag.ghost);
    }
    drag.ghost.style.left = ev.clientX + 12 + 'px'; drag.ghost.style.top = ev.clientY + 8 + 'px';
    const t = dropTarget(ev.clientX, ev.clientY);
    document.querySelectorAll('.pane.drop, .row.drop').forEach(x => x.classList.remove('drop'));
    if (t && t.pane !== drag.i) { $(`#pane${t.pane}`).classList.add('drop'); if (t.row) t.row.classList.add('drop'); }
  });
  window.addEventListener('pointerup', ev => {
    if (!drag) return;
    const d = drag; drag = null;
    document.querySelectorAll('.pane.drop, .row.drop').forEach(x => x.classList.remove('drop'));
    if (!d.ghost) return;
    d.ghost.remove();
    const t = dropTarget(ev.clientX, ev.clientY);
    if (!t || t.pane === d.i) return;
    const from = ui.panes[d.i];
    for (const name of from.sel) transfer({ host: from.host, path: joinPath(from.host, from.listing.path, name) }, t.place);
  });

  function dropTarget(x, y) {
    const hit = document.elementFromPoint(x, y);
    const paneEl = hit && hit.closest('.pane');
    if (!paneEl) return null;
    const i = Number(paneEl.dataset.pane);
    const p = ui.panes[i];
    if (!p.listing) return null;
    const row = hit.closest('.row.dir');
    const path = row ? joinPath(p.host, p.listing.path, row.dataset.name) : p.listing.path;
    if (!p.host && !path) return null; // the drive list is not a destination
    return { pane: i, row, place: { host: p.host, path } };
  }

  async function transfer(src, dst) {
    try { const j = await invoke('dc_transfer_start', { src, dst }); ui.jobs.set(j.id, j); renderJobs(); }
    catch (e) { toast('传输失败：' + e, true); }
  }

  // Files dropped from Explorer land in whichever pane is under the pointer
  try {
    window.__TAURI__.webview.getCurrentWebview().onDragDropEvent(ev => {
      const d = ev.payload;
      if (d.type !== 'drop' || !d.paths || !d.paths.length) return;
      const k = window.devicePixelRatio || 1;
      const t = dropTarget(d.position.x / k, d.position.y / k);
      if (!t) return;
      if (!t.place.host) { toast('拖到本机：请用资源管理器'); return; }
      for (const path of d.paths) transfer({ host: '', path }, t.place);
    });
  } catch (e) { /* older runtime: drop from Explorer unavailable */ }

  function renderJobs() {
    const box = $('#jobs'); box.textContent = '';
    const jobs = [...ui.jobs.values()].sort((a, b) => b.id - a.id).slice(0, 8);
    $('#jobs-wrap').hidden = !jobs.length;
    for (const j of jobs) {
      const r = el('div', 'job ' + j.status);
      const st = { running: '传输中…', done: '完成', failed: '失败', cancelled: '已取消' }[j.status] || j.status;
      r.append(el('span', 'st', st), el('span', 'path', `${j.from}  →  ${j.to}`));
      r.lastChild.title = `${j.from}  →  ${j.to}`;
      if (j.error) { const e = el('span', 'err', zhError(j.error)); e.title = j.error; r.appendChild(e); }
      if (j.started_ms) r.appendChild(el('span', 'el', elapsedText((j.status === 'running' ? Date.now() : j.ended_ms) - j.started_ms)));
      if (j.status === 'running') { const c = el('button', 'mini', '取消'); c.onclick = () => invoke('dc_transfer_cancel', { id: j.id }); r.appendChild(c); }
      box.appendChild(r);
    }
  }
  // Running jobs show a live elapsed time
  setInterval(() => { if ([...ui.jobs.values()].some(j => j.status === 'running')) renderJobs(); }, 1000);
  function clearFinished() { for (const [id, j] of ui.jobs) if (j.status !== 'running') ui.jobs.delete(id); renderJobs(); }

  listen('dc://transfer', ev => {
    const j = ev.payload; ui.jobs.set(j.id, j); renderJobs();
    if (j.status === 'done') ui.panes.forEach((p, i) => { if (p.listing && jobLandsIn(j, p.host, p.listing.path)) loadPane(i); });
  }).catch(() => {});

  // ----- chat -----

  function workspace() {
    const p = ui.panes[ui.focusPane].host ? ui.panes[ui.focusPane] : ui.panes.find(x => x.host);
    if (!p || !p.host || !p.listing) return null;
    const files = [...p.sel].filter(n => { const e = p.listing.entries.find(x => x.name === n); return e && e.kind !== 'dir'; });
    const dirs = [...p.sel].filter(n => { const e = p.listing.entries.find(x => x.name === n); return e && e.kind === 'dir'; });
    // A single selected folder becomes the workspace itself
    const cwd = dirs.length === 1 && !files.length ? joinPath(p.host, p.listing.path, dirs[0]) : p.listing.path;
    return { host: p.host, cwd, files: dirs.length === 1 && !files.length ? [] : files };
  }

  function renderChatSetup() {
    if (ui.chat.id) return; // the setup is locked once a chat runs
    const ws = workspace();
    const box = $('#setup'); box.textContent = '';
    if (!ws) { box.appendChild(el('div', 'empty', '在任一栏打开一台 VPS 上的文件夹（可再选中文件），就能在那里和 AI 对话。')); return; }
    box.appendChild(el('div', 'ws', `${ws.host}:${ws.cwd}`));
    if (ws.files.length) box.appendChild(el('div', 'wsfiles', '重点文件：' + ws.files.join('、')));
    const pr = ui.probes[ws.host];
    if (!pr) { box.appendChild(el('div', 'empty', '正在检测这台 VPS 上的 AI…')); probe(ws.host); return; }
    if (pr.error) {
      box.appendChild(el('div', 'empty bad', '连接失败：' + zhError(pr.error)));
      const acts = el('div', 'acts-row');
      const t = el('button', 'btn', '打开终端'); t.onclick = () => openTerminal(ws.host);
      const b = el('button', 'btn pri', '重试'); b.onclick = () => probe(ws.host, true);
      acts.append(t, b); box.appendChild(acts);
      return;
    }
    if (!pr.agents.length) {
      box.appendChild(el('div', 'empty', '这台 VPS 上没有检测到 Claude Code / Codex / Gemini CLI。可以在 VPS 上安装（并完成登录或配置 API Key）后点「重新检测」：'));
      for (const k of Object.keys(AGENTS)) box.appendChild(el('code', 'install', AGENTS[k].install));
      const acts = el('div', 'acts-row');
      const t = el('button', 'btn', '打开终端安装'); t.onclick = () => openTerminal(ws.host);
      const b = el('button', 'btn pri', '重新检测'); b.onclick = () => probe(ws.host, true);
      acts.append(t, b); box.appendChild(acts);
      return;
    }
    // Agents this VPS no longer offers (the workspace moved to another one) drop out
    for (let i = ui.chat.agents.length - 1; i >= 0; i--) if (!pr.agents.includes(ui.chat.agents[i])) removeMember(i);
    const picks = el('div', 'picks');
    for (const a of pr.agents) {
      const b = el('button', 'pick');
      b.append(el('span', 'plus', '＋'), el('span', null, AGENTS[a] ? AGENTS[a].label : a));
      b.disabled = ui.chat.agents.length >= MAX_MEMBERS;
      b.onclick = () => { ui.chat.agents.push(a); syncRoles(); renderChatSetup(); };
      picks.appendChild(b);
    }
    box.append(el('div', 'lbl', '添加 AI（同一个 AI 可以加多次；一个是单聊，多个是群聊）'), picks);
    if (ui.chat.agents.length) {
      const labels = memberLabels(ui.chat.agents);
      const list = el('div', 'members');
      ui.chat.agents.forEach((a, i) => {
        const m = el('span', 'member'); m.style.setProperty('--c', memberColor(i));
        const x = el('button', 'x', '×'); x.title = '移除'; x.onclick = () => { removeMember(i); renderChatSetup(); };
        m.append(el('span', 'n', String(i + 1)), el('span', null, labels[i]), x);
        list.appendChild(m);
        if (i < ui.chat.agents.length - 1) list.appendChild(el('span', 'arrow', ui.chat.mode === 'roundtable' && ui.chat.agents.length > 1 ? '⇄' : '→'));
      });
      box.append(el('div', 'lbl', ui.chat.agents.length === 1 ? '单聊' : '群聊成员（按顺序发言）'), list);
    }
    if (ui.chat.agents.length >= 2) {
      const modes = el('div', 'seg');
      for (const [m, label, tip] of [['pipeline', '分工', '每个 AI 负责一个环节，依次接力'], ['roundtable', '一起做', '大家轮流在同一工作区推进，直到都说完成']]) {
        const b = el('button', ui.chat.mode === m ? 'on' : '', label); b.title = tip; b.onclick = () => { ui.chat.mode = m; renderChatSetup(); }; modes.appendChild(b);
      }
      box.append(el('div', 'lbl', '群聊模式'), modes, el('div', 'seg-tip', ui.chat.mode === 'pipeline' ? '每个 AI 负责一个环节，后一个拿到前面所有产出；某一环失败即停止。' : '大家轮流在同一工作区推进，看得到彼此的发言；都写 [DONE] 或到轮数上限即结束。'));
      if (ui.chat.mode === 'pipeline') {
        ui.chat.agents.forEach((a, i) => {
          const r = el('div', 'role'); r.style.setProperty('--c', memberColor(i)); r.append(el('span', 'who', `${i + 1}. ${memberLabels(ui.chat.agents)[i]}`));
          const inp = el('input'); inp.value = ui.chat.roles[i] || ''; inp.maxLength = 20; inp.oninput = () => { ui.chat.roles[i] = inp.value; };
          r.appendChild(inp); box.appendChild(r);
        });
      } else {
        const r = el('div', 'role'); r.append(el('span', 'who', '最多轮数'));
        const s = el('select'); for (let n = 1; n <= 6; n++) s.appendChild(new Option(String(n), String(n)));
        s.value = String(ui.chat.rounds); s.onchange = () => { ui.chat.rounds = Number(s.value); }; r.appendChild(s); box.appendChild(r);
      }
    }
    const acc = el('div', 'role'); acc.append(el('span', 'who', '权限'));
    const sel = el('select');
    for (const [v, l] of [['read_only', '只读'], ['edit', '可改文件（默认）'], ['full', '完全放行（可执行任意命令）']]) sel.appendChild(new Option(l, v));
    sel.value = ui.chat.access; sel.onchange = () => { ui.chat.access = sel.value; }; acc.appendChild(sel); box.appendChild(acc);
  }

  function removeMember(i) {
    ui.chat.agents.splice(i, 1);
    ui.chat.roles.splice(i, 1);
  }

  async function syncRoles() {
    if (ui.chat.agents.length >= 2) {
      const d = await invoke('dc_chat_roles', { n: ui.chat.agents.length }).catch(() => []);
      ui.chat.roles = ui.chat.agents.map((_, i) => ui.chat.roles[i] || d[i] || '');
      renderChatSetup();
    }
  }

  let sending = false;
  async function send() {
    const box = $('#msg'); const text = box.value.trim();
    if (!text || sending || (ui.chat.state && ui.chat.state.running)) return;
    sending = true; syncComposer();
    try {
      if (!ui.chat.id) {
        const ws = workspace();
        if (!ws || !ui.chat.agents.length) { toast('先选一个 VPS 上的文件夹和至少一个 AI', true); return; }
        ui.chat.spec = chatSpec(Object.assign({}, ws, { agents: ui.chat.agents, mode: ui.chat.mode, roles: ui.chat.roles, rounds: ui.chat.rounds, access: ui.chat.access }));
        ui.chat.id = await invoke('dc_chat_start', { spec: ui.chat.spec });
        ui.chat.state = null;
        showChatHead();
      }
      await invoke('dc_chat_send', { chatId: ui.chat.id, message: text });
      box.value = '';
    } catch (e) { toast(String(e), true); }
    finally { sending = false; syncComposer(); }
  }

  const MODE_NAMES = { single: '单聊', pipeline: '分工', roundtable: '一起做' };
  function showChatHead() {
    const sp = ui.chat.spec;
    $('#setup').hidden = true; $('#chat-head').hidden = false;
    $('#chat-title').textContent = `${sp.host}:${sp.cwd}`;
    $('#chat-title').title = sp.files && sp.files.length ? '重点文件：' + sp.files.join('、') : '';
    $('#chat-mode').textContent = MODE_NAMES[sp.mode] || sp.mode;
  }

  /** Send is off while a turn runs (the backend would refuse it anyway). */
  function syncComposer() {
    const running = !!(ui.chat.state && ui.chat.state.running);
    $('#send').disabled = sending || running;
    $('#stop').hidden = !running;
  }

  /** The console was closed while a chat went on: pick the newest one back up. */
  async function restoreChat() {
    try {
      const list = await invoke('dc_chat_list');
      if (!list || !list.length || ui.chat.id) return;
      const c = list[0];
      const evs = await invoke('dc_chat_events', { chatId: c.id });
      Object.assign(ui.chat, { id: c.id, spec: c.spec, state: null });
      for (const e of evs) ui.chat.state = reduceChat(ui.chat.state, e);
      if (ui.chat.state && c.busy) ui.chat.state.running = true;
      showChatHead(); renderLog();
    } catch (e) { /* nothing to restore */ }
  }

  function newChat() {
    if (ui.chat.id) invoke('dc_chat_close', { chatId: ui.chat.id }).catch(() => {});
    Object.assign(ui.chat, { id: null, state: null, spec: null });
    openTools.clear();
    $('#setup').hidden = false; $('#chat-head').hidden = true;
    renderLog(); renderChatSetup();
  }

  const openTools = new Set(); // "turn:index" of tool rows the user expanded
  let logFrame = 0;
  function scheduleLog() { if (!logFrame) logFrame = requestAnimationFrame(() => { logFrame = 0; renderLog(); }); }

  function hintHtml() {
    return '<div class="hint"><div class="big">💬</div><h4>在 VPS 的文件夹里和 AI 一起干活</h4>'
      + '在中间任一栏打开 VPS 上的文件夹，可再选中几个文件作为重点；然后在上方点选 AI，输入任务发送。'
      + '<div class="modes"><div><b>分工</b>每个 AI 负责一个环节（规划 → 实现 → 审查），依次接力。</div>'
      + '<div><b>一起做</b>大家轮流在同一工作区推进，都说 [DONE] 或到轮数上限为止。</div></div></div>';
  }

  function renderLog() {
    const s = ui.chat.state; const log = $('#log');
    // Follow the stream only when the reader is already at the bottom
    const follow = log.scrollHeight - log.scrollTop - log.clientHeight < 80;
    log.textContent = '';
    if (!s) { if (!ui.chat.id) log.innerHTML = hintHtml(); syncComposer(); return; }
    for (const b of s.blocks) {
      if (b.kind === 'user') { log.appendChild(el('div', 'msg user', b.text)); continue; }
      const running = b.ok === null && s.running;
      const t = el('div', 'msg turn' + (running ? ' running' : '')); t.style.setProperty('--c', memberColor(b.member));
      const head = el('div', 'head');
      head.append(el('span', 'av', (b.label || '?').trim().charAt(0).toUpperCase()), el('span', 'who', b.label));
      if (b.stage) head.appendChild(el('span', 'stage', b.stage));
      head.appendChild(running ? el('span', 'state run', '工作中…') : b.ok === null ? el('span', 'state', '未完成') : el('span', 'state ' + (b.ok ? 'ok' : 'bad'), b.ok ? '✓ 完成' : '✗ 失败'));
      t.appendChild(head);
      b.items.forEach((it, k) => {
        if (it.type === 'text') { const d = el('div', 'text md'); d.innerHTML = renderMarkdown(it.text); t.appendChild(d); }
        else if (it.type === 'error') t.appendChild(el('div', 'text err', zhError(it.text)));
        else {
          const key = b.turn + ':' + k;
          const d = el('details', 'tool' + (it.result ? (it.result.ok ? ' ok' : ' bad') : ''));
          d.appendChild(el('summary', null, `🔧 ${it.name}${it.detail ? ' · ' + it.detail : ''}${it.result ? (it.result.ok ? '  ✓' : '  ✗') : (running ? '  …' : '')}`));
          if (it.result && it.result.text) d.appendChild(el('pre', null, it.result.text));
          d.open = openTools.has(key);
          d.addEventListener('toggle', () => { if (d.open) openTools.add(key); else openTools.delete(key); });
          t.appendChild(d);
        }
      });
      if (running && !b.items.length) { const ty = el('div', 'typing'); ty.append(el('i'), el('i'), el('i')); t.appendChild(ty); }
      const m = metaText(b.meta); if (m) t.appendChild(el('div', 'meta', m));
      log.appendChild(t);
    }
    if (s.end) log.appendChild(el('div', 'end ' + (s.end.ok ? 'ok' : 'bad'), reasonText(s.end.reason)));
    syncComposer();
    const tot = chatTotals(s);
    $('#chat-cost').textContent = [tot.ms ? elapsedText(tot.ms) : '', tot.cost != null ? '$' + tot.cost.toFixed(3) : ''].filter(Boolean).join(' · ');
    if (follow) log.scrollTop = log.scrollHeight;
  }

  listen('dc://chat', ev => {
    const e = ev.payload; if (!e || e.chat_id !== ui.chat.id) return;
    // A user message always scrolls to the bottom; stream updates only follow
    if (e.kind === 'user') { const log = $('#log'); log.scrollTop = log.scrollHeight; }
    ui.chat.state = reduceChat(ui.chat.state, e); scheduleLog();
  }).catch(() => {});

  // ----- wiring -----

  ui.panes.forEach((p, i) => {
    $(`#pane${i} .loc`).onchange = ev => { p.host = ev.target.value; p.path = p.host ? '~' : ''; p.sel.clear(); ui.focusPane = i; loadPane(i); if (p.host) probe(p.host); };
    $(`#pane${i} .up`).onclick = () => { p.path = parentPath(p.host, p.listing ? p.listing.path : p.path); p.sel.clear(); loadPane(i); };
    $(`#pane${i} .refresh`).onclick = () => loadPane(i);
    const rows = $(`#pane${i} .rows`); rows.tabIndex = 0; rows.addEventListener('keydown', ev => paneKey(i, ev));
    rows.addEventListener('contextmenu', ev => { ev.preventDefault(); openMenu(ev.clientX, ev.clientY, i, null); });
    $(`#pane${i}`).addEventListener('pointerdown', () => { if (ui.focusPane !== i) { ui.focusPane = i; renderPaneHeads(); renderChatSetup(); } });
  });
  $('#add-btn').onclick = openAdd;
  $('#jobs-clear').onclick = clearFinished;
  $('#add-form').onsubmit = submitAdd;
  $('#add-close').onclick = () => $('#add').close();
  $('#add-done').onclick = () => $('#add').close();
  document.querySelectorAll('[data-copy]').forEach(b => { b.onclick = () => { navigator.clipboard.writeText($(b.dataset.copy).textContent).then(() => toast('已复制')); }; });
  $('#open-folder').onclick = () => invoke('dc_vps_open_folder');
  $('#change-folder').onclick = async () => {
    const d = await askText('更换 VPS 文件夹', '文件夹里的 config 就是 VPS 列表。留空恢复为 ~/.ssh。', ui.folder && ui.folder.custom ? ui.folder.dir : '', 'C:\\Users\\me\\.ssh');
    if (d === null) return;
    try { await invoke('dc_vps_set_folder', { dir: d || null }); ui.probes = {}; await loadFolder(); } catch (e) { toast(String(e), true); }
  };
  $('#reload').onclick = () => { ui.probes = {}; loadFolder(); };
  $('#send').onclick = send;
  $('#msg').addEventListener('keydown', ev => { if (ev.key === 'Enter' && (ev.ctrlKey || ev.metaKey)) send(); });
  $('#stop').onclick = () => { if (ui.chat.id) invoke('dc_chat_stop', { chatId: ui.chat.id }); };
  $('#new-chat').onclick = newChat;
  $('#copy-chat').onclick = () => {
    if (!ui.chat.state) { toast('还没有对话内容'); return; }
    navigator.clipboard.writeText(transcriptMarkdown(ui.chat.state, ui.chat.spec)).then(() => toast('已复制为 Markdown'), e => toast(String(e), true));
  };

  invoke('dc_transfer_list').then(js => { for (const j of js) ui.jobs.set(j.id, j); renderJobs(); }).catch(() => {});
  initSplit(); renderLog();
  loadFolder().catch(e => toast(String(e), true)).then(restoreChat);
})();
