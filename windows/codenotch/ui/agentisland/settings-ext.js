/* AgentIsland section of Settings → General (island-mvp Requirements 3.6, 7.4, 7.5).
 *
 * Injected by one line at the end of settings.html, reusing its .sec/.group/.item/.switch styles so
 * the section looks native without touching upstream markup.
 */
(function () {
  'use strict';
  if (!window.__TAURI__) return;
  const invoke = window.__TAURI__.core.invoke;
  const pane = document.getElementById('pane-general');
  if (!pane) return;

  const TEXT = {
    zh: {
      sec: 'AgentIsland',
      approve: '在灵动岛上审批', approveCap: 'Claude Code 请求权限时，直接在灵动岛上点允许或拒绝。关闭后照常在终端里审批。',
      timeout: '审批等待时间（秒）', timeoutCap: '超过这个时间没处理，就回到终端里审批。范围 10–540 秒。',
      hooks: 'Claude Code hooks', reinstall: '重新安装', colors: '状态颜色',
      idle: '空闲', running: '工作中', error: '报错', attention: '待审批',
      status: { not_installed: '未安装', installed: '已安装', needs_update: '需要重新安装' },
      saved: '已保存', changedHooks: '已保存，点“重新安装”让 hooks 生效', failed: '保存失败：',
    },
    en: {
      sec: 'AgentIsland',
      approve: 'Approve on the island', approveCap: 'Answer Claude Code permission requests on the island. Off: approve in the terminal as usual.',
      timeout: 'Approval wait (seconds)', timeoutCap: 'After this long the request goes back to the terminal prompt. 10–540 seconds.',
      hooks: 'Claude Code hooks', reinstall: 'Reinstall', colors: 'State colours',
      idle: 'Idle', running: 'Working', error: 'Error', attention: 'Approval',
      status: { not_installed: 'Not installed', installed: 'Installed', needs_update: 'Needs reinstall' },
      saved: 'Saved', changedHooks: 'Saved — click Reinstall to apply it to the hooks', failed: 'Could not save: ',
    },
  };
  let T = TEXT.en;

  const sec = document.createElement('div');
  sec.className = 'sec';
  const group = document.createElement('div');
  group.className = 'group';
  group.id = 'ai-settings';
  const anchor = pane.querySelector('.group');
  pane.insertBefore(group, anchor ? anchor.nextSibling : null);
  pane.insertBefore(sec, group);

  let current = null;

  function item(html) {
    const d = document.createElement('div');
    d.className = 'item';
    d.innerHTML = html;
    return d;
  }

  function render() {
    sec.textContent = T.sec;
    group.textContent = '';
    if (!current) return;
    const sw = item(`<span></span><button class="switch${current.approval_in_island ? ' on' : ''}" role="switch" aria-checked="${current.approval_in_island}"></button>`);
    sw.firstChild.textContent = T.approve;
    sw.lastChild.setAttribute('aria-label', T.approve);
    sw.lastChild.addEventListener('click', () => save({ approval_in_island: !current.approval_in_island }, true));
    group.appendChild(sw);
    const cap1 = item('');
    cap1.classList.add('cap');
    cap1.textContent = T.approveCap;
    group.appendChild(cap1);

    const to = item('<span></span><input type="number" min="10" max="540" step="10" style="width:72px">');
    to.firstChild.textContent = T.timeout;
    const input = to.querySelector('input');
    input.value = current.approval_timeout_secs;
    input.addEventListener('change', () => save({ approval_timeout_secs: Math.round(Number(input.value) || 120) }, true));
    group.appendChild(to);
    const cap2 = item('');
    cap2.classList.add('cap');
    cap2.textContent = T.timeoutCap;
    group.appendChild(cap2);

    const hk = item('<span></span><span class="value" id="ai-hooks-status"></span><button class="btn"></button>');
    hk.firstChild.textContent = T.hooks;
    const btn = hk.querySelector('button');
    btn.textContent = T.reinstall;
    btn.addEventListener('click', () => {
      btn.disabled = true;
      invoke('set_hooks_installed', { on: true }).then(refreshHooks).catch(e => note(T.failed + e)).finally(() => { btn.disabled = false; });
    });
    group.appendChild(hk);

    const colors = item('<span></span><span class="ai-colors" style="display:flex;gap:8px;margin-left:auto"></span>');
    colors.firstChild.textContent = T.colors;
    const box = colors.querySelector('.ai-colors');
    for (const k of ['idle', 'running', 'error', 'attention']) {
      const l = document.createElement('label');
      l.style.cssText = 'display:flex;align-items:center;gap:3px;font-size:11px';
      const c = document.createElement('input');
      c.type = 'color';
      c.value = current.island_colors[k];
      c.style.cssText = 'width:22px;height:18px;padding:0;border:0;background:none';
      c.addEventListener('change', () => save({ island_colors: Object.assign({}, current.island_colors, { [k]: c.value.toUpperCase() }) }, false));
      l.appendChild(c);
      l.appendChild(document.createTextNode(T[k]));
      box.appendChild(l);
    }
    group.appendChild(colors);
    refreshHooks();
  }

  function refreshHooks() {
    return invoke('dc_hooks_status').then(s => {
      const el = document.getElementById('ai-hooks-status');
      if (el) el.textContent = T.status[s] || s;
    }).catch(() => {});
  }

  function note(text) {
    // settings.html's own toast, when present
    const toast = document.getElementById('toast');
    if (!toast) return;
    toast.textContent = text;
    toast.classList.add('show');
    setTimeout(() => toast.classList.remove('show'), 2200);
  }

  function save(patch, touchesHooks) {
    const value = Object.assign({}, current, patch);
    invoke('dc_set_island_settings', { value })
      .then(stored => {
        current = stored;
        render();
        note(touchesHooks ? T.changedHooks : T.saved);
      })
      .catch(e => { note(T.failed + e); render(); });
  }

  // Credit: AgentIsland is a fork; say so next to upstream's author line (this file is exempt from the
  // build-time rename, so the name below stays as written)
  const author = document.getElementById('author');
  const credit = document.createElement('div');
  credit.className = 'item cap';
  const link = document.createElement('button');
  link.className = 'link';
  link.textContent = 'github.com/vinzdg/codenotch';
  link.addEventListener('click', () => invoke('dc_open_upstream').catch(() => {}));
  function drawCredit() {
    credit.textContent = T === TEXT.zh ? 'AgentIsland 基于 Codenotch（MIT 许可）二次开发：' : 'AgentIsland is a fork of Codenotch (MIT licence): ';
    credit.appendChild(link);
  }
  if (author && author.closest('.group')) author.closest('.group').insertBefore(credit, author.closest('.item'));

  invoke('get_lang_resolved').then(l => { T = /^zh/i.test(String(l || '')) ? TEXT.zh : TEXT.en; drawCredit(); render(); }).catch(() => {});
  drawCredit();
  invoke('dc_get_island_settings').then(v => { current = v; render(); }).catch(() => {});
})();
