/* ApexOS Web/PWA Cockpit v2 helpers (`U8`, `UB-21`):
   - Single-pass 64-bit integer stringifier (`parseJsonPreserving64Bit`) so
     `1 << 62` Fabrica worker `session_id`s and 53-bit CSPRNG approval `nonce`s
     never round through IEEE-754 doubles (`Number.MAX_SAFE_INTEGER`).
   - LAN-HTTP-safe clipboard copy & `<canvas>` vision image downscaler.
   - Autonomy Drawer (`☸`: Approvals, Hadron 4-Ring Collider, Goals, Mandalas,
     Workers + Evidence + Nudge/Cancel, Schedules).
   - Mesh / ApexNET / USB Courier / Cerebro Sheet (`🛰`: 4-Tier Connectivity,
     BLE Brainstem, USB Stick Safe-Eject, Saved-Peer `dark` Beacons `UB-18`,
     A2A Inbox, 6-Digit Pairing, and Cerebro JEPA/L5/Topology vitals).
   Zero build step, zero external dependencies, strict DOM textContent (XSS-safe). */
'use strict';

(function () {
  /**
   * Single-pass JSON pre-processor that quotes bare integer values exceeding 15
   * digits (e.g. `1 << 62` worker `SessionId`s = 19 digits) OR attached to
   * `"session_id"`, `"session"`, `"parent"`, or `"nonce"` keys — while strictly
   * ignoring anything inside JSON string literals (`"` with `\"` escapes).
   */
  function quote64BitIntsInJson(raw) {
    if (typeof raw !== 'string' || !raw) return raw;
    const ID_KEYS = new Set(['session_id', 'session', 'parent', 'nonce']);
    let out = '';
    let i = 0;
    const n = raw.length;
    let inStr = false;
    let esc = false;
    let strStart = 0;
    let lastStringToken = '';
    let afterColonForIdKey = false;

    while (i < n) {
      const ch = raw[i];
      if (inStr) {
        out += ch;
        if (esc) {
          esc = false;
        } else if (ch === '\\') {
          esc = true;
        } else if (ch === '"') {
          inStr = false;
          lastStringToken = raw.slice(strStart, i);
        }
        i++;
        continue;
      }

      if (ch === '"') {
        inStr = true;
        afterColonForIdKey = false;
        out += ch;
        i++;
        strStart = i;
        continue;
      }

      if (ch === ':') {
        afterColonForIdKey = ID_KEYS.has(lastStringToken);
        out += ch;
        i++;
        continue;
      }

      if (ch === ',' || ch === '{' || ch === '}' || ch === '[') {
        afterColonForIdKey = false;
        lastStringToken = '';
        out += ch;
        i++;
        continue;
      }

      if (ch >= '0' && ch <= '9') {
        let j = i;
        while (j < n && raw[j] >= '0' && raw[j] <= '9') j++;
        const isFloatOrExp =
          j < n && (raw[j] === '.' || raw[j] === 'e' || raw[j] === 'E');
        const digits = raw.slice(i, j);
        if (!isFloatOrExp && (afterColonForIdKey || digits.length >= 16)) {
          out += '"' + digits + '"';
        } else {
          out += digits;
        }
        afterColonForIdKey = false;
        i = j;
        continue;
      }

      if (ch !== ' ' && ch !== '\t' && ch !== '\r' && ch !== '\n') {
        afterColonForIdKey = false;
      }
      out += ch;
      i++;
    }
    return out;
  }

  function parseJsonPreserving64Bit(raw) {
    return JSON.parse(quote64BitIntsInJson(raw));
  }

  /** Classify a stringified 64-bit `SessionId` (`1 << 62` = `4611686018427387904`). */
  function isWorkerSessionId(idStr) {
    if (typeof idStr !== 'string' || !/^[0-9]+$/.test(idStr)) return false;
    try {
      const v = BigInt(idStr);
      const WORKER_BASE = 1n << 62n;
      const SPAWN_BASE = 1n << 63n;
      return v >= WORKER_BASE && v < SPAWN_BASE;
    } catch (_) {
      return idStr.length >= 19 && idStr >= '4611686018427387904';
    }
  }

  /** Copy text to clipboard with fallback for plain LAN `http://<node>:8787`. */
  async function copyTextSafe(text) {
    if (navigator.clipboard && window.isSecureContext) {
      try {
        await navigator.clipboard.writeText(text);
        return true;
      } catch (_) {}
    }
    try {
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.setAttribute('readonly', '');
      ta.style.cssText = 'position:fixed;top:-9999px;left:-9999px;opacity:0;';
      document.body.appendChild(ta);
      ta.select();
      const ok = document.execCommand('copy');
      ta.remove();
      return !!ok;
    } catch (_) {
      return false;
    }
  }

  /**
   * Read & downscale a mobile camera/gallery image File (`<= 1568px` max edge)
   * into `{ name, mediaType, b64, dataUrl }` so 12 MP phone photos send fast over
   * plain LAN HTTP WebSockets without requiring HTTPS `getUserMedia`.
   */
  function prepareImageAttachment(file) {
    return new Promise((resolve, reject) => {
      if (!file || !/^image\//i.test(file.type || '')) {
        return reject(new Error('Unsupported image format'));
      }
      const reader = new FileReader();
      reader.onerror = () => reject(new Error('Could not read image file'));
      reader.onload = () => {
        const rawUrl = String(reader.result || '');
        const img = new Image();
        img.onerror = () => {
          const comma = rawUrl.indexOf(',');
          if (comma > 0) {
            resolve({
              name: file.name || 'image',
              mediaType: file.type || 'image/jpeg',
              b64: rawUrl.slice(comma + 1),
              dataUrl: rawUrl,
            });
          } else {
            reject(new Error('Image decode failed'));
          }
        };
        img.onload = () => {
          const MAX_EDGE = 1568;
          let w = img.naturalWidth || img.width || 1;
          let h = img.naturalHeight || img.height || 1;
          if (w <= MAX_EDGE && h <= MAX_EDGE && file.size <= 1400000) {
            const comma = rawUrl.indexOf(',');
            return resolve({
              name: file.name || 'image',
              mediaType: file.type || 'image/png',
              b64: comma > 0 ? rawUrl.slice(comma + 1) : '',
              dataUrl: rawUrl,
            });
          }
          if (w > h && w > MAX_EDGE) {
            h = Math.max(1, Math.round((h * MAX_EDGE) / w));
            w = MAX_EDGE;
          } else if (h >= w && h > MAX_EDGE) {
            w = Math.max(1, Math.round((w * MAX_EDGE) / h));
            h = MAX_EDGE;
          }
          const canvas = document.createElement('canvas');
          canvas.width = w;
          canvas.height = h;
          const ctx = canvas.getContext('2d');
          ctx.drawImage(img, 0, 0, w, h);
          const keepPng = /image\/(png|webp)/i.test(file.type || '');
          const outMime = keepPng ? 'image/png' : 'image/jpeg';
          const outUrl = keepPng
            ? canvas.toDataURL('image/png')
            : canvas.toDataURL('image/jpeg', 0.86);
          const comma = outUrl.indexOf(',');
          resolve({
            name: file.name || 'photo.jpg',
            mediaType: outMime,
            b64: comma > 0 ? outUrl.slice(comma + 1) : '',
            dataUrl: outUrl,
          });
        };
        img.src = rawUrl;
      };
      reader.readAsDataURL(file);
    });
  }

  function el(tag, cls, text) {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text != null) node.textContent = String(text);
    return node;
  }

  function statusPill(state) {
    const s = String(state || 'open').toLowerCase();
    let tone = 'wait';
    if (s === 'done' || s === 'extracted' || s === 'up' || s === 'full' || s === 'online') tone = 'ok';
    else if (s === 'failed' || s === 'beam_dumped' || s === 'error' || s === 'dark' || s === 'down' || s === 'isolated') tone = 'err';
    else if (s === 'running' || s === 'acting' || s === 'circulating' || s === 'degraded' || s === 'minimal') tone = 'running';
    return el('span', 'tool-status ' + tone, s);
  }

  // ══════════════════════════════════════════════════════════════════════════
  //  Autonomy Drawer (`☸`: Approvals · Hadron · Goals · Mandalas/Workers · Schedules)
  // ══════════════════════════════════════════════════════════════════════════
  async function renderAutonomyDrawer(ctx) {
    const { api, setMsg, switchSession, rewriteLoopbackHost } = ctx;
    const body = document.getElementById('autonomy-body');
    if (!body) return;
    setMsg('Loading Fabrica, Mandalas, Schedules & Hadron…');

    try {
      const [fabR, schR, appR, hadRunsR] = await Promise.all([
        api('/api/fabrica'),
        api('/api/schedules'),
        api('/api/approvals/pending'),
        api('/api/hadron/runs'),
      ]);

      if (fabR.status === 401 || fabR.status === 403) {
        body.textContent = '';
        setMsg('Autonomy controls require Owner privileges on this node.', true);
        return;
      }

      const fab = fabR.ok ? parseJsonPreserving64Bit(await fabR.text()) : {};
      const sch = schR.ok ? parseJsonPreserving64Bit(await schR.text()) : {};
      const appr = appR.ok ? parseJsonPreserving64Bit(await appR.text()) : {};
      const hadRuns = hadRunsR.ok ? parseJsonPreserving64Bit(await hadRunsR.text()) : {};

      let hadPoll = null;
      const topRun = Array.isArray(hadRuns.runs) && hadRuns.runs.length ? hadRuns.runs[0] : null;
      if (topRun && topRun.run_id) {
        const pr = await api('/api/hadron/poll?run_id=' + encodeURIComponent(topRun.run_id));
        if (pr.ok) {
          const pj = parseJsonPreserving64Bit(await pr.text());
          if (pj && pj.ok) hadPoll = pj;
        }
      }

      body.textContent = '';
      setMsg('');

      // 1. Cross-Session Pending Approvals
      const approvals = Array.isArray(appr.approvals) ? appr.approvals : [];
      if (approvals.length) {
        const card = el('section', 'cfg-card');
        const head = el('div', 'cfg-head');
        head.appendChild(el('span', '', `Pending Approvals (${approvals.length})`));
        card.appendChild(head);

        for (const a of approvals) {
          const row = el('div', 'cockpit-item');
          const top = el('div', 'cockpit-row');
          const callObj = a.call || {};
          top.appendChild(el('strong', '', callObj.tool || a.tool || 'tool'));
          top.appendChild(el('span', 'cockpit-dim', `session #${a.session}`));
          row.appendChild(top);
          if (callObj.args) {
            row.appendChild(el('pre', 'cockpit-pre', JSON.stringify(callObj.args, null, 2)));
          }
          const acts = el('div', 'sess-actions');
          const decide = async (granted) => {
            const nonceStr = String(a.nonce_str || a.nonce || '0');
            const sessStr = String(a.session || '0');
            const callStr = String(callObj.id != null ? callObj.id : a.call_id || '0');
            const res = await api('/api/approvals/decide', {
              method: 'POST',
              body: JSON.stringify({
                session: sessStr,
                call_id: callStr,
                nonce: nonceStr,
                approved: granted,
              }),
            });
            if (res.ok) renderAutonomyDrawer(ctx);
            else setMsg('Approval failed (HTTP ' + res.status + ').', true);
          };
          const yes = el('button', 'sess-btn ok-btn', '✓ Approve');
          yes.onclick = () => decide(true);
          const no = el('button', 'sess-btn danger', '✕ Reject');
          no.onclick = () => decide(false);
          acts.appendChild(yes);
          acts.appendChild(no);
          row.appendChild(acts);
          card.appendChild(row);
        }
        body.appendChild(card);
      }

      // 2. Hadron 4-Ring Accelerator Card (`⚛`)
      const hCard = el('section', 'cfg-card');
      const hHead = el('div', 'cfg-head');
      hHead.appendChild(el('span', '', '⚛ Hadron 4-Ring Accelerator'));
      const vizLink = el('a', 'chip-link', '3D :7520 ↗');
      vizLink.href = rewriteLoopbackHost('http://127.0.0.1:7520');
      vizLink.target = '_blank';
      vizLink.rel = 'noopener noreferrer';
      hHead.appendChild(vizLink);
      hCard.appendChild(hHead);

      if (hadPoll || topRun) {
        const src = hadPoll || topRun;
        const phase = String(src.phase || src.status || 'waiting').toLowerCase();
        const ring = String(src.current_ring || 'linac').toLowerCase();
        const target = String(src.target_ring || 'lhc').toLowerCase();
        const item = el('div', 'cockpit-item');
        const r1 = el('div', 'cockpit-row');
        r1.appendChild(el('strong', '', `${ring.toUpperCase()} → ${target.toUpperCase()}`));
        r1.appendChild(statusPill(phase));
        item.appendChild(r1);
        item.appendChild(el('div', 'cockpit-sub', src.task || `Run ${src.run_id}`));
        const orbits = src.total_orbits || 0;
        const toks = src.total_tokens || 0;
        item.appendChild(el('div', 'cockpit-dim', `${orbits} orbit(s) · ${toks} tokens · id ${String(src.run_id).slice(0, 8)}`));
        if (phase === 'circulating' && src.run_id) {
          const acts = el('div', 'sess-actions');
          const dump = el('button', 'sess-btn danger', '☢ P6 Beam Dump');
          dump.onclick = async () => {
            if (!window.confirm('Execute System-5 P6 Beam Dump (abort circulating Hadron run)?')) return;
            await api('/api/hadron/intervene', {
              method: 'POST',
              body: JSON.stringify({ run_id: src.run_id, action: 'abort' }),
            });
            renderAutonomyDrawer(ctx);
          };
          acts.appendChild(dump);
          item.appendChild(acts);
        }
        hCard.appendChild(item);
      } else {
        hCard.appendChild(
          el(
            'div',
            'cockpit-dim',
            hadRuns.plugin_live
              ? 'No active accelerator runs — ask APEX to call hadron_start.'
              : 'Opt-in accelerator idle (provision with `apexos-update --hadron`).'
          )
        );
      }
      body.appendChild(hCard);

      // 3. Autonomous Goals
      const goals = Array.isArray(fab.goals) ? fab.goals : [];
      const gCard = el('section', 'cfg-card');
      const gHead = el('div', 'cfg-head');
      gHead.appendChild(el('span', '', `Autonomous Goals (${goals.length})`));
      gCard.appendChild(gHead);
      if (!goals.length) {
        gCard.appendChild(el('div', 'cockpit-dim', 'No autonomous goals persisted.'));
      } else {
        for (const g of goals) {
          const gid = g.id != null ? g.id : g.goal_id;
          const st = String(g.state || 'acting').toLowerCase();
          const row = el('div', 'cockpit-item');
          const top = el('div', 'cockpit-row');
          top.appendChild(el('strong', '', `Goal #${gid}`));
          top.appendChild(statusPill(st));
          row.appendChild(top);
          row.appendChild(el('div', 'cockpit-sub', g.objective || g.goal || g.title || '(goal)'));
          const acts = el('div', 'sess-actions');
          if (g.session != null) {
            const th = el('button', 'sess-btn', 'Thread');
            th.onclick = () => switchSession(String(g.session));
            acts.appendChild(th);
          }
          if (st === 'acting' || st === 'planning' || st === 'blocked') {
            const can = el('button', 'sess-btn danger', 'Cancel');
            can.onclick = async () => {
              await api('/api/fabrica/action', {
                method: 'POST',
                body: JSON.stringify({ action: 'goal_cancel', goal_id: Number(gid) }),
              });
              renderAutonomyDrawer(ctx);
            };
            acts.appendChild(can);
          } else if (st === 'failed' || st === 'blocked') {
            const resBtn = el('button', 'sess-btn', 'Resume');
            resBtn.onclick = async () => {
              await api('/api/fabrica/action', {
                method: 'POST',
                body: JSON.stringify({ action: 'goal_resume', goal_id: Number(gid) }),
              });
              renderAutonomyDrawer(ctx);
            };
            acts.appendChild(resBtn);
          }
          row.appendChild(acts);
          gCard.appendChild(row);
        }
      }
      body.appendChild(gCard);

      // 4. Fabrica Mandalas & Workers
      const mandalas = Array.isArray(fab.mandalas) ? fab.mandalas : [];
      const workers = Array.isArray(fab.workers) ? fab.workers : [];
      const workerById = new Map();
      for (const w of workers) {
        const wid = w.worker_id != null ? w.worker_id : w.id;
        if (wid != null) workerById.set(Number(wid), w);
      }
      const claimedWorkers = new Set();

      const mCard = el('section', 'cfg-card');
      const mHead = el('div', 'cfg-head');
      const slotsTxt = fab.slots_cap ? `Slots ${fab.slots_used || 0}/${fab.slots_cap}` : `${workers.length} worker(s)`;
      mHead.appendChild(el('span', '', `☸ Mandalas (${mandalas.length}) & Workers`));
      mHead.appendChild(el('span', 'cockpit-dim', slotsTxt));
      mCard.appendChild(mHead);

      const appendWorkerControls = (container, wid, wSession, canCancel) => {
        const acts = el('div', 'sess-actions');
        const evBox = el('pre', 'cockpit-pre hidden');
        if (wid != null && Number(wid) > 0) {
          const evBtn = el('button', 'sess-btn', '📋 Evidence');
          evBtn.onclick = async () => {
            if (!evBox.classList.contains('hidden')) {
              evBox.classList.add('hidden');
              return;
            }
            evBox.textContent = 'Loading evidence…';
            evBox.classList.remove('hidden');
            const r = await api('/api/fabrica/evidence/' + encodeURIComponent(String(wid)));
            const j = r.ok ? await r.json() : null;
            evBox.textContent = j && j.ok
              ? JSON.stringify(j.evidence, null, 2)
              : ((j && j.error) || 'No terminal evidence recorded yet.');
          };
          acts.appendChild(evBtn);
        }
        if (wSession && wSession !== '0') {
          const thBtn = el('button', 'sess-btn', 'Thread');
          thBtn.onclick = () => switchSession(String(wSession));
          acts.appendChild(thBtn);

          const nudgeBtn = el('button', 'sess-btn', '💬 Nudge');
          nudgeBtn.onclick = async () => {
            const msg = window.prompt('Operator steering message for worker session #' + wSession + ':');
            if (!msg || !msg.trim()) return;
            const r = await api('/api/fabrica/action', {
              method: 'POST',
              body: JSON.stringify({ action: 'nudge', session: String(wSession), message: msg.trim() }),
            });
            const j = await r.json();
            if (r.ok && j && j.ok) setMsg('Steering delivered to worker #' + wid + '.');
            else setMsg('Nudge failed: ' + ((j && j.error) || r.status), true);
          };
          acts.appendChild(nudgeBtn);
        }
        if (canCancel && wid != null && Number(wid) > 0) {
          const stopBtn = el('button', 'sess-btn danger', '✕ Stop');
          stopBtn.onclick = async () => {
            await api('/api/fabrica/action', {
              method: 'POST',
              body: JSON.stringify({ action: 'worker_cancel', worker: Number(wid) }),
            });
            renderAutonomyDrawer(ctx);
          };
          acts.appendChild(stopBtn);
        }
        container.appendChild(acts);
        container.appendChild(evBox);
      };

      for (const m of mandalas) {
        const mid = m.mandala != null ? m.mandala : m.id;
        const mSt = String(m.state || 'open').toLowerCase();
        const box = el('div', 'cockpit-item');
        const top = el('div', 'cockpit-row');
        top.appendChild(el('strong', '', `Mandala #${mid} · ${m.lattice || 'ring'}`));
        top.appendChild(statusPill(mSt));
        box.appendChild(top);
        box.appendChild(el('div', 'cockpit-sub', m.objective || '(no objective)'));
        box.appendChild(
          el(
            'div',
            'cockpit-dim',
            `open ${m.open_cells || 0}/${m.cells_budget || 64} · epoch ${m.epoch || 0} · orbits ${m.orbits || 0}`
          )
        );
        if (mSt === 'open') {
          const mActs = el('div', 'sess-actions');
          const closeBtn = el('button', 'sess-btn danger', 'Close Mandala');
          closeBtn.onclick = async () => {
            if (!window.confirm(`Close Mandala #${mid}?`)) return;
            await api('/api/fabrica/action', {
              method: 'POST',
              body: JSON.stringify({ action: 'mandala_close', mandala: Number(mid) }),
            });
            renderAutonomyDrawer(ctx);
          };
          mActs.appendChild(closeBtn);
          box.appendChild(mActs);
        }

        const cells = Array.isArray(m.cells) ? m.cells : [];
        for (const c of cells) {
          const wid = c.worker != null ? Number(c.worker) : null;
          if (wid != null) claimedWorkers.add(wid);
          const joined = wid != null ? workerById.get(wid) : null;
          const wSess = String(c.session || (joined && joined.session) || '');
          const cSt = String(c.worker_state || c.state || 'open').toLowerCase();
          const cRow = el('div', 'cockpit-cell');
          const cTop = el('div', 'cockpit-row');
          const stall = c.k_stall ? ' ⚠ K-STALL' : '';
          cTop.appendChild(el('span', 'cockpit-addr', `[${c.addr || '?'}] ${c.form || 'cell'}${wid ? ' · w' + wid : ''}${stall}`));
          cTop.appendChild(statusPill(cSt));
          cRow.appendChild(cTop);
          if (c.task || (joined && joined.task)) {
            cRow.appendChild(el('div', 'cockpit-dim', c.task || joined.task));
          }
          const nonTerm = !['done', 'failed', 'cancelled'].includes(cSt);
          appendWorkerControls(cRow, wid, wSess, nonTerm);
          box.appendChild(cRow);
        }
        mCard.appendChild(box);
      }

      for (const w of workers) {
        const wid = Number(w.worker_id != null ? w.worker_id : w.id);
        if (claimedWorkers.has(wid)) continue;
        const wSt = String(w.state || 'running').toLowerCase();
        const box = el('div', 'cockpit-item');
        const top = el('div', 'cockpit-row');
        const peerTag = w.node ? ` @ ${w.node}` : '';
        top.appendChild(el('strong', '', `Worker #${wid} (batch ${w.batch || 0})${peerTag}`));
        top.appendChild(statusPill(wSt));
        box.appendChild(top);
        box.appendChild(el('div', 'cockpit-sub', w.task || '(worker task)'));
        const nonTerm = !['done', 'failed', 'cancelled'].includes(wSt);
        appendWorkerControls(box, wid, String(w.session || ''), nonTerm);
        mCard.appendChild(box);
      }

      if (!mandalas.length && !workers.length) {
        mCard.appendChild(el('div', 'cockpit-dim', 'No active Mandalas or Fabrica workers.'));
      }
      body.appendChild(mCard);

      // 5. Schedules & Self-Wakeups
      const crons = Array.isArray(sch.schedules) ? sch.schedules : [];
      const wakes = Array.isArray(sch.wakeups) ? sch.wakeups : [];
      const sCard = el('section', 'cfg-card');
      const sHead = el('div', 'cfg-head');
      sHead.appendChild(el('span', '', `Schedules (${crons.length}) & Wakeups (${wakes.length})`));
      sCard.appendChild(sHead);

      const allSched = [
        ...crons.map((x) => ({ item: x, wakeup: false })),
        ...wakes.map((x) => ({ item: x, wakeup: true })),
      ];
      if (!allSched.length) {
        sCard.appendChild(el('div', 'cockpit-dim', 'No recurring schedules or pending wakeups.'));
      } else {
        for (const { item, wakeup } of allSched) {
          const sid = item.id || item.schedule_id || item.wakeup_id || '';
          const row = el('div', 'cockpit-item');
          const top = el('div', 'cockpit-row');
          top.appendChild(el('strong', '', wakeup ? `⏰ Wakeup ${sid}` : `🗓 Cron ${sid}`));
          top.appendChild(el('span', 'cockpit-dim', wakeup ? (item.when || `at ${item.at || ''}`) : (item.cron || '')));
          row.appendChild(top);
          row.appendChild(el('div', 'cockpit-sub', item.prompt || item.note || ''));
          if (sid) {
            const acts = el('div', 'sess-actions');
            const cBtn = el('button', 'sess-btn danger', 'Cancel');
            cBtn.onclick = async () => {
              await api('/api/schedules/cancel', {
                method: 'POST',
                body: JSON.stringify({ id: sid, wakeup }),
              });
              renderAutonomyDrawer(ctx);
            };
            acts.appendChild(cBtn);
            row.appendChild(acts);
          }
          sCard.appendChild(row);
        }
      }
      body.appendChild(sCard);
    } catch (_) {
      setMsg('Failed to load Autonomy telemetry — node unreachable.', true);
    }
  }

  // ══════════════════════════════════════════════════════════════════════════
  //  Mesh / ApexNET / USB Courier / Cerebro Sheet (`🛰`)
  // ══════════════════════════════════════════════════════════════════════════
  async function renderMeshDrawer(ctx) {
    const { api, setMsg, switchSession } = ctx;
    const body = document.getElementById('mesh-body');
    if (!body) return;
    setMsg('Probing 4-Tier ApexNET, USB Courier, Peers & Cerebro…');

    try {
      const [connR, courR, peersR, nodesR, inboxR, telR] = await Promise.all([
        api('/api/connectivity'),
        api('/api/courier/status'),
        api('/api/mesh/peers'),
        api('/api/mesh/nodes'),
        api('/api/mesh/inbox'),
        api('/api/telemetry'),
      ]);

      const conn = connR.ok ? await connR.json() : {};
      const cour = courR.ok ? await courR.json() : {};
      const peersDoc = peersR.ok ? await peersR.json() : {};
      const nodesDoc = nodesR.ok ? await nodesR.json() : {};
      const inboxDoc = inboxR.ok ? parseJsonPreserving64Bit(await inboxR.text()) : {};
      const tel = telR.ok ? await telR.json() : {};

      body.textContent = '';
      setMsg('');

      // 1. 4-Tier ApexNET Connectivity & Tier-2a ESP32-S3 BLE Brainstem
      const cCard = el('section', 'cfg-card');
      const cHead = el('div', 'cfg-head');
      cHead.appendChild(el('span', '', '🛰 ApexNET 4-Tier Connectivity'));
      cHead.appendChild(statusPill(conn.state || 'full'));
      cCard.appendChild(cHead);

      const transports = Array.isArray(conn.transports) ? conn.transports : [];
      if (transports.length) {
        const chips = el('div', 'chip-row');
        for (const t of transports) {
          const up = t.health === 'up';
          chips.appendChild(el('span', 'chip' + (up ? ' on' : ''), `${t.id}: ${t.health}`));
        }
        cCard.appendChild(chips);
      }

      const ml = conn.mesh_link || {};
      const bs = ml.brainstem;
      if (bs) {
        cCard.appendChild(
          el(
            'div',
            'cockpit-sub',
            `Tier-2a BLE Brainstem: radio #${bs.node_id} · ${bs.neighbors || 0} neighbor(s) · rx ${ml.rx_frames || 0} / tx ${ml.tx_frames || 0} · outbox ${bs.outbox_queued || 0}`
          )
        );
      } else {
        cCard.appendChild(
          el('div', 'cockpit-dim', 'Tier-2a BLE Brainstem: link idle (attach ESP32-S3 on /mesh-bridge for off-LAN gossip).')
        );
      }
      body.appendChild(cCard);

      // 2. Tier-4 USB Courier & Mounted Exo-Workspace Sticks (`1-tap Eject`)
      const uCard = el('section', 'cfg-card');
      const uHead = el('div', 'cfg-head');
      uHead.appendChild(el('span', '', '💾 Tier-4 USB Courier & Exo-Sticks'));
      uHead.appendChild(statusPill(cour.psk_present ? 'online' : 'degraded'));
      uCard.appendChild(uHead);
      uCard.appendChild(
        el(
          'div',
          'cockpit-dim',
          `Outbox queued: ${cour.outbox_pending || 0} · Delivered: ${cour.delivered_count || 0} · PSK: ${cour.psk_present ? 'sealed ✓' : 'unseeded'}`
        )
      );

      const sticks = Array.isArray(cour.mounted_sticks) ? cour.mounted_sticks : [];
      if (sticks.length) {
        for (const mp of sticks) {
          const parts = String(mp).split('/');
          const label = parts[parts.length - 1] || String(mp);
          const row = el('div', 'cockpit-item cockpit-row');
          row.appendChild(el('strong', '', `🔌 ${label}`));
          const ej = el('button', 'sess-btn danger', '⏏ Safe Eject');
          ej.onclick = async () => {
            setMsg(`Ejecting ${label}…`);
            const r = await api('/api/media/eject', {
              method: 'POST',
              body: JSON.stringify({ label }),
            });
            const j = await r.json();
            if (r.ok && j && j.ok) {
              setMsg(`Safely ejected ${label}.`);
              renderMeshDrawer(ctx);
            } else {
              setMsg('Eject failed: ' + ((j && j.error) || r.status), true);
            }
          };
          row.appendChild(ej);
          uCard.appendChild(row);
        }
      } else {
        uCard.appendChild(el('div', 'cockpit-dim', 'No APEX-* USB exo-workspace sticks currently mounted.'));
      }
      body.appendChild(uCard);

      // 3. A2A Mesh Inbox
      const threads = Array.isArray(inboxDoc.threads)
        ? inboxDoc.threads
        : (Array.isArray(inboxDoc) ? inboxDoc : []);
      if (threads.length) {
        const iCard = el('section', 'cfg-card');
        const iHead = el('div', 'cfg-head');
        iHead.appendChild(el('span', '', `📨 A2A Colony Inbox (${threads.length})`));
        iCard.appendChild(iHead);
        for (const th of threads) {
          const sid = String(th.session_id != null ? th.session_id : th.session || '');
          const row = el('div', 'cockpit-item');
          row.style.cursor = 'pointer';
          const top = el('div', 'cockpit-row');
          top.appendChild(el('strong', '', th.node_id || 'peer'));
          if (th.unread > 0) top.appendChild(el('span', 'tool-status ok', `${th.unread} new`));
          row.appendChild(top);
          row.appendChild(el('div', 'cockpit-sub', th.preview || '(message)'));
          row.onclick = async () => {
            if (sid) {
              api('/api/mesh/inbox/read', {
                method: 'POST',
                body: JSON.stringify({ session_id: Number(sid) || 0 }),
              }).catch(() => {});
              switchSession(sid);
            }
          };
          iCard.appendChild(row);
        }
        body.appendChild(iCard);
      }

      // 4. Colony Peers & Saved-Peer `"dark"` Downtime Beacons (`UB-18`) + Pairing
      const pCard = el('section', 'cfg-card');
      const pHead = el('div', 'cfg-head');
      const peers = Array.isArray(peersDoc.peers)
        ? peersDoc.peers
        : (Array.isArray(peersDoc) ? peersDoc : []);
      const discovered = Array.isArray(nodesDoc.nodes)
        ? nodesDoc.nodes
        : (Array.isArray(nodesDoc) ? nodesDoc : []);
      pHead.appendChild(el('span', '', `🕸 Colony Peers (${peers.length})`));
      const pairBtn = el('button', 'sess-btn', '🔑 Pair Code');
      pairBtn.onclick = async () => {
        const r = await api('/api/mesh/pair/start', { method: 'POST', body: '{}' });
        const j = await r.json();
        if (r.ok && j && j.code) {
          setMsg(`Pairing PIN: ${j.code} (valid ${j.expires_in_secs || 120}s — redeem on sibling node)`);
        } else {
          setMsg('Pair start requires Owner privileges.', true);
        }
      };
      pHead.appendChild(pairBtn);
      pCard.appendChild(pHead);

      if (!peers.length && !discovered.length) {
        pCard.appendChild(el('div', 'cockpit-dim', 'No paired or mDNS-discovered colony nodes yet.'));
      }
      for (const p of peers) {
        // UB-18: ALWAYS check `status === "dark"` BEFORE `has_token` so offline
        // saved peers never masquerade as green online nodes!
        const st = p.status === 'dark'
          ? 'dark'
          : (p.status || (p.has_token ? 'online' : 'unpaired'));
        const row = el('div', 'cockpit-item');
        const top = el('div', 'cockpit-row');
        top.appendChild(el('strong', '', p.node_id || p.id || p.ws_url || 'peer'));
        top.appendChild(statusPill(st));
        row.appendChild(top);
        const fed = p.federation;
        const fedTxt = fed
          ? ` · mem rx ${fed.memories_received || 0} · recall ${fed.recalls_served || 0}`
          : '';
        row.appendChild(el('div', 'cockpit-dim', `${p.ws_url || ''}${fedTxt}`));
        pCard.appendChild(row);
      }

      // Quick Redeem Row (Owner-gated)
      const redeemRow = el('div', 'cfg-row');
      const hostIn = el('input', 'cfg-input');
      hostIn.placeholder = 'ws://192.168.0.x:8787/ws';
      const codeIn = el('input', 'cfg-input');
      codeIn.placeholder = '6-digit code';
      codeIn.style.maxWidth = '130px';
      const redBtn = el('button', 'cfg-btn', 'Redeem');
      redBtn.onclick = async () => {
        const peerWs = (hostIn.value || '').trim();
        const code = (codeIn.value || '').trim();
        if (!peerWs || !code) {
          setMsg('Enter peer ws:// URL and 6-digit pairing code.', true);
          return;
        }
        setMsg('Redeeming pairing code…');
        const r = await api('/api/mesh/pair/redeem', {
          method: 'POST',
          body: JSON.stringify({ peer_ws: peerWs, code }),
        });
        const j = await r.json();
        if (r.ok && j && j.ok) {
          hostIn.value = '';
          codeIn.value = '';
          setMsg(`Paired with ${j.peer_id || peerWs}!`);
          renderMeshDrawer(ctx);
        } else {
          setMsg('Pairing failed: ' + ((j && j.error) || r.status), true);
        }
      };
      redeemRow.appendChild(hostIn);
      redeemRow.appendChild(codeIn);
      redeemRow.appendChild(redBtn);
      pCard.appendChild(redeemRow);
      body.appendChild(pCard);

      // 5. CerebroCortex-RS Exo-Brain Vitals (JEPA · Layer-5 · Flag-Complex Topology)
      const cer = tel && tel.cerebro;
      const bCard = el('section', 'cfg-card');
      const bHead = el('div', 'cfg-head');
      bHead.appendChild(el('span', '', '🧠 CerebroCortex-RS Exo-Brain'));
      bHead.appendChild(statusPill(cer && cer.online ? 'online' : 'dark'));
      bCard.appendChild(bHead);
      if (cer && cer.online) {
        bCard.appendChild(
          el(
            'div',
            'cockpit-sub',
            `${cer.memories || 0} memories · ${cer.links || 0} links · ${cer.episodes || 0} episodes (${cer.embed_backend || 'pure-rust'})`
          )
        );
        if (cer.jepa_steps != null || cer.jepa_gamma != null) {
          bCard.appendChild(
            el(
              'div',
              'cockpit-dim',
              `Micro-JEPA: ${cer.jepa_steps || 0} steps · γ=${Number(cer.jepa_gamma || 0).toFixed(2)} · Layer-5 BTSP: ${cer.l5_btsp_total || 0} (spines ${cer.l5_mature_spines || 0} mature / ${cer.l5_nascent_spines || 0} nascent)`
            )
          );
        }
        if (cer.topo_simplices_4 != null || cer.topo_unconed_cavities != null) {
          bCard.appendChild(
            el(
              'div',
              'cockpit-dim',
              `Topology: ${cer.topo_simplices_4 || 0} 4-simplices · ${cer.topo_unconed_cavities || 0} unconed cavities`
            )
          );
        }
      } else {
        bCard.appendChild(el('div', 'cockpit-dim', 'Cerebro REST API (:8765) offline or Nano FTS5-only mode.'));
      }
      body.appendChild(bCard);
    } catch (_) {
      setMsg('Failed to load Mesh & Exo-Brain telemetry.', true);
    }
  }

  const ApexCockpit = {
    quote64BitIntsInJson,
    parseJsonPreserving64Bit,
    isWorkerSessionId,
    copyTextSafe,
    prepareImageAttachment,
    renderAutonomyDrawer,
    renderMeshDrawer,
  };

  if (typeof window !== 'undefined') {
    window.ApexCockpit = ApexCockpit;
  }
  if (typeof module !== 'undefined' && module.exports) {
    module.exports = ApexCockpit;
  }
})();
