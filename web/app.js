/* ApexOS web/PWA client — login (3e session-token auth) + streaming chat + tool
   cards + inline approvals + headless Sessions & Owner-gated Node Settings over
   the agentd WS/REST contract. Vanilla JS, zero build.

   Wire contract (see docs/agentd-protocol.md):
   - Auth: GET /api/auth/profiles (ungated) → POST /api/auth/login {user_id,pin}
     → {token}. The token is the Bearer for gated REST + `?token=` on the WS.
   - WS: on connect the gateway pushes a provisional {type:session_init, session_id, history};
     when resuming a session we send {type:hello, resume_session} and skip the provisional
     frame so reconnects preserve active transcripts and pending tool approvals (H-24).
*/
'use strict';

const $ = (id) => document.getElementById(id);
const TOKEN_KEY = 'apexos_token';
const SESSION_KEY = 'apexos_session_id';

const getToken = () => localStorage.getItem(TOKEN_KEY) || '';
const setToken = (t) => localStorage.setItem(TOKEN_KEY, t);
const clearToken = () => localStorage.removeItem(TOKEN_KEY);

const getSavedSession = () => {
  try { return sessionStorage.getItem(SESSION_KEY); } catch (_) { return null; }
};
const setSavedSession = (id) => {
  try {
    if (id != null && id !== '') sessionStorage.setItem(SESSION_KEY, String(id));
  } catch (_) {}
};
const clearSavedSession = () => {
  try { sessionStorage.removeItem(SESSION_KEY); } catch (_) {}
};

// ── REST helper ──────────────────────────────────────────────────────────────
async function api(path, opts = {}) {
  const headers = Object.assign({ 'Content-Type': 'application/json' }, opts.headers || {});
  const t = getToken();
  if (t) headers['Authorization'] = 'Bearer ' + t;
  return fetch(path, Object.assign({}, opts, { headers }));
}

// ── App state ─────────────────────────────────────────────────────────────────
const S = {
  ws: null,
  sessionId: null,
  skipInitialInit: false,    // true when ws.onopen sent hello{resume_session}
  agentId: 'APEX',
  role: 'user',
  isOwner: false,
  busy: false,
  openBubble: null,          // the assistant text node currently streaming, or null
  tools: new Map(),          // call_id → tool card element
  reconnectMs: 1000,
  reconnectTimer: null,
  closing: false,            // true while logging out — suppresses reconnect
  justLoggedOut: false,      // suppresses open default_user auto-login loop (M-21)
  pinUser: null,             // {id,name} mid-PIN-entry
  pinBuf: '',
  tts: false,                // speak agent replies (client-side playback)
  audio: null,               // active HTMLAudioElement for TTS
  audioUrl: null,            // active ObjectURL for TTS
  gotAgentText: false,       // did this turn produce agent text (→ worth speaking)?
  recording: false,          // mic capture in progress
  abortRec: false,           // true when logout aborts an active recording
  rec: null,                 // MediaRecorder
  recStream: null,           // MediaStream
  cfgBackend: 'gemini',
  cfgVoiceTts: 'auto',
  cfgVoiceStt: 'auto',
};

function clearReconnectTimer() {
  if (S.reconnectTimer != null) {
    clearTimeout(S.reconnectTimer);
    S.reconnectTimer = null;
  }
}

function stopAudio() {
  if (S.audio) {
    try { S.audio.pause(); } catch (_) {}
    S.audio = null;
  }
  if (S.audioUrl) {
    try { URL.revokeObjectURL(S.audioUrl); } catch (_) {}
    S.audioUrl = null;
  }
}

function stopRecording(abort) {
  S.abortRec = !!abort;
  if (S.rec) {
    try { if (S.rec.state !== 'inactive') S.rec.stop(); } catch (_) {}
    S.rec = null;
  }
  if (S.recStream) {
    try { S.recStream.getTracks().forEach((t) => t.stop()); } catch (_) {}
    S.recStream = null;
  }
  S.recording = false;
  updateVoiceUI();
}

function closeAllOverlays() {
  $('files').classList.add('hidden');
  $('sessions-panel').classList.add('hidden');
  $('settings-panel').classList.add('hidden');
}

// ════════════════════════════════════════════════════════════════════════════
//  Boot
// ════════════════════════════════════════════════════════════════════════════
async function boot() {
  if ('serviceWorker' in navigator) {
    navigator.serviceWorker.register('/sw.js').catch(() => {});
  }
  wireUI();

  // Verify stored token against /api/auth/me; agentd clears session tokens on restart.
  if (getToken()) {
    try {
      const r = await api('/api/auth/me');
      if (r.ok) {
        const me = await r.json();
        if (me && me.user_id) {
          applyMe(me);
          return enterApp();
        }
        // Admin token on a gated node returns 200 with {user_id: null}.
        if (me && me.user_id === null) {
          S.role = 'owner';
          S.isOwner = true;
          return enterApp();
        }
      }
    } catch (_) { /* fall through to login */ }
    clearToken();
  }
  showLogin();
}

function applyMe(me) {
  if (!me) return;
  if (me.user_id === null) {
    S.role = 'owner';
    S.isOwner = true;
    return;
  }
  S.agentId = me.agent_id || S.agentId || 'APEX';
  S.role = me.role || 'user';
  S.isOwner = S.role === 'owner';
}

async function refreshMe() {
  try {
    const r = await api('/api/auth/me');
    if (r.ok) applyMe(await r.json());
  } catch (_) {}
  $('settings-btn').classList.toggle('hidden', !S.isOwner);
  $('agent-name').textContent = S.agentId || 'APEX';
}

// ════════════════════════════════════════════════════════════════════════════
//  Login (3e)
// ════════════════════════════════════════════════════════════════════════════
async function showLogin() {
  S.closing = true;
  clearReconnectTimer();
  stopAudio();
  stopRecording(true);
  closeAllOverlays();
  if (S.ws) { try { S.ws.close(); } catch (_) {} S.ws = null; }
  $('app').classList.add('hidden');
  $('login').classList.remove('hidden');
  $('login-err').textContent = '';
  showProfiles();
  let data;
  try {
    const r = await fetch('/api/auth/profiles'); // UNgated — no token yet
    data = await r.json();
  } catch (_) {
    $('login-err').textContent = 'Cannot reach this node. Check the connection.';
    return;
  }
  const users = (data && data.users) || [];
  const setupRequired = !!(data && data.setup_required);
  if (setupRequired && data && data.login_open === false) {
    $('login-sub').textContent = 'This node is not claimed.';
    $('setup').classList.add('hidden');
    $('profiles').classList.add('hidden');
    $('login-err').textContent = 'Set the owner PIN on the device (or with the admin token). LAN login is closed.';
    return;
  }
  if (setupRequired && data && data.login_open) {
    $('login-sub').textContent = 'Claim this node';
    $('setup').classList.remove('hidden');
    $('profiles').classList.add('hidden');
    return;
  }
  $('setup').classList.add('hidden');
  $('profiles').classList.remove('hidden');
  renderProfiles(users);

  // Default-profile auto-skip (slice 3e): suppressed right after an explicit
  // logout so an open default_user does not trap the browser in an auto-relogin loop (M-21).
  const def = data && data.default_user;
  if (def && !S.justLoggedOut) {
    const u = users.find((x) => x.id === def);
    if (u && !u.has_pin) return login(u.id, '');
    if (u && u.has_pin) return startPin(u);
  }
}

