/* AgentIsland Settings → Accounts → "VPS & AI": a way into the console window (VPS files, agent
 * chats) besides the tray menu. Reuses settings.html's .sec/.group/.item styles. Injected after
 * settings-relay.js by build/rebrand.rs.
 */
(function () {
  'use strict';
  if (!window.__TAURI__) return;
  const invoke = window.__TAURI__.core.invoke;
  const pane = document.getElementById('pane-accounts');
  if (!pane) return;

  const TEXT = {
    zh: { sec: 'VPS 与 AI', cap: 'VPS 来自一个文件夹（默认 ~/.ssh）里的 config。在控制台里浏览和拖动传输文件，并在 VPS 的文件夹里与 Claude Code / Codex / Gemini CLI 单聊或群聊。', open: '打开控制台' },
    en: { sec: 'VPS & AI', cap: 'VPSes come from the config in a folder (~/.ssh by default). The console browses and copies their files by drag and drop, and chats with Claude Code / Codex / Gemini CLI in a VPS folder, alone or as a group.', open: 'Open console' },
  };

  const sec = document.createElement('div'); sec.className = 'sec';
  const group = document.createElement('div'); group.className = 'group'; group.id = 'ai-vps';
  const cap = document.createElement('div'); cap.className = 'item cap';
  const row = document.createElement('div'); row.className = 'item';
  const btn = document.createElement('button'); btn.className = 'btn';
  btn.onclick = () => invoke('dc_open_console').catch(() => {});
  row.appendChild(btn); group.append(cap, row);
  pane.append(sec, group);

  function paint(T) { sec.textContent = T.sec; cap.textContent = T.cap; btn.textContent = T.open; }
  paint(TEXT.en);
  invoke('get_lang_resolved').then(l => paint(/^zh/i.test(String(l || '')) ? TEXT.zh : TEXT.en)).catch(() => {});
})();
