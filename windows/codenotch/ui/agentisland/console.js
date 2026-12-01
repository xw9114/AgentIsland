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
        // `at`: when the console heard it (the backend sends no clock), for the running timer
        blocks.push({ kind: 'turn', turn: e.turn, member: e.member, label: e.label, stage: e.stage || '', items: [], ok: null, meta: null, at: e.at || 0 });
        return Object.assign({}, s, { blocks, gate: null });
      case 'gate':
        // A pipeline waiting for the user between two stages
        return Object.assign({}, s, { blocks, gate: { stage: e.stage, done: e.done || '', next: e.next || '' } });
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
        return Object.assign({}, s, { blocks, running: false, gate: null, end: { ok: e.ok, reason: e.reason } });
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
    [/^held after stage (\d+)$/, '第 $1 环节后按你的决定停下'],
    [/^(.+) failed$/, '$1 失败'],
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
      review: mode === 'pipeline' && !!sel.review,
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
    [/^not waiting for you$/, '它现在没有在等你确认'],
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
    [/^.*Connection closed by .*$/, '连接被对方关闭（机器离线、sshd 拒绝或网络中断）：$&'],
    [/^.*No route to host.*$/, '网络不通（机器离线或不在同一网络）：$&'],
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

  const MENTION_SEP = /[\s，,：:、]/;
  /**
   * The group member a message names first ("@Codex 修测试"), as chat.rs `addressed` reads it:
   * {member, label, rest}, or null when it goes to the whole group.
   */
  function addressedTo(kinds, text) {
    const m = /^\s*[@＠]/.exec(String(text || ''));
    if (!m || !kinds || kinds.length < 2) return null;
    const body = String(text).slice(m[0].length);
    const labels = memberLabels(kinds);
    const names = [];
    kinds.forEach((k, i) => {
      names.push([labels[i], i], [labels[i].replace(/ /g, ''), i]);
      const twins = kinds.map((x, j) => (x === k ? j : -1)).filter(j => j >= 0);
      if (twins.length === 1) names.push([k, i], [(AGENTS[k] ? AGENTS[k].label : k).split(' ')[0], i]);
      else { const n = twins.indexOf(i) + 1; names.push([`${k}#${n}`, i], [`${k}${n}`, i]); }
    });
    names.sort((a, b) => b[0].length - a[0].length);
    for (const [name, i] of names) {
      if (!name || body.slice(0, name.length).toLowerCase() !== name.toLowerCase()) continue;
      const after = body.slice(name.length);
      if (after && !MENTION_SEP.test(after[0])) continue;
      const rest = after.replace(/^[\s，,：:、]+/, '').trim();
      return rest ? { member: i, label: labels[i], rest } : null;
    }
    return null;
  }

  /** Members whose name starts with what follows "@" (case and spaces ignored). */
  function mentionMatches(kinds, typed) {
    const q = String(typed || '').toLowerCase().replace(/\s+/g, '');
    return memberLabels(kinds || []).map((label, i) => ({ member: i, label, kind: kinds[i] }))
      .filter(m => !q || m.label.toLowerCase().replace(/\s+/g, '').startsWith(q) || m.kind.startsWith(q));
  }

  /** The message addressed to `label` instead: an earlier "@someone" at its start is replaced. */
  function withMention(text, label, labels) {
    let body = String(text || '').replace(/^\s+/, '');
    if (/^[@＠]/.test(body)) {
      const after = body.slice(1);
      const hit = (labels || []).slice().sort((a, b) => b.length - a.length).find(l => after.toLowerCase().startsWith(l.toLowerCase()));
      if (hit) body = after.slice(hit.length).replace(/^[\s，,：:、]+/, '');
    }
    return `@${label} ` + body;
  }

  /** Each member's latest turn: 'run', 'ok', 'bad' or '' (has not spoken yet). */
  function memberStates(state, n) {
    const out = Array(n).fill('');
    for (const b of (state && state.blocks) || []) {
      if (b.kind !== 'turn' || !(b.member >= 0 && b.member < n)) continue;
      out[b.member] = b.ok === null ? (state.running ? 'run' : '') : (b.ok ? 'ok' : 'bad');
    }
    return out;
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

  /** The dot of a VPS row: a login probe outranks a port check. */
  function hostDot(probe, reach) {
    if (probe) return probe.error ? 'bad' : 'ok';
    if (!reach) return '';
    return { up: 'up', down: 'down' }[reach.state] || '';
  }
  function reachTip(r) {
    if (r.state === 'up') return `ssh 端口可连（${r.ms} ms），点击浏览它的文件夹`;
    if (r.state === 'down') return 'ssh 端口连不上：机器可能离线，或不在当前网络';
    return '经跳板机连接或域名无法直接解析，状态未知；点击试试';
  }
  function reachSummary(list) {
    const known = list.filter(r => r.state !== 'unknown');
    if (!list.length) return '';
    return `在线 ${known.filter(r => r.state === 'up').length}/${list.length}`;
  }

  /** What a pane lists: dotfiles only when asked for (as Linux file managers do). */
  function visibleEntries(entries, showHidden) {
    return showHidden ? entries : entries.filter(e => !isHiddenEntry(e));
  }
  /** Dotfiles anywhere, plus what Windows itself marks hidden (AppData, Cookies…). */
  function isHiddenEntry(e) {
    return !!e.hidden || e.name.startsWith('.');
  }

  /** Explorer-style type-ahead: the next name after `from` starting with `prefix` (wrapping). */
  function typeAhead(names, prefix, from) {
    const q = prefix.toLowerCase();
    if (!q || !names.length) return -1;
    // Repeating one letter cycles through the names that start with it
    const cycle = q.length > 1 && [...q].every(c => c === q[0]);
    const want = cycle ? q[0] : q;
    const start = cycle || q.length === 1 ? from + 1 : Math.max(0, from);
    for (let k = 0; k < names.length; k++) {
      const i = (start + k) % names.length;
      if (names[i].toLowerCase().startsWith(want)) return i;
    }
    return -1;
  }

  /** The host filter: alias, address or user, any order of words. */
  function matchHost(h, query) {
    const hay = [h.alias, h.hostname, h.user].filter(Boolean).join(' ').toLowerCase();
    return String(query || '').toLowerCase().split(/\s+/).filter(Boolean).every(w => hay.includes(w));
  }

  /** Files dragged into the message box, as the text the agents read: full paths, quoted when needed. */
  function mentionText(host, dir, names) {
    return names.map(n => {
      const path = joinPath(host, dir, n);
      return /[\s"'`]/.test(path) ? '"' + path.replace(/"/g, '\\"') + '"' : path;
    }).join(' ');
  }

  /** "刚刚", "5 分钟前", "3 小时前", "2 天前", else the date. */
  function timeAgo(ms, now) {
    const d = Math.max(0, (now - ms) / 1000);
    if (d < 60) return '刚刚';
    if (d < 3600) return Math.floor(d / 60) + ' 分钟前';
    if (d < 86400) return Math.floor(d / 3600) + ' 小时前';
    if (d < 7 * 86400) return Math.floor(d / 86400) + ' 天前';
    const t = new Date(ms);
    return `${t.getMonth() + 1}月${t.getDate()}日`;
  }

  /** A file time in little room: "11/26 22:49" this year, "2025/3/1" before. */
  function shortTime(ms, now) {
    if (!ms) return '';
    const t = new Date(ms); const n = new Date(now);
    const p2 = x => String(x).padStart(2, '0');
    return t.getFullYear() === n.getFullYear()
      ? `${t.getMonth() + 1}/${t.getDate()} ${p2(t.getHours())}:${p2(t.getMinutes())}`
      : `${t.getFullYear()}/${t.getMonth() + 1}/${t.getDate()}`;
  }

  function isOffline(probe, reach) { return probe ? !!probe.error : !!reach && reach.state === 'down'; }

  /** Hosts in config order, but the reachable ones first and the offline ones last. */
  function sortHosts(hosts, probes, reach) {
    const rank = h => {
      const p = probes && probes[h.alias]; const r = reach && reach[h.alias];
      if (p && !p.error) return 0;
      if (r && r.state === 'up') return 0;
      if (p && p.error) return 2;
      if (r && r.state === 'down') return 2;
      return 1;
    };
    return hosts.map((h, i) => [rank(h), i, h]).sort((a, b) => a[0] - b[0] || a[1] - b[1]).map(x => x[2]);
  }

  // ----- the picked VPS (pure) -----

  const CLI_LABELS = { claude: 'Claude Code', codex: 'Codex', gemini: 'Gemini CLI', t3: 't3code' };

  /** "3 天 2 小时", "5 小时 3 分", "12 分钟", "40 秒". */
  function durationText(s) {
    s = Math.max(0, Math.floor(s || 0));
    if (s < 60) return s + ' 秒';
    const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
    if (d) return h ? `${d} 天 ${h} 小时` : `${d} 天`;
    if (h) return m ? `${h} 小时 ${m} 分` : `${h} 小时`;
    return m + ' 分钟';
  }

  /** "1.1 GB / 3.8 GB（30%）" from kilobytes. */
  function usageText(u) {
    if (!u || !u.total_kb) return '';
    const pct = Math.round((u.used_kb / u.total_kb) * 100);
    return `${formatSize(u.used_kb * 1024)} / ${formatSize(u.total_kb * 1024)}（${pct}%）`;
  }

  /** The chats on one VPS: the running ones first, then newest first. */
  function chatsOn(list, alias) {
    return (list || []).filter(c => c.spec && c.spec.host === alias)
      .sort((a, b) => (b.busy - a.busy) || (b.created_ms - a.created_ms));
  }

  /**
   * What the chat column does when `alias` is picked: stay on the chat already on screen if it is
   * that VPS's, else open its running (or newest) chat, else start a fresh one there.
   */
  function chatToFollow(currentSpec, list, alias) {
    if (currentSpec && currentSpec.host === alias) return { stay: true };
    const pick = chatsOn(list, alias)[0];
    return pick ? { open: pick } : { fresh: true };
  }

  /** The history list: the picked VPS's chats unless all are asked for (or none is picked). */
  function historyFor(list, alias, all) {
    return all || !alias ? (list || []) : (list || []).filter(c => c.spec && c.spec.host === alias);
  }

  /**
   * What the VPS card shows, from a dc_vps_snapshot answer and the chat list: facts about the box,
   * its agent CLIs, the agents running there (ours linked to their chat), t3 and the chat counts.
   */
  function vpsOverview(view, chats) {
    const facts = [];
    if (view.system) facts.push(['系统', view.system]);
    if (view.uptime_s != null) facts.push(['已运行', durationText(view.uptime_s)]);
    if (view.load && view.load.length) facts.push(['负载', view.load.map(x => Number(x).toFixed(2)).join(' / ')]);
    if (view.mem) facts.push(['内存', usageText(view.mem)]);
    if (view.disk) facts.push(['磁盘', usageText(view.disk)]);
    const byId = new Map((chats || []).map(c => [c.id, c]));
    const procs = (view.procs || []).map(p => {
      const c = p.chat ? byId.get(p.chat) : null;
      return {
        pid: p.pid, kind: p.kind, label: CLI_LABELS[p.kind] || p.kind, elapsed: durationText(p.elapsed_s),
        cwd: p.cwd || '', cmd: p.cmd || '', port: p.port == null ? null : p.port,
        // Ours: started by a console chat (which may since have left the history)
        ours: !!p.run, chatId: c ? c.id : null, chatTitle: c ? (c.title || '（还没发消息）') : null,
      };
    });
    const serve = procs.find(p => p.kind === 't3');
    const mine = chatsOn(chats, view.alias);
    return {
      alias: view.alias,
      facts,
      clis: (view.clis || []).map(c => ({ name: c.name, label: CLI_LABELS[c.name] || c.name, version: c.version || '' })),
      procs,
      more: view.more_procs || 0,
      t3: {
        installed: (view.clis || []).some(c => c.name === 't3'),
        port: serve ? serve.port : null,
        paired: !!(view.t3_link && view.t3_link.paired),
      },
      chats: { total: mine.length, busy: mine.filter(c => c.busy).length },
    };
  }

  /**
   * The line under the "GitHub through this machine" switch: what it does now, from
   * {on, local_port} (dc_vps_github_proxy_set / the card's look).
   */
  function githubProxyNote(gp) {
    if (!gp) return '';
    if (!gp.on) return 'AI 对话时，这台 VPS 上的 git 借本机代理访问 GitHub（只在对话进行时）';
    if (!gp.local_port) return '本机没有开启系统代理（或不在本机），暂不生效';
    return `生效中：git → github.com 经本机 127.0.0.1:${gp.local_port}；Codex「可改文件」档位同时允许命令联网`;
  }

  const api = { githubProxyNote, durationText, usageText, chatsOn, chatToFollow, historyFor, vpsOverview, sortHosts, shortTime, timeAgo, mentionText, visibleEntries, typeAhead, matchHost, hostDot, reachTip, reachSummary, chatTotals, transcriptMarkdown, jobLandsIn, memberLabels, addressedTo, mentionMatches, withMention, memberStates, elapsedText, zhError, escHtml, renderMarkdown, formatSize, joinPath, parentPath, crumbs, memberColor, reduceChat, reasonText, metaText, chatSpec, AGENTS };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  if (typeof window === 'undefined' || !window.__TAURI__) return;

  // ---------- in the app ----------

  const invoke = window.__TAURI__.core.invoke;
  const listen = window.__TAURI__.event.listen;
  const $ = s => document.querySelector(s);
  const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };

  const ui = {
    folder: null, hosts: [], probes: {}, reach: {}, hostQuery: '', showHidden: loadFlag('agentisland.showHidden'),
    // The top pane starts in the user's own folder, the bottom one waits for a VPS (see checkReach)
    panes: [{ host: '', path: '~', listing: null, sel: new Set(), err: '' }, { host: '', path: '', listing: null, sel: new Set(), err: '' }],
    focusPane: 1,
    chat: { id: null, state: null, agents: [], mode: 'pipeline', roles: [], rounds: 3, access: 'edit', review: false, spec: null },
    jobs: new Map(),
    // The picked VPS (shared with the t3 window), its looks by alias {at, data | error}, the chat
    // list they were drawn with, and the card / history choices
    active: null, views: {}, chatList: [], viewFolded: loadFlag('agentisland.vpsViewFolded'), historyAll: false,
    // Starred VPSes: the ones the dock on the screen's right edge shows
    starred: [],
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
    ui.starred = await invoke('dc_vps_starred').catch(() => []);
    renderSide();
    checkReach();
    // Each pane comes back where it was (host and folder); a new console starts the second pane on
    // the first VPS. A remembered host that left the config is dropped.
    ui.panes.forEach((p, i) => {
      if (p.host || p.listing) return;
      const last = remembered(i);
      // (An empty remembered path is the drive list an older version saved: not a place to return to)
      if (last && (last.host || last.path) && (!last.host || ui.hosts.some(h => h.alias === last.host))) { p.host = last.host; p.path = last.path || '~'; }
    });
    // A first-ever console puts the second pane on the first VPS that is online (see checkReach)
    renderPaneHeads(); loadPane(0); loadPane(1);
  }

  function renderSide() {
    $('#folder-path').textContent = ui.folder ? ui.folder.dir : '';
    $('#folder-path').title = ui.folder ? ui.folder.dir : '';
    const list = $('#hosts'); list.textContent = '';
    if (!ui.hosts.length) list.appendChild(el('div', 'empty', ui.folder && ui.folder.config_exists ? 'config 里还没有具体的 Host。' : '这个文件夹里还没有 config。点下面「添加 VPS」。'));
    const shown = sortHosts(ui.hosts.filter(h => matchHost(h, ui.hostQuery)), ui.probes, ui.reach);
    if (ui.hosts.length && !shown.length) list.appendChild(el('div', 'empty', '没有匹配的 VPS'));
    let dividerShown = false;
    const offline = shown.filter(h => isOffline(ui.probes[h.alias], ui.reach[h.alias])).length;
    for (const h of shown) {
      if (!dividerShown && offline && offline < shown.length && isOffline(ui.probes[h.alias], ui.reach[h.alias])) {
        list.appendChild(el('div', 'grp', `离线 · ${offline}`)); dividerShown = true;
      }
      const row = el('div', 'host'); row.dataset.alias = h.alias; row.tabIndex = 0; row.setAttribute('role', 'button');
      if (h.alias === ui.active) { row.classList.add('cur'); row.setAttribute('aria-current', 'true'); }
      const p = ui.probes[h.alias];
      const rc = ui.reach[h.alias];
      const dot = el('span', 'dot ' + hostDot(p, rc));
      row.classList.toggle('off', !p && !!rc && rc.state === 'down');
      const name = el('span', 'name', h.alias);
      const sub = el('span', 'sub', `${h.user ? h.user + '@' : ''}${h.hostname || h.alias}${h.port && h.port !== 22 ? ':' + h.port : ''}`);
      const ag = el('span', 'agents');
      if (p && p.agents) for (const a of p.agents) ag.appendChild(el('span', 'chip', AGENTS[a] ? AGENTS[a].label : a));
      if (p && p.error) ag.appendChild(el('span', 'chip bad', '连接失败'));
      else if (!p && rc && rc.state === 'down') ag.appendChild(el('span', 'chip', '离线'));
      else if (!p && rc && rc.state === 'up' && rc.ms != null) ag.appendChild(el('span', 'chip ms', rc.ms + ' ms'));
      row.append(dot, el('span', 'txt', null)); row.lastChild.append(name, sub, ag);
      row.title = p && p.error ? zhError(p.error) : p ? p.system : rc ? reachTip(rc) : '点击查看这台 VPS';
      row.onclick = () => selectHost(h.alias, 'console');
      row.onkeydown = ev => { if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); row.onclick(); } };
      const starred = ui.starred.includes(h.alias);
      const star = el('button', 'star' + (starred ? ' on' : ''), starred ? '★' : '☆'); star.dataset.act = 'star';
      star.setAttribute('aria-pressed', starred ? 'true' : 'false');
      star.title = starred ? '取消加星（不再显示在屏幕右边缘的悬浮窗里）' : '加星：显示在屏幕右边缘的 VPS 悬浮窗里';
      star.onclick = ev => { ev.stopPropagation(); invoke('dc_vps_star_set', { alias: h.alias, on: !starred }).then(l => { ui.starred = l || []; renderSide(); }, e => toast(String(e), true)); };
      row.appendChild(star);
      const term = el('button', 'term', '>_'); term.title = '打开 ssh 终端'; term.setAttribute('aria-label', `打开 ${h.alias} 的 ssh 终端`);
      term.onclick = ev => { ev.stopPropagation(); openTerminal(h.alias); };
      row.appendChild(term);
      list.appendChild(row);
    }
  }

  /** One port check of every VPS (no login) so the list shows what is online before a click. */
  let reaching = false;
  async function checkReach(quiet) {
    if (reaching || !ui.hosts.length) return;
    reaching = true; if (!quiet) $('#reach-sum').textContent = '检测中…';
    try { for (const r of await invoke('dc_vps_reach')) ui.reach[r.alias] = r; } catch (e) { /* the list still works */ }
    reaching = false;
    $('#reach-sum').textContent = reachSummary(Object.values(ui.reach));
    renderSide(); renderPaneHeads();
    const p1 = ui.panes[1];
    if (!p1.host && !p1.path) {
      const first = ui.hosts.find(h => ui.reach[h.alias] && ui.reach[h.alias].state === 'up');
      if (first) { p1.host = first.alias; p1.path = '~'; p1.sel.clear(); loadPane(1); }
    }
  }

  // Kept fresh while someone looks: a quiet port check every two minutes, only when visible
  setInterval(() => { if (document.visibilityState === 'visible') checkReach(true); }, 120000);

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

  // ----- the picked VPS -----
  // One VPS is the app's picked one (dc_vps_activate). Picking it here or in the t3 window moves
  // the focused pane there, brings up its chat, and shows a card of what runs on it right now.

  const VIEW_FRESH_MS = 15000;   // a click within this reuses the last look (one ssh login each)
  const VIEW_REFRESH_MS = 30000; // while picked and on screen, a quiet look this often
  const viewing = new Map();     // alias → the look in flight

  /** One look at a VPS (machine, agent CLIs, running agents) plus the chat list to link them. */
  function loadView(alias, force) {
    const v = ui.views[alias];
    if (!force && v && v.data && Date.now() - v.at < VIEW_FRESH_MS) return Promise.resolve(v);
    if (viewing.has(alias)) return viewing.get(alias);
    const look = Promise.all([invoke('dc_vps_snapshot', { alias }), invoke('dc_chat_list').catch(() => ui.chatList)])
      .then(([r, list]) => {
        ui.views[alias] = { at: Date.now(), data: r }; ui.chatList = list || [];
        // The look answers a probe too: the list's chips and the chat setup need no second login
        ui.probes[alias] = { system: r.system, agents: (r.clis || []).map(c => c.name).filter(n => AGENTS[n]) };
      }, e => {
        ui.views[alias] = { at: Date.now(), error: String(e) };
        ui.probes[alias] = { error: String(e), agents: [] };
      })
      .then(() => { viewing.delete(alias); renderSide(); renderChatSetup(); if (ui.active === alias) renderView(); return ui.views[alias]; });
    viewing.set(alias, look);
    // A probe asked for meanwhile (the chat setup) waits for this look instead of logging in again
    if (!probing.has(alias)) {
      const pr = look.then(() => { probing.delete(alias); return ui.probes[alias]; });
      probing.set(alias, pr);
    }
    if (ui.active === alias) renderView();
    return look;
  }

  /**
   * Picks a VPS. `from`: 'console' (a click here: the t3 window follows), 't3' (picked there),
   * 'restore' (the console opens on the one picked before: only marked, nothing moves).
   */
  async function selectHost(alias, from) {
    if (!ui.hosts.some(h => h.alias === alias)) return;
    ui.active = alias;
    if (from === 'console') invoke('dc_vps_activate', { alias, from: 'console' }).catch(e => toast(String(e), true));
    renderSide(); loadView(alias); renderView();
    if (from === 'restore') return;

    // Its chat, decided before the pane moves so the pane can open that chat's folder
    const list = await invoke('dc_chat_list').catch(() => ui.chatList);
    if (ui.active !== alias) return; // another VPS was picked meanwhile
    ui.chatList = list || [];
    const follow = chatToFollow(ui.chat.spec, ui.chatList, alias);
    const i = ui.focusPane; const p = ui.panes[i];
    // A click here always lands somewhere (as before); a pick from t3 leaves a pane already there
    if (from === 'console' || p.host !== alias) {
      const dir = follow.open ? follow.open.spec.cwd : follow.stay && ui.chat.spec ? ui.chat.spec.cwd : '~';
      p.host = alias; p.path = dir || '~'; p.sel.clear(); renderPaneHeads(); loadPane(i);
    }
    try {
      if (follow.open) { toggleHistory(false); await openChat(follow.open); }
      else if (follow.fresh && ui.chat.id) newChat(); // an unstarted chat already follows the pane
    } catch (e) { toast(e, true); }
    renderView();
  }

  function viewBox() {
    let box = $('#vps-view');
    if (!box) {
      // Built here rather than in console.html: the card is a JS view; styles live with the page's CSS
      box = el('section', null); box.id = 'vps-view'; box.setAttribute('aria-label', '当前 VPS'); box.hidden = true;
      $('#chat-top').after(box);
    }
    return box;
  }

  function actButton(label, act, fn, cls) {
    const b = el('button', cls || 'mini', label); b.dataset.act = act; b.onclick = fn; return b;
  }

  /** The card of the picked VPS, at the top of the chat column. */
  function renderView() {
    const box = viewBox(); const alias = ui.active;
    box.hidden = !alias;
    if (!alias) return;
    box.dataset.alias = alias; box.classList.toggle('folded', ui.viewFolded);
    box.textContent = '';
    const v = ui.views[alias]; const busy = viewing.has(alias);
    box.classList.toggle('run', busy);

    const head = el('div', 'vv-head');
    head.append(el('span', 'dot ' + hostDot(ui.probes[alias], ui.reach[alias])), el('strong', 'vv-name', alias),
      el('span', 'vv-at', busy ? '读取中…' : v ? '更新于 ' + timeAgo(v.at, Date.now()) : ''));
    head.append(actButton('刷新', 'refresh', () => loadView(alias, true)),
      actButton(ui.viewFolded ? '展开' : '收起', 'fold', () => { ui.viewFolded = !ui.viewFolded; saveFlag('agentisland.vpsViewFolded', ui.viewFolded); renderView(); }));
    box.appendChild(head);
    if (ui.viewFolded) return;
    if (!v) { box.appendChild(el('div', 'empty', '正在读取这台 VPS 的状态…')); return; }
    if (v.error) {
      const e = el('div', 'empty bad', '读取失败：' + zhError(v.error));
      box.append(e, actButton('打开终端', 'terminal', () => openTerminal(alias)));
      return;
    }
    const o = vpsOverview(v.data, ui.chatList);

    const facts = el('dl', 'vv-facts');
    for (const [k, val] of o.facts) facts.append(el('dt', null, k), el('dd', null, val));
    box.appendChild(facts);

    const clis = el('div', 'vv-clis');
    if (!o.clis.length) clis.appendChild(el('span', 'chip', '还没装 AI CLI'));
    for (const c of o.clis) { const chip = el('span', 'chip', c.label); chip.dataset.cli = c.name; chip.title = c.version || '版本未知'; clis.appendChild(chip); }
    box.appendChild(clis);

    const procs = el('div', 'vv-procs');
    procs.appendChild(el('div', 'vv-sub', o.procs.length ? `正在运行的 AI · ${o.procs.length + o.more}` : '现在没有 AI 在运行'));
    for (const p of o.procs) {
      const row = el('div', 'vv-proc' + (p.ours ? ' ours' : '')); row.dataset.pid = p.pid; row.dataset.kind = p.kind;
      row.title = p.cmd;
      row.append(el('span', 'vv-k', p.label), el('span', 'vv-t', p.elapsed), el('span', 'vv-cwd', p.kind === 't3' && p.port ? '端口 ' + p.port : p.cwd || ''));
      if (p.chatId) { const b = actButton('打开对话', 'open-chat', () => focusChat(p.chatId)); b.dataset.chat = p.chatId; row.appendChild(b); }
      else row.appendChild(el('span', 'vv-src', p.ours ? '本应用启动' : p.kind === 't3' ? '' : '外部'));
      procs.appendChild(row);
    }
    if (o.more) procs.appendChild(el('div', 'empty', `另有 ${o.more} 个未列出`));
    box.appendChild(procs);

    const t3 = el('div', 'vv-t3');
    t3.appendChild(el('span', null, !o.t3.installed ? 't3code：未安装' : o.t3.port ? `t3code：运行中（端口 ${o.t3.port}）${o.t3.paired ? '，已配对' : ''}` : 't3code：已安装，未运行'));
    t3.appendChild(actButton('在 t3code 中打开', 't3', () => invoke('dc_t3_open', { alias }).catch(e => toast(String(e), true))));
    box.appendChild(t3);

    // GitHub through this machine's proxy, for a VPS whose own network cannot reach it
    const gp = v.data.github_proxy || { on: false, local_port: null };
    const net = el('div', 'vv-net'); net.dataset.on = gp.on ? '1' : '0';
    const lab = el('label', null); const cb = el('input'); cb.type = 'checkbox'; cb.checked = !!gp.on; cb.dataset.act = 'github-proxy';
    cb.onchange = async () => {
      cb.disabled = true;
      try { v.data.github_proxy = await invoke('dc_vps_github_proxy_set', { alias, on: cb.checked }); }
      catch (e) { toast(String(e), true); }
      renderView();
    };
    lab.append(cb, document.createTextNode(' 经本机代理访问 GitHub'));
    net.append(lab, el('span', 'vv-note', githubProxyNote(gp)));
    box.appendChild(net);

    const chats = el('div', 'vv-chats');
    chats.appendChild(el('span', null, o.chats.total ? `本机与它的对话：${o.chats.total} 个${o.chats.busy ? `，${o.chats.busy} 个运行中` : ''}` : '本机还没和它对话过'));
    if (o.chats.total) chats.appendChild(actButton('查看', 'history', () => { ui.historyAll = false; toggleHistory(true); }));
    box.appendChild(chats);
  }

  // The look stays fresh while someone watches; a run that ends changes what runs there
  setInterval(() => { if (ui.active && !ui.viewFolded && document.visibilityState === 'visible') loadView(ui.active, true); }, VIEW_REFRESH_MS);
  // The card's "更新于" text ages between looks
  setInterval(() => { if (ui.active && !ui.viewFolded && !viewing.has(ui.active)) { const at = document.querySelector('#vps-view .vv-at'); const v = ui.views[ui.active]; if (at && v) at.textContent = '更新于 ' + timeAgo(v.at, Date.now()); } }, 20000);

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
      $('#add-test').dataset.alias = r.alias; $('#add-install').dataset.alias = r.alias; $('#add-test-st').textContent = '在 VPS 上执行完上面的命令后点这里'; $('#add-test-st').className = '';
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
    const shownEntries = visibleEntries(p.listing.entries, ui.showHidden);
    const names = shownEntries.map(e => e.name);
    const cur = [...p.sel].pop();
    const at = names.indexOf(cur);
    if (ev.key === 'ArrowDown' || ev.key === 'ArrowUp') {
      ev.preventDefault();
      if (!names.length) return;
      const next = at < 0 ? 0 : Math.min(names.length - 1, Math.max(0, at + (ev.key === 'ArrowDown' ? 1 : -1)));
      select(i, names[next], ev.shiftKey ? { shiftKey: true } : null);
      const row = $(`#pane${i} .row[data-name="${CSS.escape(names[next])}"]`); if (row) row.scrollIntoView({ block: 'nearest' });
    } else if (ev.key === 'Enter' && at >= 0) {
      openEntry(i, shownEntries[at]);
    } else if (ev.key === 'F2' && at >= 0) {
      ev.preventDefault(); renameEntry(i, shownEntries[at]);
    } else if (ev.key === 'Delete' && at >= 0 && p.host) {
      ev.preventDefault(); const r = $(`#pane${i} .row[data-name="${CSS.escape(cur)}"]`);
      const b = r ? r.getBoundingClientRect() : { left: 200, bottom: 200 };
      openMenu(b.left + 40, b.bottom, i, shownEntries[at]);
    } else if (ev.key === 'Backspace') {
      ev.preventDefault(); p.path = parentPath(p.host, p.listing.path); p.sel.clear(); loadPane(i);
    } else if (ev.key === 'F5') {
      ev.preventDefault(); loadPane(i);
    } else if (ev.key.length === 1 && !ev.ctrlKey && !ev.metaKey && !ev.altKey && ev.key !== ' ') {
      const now = Date.now();
      p.typed = (now - (p.typedAt || 0) < 900 ? p.typed || '' : '') + ev.key;
      p.typedAt = now;
      const k = typeAhead(names, p.typed, at);
      if (k >= 0) {
        select(i, names[k], null);
        const row = $(`#pane${i} .row[data-name="${CSS.escape(names[k])}"]`); if (row) row.scrollIntoView({ block: 'nearest' });
      }
    } else if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === 'a') {
      ev.preventDefault(); p.sel = new Set(names); syncSelection(i); renderChatSetup();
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

  function loadFlag(k) { try { return localStorage.getItem(k) === '1'; } catch (e) { return false; } }
  function saveFlag(k, v) { try { localStorage.setItem(k, v ? '1' : '0'); } catch (e) { /* storage off */ } }

  // Where each pane was, per viewer (a convenience: missing storage just means a fresh start)
  function remembered(i) {
    try { const v = JSON.parse(localStorage.getItem('agentisland.pane' + i) || 'null'); return v && typeof v.host === 'string' ? v : null; } catch (e) { return null; }
  }
  function remember(i, host, path) {
    // The drive list is where a pane starts anyway, not a place worth coming back to
    if (!host && !path) return;
    try { localStorage.setItem('agentisland.pane' + i, JSON.stringify({ host, path })); } catch (e) { /* storage off */ }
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
    if (listing) { p.path = listing.path; remember(i, p.host, listing.path); }
    renderPaneHeads(); renderRows(i); renderChatSetup();
  }

  function renderRows(i) {
    const p = ui.panes[i]; const body = $(`#pane${i} .rows`); body.textContent = '';
    if (p.err) { body.appendChild(el('div', 'empty bad', p.err)); return; }
    if (!p.listing) return;
    const entries = visibleEntries(p.listing.entries, ui.showHidden);
    const hiddenCount = p.listing.entries.length - entries.length;
    if (!entries.length) body.appendChild(el('div', 'empty', hiddenCount ? `只有 ${hiddenCount} 个隐藏项（点 .* 显示）` : '空文件夹'));
    for (const e of entries) {
      const r = el('div', 'row ' + e.kind + (isHiddenEntry(e) ? ' dot' : '')); r.dataset.name = e.name;
      if (p.sel.has(e.name)) r.classList.add('sel');
      r.append(el('span', 'ico', e.kind === 'dir' ? '📁' : e.kind === 'link' ? '🔗' : '📄'), el('span', 'nm', e.name), el('span', 'sz', e.kind === 'dir' ? '' : formatSize(e.size)), el('span', 'tm', shortTime(e.modified, Date.now())));
      r.title = e.name + (e.modified ? '\n' + new Date(e.modified).toLocaleString() : '');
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
      const names = visibleEntries(p.listing.entries, ui.showHidden).map(e => e.name); const last = [...p.sel].pop();
      const [a, b] = [names.indexOf(last), names.indexOf(name)].sort((x, y) => x - y);
      for (let k = a; k <= b; k++) p.sel.add(names[k]);
    } else { p.sel.clear(); p.sel.add(name); }
    // A click only moves highlights: rebuilding up to 2000 rows per click made big folders sluggish
    markFocus(); syncSelection(i); renderChatSetup();
  }

  function syncSelection(i) {
    const p = ui.panes[i];
    for (const r of document.querySelectorAll(`#pane${i} .row`)) r.classList.toggle('sel', p.sel.has(r.dataset.name));
  }

  function markFocus() {
    ui.panes.forEach((_, k) => $(`#pane${k}`).classList.toggle('focus', ui.focusPane === k));
    const cur = ui.panes[ui.focusPane].host;
    document.querySelectorAll('.host').forEach(h => h.classList.toggle('cur', h.dataset.alias === cur));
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
      if (!p.sel.has(drag.name)) { p.sel.clear(); p.sel.add(drag.name); syncSelection(drag.i); }
      drag.ghost = el('div', 'ghost', p.sel.size === 1 ? [...p.sel][0] : `${p.sel.size} 个项目`);
      document.body.appendChild(drag.ghost);
    }
    drag.ghost.style.left = ev.clientX + 12 + 'px'; drag.ghost.style.top = ev.clientY + 8 + 'px';
    const t = dropTarget(ev.clientX, ev.clientY);
    document.querySelectorAll('.pane.drop, .row.drop').forEach(x => x.classList.remove('drop'));
    if (t && t.pane !== drag.i) { $(`#pane${t.pane}`).classList.add('drop'); if (t.row) t.row.classList.add('drop'); }
    $('#msg').classList.toggle('drop', overComposer(ev.clientX, ev.clientY));
  });
  window.addEventListener('pointerup', ev => {
    if (!drag) return;
    const d = drag; drag = null;
    document.querySelectorAll('.pane.drop, .row.drop').forEach(x => x.classList.remove('drop'));
    $('#msg').classList.remove('drop');
    if (!d.ghost) return;
    d.ghost.remove();
    // Dropped on the message box: mention the files by path instead of copying them
    if (overComposer(ev.clientX, ev.clientY)) {
      const from = ui.panes[d.i];
      insertAtCursor($('#msg'), mentionText(from.host, from.listing.path, [...from.sel]));
      return;
    }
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
    if (!ui.chat.state) $('#log').innerHTML = hintHtml(!!ws); // the hint follows the workspace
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
      // The key is not on the VPS yet: one password login puts it there
      if (/Permission denied \(publickey/.test(pr.error)) { const k = el('button', 'btn', '用密码登录并安装公钥'); k.onclick = () => installKey(ws.host); acts.append(k); }
      acts.append(t, b); box.appendChild(acts);
      return;
    }
    if (!pr.agents.length) {
      box.appendChild(el('div', 'empty', '这台 VPS 上没有检测到 Claude Code / Codex / Gemini CLI。可以在 VPS 上安装（并完成登录或配置 API Key）后点「重新检测」：'));
      for (const k of Object.keys(AGENTS)) {
        const c = el('code', 'install', AGENTS[k].install); c.title = '点击复制';
        c.onclick = () => navigator.clipboard.writeText(AGENTS[k].install).then(() => { c.classList.add('copied'); toast('已复制，粘到终端里执行'); setTimeout(() => c.classList.remove('copied'), 1200); });
        box.appendChild(c);
      }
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
        const g = el('label', 'role gate-opt'); const cb = el('input'); cb.type = 'checkbox'; cb.checked = !!ui.chat.review;
        cb.onchange = () => { ui.chat.review = cb.checked; };
        g.title = '像审批节点一样：前一环节做完先停下，你看过（可以补充意见）再交给下一环节';
        g.append(cb, el('span', null, '每个环节做完先停下，等我确认再继续'));
        box.appendChild(g);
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
    syncComposer();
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
  let lastSent = '';

  function overComposer(x, y) { const hit = document.elementFromPoint(x, y); return !!(hit && hit.closest('#composer')); }
  function insertAtCursor(box, text) {
    const a = box.selectionStart ?? box.value.length; const b = box.selectionEnd ?? a;
    const before = box.value.slice(0, a); const pad = before && !/\s$/.test(before) ? ' ' : '';
    box.value = before + pad + text + ' ' + box.value.slice(b);
    const at = (before + pad + text + ' ').length; box.focus(); box.setSelectionRange(at, at); fitComposer();
  }
  function atGate() { return !!(ui.chat.state && ui.chat.state.running && ui.chat.state.gate); }
  /** Lets a pipeline waiting between stages go on (with what is in the message box as a note) or end. */
  async function answerGate(go) {
    const box = $('#msg'); const note = go ? box.value.trim() : '';
    try {
      await invoke('dc_chat_gate', { chatId: ui.chat.id, go, note });
      if (note) { lastSent = note; box.value = ''; fitComposer(); }
    } catch (e) { if (String(e) !== 'already answered') toast(zhError(e), true); }
  }
  async function send() {
    if (atGate()) { answerGate(true); return; }
    const box = $('#msg'); const text = box.value.trim();
    if (!text || sending || (ui.chat.state && ui.chat.state.running)) return;
    sending = true; syncComposer();
    try {
      if (!ui.chat.id) {
        const ws = workspace();
        if (!ws || !ui.chat.agents.length) { toast('先选一个 VPS 上的文件夹和至少一个 AI', true); return; }
        ui.chat.spec = chatSpec(Object.assign({}, ws, { agents: ui.chat.agents, mode: ui.chat.mode, roles: ui.chat.roles, rounds: ui.chat.rounds, access: ui.chat.access, review: ui.chat.review }));
        ui.chat.id = await invoke('dc_chat_start', { spec: ui.chat.spec });
        ui.chat.state = null;
        showChatHead();
      }
      await invoke('dc_chat_send', { chatId: ui.chat.id, message: text });
      lastSent = text; box.value = ''; fitComposer();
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
    const gate = atGate();
    $('#send').disabled = sending || (running && !gate);
    $('#send').textContent = gate ? '继续' : '发送';
    $('#stop').hidden = !running;
    $('#msg').placeholder = gate ? '可选：写给下一环节的补充意见（Ctrl+Enter 继续）'
      : groupKinds().length ? '说说要做什么…（开头写 @成员 只让它回答 · Ctrl+Enter 发送）' : '说说要做什么…（Ctrl+Enter 发送）';
  }

  /** The members of the group on screen (open chat, or the one being set up); [] for a single chat. */
  function groupKinds() {
    const kinds = ui.chat.spec ? ui.chat.spec.members.map(m => m.kind) : ui.chat.agents;
    return kinds.length >= 2 ? kinds : [];
  }

  /** The members strip of an open group chat: who is working, who is done, click to address one. */
  function renderCrew() {
    const box = $('#crew'); const kinds = ui.chat.id ? groupKinds() : [];
    box.hidden = !kinds.length;
    if (!kinds.length) return;
    const labels = memberLabels(kinds); const states = memberStates(ui.chat.state, kinds.length);
    const tips = { run: '工作中', ok: '上一次完成', bad: '上一次失败', '': '还没发言' };
    const key = labels.join('|') + '/' + states.join('|');
    if (box.dataset.key === key) return; // redrawn on every stream frame otherwise
    box.dataset.key = key; box.textContent = '';
    labels.forEach((label, i) => {
      const b = el('button'); b.type = 'button'; b.style.setProperty('--c', memberColor(i));
      b.title = `${label} · ${tips[states[i]]}\n点击：只对它说（在消息开头加 @${label}）`;
      b.append(el('span', 'av', label.charAt(0).toUpperCase()), el('span', null, label), el('span', 'st ' + states[i]));
      b.onclick = () => { const m = $('#msg'); m.value = withMention(m.value, label, labels); m.focus(); m.setSelectionRange(m.value.length, m.value.length); fitComposer(); };
      box.appendChild(b);
    });
    box.appendChild(el('span', 'tip', '@ 点名只让一个回答'));
  }

  // ----- "@" completion in the message box -----
  const mention = { items: [], at: 0 };
  function syncMention() {
    const box = $('#msg'); const list = $('#mention');
    const kinds = groupKinds();
    const head = box.value.slice(0, box.selectionStart ?? box.value.length);
    const m = kinds.length ? /^\s*[@＠]([^\s，,：:、]*)$/.exec(head) : null;
    mention.items = m ? mentionMatches(kinds, m[1]) : [];
    if (!mention.items.length) { list.hidden = true; return; }
    mention.at = Math.min(mention.at, mention.items.length - 1);
    list.textContent = '';
    mention.items.forEach((it, k) => {
      const o = el('div', 'opt' + (k === mention.at ? ' on' : '')); o.setAttribute('role', 'option');
      o.style.setProperty('--c', memberColor(it.member));
      o.append(el('span', 'av', it.label.charAt(0).toUpperCase()), el('span', null, it.label), el('span', 'k', k === mention.at ? 'Tab' : ''));
      o.onpointerdown = ev => { ev.preventDefault(); pickMention(k); };
      list.appendChild(o);
    });
    list.hidden = false;
  }
  function pickMention(k) {
    const it = mention.items[k]; if (!it) return;
    const box = $('#msg');
    const tail = box.value.slice(box.selectionStart ?? box.value.length);
    box.value = `@${it.label} ` + tail.replace(/^\s+/, '');
    const at = it.label.length + 2; box.setSelectionRange(at, at);
    mention.items = []; mention.at = 0; $('#mention').hidden = true; fitComposer();
  }

  /** The console was closed while a chat went on: pick the newest one back up. */
  /** Shows a chat (running, finished or from an earlier run) by replaying what it said. */
  async function openChat(c) {
    const evs = await invoke('dc_chat_events', { chatId: c.id });
    openTools.clear();
    Object.assign(ui.chat, { id: c.id, spec: c.spec, state: null });
    for (const e of evs) ui.chat.state = reduceChat(ui.chat.state, e);
    if (ui.chat.state) ui.chat.state.running = !!c.busy;
    showChatHead(); renderLog();
  }

  /** A console opened while a chat runs picks that one back up; otherwise it starts fresh. */
  /** Shows the chat with this id (a click on its session in the island). */
  async function focusChat(chatId) {
    if (!chatId) return false;
    const list = await invoke('dc_chat_list').catch(() => []);
    const c = (list || []).find(x => x.id === chatId);
    if (!c) return false;
    toggleHistory(false);
    await openChat(c);
    return true;
  }

  async function restoreChat() {
    try {
      // Opened from the island: that chat first
      if (await focusChat(await invoke('dc_chat_focus_take').catch(() => null))) return;
      const list = await invoke('dc_chat_list');
      const running = (list || []).find(c => c.busy);
      if (running && !ui.chat.id) await openChat(running);
    } catch (e) { /* nothing to restore */ }
  }

  // ----- history -----
  async function toggleHistory(show) {
    const box = $('#history');
    if (show === false || (!box.hidden && show !== true)) { box.hidden = true; return; }
    let all = [];
    try { all = await invoke('dc_chat_list'); } catch (e) { toast(e, true); return; }
    ui.chatList = all;
    // The picked VPS's chats by default; one click shows every VPS's
    const list = historyFor(all, ui.active, ui.historyAll);
    box.textContent = '';
    if (ui.active && all.length) {
      const scope = el('div', 'hscope');
      scope.appendChild(el('span', null, ui.historyAll ? `全部 VPS · ${all.length}` : `${ui.active} · ${list.length}`));
      const b = el('button', 'mini', ui.historyAll ? `只看 ${ui.active}` : `全部 VPS（${all.length}）`); b.dataset.act = 'history-scope';
      b.onclick = ev => { ev.stopPropagation(); ui.historyAll = !ui.historyAll; toggleHistory(true); };
      scope.appendChild(b); box.appendChild(scope);
    }
    if (!list.length) box.appendChild(el('div', 'empty', all.length ? '这台 VPS 还没有对话记录。' : '还没有对话记录。'));
    for (const c of list) {
      const row = el('div', 'hrow' + (c.id === ui.chat.id ? ' cur' : ''));
      const main = el('div', 'hmain');
      main.append(el('div', 'ht', c.title || '（还没发消息）'), el('div', 'hs', `${MODE_NAMES[c.spec.mode] || c.spec.mode} · ${memberLabels(c.spec.members.map(m => m.kind)).join('、')} · ${c.spec.host}:${c.spec.cwd}`));
      const meta = el('div', 'hm', c.busy ? '运行中' : timeAgo(c.created_ms, Date.now()));
      if (c.busy) meta.classList.add('busy');
      const del = el('button', 'x', '×'); del.title = '从历史里删除';
      del.onclick = async ev => {
        ev.stopPropagation();
        await invoke('dc_chat_delete', { chatId: c.id }).catch(() => {});
        if (c.id === ui.chat.id) newChat();
        toggleHistory(true);
      };
      row.append(main, meta, del);
      row.onclick = async () => { box.hidden = true; try { await openChat(c); } catch (e) { toast(e, true); } };
      box.appendChild(row);
    }
    box.hidden = false;
  }

  /** A fresh chat; the one on screen stays in the history (and keeps running if it is). */
  function newChat() {
    Object.assign(ui.chat, { id: null, state: null, spec: null });
    openTools.clear();
    $('#setup').hidden = false; $('#chat-head').hidden = true;
    renderLog(); renderChatSetup();
  }

  /** A copy button on each code block of a reply. */
  function addCopyButtons(root) {
    for (const pre of root.querySelectorAll('pre.code')) {
      const b = el('button', 'copy', '复制');
      b.onclick = () => navigator.clipboard.writeText(pre.querySelector('code').textContent).then(() => { b.textContent = '已复制'; setTimeout(() => { b.textContent = '复制'; }, 1200); });
      pre.appendChild(b);
    }
  }

  // The log is redrawn on every frame of a stream; finished texts need not be parsed again
  const mdCache = new Map();
  function mdCached(text) {
    let html = mdCache.get(text);
    if (html === undefined) {
      html = renderMarkdown(text);
      if (mdCache.size > 400) mdCache.delete(mdCache.keys().next().value);
      mdCache.set(text, html);
    }
    return html;
  }

  const openTools = new Set(); // "turn:index" of tool rows the user expanded
  let logFrame = 0;
  function scheduleLog() { if (!logFrame) logFrame = requestAnimationFrame(() => { logFrame = 0; renderLog(); }); }

  function runningLabel(at) {
    const sp = el('span', 'state run', at ? `工作中… ${elapsedText(Date.now() - at)}` : '工作中…');
    if (at) sp.dataset.at = String(at);
    return sp;
  }
  // The timers tick between stream events without redrawing the log
  setInterval(() => {
    for (const sp of document.querySelectorAll('#log .state.run[data-at]')) sp.textContent = `工作中… ${elapsedText(Date.now() - Number(sp.dataset.at))}`;
  }, 1000);

  function hintHtml(hasWorkspace) {
    return '<div class="hint"><div class="big">💬</div><h4>在 VPS 的文件夹里和 AI 一起干活</h4>'
      + (hasWorkspace
        ? '工作区已经选好。在上方添加 AI（可以加多个），然后在下面输入任务发送。'
        : '在中间任一栏打开 VPS 上的文件夹，可再选中几个文件作为重点；然后在上方点选 AI，输入任务发送。')
      + '<div class="modes"><div><b>分工</b>每个 AI 负责一个环节（规划 → 实现 → 审查），依次接力。</div>'
      + '<div><b>一起做</b>大家轮流在同一工作区推进，都说 [DONE] 或到轮数上限为止。</div>'
      + '<div><b>@点名</b>群聊里消息以 @成员 开头，只让它一个人回答，其余成员不动。</div></div></div>';
  }

  function renderLog() {
    const s = ui.chat.state; const log = $('#log');
    // Follow the stream only when the reader is already at the bottom
    const follow = log.scrollHeight - log.scrollTop - log.clientHeight < 80;
    log.textContent = '';
    if (!s) { if (!ui.chat.id) log.innerHTML = hintHtml(!!workspace()); syncComposer(); renderCrew(); return; }
    for (const b of s.blocks) {
      if (b.kind === 'user') {
        const to = addressedTo(groupKinds(), b.text);
        const u = el('div', 'msg user', to ? to.rest : b.text);
        if (to) { const tag = el('span', 'to', '@' + to.label); tag.style.setProperty('--c', memberColor(to.member)); u.prepend(tag); }
        log.appendChild(u); continue;
      }
      const running = b.ok === null && s.running;
      const t = el('div', 'msg turn' + (running ? ' running' : '')); t.style.setProperty('--c', memberColor(b.member));
      const head = el('div', 'head');
      head.append(el('span', 'av', (b.label || '?').trim().charAt(0).toUpperCase()), el('span', 'who', b.label));
      if (b.stage) head.appendChild(el('span', 'stage', b.stage));
      head.appendChild(running ? runningLabel(b.at) : b.ok === null ? el('span', 'state', '未完成') : el('span', 'state ' + (b.ok ? 'ok' : 'bad'), b.ok ? '✓ 完成' : '✗ 失败'));
      t.appendChild(head);
      b.items.forEach((it, k) => {
        if (it.type === 'text') { const d = el('div', 'text md'); d.innerHTML = mdCached(it.text); addCopyButtons(d); t.appendChild(d); }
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
    if (s.gate && s.running) {
      const g = el('div', 'gate');
      g.append(el('div', 'gt', `⏸ 「${s.gate.done}」已完成，等你确认`), el('div', 'gs', `下一环节：${s.gate.next}。可以先看看上面的产出和文件，在下方输入框写补充意见，会一起交给它。`));
      const go = el('button', 'btn pri', '继续下一环节'); go.onclick = () => answerGate(true);
      const halt = el('button', 'btn', '到此为止'); halt.onclick = () => answerGate(false);
      const row = el('div', 'ga'); row.append(go, halt); g.appendChild(row); log.appendChild(g);
    }
    if (s.end) log.appendChild(el('div', 'end ' + (s.end.ok ? 'ok' : 'bad'), reasonText(s.end.reason)));
    syncComposer(); renderCrew();
    const tot = chatTotals(s);
    $('#chat-cost').textContent = [tot.ms ? elapsedText(tot.ms) : '', tot.cost != null ? '$' + tot.cost.toFixed(3) : ''].filter(Boolean).join(' · ');
    if (follow) log.scrollTop = log.scrollHeight;
  }

  // A console already open hears the island's click directly
  listen('dc://chat-focus', ev => { invoke('dc_chat_focus_take').catch(() => {}); focusChat(ev.payload); }).catch(() => {});

  listen('dc://chat', ev => {
    const e = ev.payload; if (!e || e.chat_id !== ui.chat.id) return;
    // A user message always scrolls to the bottom; stream updates only follow
    if (e.kind === 'user') { const log = $('#log'); log.scrollTop = log.scrollHeight; }
    ui.chat.state = reduceChat(ui.chat.state, Object.assign({ at: Date.now() }, e)); scheduleLog();
  }).catch(() => {});

  // A chat that ends changes what runs on its VPS: the card of the picked one looks again
  listen('dc://chat', ev => {
    const e = ev.payload;
    if (!e || e.kind !== 'chat_end' || !ui.active) return;
    const c = ui.chatList.find(x => x.id === e.chat_id);
    if (!c || c.spec.host === ui.active) setTimeout(() => loadView(ui.active, true), 800);
  }).catch(() => {});

  // Picked in the t3 window or the dock: this console follows
  listen('dc://vps-active', ev => {
    const a = ev.payload; if (!a || a.from === 'console') return;
    if (a.from === 'dock') invoke('dc_vps_focus_take').catch(() => {}); // heard: no need to keep it for a reopen
    if (a.alias !== ui.active) selectHost(a.alias, a.from || 't3');
  }).catch(() => {});
  listen('dc://vps-starred', ev => { ui.starred = ev.payload || []; renderSide(); }).catch(() => {});

  // ----- wiring -----

  ui.panes.forEach((p, i) => {
    $(`#pane${i} .loc`).onchange = ev => { p.host = ev.target.value; p.path = '~'; p.sel.clear(); ui.focusPane = i; loadPane(i); if (p.host) probe(p.host); };
    $(`#pane${i} .up`).onclick = () => { p.path = parentPath(p.host, p.listing ? p.listing.path : p.path); p.sel.clear(); loadPane(i); };
    $(`#pane${i} .refresh`).onclick = () => loadPane(i);
    const rows = $(`#pane${i} .rows`); rows.tabIndex = 0; rows.addEventListener('keydown', ev => paneKey(i, ev));
    rows.addEventListener('contextmenu', ev => { ev.preventDefault(); openMenu(ev.clientX, ev.clientY, i, null); });
    $(`#pane${i}`).addEventListener('pointerdown', () => { if (ui.focusPane !== i) { ui.focusPane = i; renderPaneHeads(); renderChatSetup(); } });
  });
  function syncHiddenButtons() {
    document.querySelectorAll('.hid').forEach(b => { b.classList.toggle('on', ui.showHidden); b.title = ui.showHidden ? '隐藏 . 开头的文件' : '显示 . 开头的隐藏文件'; });
  }
  document.querySelectorAll('.hid').forEach(b => {
    b.onclick = () => { ui.showHidden = !ui.showHidden; saveFlag('agentisland.showHidden', ui.showHidden); syncHiddenButtons(); ui.panes.forEach((_, i) => renderRows(i)); };
  });
  syncHiddenButtons();
  $('#host-filter').addEventListener('input', ev => { ui.hostQuery = ev.target.value; renderSide(); });
  $('#add-btn').onclick = openAdd;
  /** A terminal that logs in with the password once and installs the key (then test again). */
  function installKey(alias) {
    invoke('dc_vps_install_key', { alias }).then(() => toast('在弹出的窗口里输入一次密码，装好后回来点「测试连接」'), e => toast(e, true));
  }
  $('#add-install').onclick = () => { const a = $('#add-install').dataset.alias; if (a) installKey(a); };

  // Right after adding: does the key work yet?
  $('#add-test').onclick = async () => {
    const alias = $('#add-test').dataset.alias; const st = $('#add-test-st');
    if (!alias) return;
    st.className = ''; st.textContent = '连接中…'; $('#add-test').disabled = true;
    delete ui.probes[alias];
    const p = await probe(alias, true);
    $('#add-test').disabled = false;
    if (p && !p.error) {
      st.className = 'ok';
      st.textContent = `✓ 连上了（${p.system || 'Linux'}）` + (p.agents && p.agents.length ? `，已装：${p.agents.map(a => AGENTS[a] ? AGENTS[a].label : a).join('、')}` : '，还没有装 AI CLI');
    } else {
      st.className = 'bad'; st.textContent = zhError((p && p.error) || '连接失败');
    }
  };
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
  $('#reload').onclick = () => { ui.probes = {}; ui.reach = {}; loadFolder(); };
  $('#send').onclick = send;
  // The message box grows with what is typed (up to a limit) and shrinks back after sending
  function fitComposer() {
    const box = $('#msg');
    box.style.height = 'auto';
    box.style.height = Math.min(Math.max(box.scrollHeight + 2, 60), 220) + 'px';
  }
  $('#msg').addEventListener('input', () => { fitComposer(); syncMention(); });
  $('#msg').addEventListener('blur', () => { $('#mention').hidden = true; });
  $('#msg').addEventListener('keydown', ev => {
    const box = ev.target;
    if (!$('#mention').hidden && mention.items.length) {
      const n = mention.items.length;
      if (ev.key === 'ArrowDown' || ev.key === 'ArrowUp') { ev.preventDefault(); mention.at = (mention.at + (ev.key === 'ArrowDown' ? 1 : n - 1)) % n; syncMention(); return; }
      if (ev.key === 'Tab' || (ev.key === 'Enter' && !ev.ctrlKey && !ev.metaKey)) { ev.preventDefault(); pickMention(mention.at); return; }
      if (ev.key === 'Escape') { ev.preventDefault(); $('#mention').hidden = true; return; }
    }
    if (ev.key === 'Enter' && (ev.ctrlKey || ev.metaKey)) { ev.preventDefault(); send(); }
    else if (ev.key === 'ArrowUp' && !box.value && lastSent) { ev.preventDefault(); box.value = lastSent; box.setSelectionRange(box.value.length, box.value.length); fitComposer(); }
    else if (ev.key === 'Escape' && ui.chat.id && ui.chat.state && ui.chat.state.running) { ev.preventDefault(); invoke('dc_chat_stop', { chatId: ui.chat.id }); toast('正在停止…'); }
  });
  $('#stop').onclick = () => { if (ui.chat.id) invoke('dc_chat_stop', { chatId: ui.chat.id }); };
  $('#new-chat').onclick = () => { toggleHistory(false); newChat(); };
  $('#history-btn').onclick = () => toggleHistory();
  // t3code's own app from a VPS, in its window: the VPS of the focused pane, if it shows one
  $('#t3-btn').onclick = () => { const p = ui.panes[ui.focusPane]; invoke('dc_t3_open', { alias: ui.active || (p && p.host) || null }).catch(e => toast(String(e), true)); };
  window.addEventListener('pointerdown', ev => { if (!ev.target.closest('#history, #history-btn')) $('#history').hidden = true; }, true);
  $('#copy-chat').onclick = () => {
    if (!ui.chat.state) { toast('还没有对话内容'); return; }
    navigator.clipboard.writeText(transcriptMarkdown(ui.chat.state, ui.chat.spec)).then(() => toast('已复制为 Markdown'), e => toast(String(e), true));
  };

  invoke('dc_transfer_list').then(js => { for (const j of js) ui.jobs.set(j.id, j); renderJobs(); }).catch(() => {});
  initSplit(); renderLog();
  loadFolder().catch(e => toast(String(e), true)).then(restoreChat)
    // Reopened after a VPS was picked (here or in the t3 window): mark it and show its card
    // Opened from the dock: that VPS, fully (pane, chat, card)
    .then(() => invoke('dc_vps_focus_take')).then(f => f ? selectHost(f, 'dock') : invoke('dc_vps_active').then(a => { if (a && !ui.active) selectHost(a, 'restore'); }))
    .catch(() => {});
})();