function showProfiles() {
  $('profiles').classList.remove('hidden');
  $('pinpad').classList.add('hidden');
  $('login-sub').textContent = 'Choose your profile';
}

function renderProfiles(users) {
  const box = $('profiles');
  box.innerHTML = '';
  if (!users.length) {
    box.innerHTML = '<div class="login-sub">No profiles on this node yet.</div>';
    return;
  }
  for (const u of users) {
    const tile = document.createElement('button');
    tile.className = 'profile-tile';
    const initial = (u.name || u.id || '?').trim().charAt(0).toUpperCase();
    const av = document.createElement('div'); av.className = 'profile-avatar'; av.textContent = initial;
    const meta = document.createElement('div'); meta.className = 'profile-meta';
    const nm = document.createElement('div'); nm.className = 'profile-name'; nm.textContent = u.name || u.id;
    const hint = document.createElement('div'); hint.className = 'profile-hint';
    hint.textContent = u.has_pin ? 'PIN required' : 'One-tap sign in';
    meta.appendChild(nm); meta.appendChild(hint);
    const lock = document.createElement('div'); lock.className = 'profile-lock'; lock.textContent = u.has_pin ? '🔒' : '→';
    tile.appendChild(av); tile.appendChild(meta); tile.appendChild(lock);
    tile.onclick = () => {
      S.justLoggedOut = false;
      return u.has_pin ? startPin(u) : login(u.id, '');
    };
    box.appendChild(tile);
  }
}

function startPin(u) {
  S.pinUser = u; S.pinBuf = '';
  $('profiles').classList.add('hidden');
  $('pinpad').classList.remove('hidden');
  $('login-sub').textContent = 'Enter your PIN';
  $('pin-name').textContent = u.name || u.id;
  $('login-err').textContent = '';
  renderPinDots(false);
}

function renderPinDots(bad) {
  const dots = $('pin-dots'); dots.innerHTML = '';
  const n = Math.max(4, S.pinBuf.length);
  for (let i = 0; i < n; i++) {
    const d = document.createElement('div');
    d.className = 'pin-dot' + (i < S.pinBuf.length ? ' on' : '') + (bad ? ' bad' : '');
    dots.appendChild(d);
  }
}

function pinKey(k) {
  if (k === 'back') { S.pinBuf = S.pinBuf.slice(0, -1); renderPinDots(false); return; }
  if (k === 'ok') { if (S.pinBuf.length) login(S.pinUser.id, S.pinBuf); return; }
  if (S.pinBuf.length >= 12) return;
  S.pinBuf += k; renderPinDots(false);
  $('login-err').textContent = '';
}

async function claimNode() {
  const a = ($('setup-pin').value || '').trim();
  const b = ($('setup-pin2').value || '').trim();
  $('login-err').textContent = '';
  if (a !== b) { $('login-err').textContent = 'PINs do not match.'; return; }
  if (!/^[0-9]{4,8}$/.test(a)) { $('login-err').textContent = 'PIN must be 4–8 digits.'; return; }
  let res;
  try {
    const r = await fetch('/api/auth/setup', {
      method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ pin: a }),
    });
    res = await r.json();
    if (!r.ok || !(res && res.ok)) {
      $('login-err').textContent = (res && res.error) === 'owner_setup_required'
        ? 'Claim this node from the device itself.'
        : ((res && res.error) || 'Could not set PIN.');
      return;
    }
  } catch (_) {
    $('login-err').textContent = 'Setup failed — node unreachable.';
    return;
  }
  S.justLoggedOut = false;
  return login('owner', a);
}

async function login(userId, pin) {
  $('login-err').textContent = '';
  let res;
  try {
    const r = await fetch('/api/auth/login', {
      method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ user_id: userId, pin: pin || '' }),
    });
    res = await r.json();
  } catch (_) {
    $('login-err').textContent = 'Login failed — node unreachable.';
    return;
  }
  if (res && res.ok && res.token) {
    S.justLoggedOut = false;
    setToken(res.token);
    S.agentId = res.agent_id || 'APEX';
    return enterApp();
  }
  if (res && res.locked) {
    const secs = res.retry_after_secs || 60;
    $('login-err').textContent = `Too many attempts — locked for ${secs}s.`;
  } else if (res && res.setup_required) {
    $('login-err').textContent = 'This node is not claimed. Set the owner PIN on the device.';
  } else {
    $('login-err').textContent = pin ? 'Wrong PIN.' : 'Sign-in failed.';
  }
  S.pinBuf = '';
  if (!$('pinpad').classList.contains('hidden')) renderPinDots(true);
}

// ════════════════════════════════════════════════════════════════════════════
//  App & WebSocket
// ════════════════════════════════════════════════════════════════════════════
function enterApp() {
  S.closing = false;
  $('login').classList.add('hidden');
  $('app').classList.remove('hidden');
  $('agent-name').textContent = S.agentId || 'APEX';
  clearMessages();
  refreshMe();
  refreshVastBanner();
  connect();
}

function setVastBanner(kind, text) {
  const pill = $('vast-pill');
  if (!pill) return;
  if (!kind || kind === 'idle' || !text) {
    pill.textContent = '';
    pill.classList.add('hidden');
    pill.classList.remove('lost');
    return;
  }
  pill.textContent = text;
  pill.classList.remove('hidden');
  pill.classList.toggle('lost', kind === 'lost');
}

async function refreshVastBanner() {
  try {
    const r = await api('/api/telemetry');
    if (!r.ok) return;
    const j = await r.json();
    const v = j && j.vast;
    if (!v || !v.status || v.status === 'idle') {
      setVastBanner('idle', '');
      return;
    }
    const rate = typeof v.cost_per_hr === 'number' && v.cost_per_hr > 0
      ? ` · $${v.cost_per_hr.toFixed(2)}/hr` : '';
    const rec = v.recipe ? ` (${v.recipe})` : '';
    if (v.status === 'launching') {
      setVastBanner('active', `⚡ Vast Booting${rec}${rate}`);
    } else if (v.status === 'destroying') {
      setVastBanner('active', `⚡ Vast Destroying${rec}`);
    } else {
      setVastBanner('active', `⚡ Vast GPU${rec}${rate}`);
    }
  } catch (_) {}
}

