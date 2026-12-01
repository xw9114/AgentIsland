/* AgentIsland Settings → Accounts → "VPS & AI": a way into the console window (VPS files, agent
 * chats) besides the tray menu, and the VPS dock's on/off switch. Reuses settings.html's
 * .sec/.group/.item/.switch styles. Injected after settings-relay.js by build/rebrand.rs.
 */
(function () {
  'use strict';
  if (!window.__TAURI__) return;
  const invoke = window.__TAURI__.core.invoke;
  const pane = document.getElementById('pane-accounts');
  if (!pane) return;

  const TEXT = {
    zh: { sec: 'VPS 与 AI', cap: 'VPS 来自一个文件夹（默认 ~/.ssh）里的 config。在控制台里浏览和拖动传输文件，并在 VPS 的文件夹里与 Claude Code / Codex / Gemini CLI 单聊或群聊。', open: '打开控制台', dock: '屏幕右边缘的 VPS 悬浮窗', dockCap: '默认显示全部 VPS 的在线状态；加星（☆，悬浮窗或控制台里都能加）后只显示加星的，并每 5 分钟读取负载、内存、磁盘和正在运行的 AI。鼠标移上去展开，📌 可固定，× 只是暂时隐藏。' },
    en: { sec: 'VPS & AI', cap: 'VPSes come from the config in a folder (~/.ssh by default). The console browses and copies their files by drag and drop, and chats with Claude Code / Codex / Gemini CLI in a VPS folder, alone or as a group.', open: 'Open console', dock: 'VPS dock on the right screen edge', dockCap: 'Shows every VPS online or not by default; once some are starred (☆, in the dock or the console), only those, with load, memory, disk and agents read every 5 minutes. Opens under the cursor; 📌 keeps it open; × hides it until the next start.' },
  };

  const sec = document.createElement('div'); sec.className = 'sec';
  const group = document.createElement('div'); group.className = 'group'; group.id = 'ai-vps';
  const cap = document.createElement('div'); cap.className = 'item cap';
  const row = document.createElement('div'); row.className = 'item';
  const btn = document.createElement('button'); btn.className = 'btn';
  btn.onclick = () => invoke('dc_open_console').catch(() => {});
  row.appendChild(btn);

  // The dock's switch, as settings-ext.js builds its switches
  const dockRow = document.createElement('div'); dockRow.className = 'item'; dockRow.id = 'ai-vps-dock';
  const dockLabel = document.createElement('span');
  const dockSw = document.createElement('button'); dockSw.className = 'switch'; dockSw.setAttribute('role', 'switch'); dockSw.dataset.act = 'vps-dock';
  dockRow.append(dockLabel, dockSw);
  const dockCap = document.createElement('div'); dockCap.className = 'item cap';
  let dockOn = true;
  function paintSwitch() { dockSw.classList.toggle('on', dockOn); dockSw.setAttribute('aria-checked', String(dockOn)); }
  dockSw.onclick = () => {
    const next = !dockOn;
    invoke('dc_vpsdock_set', { on: next }).then(() => { dockOn = next; paintSwitch(); }).catch(() => {});
  };
  invoke('dc_vpsdock_get').then(v => { dockOn = !!v; paintSwitch(); }).catch(() => {});

  group.append(cap, row, dockRow, dockCap);
  pane.append(sec, group);

  function paint(T) {
    sec.textContent = T.sec; cap.textContent = T.cap; btn.textContent = T.open;
    dockLabel.textContent = T.dock; dockSw.setAttribute('aria-label', T.dock); dockCap.textContent = T.dockCap;
  }
  paint(TEXT.en); paintSwitch();
  invoke('get_lang_resolved').then(l => paint(/^zh/i.test(String(l || '')) ? TEXT.zh : TEXT.en)).catch(() => {});
})();
