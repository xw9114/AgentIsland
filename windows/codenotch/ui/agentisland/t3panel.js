// [agentisland] The VPS picker of the t3 window (t3panel.html). Pure helpers first, exported for
// node tests (test-agentisland-t3panel.cjs); the page wiring runs only in the window.
(function () {
  const STAGES = {
    starting: '在 VPS 上启动 t3…', tunnel: '建立端口转发…', pairing: '配对中…',
    'install-check': '检查 VPS 环境…', 'install-download': '本机下载 t3…', 'install-upload': '上传到 VPS…', 'install-setup': '在 VPS 上安装…',
  };

  const ZH = [
    [/^t3 is not installed$/, '这台 VPS 还没装 t3'],
    [/^already installing$/, '正在安装中，请稍候'],
    [/^the VPS has no tar$/, 'VPS 上没有 tar，装不了'],
    [/^the VPS has no sha256sum$/, 'VPS 上没有 sha256sum / shasum，无法校验'],
    [/^t3 has no build for (.+)$/, 't3 没有 $1 的版本'],
    [/^t3 (\S+) has no build for (.+)$/, 't3 $1 没有 $2 的版本'],
    [/^not a stable release: (.+)$/, 'GitHub 上最新的不是正式版：$1'],
    [/^GitHub: (.+)$/, '访问 GitHub 失败：$1'],
    [/^t3\.codes: (.+)$/, '访问 t3.codes 失败：$1'],
    [/^the download does not match the release checksum$/, '下载的文件和官方校验值不一致，已丢弃'],
    [/^the copy on the VPS does not match the release$/, '传到 VPS 的文件校验不一致，已清理'],
    [/^unexpected install script from t3\.codes$/, 't3.codes 返回的安装脚本不对劲，已停止'],
    [/^t3 setup: (.+)$/, '安装失败：$1'],
    [/^t3 did not start: .*ServerAlreadyRunningError.*$/, 'VPS 上已经有一个 t3 在运行，但没找到它的端口（需要 ss 命令）'],
    [/^t3 did not start: (.*)$/, 't3 没能启动：$1'],
    [/^t3 pair: (.*)$/, '配对失败：$1'],
    [/^t3 paired on another address$/, '配对地址和转发端口对不上'],
    [/^port (\d+) is in use on this machine$/, '本机端口 $1 被别的程序占用了'],
    [/^no free port for t3$/, '本机 3773 起的端口都被占用了'],
    [/^timed out after (\d+)s$/, '$1 秒内没有响应'],
    [/^the t3 window is closed$/, '窗口已经关闭'],
    [/^(.+) is not in the VPS folder$/, '$1 不在 VPS 文件夹的 config 里'],
    [/^.*Permission denied \(publickey.*$/, '公钥认证失败：$&'],
    [/^.*Connection refused.*$/, '连接被拒绝：$&'],
    [/^.*Connection timed out.*$/, '连接超时：$&'],
    [/^.*Could not resolve hostname.*$/, '解析不了主机名：$&'],
    [/^.*Address already in use.*$/, '本机端口被占用：$&'],
  ];
  function zhT3(msg) {
    const m = String(msg == null ? '' : msg);
    for (const [re, to] of ZH) if (re.test(m)) return m.replace(re, to);
    return m;
  }

  /** Online first, then unknown, offline last; config order inside each group. */
  function sortHosts(hosts, reach) {
    const rank = h => ({ up: 0, unknown: 1, down: 2 }[(reach[h.alias] || {}).state] ?? 1);
    return hosts.map((h, i) => [h, i]).sort((a, b) => rank(a[0]) - rank(b[0]) || a[1] - b[1]).map(x => x[0]);
  }

  /** The tag on a VPS row: {text, cls}, or null for none. */
  function rowTag(alias, status, busy) {
    if (busy === alias) return { text: '连接中…', cls: 'run' };
    if (status && status.current === alias) return { text: '当前', cls: 'cur' };
    if (status && (status.linked || []).includes(alias)) return { text: '已连接', cls: '' };
    if (status && (status.paired || []).includes(alias)) return { text: '已配对', cls: '' };
    return null;
  }

  function matches(h, q) {
    const s = String(q || '').trim().toLowerCase();
    return !s || [h.alias, h.hostname, h.user].some(v => String(v || '').toLowerCase().includes(s));
  }

  const api = { zhT3, sortHosts, rowTag, matches, STAGES };
  if (typeof module !== 'undefined' && module.exports) { module.exports = api; return; }

  // ----- the page -----
  const T = window.__TAURI__;
  const invoke = (c, a) => T.core.invoke(c, a);
  const $ = s => document.querySelector(s);
  const ui = { hosts: [], reach: {}, status: null, busy: null, last: null, query: '' };

  function el(tag, cls, text) { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; }

  function say(cls, text, spin) {
    const m = $('#msg'); m.className = cls || ''; m.textContent = '';
    if (spin) m.appendChild(el('span', 'spin'));
    m.append(text);
  }

  function render() {
    const list = $('#list'); list.textContent = '';
    const shown = sortHosts(ui.hosts, ui.reach).filter(h => matches(h, ui.query));
    const known = Object.values(ui.reach).filter(r => r.state !== 'unknown');
    $('#sum').textContent = ui.hosts.length ? `在线 ${known.filter(r => r.state === 'up').length}/${ui.hosts.length}` : '';
    let offline = false;
    for (const h of shown) {
      const r = ui.reach[h.alias] || {};
      if (r.state === 'down' && !offline) { offline = true; list.appendChild(el('div', 'sec', '离线')); }
      const row = el('button', 'row' + (ui.status && ui.status.current === h.alias ? ' cur' : '') + (r.state === 'down' ? ' off' : ''));
      row.title = r.state === 'up' ? `ssh 可连（${r.ms} ms）` : r.state === 'down' ? 'ssh 端口连不上' : '在线状态未知';
      const nm = el('span', 'nm');
      nm.append(el('span', 'a', h.alias), el('span', 'h', `${h.user ? h.user + '@' : ''}${h.hostname || ''}`));
      row.append(el('span', 'dot ' + (r.state || '')), nm);
      const tag = rowTag(h.alias, ui.status, ui.busy);
      if (tag) row.appendChild(el('span', 'tag ' + tag.cls, tag.text));
      row.onclick = () => connect(h.alias, false);
      list.appendChild(row);
    }
    if (!shown.length) list.appendChild(el('div', 'sec', ui.hosts.length ? '没有匹配的 VPS' : 'VPS 文件夹的 config 里还没有主机'));
    $('#fdot').hidden = !(ui.status && ui.status.current);
  }

  async function refreshStatus() {
    try { ui.status = await invoke('dc_t3_status'); } catch (e) { /* window closing */ }
    if (ui.status && ui.status.pick) connect(ui.status.pick, false);
    render();
  }

  async function load() {
    try { ui.hosts = await invoke('dc_vps_list'); } catch (e) { say('bad', zhT3(e)); }
    render();
    invoke('dc_vps_reach').then(list => { for (const r of list || []) ui.reach[r.alias] = r; render(); }).catch(() => {});
    refreshStatus();
  }

  async function connect(alias, repair) {
    if (ui.busy) return;
    ui.busy = alias; ui.last = alias; render();
    $('#help').hidden = true; $('#acts').hidden = true;
    say('run', `${alias}：${STAGES.starting}`, true);
    try {
      await invoke('dc_t3_connect', { alias, repair });
      say('ok', `${alias}：已连接`);
      $('#acts').hidden = false; $('#retry').hidden = true;
    } catch (e) {
      const msg = zhT3(e);
      say('bad', `${alias}：${msg}`);
      $('#help').hidden = !/还没装 t3/.test(msg);
      $('#acts').hidden = false; $('#retry').hidden = false;
    } finally {
      ui.busy = null; await refreshStatus();
    }
  }

  T.event.listen('dc://t3', ev => {
    const p = ev.payload || {};
    if (STAGES[p.stage] && ui.busy === p.alias) say('run', `${p.alias}：${STAGES[p.stage]}${p.message ? ' ' + p.message : ''}`, true);
  }).catch(() => {});
  T.event.listen('dc://t3-pick', ev => { invoke('dc_t3_status').then(s => { ui.status = s; if (s.pick) connect(s.pick, false); }).catch(() => {}); }).catch(() => {});

  function fold(on) {
    $('#open').hidden = on; $('#folded').hidden = !on;
    invoke('dc_t3_fold', { foldedNow: on }).catch(() => {});
  }
  $('#fold').onclick = () => fold(true);
  $('#folded').onclick = () => fold(false);
  $('#reload').onclick = () => { ui.reach = {}; load(); };
  $('#filter').addEventListener('input', ev => { ui.query = ev.target.value; render(); });
  $('#repair').onclick = () => { const a = (ui.status && ui.status.current) || ui.last; if (a) connect(a, true); };
  $('#retry').onclick = () => { if (ui.last) connect(ui.last, false); };
  /** Installs t3 there from this machine, then connects. */
  async function install(alias) {
    if (ui.busy || !alias) return;
    ui.busy = alias; render();
    $('#help').hidden = true; $('#acts').hidden = true;
    say('run', `${alias}：${STAGES['install-check']}`, true);
    try {
      await invoke('dc_t3_install', { alias });
      ui.busy = null;
      say('ok', `${alias}：t3 已装好，正在连接…`);
      await connect(alias, false);
    } catch (e) {
      say('bad', `${alias}：${zhT3(e)}`);
      $('#help').hidden = false; $('#acts').hidden = false; $('#retry').hidden = false;
    } finally {
      ui.busy = null; refreshStatus();
    }
  }
  $('#install-btn').onclick = () => install(ui.last);
  $('#install').onclick = () => navigator.clipboard.writeText($('#install').textContent).then(() => say('ok', '安装命令已复制'));
  load();
})();