function connect() {
  clearReconnectTimer();
  if (S.ws) {
    try { S.ws.onclose = null; S.ws.close(); } catch (_) {}
    S.ws = null;
  }
  const proto = location.protocol === 'https:' ? 'wss' : 'ws';
  const url = `${proto}://${location.host}/ws?token=${encodeURIComponent(getToken())}`;
  let opened = false;
  setConn('off');
  const ws = new WebSocket(url);
  S.ws = ws;

  ws.onopen = () => {
    opened = true;
    S.reconnectMs = 1000;
    setConn('live');
    // Resume the active session across mobile screen-locks & transient drops (H-24).
    const resumeRaw = S.sessionId != null ? String(S.sessionId) : getSavedSession();
    if (resumeRaw != null && /^[0-9]+$/.test(resumeRaw)) {
      S.skipInitialInit = true;
      sendRaw(`{"type":"hello","resume_session":${resumeRaw}}`);
    } else {
      S.skipInitialInit = false;
    }
  };

  ws.onmessage = (ev) => {
    const raw = typeof ev.data === 'string' ? ev.data : '';
    let m;
    try { m = JSON.parse(raw); } catch (_) { return; }
    // Preserve exact 64-bit integer digits before IEEE-754 double rounding (C-09).
    if (m && m.type === 'approval_pending') {
      const nm = /"nonce"\s*:\s*([0-9]+)/.exec(raw);
      if (nm) m._rawNonce = nm[1];
    }
    if (m && m.type === 'session_init') {
      const sm = /"session_id"\s*:\s*([0-9]+)/.exec(raw);
      if (sm) m._rawSessionId = sm[1];
    }
    onEvent(m);
  };

  ws.onclose = async () => {
    if (S.ws === ws) S.ws = null;
    setConn('off');
    if (S.closing) return;
    if (!opened) {
      try {
        const r = await api('/api/auth/me');
        const me = r.ok ? await r.json() : null;
        if (!r.ok || (!me || (me.user_id == null && getToken()))) {
          clearToken();
          return showLogin();
        }
      } catch (_) { /* network blip — keep retrying */ }
    }
    clearReconnectTimer();
    S.reconnectTimer = setTimeout(connect, S.reconnectMs);
    S.reconnectMs = Math.min(S.reconnectMs * 1.7, 15000);
  };

  ws.onerror = () => { try { ws.close(); } catch (_) {} };
}

function sendRaw(jsonText) {
  if (S.ws && S.ws.readyState === WebSocket.OPEN) S.ws.send(jsonText);
}

function send(obj) {
  sendRaw(JSON.stringify(obj));
}

// ── Inbound event dispatch ────────────────────────────────────────────────────
function onEvent(m) {
  switch (m.type) {
    case 'session_init': {
      // Skip the server's pre-hello provisional session_init when ws.onopen
      // immediately requested hello{resume_session} (H-24).
      if (S.skipInitialInit) {
        S.skipInitialInit = false;
        break;
      }
      const sid = m._rawSessionId || String(m.session_id);
      S.sessionId = sid;
      setSavedSession(sid);
      clearMessages();
      replayHistory(m.history || []);
      setBusy(false);
      hydratePendingApprovals(sid);
      break;
    }
    case 'agent_text':
      appendAgentText(m.delta || '');
      S.gotAgentText = true;
      setBusy(true);
      break;
    case 'agent_thinking':
      appendThinking(m.delta || '');
      setBusy(true);
      break;
    case 'tool_requested':
      addToolCard(m.call, 'running');
      setBusy(true);
      break;
    case 'tool_result':
      updateToolCard(m.call, m.output);
      break;
    case 'approval_pending':
      addApprovalCard(m.call, m._rawNonce != null ? m._rawNonce : m.nonce);
      setBusy(true);
      break;
    case 'turn_complete':
      closeBubble();
      setBusy(false);
      if (S.tts && S.gotAgentText) speakWeb(lastAgentText());
      S.gotAgentText = false;
      break;
    case 'error':
      closeBubble();
      if (m.message) sysLine(m.message, true);
      setBusy(false);
      break;
    case 'vast_instance_launched': {
      const rate = typeof m.cost_per_hr === 'number' ? ` · $${m.cost_per_hr.toFixed(2)}/hr` : '';
      const rec = m.recipe ? ` (${m.recipe})` : '';
      setVastBanner('active', `⚡ Vast GPU${rec}${rate}`);
      break;
    }
    case 'vast_instance_ready':
      refreshVastBanner();
      break;
    case 'vast_instance_destroyed':
      setVastBanner('idle', '');
      break;
    case 'vast_tunnel_lost':
      setVastBanner('lost', '⚠ Vast Tunnel Lost! GPU still billing');
      sysLine('⚠ Vast.ai SSH tunnel lost — check or destroy active GPU instance!', true);
      break;
    default: break;
  }
}

// ════════════════════════════════════════════════════════════════════════════
//  Rendering
// ════════════════════════════════════════════════════════════════════════════
const messagesEl = () => $('messages');
function clearMessages() { messagesEl().innerHTML = ''; S.openBubble = null; S.tools.clear(); }
function atBottom() { const m = messagesEl(); return m.scrollHeight - m.scrollTop - m.clientHeight < 80; }
function scroll(force) { const m = messagesEl(); if (force || atBottom()) m.scrollTop = m.scrollHeight; }

function closeBubble() {
  if (S.openBubble) {
    S.openBubble.classList.remove('streaming');
    S.openBubble = null;
  }
  const last = messagesEl().lastElementChild;
  if (last && last.classList && last.classList.contains('thinking')) {
    const sum = last.querySelector('summary');
    if (sum) sum.textContent = '💭 Thought';
  }
}

async function hydratePendingApprovals(sid) {
  if (sid == null || sid === '') return;
  try {
    const r = await api('/api/approvals/pending?session=' + encodeURIComponent(String(sid)));
    if (!r.ok) return;
    const j = await r.json();
    const list = (j && j.approvals) || [];
    if (!list.length) return;
    for (const a of list) {
      if (a && a.call) addApprovalCard(a.call, a.nonce_str || a.nonce);
    }
    setBusy(true);
  } catch (_) {}
}

function userMsg(text) {
  closeBubble();
  const d = document.createElement('div');
  d.className = 'msg user'; d.textContent = text;
  messagesEl().appendChild(d); scroll(true);
}

function appendAgentText(delta) {
  if (!S.openBubble) {
    const d = document.createElement('div');
    d.className = 'msg agent streaming';
    d._raw = '';
    messagesEl().appendChild(d);
    S.openBubble = d;
  }
  S.openBubble._raw += delta;
  renderMarkdownInto(S.openBubble, S.openBubble._raw);
  scroll(false);
}

function buildThinkingEl(initialText, streaming) {
  const det = document.createElement('details');
  det.className = 'thinking';
  const sum = document.createElement('summary');
  sum.textContent = streaming ? '💭 Thinking…' : '💭 Thought';
  const body = document.createElement('div');
  body.className = 'thinking-body';
  body.textContent = initialText || '';
  det.appendChild(sum);
  det.appendChild(body);
  det._raw = initialText || '';
  det._body = body;
  det._sum = sum;
  return det;
}

function appendThinking(delta) {
  let el = messagesEl().lastElementChild;
  if (!el || !el.classList.contains('thinking') || S.openBubble) {
    closeBubble();
    el = buildThinkingEl('', true);
    messagesEl().appendChild(el);
  }
  el._raw += delta;
  if (el._body) el._body.textContent = el._raw;
  if (el._sum) el._sum.textContent = '💭 Thinking…';
  scroll(false);
}

function toolIcon(name) {
  if (/read|list|cat|grep|search|recall|get/i.test(name)) return '📄';
  if (/write|edit|create|save|append/i.test(name)) return '✏️';
  if (/run|exec|command|shell|bash/i.test(name)) return '⚙️';
  if (/git/i.test(name)) return '🔱';
  if (/http|fetch|web|curl/i.test(name)) return '🌐';
  if (/face|sketch|display/i.test(name)) return '🎨';
  if (/mesh|agent|spawn|peer/i.test(name)) return '🛰️';
  return '🔧';
}

