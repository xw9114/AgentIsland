/* AgentIsland Settings → Accounts → "Relays": relays entered one by one, each a ring on the island.
 *
 * Keys are typed here and handed straight to dc_relay_save (→ Windows Credential Manager); the page
 * never receives a saved key back, only whether one exists. Reuses settings.html's .sec/.group/.item
 * styles. Injected after settings-ext.js by build/rebrand.rs.
 */
(function () {
  'use strict';
  if (!window.__TAURI__) return;
  const invoke = window.__TAURI__.core.invoke;
  const pane = document.getElementById('pane-accounts');
  if (!pane) return;

  const KINDS = ['auto', 'newapi', 'sub2api_key', 'sub2api_admin'];
  const MARKS = ['', 'claude', 'codex', 'gemini', 'grok', 'deepseek', 'copilot', 'cursor', 'opencode', 'qoder', 'mistral'];
  const TEXT = {
    zh: {
      sec: '中转站额度', add: '添加中转站', none: '还没有添加中转站。',
      cap: '他人的中转站显示你在那里的余额或额度；自建 sub2api 用管理员密钥读取上游账号池，每个上游平台一个圆环，鼠标停在圆环里显示「健康数/总数」。',
      name: '名称', url: '地址', kind: '类型', key: '密钥', unit: '金额单位', mark: '图标',
      kinds: { auto: '自动识别', newapi: 'new-api / one-api', sub2api_key: 'sub2api（用户密钥）', sub2api_admin: '自建 sub2api（管理员密钥）' },
      marks: { '': '首字母' },
      keyNew: 'sk-… 或管理员密钥', keyKeep: '已保存，留空则不修改',
      adminHint: '在 sub2api 后台新建一个受限管理员密钥，只勾选 accounts.read 和 accounts.usage.read 两项权限。',
      insecure: '这是 http 地址，密钥会以明文传输。',
      test: '测试', save: '保存', cancel: '取消', edit: '编辑', del: '删除',
      confirmDel: '确认删除？',
      testing: '正在连接…', saved: '已保存', deleted: '已删除', failed: '失败：',
    },
    en: {
      sec: 'Relays', add: 'Add relay', none: 'No relays yet.',
      cap: "Someone else's relay shows your balance or quota there; your own sub2api is read with an admin key: one ring per upstream platform, with healthy/total accounts inside the ring on hover.",
      name: 'Name', url: 'Address', kind: 'Kind', key: 'Key', unit: 'Currency', mark: 'Icon',
      kinds: { auto: 'Detect', newapi: 'new-api / one-api', sub2api_key: 'sub2api (user key)', sub2api_admin: 'Own sub2api (admin key)' },
      marks: { '': 'Letter' },
      keyNew: 'sk-… or admin key', keyKeep: 'Saved — leave empty to keep',
      adminHint: 'In sub2api, create a restricted admin key with only accounts.read and accounts.usage.read.',
      insecure: 'Plain http: the key crosses the network unencrypted.',
      test: 'Test', save: 'Save', cancel: 'Cancel', edit: 'Edit', del: 'Delete',
      confirmDel: 'Confirm delete?',
      testing: 'Connecting…', saved: 'Saved', deleted: 'Deleted', failed: 'Failed: ',
    },
  };
  let T = TEXT.en;

  // The backend answers in English; the common phrases read in Chinese when the UI is Chinese
  const ZH = [
    [/^connected/, '已连接'],
    [/(\S+) left of (\S+)/g, '剩余 $1 / 共 $2'],
    [/(\S+) (\d+)\/(\d+) healthy, (\d+)% left/g, '$1：健康 $2/$3，剩余 $4%'],
    [/no upstream accounts/, '没有上游账号'],
    [/unlimited key · spent (\S+)/, '不限额 · 已用 $1'],
    [/balance (\S+)/, '余额 $1'],
    [/^enter the key first$/, '请先填写密钥'],
    [/^a new relay needs its key$/, '新中转站需要填写密钥'],
    [/^name: 1–40 characters$/, '名称需要 1–40 个字符'],
    [/^unit: up to 4 characters$/, '单位最多 4 个字符'],
    [/^the address must start with http:\/\/ or https:\/\/$/, '地址必须以 http:// 或 https:// 开头'],
    [/^the address has no host$/, '地址缺少域名'],
    [/^at most (\d+) relays$/, '最多 $1 个中转站'],
    [/^unreachable: /, '无法连接：'],
  ];
  const tr = s => (T === TEXT.zh ? ZH.reduce((acc, [re, to]) => acc.replace(re, to), String(s)) : String(s));
  let relays = [];
  let editing = null; // null = list only; {} = new; {id,…} = editing

  const sec = document.createElement('div');
  sec.className = 'sec';
  const group = document.createElement('div');
  group.className = 'group';
  group.id = 'ai-relays';
  pane.appendChild(sec);
  pane.appendChild(group);

  function el(tag, props, children) {
    const e = document.createElement(tag);
    Object.assign(e, props || {});
    for (const c of children || []) e.appendChild(typeof c === 'string' ? document.createTextNode(c) : c);
    return e;
  }

  function item(children, cls) {
    const d = el('div', { className: 'item' + (cls ? ' ' + cls : '') }, children);
    return d;
  }

  function host(url) {
    try { return new URL(url).host; } catch (e) { return url; }
  }

  function note(text) {
    const toast = document.getElementById('toast');
    if (!toast) return;
    toast.textContent = text;
    toast.classList.add('show');
    setTimeout(() => toast.classList.remove('show'), 2600);
  }

  function renderList() {
    sec.textContent = T.sec;
    group.textContent = '';
    group.appendChild(item([document.createTextNode(T.cap)], 'cap'));
    if (!relays.length && !editing) group.appendChild(item([el('span', { className: 'value', textContent: T.none })]));
    for (const r of relays) {
      if (editing && editing.id === r.id) { group.appendChild(form(r)); continue; }
      const label = el('span', {}, [
        el('span', { textContent: r.name }),
        el('span', { className: 'hint', textContent: `  ${host(r.base_url)} · ${T.kinds[r.kind] || r.kind}${r.insecure ? ' · http' : ''}${r.has_secret ? '' : ' · ' + T.keyNew}` }),
      ]);
      const ed = el('button', { className: 'btn', textContent: T.edit, onclick: () => { editing = r; renderList(); } });
      // Two clicks, no dialog: window.confirm is not something to rely on inside the WebView
      const del = el('button', { className: 'btn', textContent: T.del });
      del.onclick = () => {
        if (del.dataset.armed) { remove(r); return; }
        del.dataset.armed = '1';
        del.textContent = T.confirmDel;
        setTimeout(() => { delete del.dataset.armed; del.textContent = T.del; }, 4000);
      };
      group.appendChild(item([label, el('span', { style: 'display:flex;gap:6px;margin-left:auto' }, [ed, del])]));
    }
    if (editing && !editing.id) group.appendChild(form({}));
    if (!editing) group.appendChild(item([el('button', { className: 'btn', textContent: T.add, onclick: () => { editing = {}; renderList(); } })]));
  }

  function form(r) {
    const wrap = el('div', { className: 'item', style: 'display:block' });
    const row = (label, input) => el('label', { style: 'display:flex;align-items:center;gap:10px;margin:6px 0' }, [el('span', { style: 'width:72px;flex:none', textContent: label }), input]);
    const inputStyle = 'flex:1;min-width:0;font:inherit;font-size:13px;color:var(--text);background:var(--seg-bg);border:0;border-radius:6px;padding:5px 8px';
    const name = el('input', { value: r.name || '', maxLength: 40, style: inputStyle });
    const url = el('input', { value: r.base_url || '', placeholder: 'https://', style: inputStyle });
    const kind = el('select', {}, KINDS.map(k => el('option', { value: k, textContent: T.kinds[k] })));
    kind.value = r.kind || 'auto';
    const key = el('input', { type: 'password', autocomplete: 'off', placeholder: r.id && r.has_secret ? T.keyKeep : T.keyNew, style: inputStyle });
    const unit = el('input', { value: r.unit || '$', maxLength: 4, style: inputStyle + ';flex:0 0 60px' });
    const mark = el('select', {}, MARKS.map(m => el('option', { value: m, textContent: T.marks[m] || m })));
    mark.value = r.mark || '';
    const hint = el('div', { className: 'hint', style: 'margin:4px 0 0 82px' });
    const status = el('div', { className: 'hint', style: 'margin:6px 0 0 82px;white-space:pre-wrap' });
    function refreshHint() {
      const parts = [];
      if (kind.value === 'sub2api_admin') parts.push(T.adminHint);
      if (/^http:\/\//i.test(url.value.trim())) parts.push(T.insecure);
      hint.textContent = parts.join(' ');
      unit.parentElement.style.display = kind.value === 'newapi' || kind.value === 'auto' ? 'flex' : 'none';
    }
    const value = () => ({
      id: r.id || null, name: name.value, base_url: url.value, kind: kind.value,
      unit: unit.value, mark: mark.value, secret: key.value || null,
    });
    const busy = on => wrap.querySelectorAll('button').forEach(b => { b.disabled = on; });
    const test = el('button', { className: 'btn', textContent: T.test, onclick: () => {
      busy(true); status.textContent = T.testing;
      invoke('dc_relay_test', { value: value() })
        .then(msg => { status.textContent = '✓ ' + tr(msg); })
        .catch(e => { status.textContent = '✗ ' + T.failed + tr(e); })
        .finally(() => busy(false));
    } });
    const save = el('button', { className: 'btn', textContent: T.save, onclick: () => {
      busy(true);
      invoke('dc_relay_save', { value: value() })
        .then(() => { key.value = ''; editing = null; note(T.saved); return load(); })
        .catch(e => { status.textContent = '✗ ' + T.failed + tr(e); busy(false); });
    } });
    const cancel = el('button', { className: 'btn', textContent: T.cancel, onclick: () => { editing = null; renderList(); } });
    [kind, url].forEach(i => i.addEventListener('input', refreshHint));
    kind.addEventListener('change', refreshHint);
    wrap.append(
      row(T.name, name), row(T.url, url), row(T.kind, kind), row(T.key, key), row(T.unit, unit), row(T.mark, mark),
      hint, status,
      el('div', { style: 'display:flex;gap:6px;justify-content:flex-end;margin-top:8px' }, [test, cancel, save]),
    );
    refreshHint();
    setTimeout(() => (r.id ? key : name).focus(), 0);
    return wrap;
  }

  function remove(r) {
    invoke('dc_relay_delete', { id: r.id }).then(() => { note(T.deleted); return load(); }).catch(e => note(T.failed + tr(e)));
  }

  function load() {
    return invoke('dc_relay_list').then(list => { relays = Array.isArray(list) ? list : []; renderList(); }).catch(() => {});
  }

  invoke('get_lang_resolved').then(l => { T = /^zh/i.test(String(l || '')) ? TEXT.zh : TEXT.en; renderList(); }).catch(() => {});
  load();
})();