function buildToolCard(call) {
  const card = document.createElement('div');
  card.className = 'tool';
  const head = document.createElement('div'); head.className = 'tool-head';
  const icn = document.createElement('span'); icn.className = 'tool-icn'; icn.textContent = toolIcon(call.tool || '');
  const name = document.createElement('span'); name.className = 'tool-name'; name.textContent = call.tool || 'tool';
  const status = document.createElement('span'); status.className = 'tool-status running'; status.textContent = '···';
  head.appendChild(icn); head.appendChild(name); head.appendChild(status);
  head.onclick = () => card.classList.toggle('open');
  const body = document.createElement('div'); body.className = 'tool-body';
  const argLbl = document.createElement('div'); argLbl.className = 'tool-label'; argLbl.textContent = 'arguments';
  const argPre = document.createElement('pre'); argPre.textContent = pretty(call.args);
  body.appendChild(argLbl); body.appendChild(argPre);
  card.appendChild(head); card.appendChild(body);
  card._status = status; card._body = body; card._hasResult = false;
  return card;
}

function addToolCard(call, _state) {
  closeBubble();
  const key = String(call.id);
  const existing = S.tools.get(key);
  if (existing) return existing;
  const card = buildToolCard(call);
  messagesEl().appendChild(card);
  S.tools.set(key, card);
  scroll(false);
  return card;
}

function updateToolCard(callId, output) {
  const card = S.tools.get(String(callId));
  if (!card) return;
  const staleApprove = card.querySelector('.approve-row');
  if (staleApprove) staleApprove.remove();
  const ok = !!(output && output.ok);
  card._status.className = 'tool-status ' + (ok ? 'ok' : 'err');
  card._status.textContent = ok ? 'done' : 'error';
  if (!card._hasResult) {
    card._hasResult = true;
    const lbl = document.createElement('div'); lbl.className = 'tool-label'; lbl.textContent = 'result';
    const pre = document.createElement('pre'); pre.textContent = pretty(output ? output.content : null);
    card._body.appendChild(lbl); card._body.appendChild(pre);
  }
  if (!ok) card.classList.add('open');
  scroll(false);
}

function sendApproval(actionId, granted, nonceVal) {
  const rawNonce = (typeof nonceVal === 'string' && /^[0-9]+$/.test(nonceVal))
    ? nonceVal
    : String(Number(nonceVal) || 0);
  const rawAction = (typeof actionId === 'string' && /^[0-9]+$/.test(String(actionId)))
    ? String(actionId)
    : String(Number(actionId) || 0);
  sendRaw(`{"type":"user_approval","action":${rawAction},"granted":${granted ? 'true' : 'false'},"nonce":${rawNonce}}`);
}

function addApprovalCard(call, nonce) {
  closeBubble();
  const key = String(call.id);
  // Upgrade any existing tool_requested card in place instead of duplicating it (H-24).
  let card = S.tools.get(key);
  if (!card) {
    card = buildToolCard(call);
    messagesEl().appendChild(card);
    S.tools.set(key, card);
  }
  const prevRow = card.querySelector('.approve-row');
  if (prevRow) prevRow.remove();
  card.classList.add('open');
  card._status.className = 'tool-status wait';
  card._status.textContent = 'approve?';

  const row = document.createElement('div'); row.className = 'approve-row';
  const yes = document.createElement('button'); yes.className = 'btn-approve'; yes.textContent = '✓ Approve';
  const no = document.createElement('button'); no.className = 'btn-reject'; no.textContent = '✕ Reject';
  const decide = (granted) => {
    sendApproval(call.id, granted, nonce);
    row.remove();
    card._status.className = 'tool-status ' + (granted ? 'running' : 'err');
    card._status.textContent = granted ? '···' : 'rejected';
  };
  yes.onclick = () => decide(true);
  no.onclick = () => decide(false);
  row.appendChild(yes); row.appendChild(no);
  card.appendChild(row);
  scroll(true);
}

function sysLine(text, isErr) {
  const d = document.createElement('div');
  d.className = 'sys-line' + (isErr ? ' err' : ''); d.textContent = text;
  messagesEl().appendChild(d); scroll(false);
}

// History replay from session_init (Vec<Message>; ContentBlock tagged by `type`).
// Preserves thinking blocks and applies subsequent user tool_result blocks so failed
// historical tools show red `error` + output instead of false green `done` (M-21).
function replayHistory(history) {
  for (const msg of history) {
    const blocks = msg.content || [];
    if (msg.role === 'user') {
      for (const b of blocks) {
        if (b.type === 'tool_result') {
          updateToolCard(b.tool_use_id, { ok: !b.is_error, content: b.content });
        }
      }
      const text = blocks.filter((b) => b.type === 'text').map((b) => b.text).join('\n').trim();
      if (text) userMsg(text);
      for (const b of blocks) if (b.type === 'image') renderImage(b);
    } else if (msg.role === 'assistant') {
      for (const b of blocks) {
        if (b.type === 'thinking' && (b.thinking || '').trim()) {
          messagesEl().appendChild(buildThinkingEl(b.thinking, false));
        } else if (b.type === 'text' && (b.text || '').trim()) {
          const d = document.createElement('div'); d.className = 'msg agent';
          d._raw = b.text;
          renderMarkdownInto(d, b.text);
          messagesEl().appendChild(d);
        } else if (b.type === 'tool_use') {
          addToolCard({ id: b.id, tool: b.name, args: b.input }, 'running');
        }
      }
    }
  }
  closeBubble();
  scroll(true);
}

function renderImage(b) {
  const mime = (b && b.media_type) || '';
  const data = (b && b.data) || '';
  // Strict raster MIME + base64 allowlist — rejects SVG/script data: URIs (L-12).
  if (!/^image\/(png|jpeg|jpg|gif|webp|bmp)$/i.test(mime)) return;
  if (!data || !/^[A-Za-z0-9+/=\s]+$/.test(data)) return;
  const img = document.createElement('img');
  img.src = `data:${mime};base64,${data.replace(/\s+/g, '')}`;
  img.style.cssText = 'max-width:88%;border-radius:10px;margin:0 0 12px;display:block;';
  messagesEl().appendChild(img);
}

// ── XSS-safe markdown-lite: escapes everything via textContent, then renders ``` fences
//    and `inline code`. Anything else stays literal pre-wrapped text.
function renderMarkdownInto(el, raw) {
  el.innerHTML = '';
  const parts = raw.split(/```/);
  parts.forEach((part, i) => {
    if (i % 2 === 1) {
      const pre = document.createElement('pre'); const code = document.createElement('code');
      code.textContent = part.replace(/^[^\n]*\n/, (m) => (/^\w+\n$/.test(m) ? '' : m));
      pre.appendChild(code); el.appendChild(pre);
    } else {
      const segs = part.split(/`/);
      segs.forEach((seg, j) => {
        if (j % 2 === 1) { const c = document.createElement('code'); c.textContent = seg; el.appendChild(c); }
        else if (seg) el.appendChild(document.createTextNode(seg));
      });
    }
  });
}

function pretty(v) {
  if (v == null) return '';
  if (typeof v === 'string') return v;
  try { return JSON.stringify(v, null, 2); } catch (_) { return String(v); }
}

// ════════════════════════════════════════════════════════════════════════════
//  Actions + Voice
// ════════════════════════════════════════════════════════════════════════════
function setBusy(b) {
  S.busy = b;
  $('cancel-btn').classList.toggle('hidden', !b);
  $('send-btn').disabled = b;
  if (S.busy && S.openBubble) S.openBubble.classList.add('streaming');
  if (!S.busy && S.openBubble) S.openBubble.classList.remove('streaming');
}
function setConn(cls) { const d = $('conn-dot'); d.className = 'dot ' + (cls === 'live' ? 'live' : 'off'); }

function sendPrompt() {
  const ta = $('input'); const text = ta.value.trim();
  if (!text || S.busy) return;
  userMsg(text);
  send({ type: 'user_prompt', text });
  ta.value = ''; ta.style.height = 'auto';
  S.gotAgentText = false;
  setBusy(true);
}

function lastAgentText() {
  const bubbles = messagesEl().querySelectorAll('.msg.agent');
  const last = bubbles[bubbles.length - 1];
  return last ? (last._raw || last.textContent || '').trim() : '';
}

// Fetch synthesized audio from /api/tts and play it in the browser (M-22).
async function speakWeb(text) {
  if (!text) return;
  stopAudio();
  try {
    const r = await api('/api/tts', { method: 'POST', body: JSON.stringify({ text }) });
    if (!r.ok) {
      let detail = 'HTTP ' + r.status;
      try { const j = await r.json(); if (j && j.error) detail = j.error; } catch (_) {}
      sysLine('TTS unavailable: ' + detail, true);
      return;
    }
    const blob = await r.blob();
    if (!blob.size) return;
    const url = URL.createObjectURL(blob);
    const audio = new Audio(url);
    S.audio = audio;
    S.audioUrl = url;
    const cleanup = () => {
      if (S.audioUrl === url) { URL.revokeObjectURL(url); S.audioUrl = null; S.audio = null; }
      else { try { URL.revokeObjectURL(url); } catch (_) {} }
    };
    audio.onended = cleanup;
    audio.onerror = cleanup;
    await audio.play();
  } catch (_) { /* autoplay blocked until user gesture */ }
}

function toggleTts() {
  S.tts = !S.tts;
  if (!S.tts) stopAudio();
  updateVoiceUI();
}

const micAvailable = () =>
  window.isSecureContext && navigator.mediaDevices && navigator.mediaDevices.getUserMedia;

// Record the mic (MediaRecorder → webm) and POST to /api/transcribe → prompt (M-22).
async function micToggle() {
  if (S.recording) { stopRecording(false); return; }
  let stream;
  try {
    stream = await navigator.mediaDevices.getUserMedia({ audio: true });
  } catch (_) {
    sysLine('Microphone unavailable (needs HTTPS or localhost).', true);
    return;
  }
  const chunks = [];
  const rec = new MediaRecorder(stream);
  S.abortRec = false;
  S.rec = rec;
  S.recStream = stream;
  rec.ondataavailable = (e) => { if (e.data && e.data.size) chunks.push(e.data); };
  rec.onstop = async () => {
    try { stream.getTracks().forEach((t) => t.stop()); } catch (_) {}
    if (S.recStream === stream) S.recStream = null;
    if (S.rec === rec) S.rec = null;
    S.recording = false;
    updateVoiceUI();
    if (S.abortRec || S.closing) return;
    const blob = new Blob(chunks, { type: rec.mimeType || 'audio/webm' });
    if (!blob.size) return;
    try {
      const r = await api('/api/transcribe', {
        method: 'POST', body: blob, headers: { 'Content-Type': blob.type || 'audio/webm' },
      });
      if (!r.ok) {
        let detail = 'HTTP ' + r.status;
        try { const j = await r.json(); if (j && j.error) detail = j.error; } catch (_) {}
        sysLine('Transcription failed: ' + detail, true);
        return;
      }
      const j = await r.json();
      const text = (j.text || '').trim();
      if (text) { $('input').value = text; sendPrompt(); }
      else sysLine('No speech detected.');
    } catch (_) {
      sysLine('Transcription failed — node unreachable.', true);
    }
  };
  rec.start();
  S.recording = true;
  updateVoiceUI();
}

function updateVoiceUI() {
  const tts = $('tts-btn');
  if (tts) tts.classList.toggle('voice-on', S.tts);
  const mic = $('mic-btn');
  if (mic) mic.classList.toggle('voice-rec', S.recording);
}

function newChat() {
  if (S.busy) send({ type: 'user_cancel' });
  S.skipInitialInit = false;
  send({ type: 'hello', new: true });
  clearMessages();
  setBusy(false);
}

function cancelTurn() {
  send({ type: 'user_cancel' });
  closeBubble();
  setBusy(false);
  sysLine('— turn cancelled —');
}

async function logout() {
  S.closing = true;
  S.justLoggedOut = true;
  clearReconnectTimer();
  stopAudio();
  stopRecording(true);
  closeAllOverlays();
  if (S.ws) { try { S.ws.onclose = null; S.ws.close(); } catch (_) {} S.ws = null; }
  const tok = getToken();
  clearToken();
  clearSavedSession();
  S.sessionId = null;
  S.isOwner = false;
  $('settings-btn').classList.add('hidden');
  clearMessages();
  if (tok) {
    try {
      await fetch('/api/auth/logout', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'Authorization': 'Bearer ' + tok },
        body: JSON.stringify({ token: tok }),
      });
    } catch (_) {}
  }
  showLogin();
}

// ════════════════════════════════════════════════════════════════════════════
//  Files (phone-handoff: browse / upload / single-use download ticket H-24)
// ════════════════════════════════════════════════════════════════════════════
let filesPath = '';

function openFiles() {
  closeAllOverlays();
  $('files').classList.remove('hidden');
  loadDir('');
}
function closeFiles() { $('files').classList.add('hidden'); }

function filesMsg(t, isErr) {
  const el = $('files-msg');
  if (!t) { el.classList.add('hidden'); el.classList.remove('err'); el.textContent = ''; return; }
  el.classList.remove('hidden');
  el.classList.toggle('err', !!isErr);
  el.textContent = t;
}

function humanSize(n) {
  if (!n) return '';
  const u = ['B', 'KB', 'MB', 'GB']; let i = 0; let v = n;
  while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
  return i === 0 ? n + ' B' : v.toFixed(1) + ' ' + u[i];
}

function fileIcon(ext) {
  ext = (ext || '').toLowerCase();
  if (['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'svg', 'heic'].includes(ext)) return '🖼';
  if (['mp4', 'webm', 'mov', 'mkv'].includes(ext)) return '🎬';
  if (['mp3', 'wav', 'ogg', 'flac', 'm4a'].includes(ext)) return '🎵';
  if (ext === 'pdf') return '📕';
  if (['zip', 'tar', 'gz'].includes(ext)) return '🗜';
  return '📄';
}

async function downloadFile(path, name) {
  filesMsg('');
  try {
    const r = await api('/api/workspace/download-ticket', { method: 'POST', body: '{}' });
    const data = r.ok ? await r.json() : null;
    if (!data || !data.ok || !data.ticket) {
      filesMsg('Download failed: could not mint download ticket.', true);
      return;
    }
    const a = document.createElement('a');
    a.href = '/api/workspace/download?path=' + encodeURIComponent(path) + '&ticket=' + encodeURIComponent(data.ticket);
    a.setAttribute('download', name || 'download');
    a.style.display = 'none';
    document.body.appendChild(a);
    a.click();
    a.remove();
  } catch (_) {
    filesMsg('Download failed — node unreachable.', true);
  }
}

async function loadDir(path) {
  filesPath = path;
  $('files-path').textContent = path === '' ? 'workspace' : path;
  filesMsg('');
  const list = $('files-list');
  list.textContent = '';
  let entries = [];
  try {
    const r = await api('/api/workspace/list?path=' + encodeURIComponent(path));
    if (!r.ok) { filesMsg('Could not load folder (HTTP ' + r.status + ').', true); return; }
    const data = await r.json();
    entries = (data && data.entries) || [];
  } catch (_) { filesMsg('Could not load this folder.', true); return; }
  if (!entries.length) { filesMsg('Empty folder.'); return; }
  for (const e of entries) {
    const isDir = e.kind === 'dir';
    const row = document.createElement('div');
    row.className = 'file-row' + (isDir ? ' is-dir' : '');
    const icn = document.createElement('span'); icn.className = 'file-icon'; icn.textContent = isDir ? '📁' : fileIcon(e.ext);
    const nm = document.createElement('span'); nm.className = 'file-name'; nm.textContent = e.name;
    const sz = document.createElement('span'); sz.className = 'file-size'; sz.textContent = isDir ? '' : humanSize(e.size);
    row.appendChild(icn); row.appendChild(nm); row.appendChild(sz);
    if (isDir) {
      row.onclick = () => loadDir(e.path);
    } else {
      const dl = document.createElement('button');
      dl.type = 'button';
      dl.className = 'file-dl'; dl.textContent = '⤓'; dl.title = 'Download';
      dl.onclick = () => downloadFile(e.path, e.name);
      row.appendChild(dl);
    }
    list.appendChild(row);
  }
}

function filesUp() {
  if (filesPath === '') return;
  const i = filesPath.lastIndexOf('/');
  loadDir(i >= 0 ? filesPath.slice(0, i) : '');
}

async function uploadFile(file) {
  if (!file) return;
  const target = (filesPath === '' ? '' : filesPath + '/') + file.name;
  filesMsg('Uploading ' + file.name + '…');
  try {
    const r = await api('/api/workspace/upload?path=' + encodeURIComponent(target), {
      method: 'POST',
      body: file,
      headers: { 'Content-Type': file.type || 'application/octet-stream' },
    });
    if (!r.ok) {
      if (r.status === 413) { filesMsg('Upload failed: file too large (HTTP 413).', true); return; }
      let detail = 'HTTP ' + r.status;
      try { const j = await r.json(); if (j && j.error) detail = j.error; } catch (_) {}
      filesMsg('Upload failed: ' + detail, true);
      return;
    }
    const data = await r.json();
    if (data && data.ok) { filesMsg(''); loadDir(filesPath); }
    else { filesMsg('Upload failed: ' + ((data && data.error) || 'unknown'), true); }
  } catch (_) { filesMsg('Upload failed — node unreachable.', true); }
}

// ════════════════════════════════════════════════════════════════════════════
//  Sessions Drawer (headless cockpit parity)
// ════════════════════════════════════════════════════════════════════════════
function sessionsMsg(t, isErr) {
  const el = $('sessions-msg');
  if (!t) { el.classList.add('hidden'); el.classList.remove('err'); el.textContent = ''; return; }
  el.classList.remove('hidden');
  el.classList.toggle('err', !!isErr);
  el.textContent = t;
}

function openSessions() {
  closeAllOverlays();
  $('sessions-panel').classList.remove('hidden');
  loadSessions();
}

function closeSessions() { $('sessions-panel').classList.add('hidden'); }

function relTime(epochSecs) {
  if (!epochSecs) return '';
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - epochSecs);
  if (diff < 60) return 'just now';
  if (diff < 3600) return Math.floor(diff / 60) + 'm ago';
  if (diff < 86400) return Math.floor(diff / 3600) + 'h ago';
  return Math.floor(diff / 86400) + 'd ago';
}

function switchSession(rawId) {
  const idStr = String(rawId);
  if (!/^[0-9]+$/.test(idStr)) return;
  closeSessions();
  if (S.busy) send({ type: 'user_cancel' });
  S.skipInitialInit = false;
  setSavedSession(idStr);
  sendRaw(`{"type":"hello","resume_session":${idStr}}`);
}

async function consolidateSession(idStr) {
  sessionsMsg(`Distilling session #${idStr} into CerebroCortex…`);
  try {
    const r = await api(`/api/sessions/${encodeURIComponent(idStr)}/consolidate`, { method: 'POST', body: '{}' });
    const j = await r.json();
    if (r.ok && j && j.ok) sessionsMsg(`Session #${idStr} distilled into memory.`);
    else sessionsMsg('Distill failed: ' + ((j && j.error) || ('HTTP ' + r.status)), true);
  } catch (_) {
    sessionsMsg('Distill failed — node unreachable.', true);
  }
}

async function archiveSession(idStr) {
  sessionsMsg(`Archiving session #${idStr}…`);
  try {
    const r = await api(`/api/sessions/${encodeURIComponent(idStr)}/archive`, { method: 'POST', body: '{}' });
    const j = await r.json();
    if (r.ok && j && j.ok) {
      if (String(S.sessionId) === idStr) newChat();
      loadSessions();
    } else {
      sessionsMsg('Archive failed: ' + ((j && j.error) || ('HTTP ' + r.status)), true);
    }
  } catch (_) {
    sessionsMsg('Archive failed — node unreachable.', true);
  }
}

async function deleteSession(idStr) {
  if (!window.confirm(`Delete session #${idStr}? This permanently removes its transcript.`)) return;
  sessionsMsg(`Deleting session #${idStr}…`);
  try {
    const r = await api(`/api/sessions/${encodeURIComponent(idStr)}`, { method: 'DELETE' });
    const j = await r.json();
    if (r.ok && j && j.ok) {
      if (String(S.sessionId) === idStr) newChat();
      loadSessions();
    } else {
      sessionsMsg('Delete failed: ' + ((j && j.error) || ('HTTP ' + r.status)), true);
    }
  } catch (_) {
    sessionsMsg('Delete failed — node unreachable.', true);
  }
}

async function loadSessions() {
  sessionsMsg('Loading sessions…');
  const list = $('sessions-list');
  list.textContent = '';
  try {
    const r = await api('/api/sessions');
    if (!r.ok) { sessionsMsg('Failed to load sessions (HTTP ' + r.status + ').', true); return; }
    const raw = await r.text();
    const items = JSON.parse(raw);
    sessionsMsg('');
    if (!Array.isArray(items) || !items.length) {
      sessionsMsg('No persisted sessions yet.');
      return;
    }
    for (const s of items) {
      const idStr = String(s.session_id);
      const isRoot = idStr === '0';
      const active = String(S.sessionId) === idStr;
      const row = document.createElement('div');
      row.className = 'sess-row' + (active ? ' active' : '');

      const main = document.createElement('div');
      main.className = 'sess-main';
      const idEl = document.createElement('span');
      idEl.className = 'sess-id';
      idEl.textContent = isRoot ? '#0 (root)' : ('#' + idStr);
      const prev = document.createElement('span');
      prev.className = 'sess-preview';
      prev.textContent = (s.preview || '').trim() || '(no user prompt)';
      const meta = document.createElement('span');
      meta.className = 'sess-meta';
      meta.textContent = `${s.message_count || 0} msg · ${relTime(s.last_active)}`;
      main.appendChild(idEl); main.appendChild(prev); main.appendChild(meta);
      main.onclick = () => switchSession(idStr);

      const acts = document.createElement('div');
      acts.className = 'sess-actions';
      const openBtn = document.createElement('button');
      openBtn.className = 'sess-btn';
      openBtn.textContent = active ? 'Active' : 'Resume';
      openBtn.onclick = () => switchSession(idStr);
      acts.appendChild(openBtn);

      const distBtn = document.createElement('button');
      distBtn.className = 'sess-btn';
      distBtn.textContent = '🧠 Distill';
      distBtn.onclick = () => consolidateSession(idStr);
      acts.appendChild(distBtn);

      if (!isRoot) {
        const archBtn = document.createElement('button');
        archBtn.className = 'sess-btn';
        archBtn.textContent = '📦 Archive';
        archBtn.onclick = () => archiveSession(idStr);
        acts.appendChild(archBtn);

        const delBtn = document.createElement('button');
        delBtn.className = 'sess-btn danger';
        delBtn.textContent = '🗑 Delete';
        delBtn.onclick = () => deleteSession(idStr);
        acts.appendChild(delBtn);
      }

      row.appendChild(main);
      row.appendChild(acts);
      list.appendChild(row);
    }
  } catch (_) {
    sessionsMsg('Could not load sessions — node unreachable.', true);
  }
}

// ════════════════════════════════════════════════════════════════════════════
//  Owner-Gated Node Settings Sheet (headless cockpit parity)
// ════════════════════════════════════════════════════════════════════════════
const BACKEND_CHIPS = [
  { id: 'gemini', label: 'Gemini' },
  { id: 'apexrouter', label: 'ApexRouter :8888' },
  { id: 'anthropic', label: 'Anthropic' },
  { id: 'openrouter', label: 'OpenRouter' },
  { id: 'xai', label: 'xAI' },
  { id: 'ollama', label: 'Ollama' },
  { id: 'oai', label: 'Custom OAI' },
];
const POLICY_CHIPS = ['suggest', 'auto-edit', 'yolo'];
const VOICE_CHIPS = ['auto', 'local', 'api', 'off'];

function settingsMsg(t, isErr) {
  const el = $('settings-msg');
  if (!t) { el.classList.add('hidden'); el.classList.remove('err'); el.textContent = ''; return; }
  el.classList.remove('hidden');
  el.classList.toggle('err', !!isErr);
  el.textContent = t;
}

function openSettings() {
  if (!S.isOwner) return;
  closeAllOverlays();
  $('settings-panel').classList.remove('hidden');
  loadSettings();
}
function closeSettings() { $('settings-panel').classList.add('hidden'); }

function rewriteLoopbackHost(rawUrl) {
  try {
    const u = new URL(rawUrl);
    if ((u.hostname === '127.0.0.1' || u.hostname === 'localhost') && location.hostname) {
      u.hostname = location.hostname;
    }
    return u.toString().replace(/\/$/, '');
  } catch (_) {
    return rawUrl;
  }
}

function renderChips(containerId, items, activeId, onPick) {
  const box = $(containerId);
  box.textContent = '';
  for (const item of items) {
    const id = typeof item === 'string' ? item : item.id;
    const label = typeof item === 'string' ? item : item.label;
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'chip' + (id === activeId ? ' on' : '');
    b.textContent = label;
    b.onclick = () => onPick(id);
    box.appendChild(b);
  }
}

async function loadModelsIntoPicker(preferredModel) {
  const sel = $('cfg-model-select');
  sel.textContent = '';
  try {
    const r = await api('/api/models');
    if (!r.ok) return;
    const data = await r.json();
    const cur = preferredModel || data.current || '';
    const models = (data && data.models) || [];
    for (const m of models) {
      const opt = document.createElement('option');
      opt.value = m.id;
      opt.textContent = m.name && m.name !== m.id ? `${m.name} (${m.id})` : m.id;
      if (m.id === cur) opt.selected = true;
      sel.appendChild(opt);
    }
    if (cur) $('cfg-model-input').value = cur;
  } catch (_) {}
}

function updateBackendUI(bData) {
  if (!bData) return;
  const backend = bData.backend || 'gemini';
  S.cfgBackend = backend;
  renderChips('cfg-backends', BACKEND_CHIPS, backend, switchBackend);

  const badge = $('cfg-key-badge');
  const keyOk = !!bData.active_key_set;
  badge.className = 'tool-status ' + (keyOk ? 'ok' : 'err');
  badge.textContent = (backend === 'ollama' || backend === 'apexrouter')
    ? 'local ready'
    : (keyOk ? 'key set' : 'key missing');

  const slot = backend === 'anthropic'
    ? 'anthropic'
    : (bData.key_slot || (backend === 'gemini' ? 'gemini' : 'oai'));
  if ($('cfg-key-slot').querySelector(`option[value="${slot}"]`)) {
    $('cfg-key-slot').value = slot;
  }

  $('cfg-base-url').value = bData.oai_base_url || '';
  $('cfg-url-wrap').classList.toggle('hidden', backend === 'gemini' || backend === 'anthropic');
  if (bData.model) $('cfg-model-input').value = bData.model;
}

async function loadSettings() {
  if (!S.isOwner) return;
  settingsMsg('Loading node configuration…');
  try {
    const [bRes, stRes, vRes, soulRes, cerRes] = await Promise.all([
      api('/api/backend'),
      api('/api/status'),
      api('/api/voice'),
      api('/api/soul'),
      api('/api/cerebro'),
    ]);
    const bData = bRes.ok ? await bRes.json() : null;
    const stData = stRes.ok ? await stRes.json() : null;
    const vData = vRes.ok ? await vRes.json() : null;
    const soulData = soulRes.ok ? await soulRes.json() : null;
    const cerData = cerRes.ok ? await cerRes.json() : null;

    updateBackendUI(bData);
    await loadModelsIntoPicker(bData && bData.model);

    const pMode = (stData && stData.policy_mode) || 'suggest';
    renderChips('cfg-policy', POLICY_CHIPS, pMode, savePolicy);

    S.cfgVoiceTts = (vData && vData.voice_backend) || 'auto';
    S.cfgVoiceStt = (vData && vData.stt_backend) || 'auto';
    renderChips('cfg-voice-tts', VOICE_CHIPS, S.cfgVoiceTts, (v) => saveVoice(v, S.cfgVoiceStt));
    renderChips('cfg-voice-stt', VOICE_CHIPS, S.cfgVoiceStt, (v) => saveVoice(S.cfgVoiceTts, v));

    if (soulData && soulData.ok && typeof soulData.content === 'string') {
      $('cfg-soul').value = soulData.content;
    }

    const luc = $('cfg-lucida-link');
    if (cerData && cerData.url) {
      const base = rewriteLoopbackHost(cerData.url);
      luc.href = cerData.token ? `${base}/?token=${encodeURIComponent(cerData.token)}` : base;
      luc.classList.remove('hidden');
    } else {
      luc.classList.add('hidden');
    }
    settingsMsg('');
  } catch (_) {
    settingsMsg('Failed to load settings — node unreachable.', true);
  }
}

async function switchBackend(backend) {
  settingsMsg(`Switching backend to ${backend}…`);
  try {
    const r = await api('/api/backend', { method: 'POST', body: JSON.stringify({ backend }) });
    const j = await r.json();
    if (!r.ok || (j && j.ok === false)) {
      settingsMsg('Switch failed: ' + ((j && j.error) || ('HTTP ' + r.status)), true);
      return;
    }
    updateBackendUI(j);
    await loadModelsIntoPicker(j.model);
    settingsMsg(`Active backend: ${j.backend} (${j.model}).`);
  } catch (_) {
    settingsMsg('Backend switch failed — node unreachable.', true);
  }
}

async function saveBaseUrl() {
  const url = ($('cfg-base-url').value || '').trim();
  if (!url) return;
  settingsMsg('Saving base URL…');
  try {
    const r = await api('/api/backend', {
      method: 'POST',
      body: JSON.stringify({ backend: S.cfgBackend, oai_base_url: url }),
    });
    const j = await r.json();
    if (!r.ok || (j && j.ok === false)) {
      settingsMsg('URL save failed: ' + ((j && j.error) || ('HTTP ' + r.status)), true);
      return;
    }
    updateBackendUI(j);
    await loadModelsIntoPicker(j.model);
    settingsMsg('Endpoint URL updated.');
  } catch (_) {
    settingsMsg('URL save failed — node unreachable.', true);
  }
}

async function saveModel() {
  const model = ($('cfg-model-input').value || '').trim();
  if (!model) return;
  settingsMsg(`Applying model ${model}…`);
  try {
    const r = await api('/api/model', { method: 'POST', body: JSON.stringify({ model }) });
    const j = await r.json();
    if (r.ok && j && j.ok) settingsMsg(`Active model: ${model}.`);
    else settingsMsg('Model update failed: ' + ((j && j.error) || ('HTTP ' + r.status)), true);
  } catch (_) {
    settingsMsg('Model update failed — node unreachable.', true);
  }
}

async function saveApiKey() {
  const slot = $('cfg-key-slot').value;
  const key = ($('cfg-key-input').value || '').trim();
  if (!key) { settingsMsg('Paste a non-empty API key first.', true); return; }
  settingsMsg(`Saving ${slot} key…`);
  try {
    const body = {}; body[slot] = key;
    const r = await api('/api/keys', { method: 'POST', body: JSON.stringify(body) });
    const j = await r.json();
    $('cfg-key-input').value = '';
    if (r.ok && j && j.ok) {
      const bRes = await api('/api/backend');
      if (bRes.ok) updateBackendUI(await bRes.json());
      await loadModelsIntoPicker();
      settingsMsg(`Saved ${slot} API key.`);
    } else {
      settingsMsg('Key save warning: ' + ((j && j.error) || ('HTTP ' + r.status)), true);
    }
  } catch (_) {
    settingsMsg('Key save failed — node unreachable.', true);
  }
}

async function savePolicy(mode) {
  try {
    const r = await api('/api/policy', { method: 'POST', body: JSON.stringify({ mode }) });
    const j = await r.json();
    if (r.ok && j && j.ok) {
      renderChips('cfg-policy', POLICY_CHIPS, mode, savePolicy);
      settingsMsg(`Policy mode set to ${mode}.`);
    } else {
      settingsMsg('Policy update failed: ' + ((j && j.error) || ('HTTP ' + r.status)), true);
    }
  } catch (_) {
    settingsMsg('Policy update failed — node unreachable.', true);
  }
}

async function saveVoice(ttsMode, sttMode) {
  try {
    const r = await api('/api/voice', {
      method: 'POST',
      body: JSON.stringify({ voice_backend: ttsMode, stt_backend: sttMode }),
    });
    if (r.ok) {
      S.cfgVoiceTts = ttsMode;
      S.cfgVoiceStt = sttMode;
      renderChips('cfg-voice-tts', VOICE_CHIPS, ttsMode, (v) => saveVoice(v, S.cfgVoiceStt));
      renderChips('cfg-voice-stt', VOICE_CHIPS, sttMode, (v) => saveVoice(S.cfgVoiceTts, v));
      settingsMsg(`Voice updated (TTS: ${ttsMode}, STT: ${sttMode}).`);
    } else {
      settingsMsg('Voice update failed (HTTP ' + r.status + ').', true);
    }
  } catch (_) {
    settingsMsg('Voice update failed — node unreachable.', true);
  }
}

async function saveSoul() {
  const content = $('cfg-soul').value || '';
  settingsMsg('Saving soul.md…');
  try {
    const r = await api('/api/soul', { method: 'POST', body: JSON.stringify({ content }) });
    const j = await r.json();
    if (r.ok && j && j.ok) settingsMsg('Saved soul.md.');
    else settingsMsg('Soul save failed: ' + ((j && j.error) || ('HTTP ' + r.status)), true);
  } catch (_) {
    settingsMsg('Soul save failed — node unreachable.', true);
  }
}

// ════════════════════════════════════════════════════════════════════════════
//  UI Wiring
// ════════════════════════════════════════════════════════════════════════════
function wireUI() {
  // PIN keypad
  document.querySelectorAll('#pinpad .keys button').forEach((b) => {
    b.onclick = () => pinKey(b.dataset.k);
  });
  $('pin-cancel').onclick = () => { S.pinUser = null; S.pinBuf = ''; showProfiles(); $('login-err').textContent = ''; };
  $('setup-go').onclick = claimNode;

  // Composer (with !e.isComposing IME guard — L-12)
  const ta = $('input');
  ta.addEventListener('input', () => { ta.style.height = 'auto'; ta.style.height = Math.min(ta.scrollHeight, 140) + 'px'; });
  ta.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
      e.preventDefault();
      sendPrompt();
    }
  });
  $('send-btn').onclick = sendPrompt;
  $('cancel-btn').onclick = cancelTurn;
  $('new-btn').onclick = newChat;
  $('logout-btn').onclick = logout;

  // Voice
  $('tts-btn').onclick = toggleTts;
  if (micAvailable()) $('mic-btn').onclick = micToggle;
  else $('mic-btn').classList.add('hidden');

  // Files
  $('files-btn').onclick = openFiles;
  $('files-close').onclick = closeFiles;
  $('files-up').onclick = filesUp;
  $('files-refresh').onclick = () => loadDir(filesPath);
  $('files-upload').onchange = (e) => { const f = e.target.files[0]; uploadFile(f); e.target.value = ''; };

  // Sessions Drawer
  $('sessions-btn').onclick = openSessions;
  $('sessions-close').onclick = closeSessions;
  $('sessions-refresh').onclick = loadSessions;

  // Owner Settings Sheet
  $('settings-btn').onclick = openSettings;
  $('settings-close').onclick = closeSettings;
  $('settings-refresh').onclick = loadSettings;
  $('cfg-model-select').onchange = (e) => { if (e.target.value) $('cfg-model-input').value = e.target.value; };
  $('cfg-model-save').onclick = saveModel;
  $('cfg-url-8888').onclick = () => { $('cfg-base-url').value = 'http://127.0.0.1:8888/v1'; };
  $('cfg-url-save').onclick = saveBaseUrl;
  $('cfg-key-save').onclick = saveApiKey;
  $('cfg-soul-save').onclick = saveSoul;

  // Hardware keyboard PIN entry on desktop
  document.addEventListener('keydown', (e) => {
    if ($('pinpad').classList.contains('hidden') || $('login').classList.contains('hidden')) return;
    if (/^[0-9]$/.test(e.key)) pinKey(e.key);
    else if (e.key === 'Backspace') pinKey('back');
    else if (e.key === 'Enter') pinKey('ok');
  });
}

boot();
