# Web UI — Browser & Mobile Headless PWA Cockpit v2 (`web/`)

The human-access surface for **headless** colony nodes (Pi Zero 2W `Nano`, HTPC/ROCm/DGX servers) and a second mobile screen for kiosk/desktop nodes. Served directly by `agentd` at `http://<node>:8787/`.

> **Zero build step, zero npm, zero external dependencies** — plain HTML, CSS, and vanilla JS wearing the unified **Cyber-Aurum** obsidian & gold theme (`#090b10` / `#f59e0b` / `#22d3ee`), matching the native `ui-slint` shell.

---

## 1. Layout & Deploy (`web/`)

| File | Role |
| :--- | :--- |
| `index.html` | App shell — 3e PIN login + chat + `☸` Autonomy + `🛰` Mesh + `🕘` Sessions + `📁` Files + `⚙` Settings |
| `style.css` | Flagship Cyber-Aurum responsive mobile-first stylesheet (360px phone $\rightarrow$ desktop) |
| `lib/cockpit.js` | Single-pass 64-bit JSON integer stringifier (`UB-21`), LAN-HTTP clipboard & `<canvas>` vision downscaler, `☸` Autonomy & `🛰` Mesh drawers |
| `app.js` | 3e session-token auth, WS reconnect loop, chat/thinking/tools/approvals, persistent-`<audio>` TTS, Files browser & Node Settings |
| `sw.js` | Offline-capable network-first service worker (`apexos-web-v3`, bypasses `/api/*` & all WS paths) |
| `manifest.json` / `icon.svg` | Installable standalone PWA manifest & Apex mark |

`install.sh` copies `web/*.{html,css,js,json,svg}` and `web/lib/*.{js,css}` into `AGENTD_UI` (`/var/lib/agentd/ui`) on **every** `apexos-update`, while `gateway::static_handler` enforces strict filename allowlisting + `Content-Security-Policy: default-src 'self'; img-src 'self' data: blob:; media-src 'self' data: blob:; connect-src 'self' ws: wss:; style-src 'self' 'unsafe-inline'`.

---

## 2. 64-Bit `SessionId` & 53-Bit Approval Nonce Fidelity (`UB-21`, `C-09`)

Fabrica worker sessions allocate IDs starting at `WORKER_SESSION_BASE = 1 << 62` (`4611686018427387904`, 19 decimal digits), which exceeds JavaScript's IEEE-754 `Number.MAX_SAFE_INTEGER` (`9007199254740991`).
- `ApexCockpit.parseJsonPreserving64Bit(raw)` runs a single-pass lexer over inbound `/ws`, `/api/sessions`, `/api/fabrica`, `/api/approvals/pending`, and `/api/mesh/inbox` JSON payloads, wrapping bare integer tokens attached to `session_id`/`session`/`parent`/`nonce` (or $\ge 16$ digits) in string quotes *outside* JSON string literals before `JSON.parse`.
- Outbound `hello { resume_session }`, `user_approval { action, granted, nonce }`, and `/api/approvals/decide` splice the exact decimal digit strings onto the wire without passing through `Number()`.

---

## 3. Conversational Core, LAN-HTTP Vision (`🖼`) & iOS-Safe Voice (`🔊` / `🎤`)

- **Gemini `thought` Streaming (`UB-01`):** `agent_thinking` deltas stream into collapsible `<details class="thinking">` drawers and flip `busy = true` immediately so the `■` Stop button stays reachable during deep reasoning turns.
- **Copy-Code Headers:** Fenced markdown ` ```lang ` blocks render with a language header and 1-tap **`Copy`** button (`navigator.clipboard` with hidden `<textarea>` fallback so plain LAN `http://<IP>:8787` copies cleanly without HTTPS).
- **Mobile `🖼` Camera / Photo Attachments (Zero HTTPS Required):** `<input type="file" accept="image/*" multiple>` opens the phone camera or photo library over plain LAN HTTP, downscales large photos client-side via `<canvas>` ($\le 1568\text{ px}$ max edge), previews pending chips in `#attach-bar`, and sends `user_prompt { text, images: [{ b64 }] }` (up to 8 images).
- **iOS Safari Persistent-`<audio>` TTS + Per-Bubble `🔊`:** A single `playsInline` `HTMLAudioElement` is gesture-unlocked on user tap, enabling reliable `turn_complete` auto-speech (`POST /api/tts`) as well as per-message **`🔊 Speak`** replay buttons on every assistant bubble. `🎤` `MediaRecorder` STT (`POST /api/transcribe`) auto-enables whenever `window.isSecureContext` is true.

---

## 4. Cockpit Sheets & Drawers

- **`📁` Files (`openat2` Confined):** Browse, upload (`256 MB` raw body), single-use 30s download tickets (`POST /api/workspace/download-ticket`, `H-24`), **`＋📁` `mkdir`**, **`✎` `rename`**, **`🗑` `delete`**, and tap-to-open **inline previews** for text/code (`/api/workspace/read` + Copy), raster images, audio, and video.
- **`🕘` Sessions:** Lists root `#0`, conversational threads, and `⚙ w…` Fabrica worker threads with 1-tap **Resume**, **🧠 Distill** (`/consolidate`), **📦 Archive**, and **🗑 Delete**.
- **`☸` Autonomy Drawer (Owner-Gated):**
  - Cross-session **Pending Approvals** (`POST /api/approvals/decide`).
  - **⚛ Hadron 4-Ring Accelerator** live status (`ring`, `phase`, `orbits`, `tokens`, **`:7520` 3D Observatory** link, and System-5 **`☢ P6 Beam Dump`** abort).
  - **Autonomous Goals** (Thread / Cancel / Resume), **Fabrica Mandalas & Workers** (K-stall badges, inline `agents/<id>.json` **📋 Evidence** viewer, **💬 Nudge** operator steering, **Thread**, **✕ Stop**, **Close Mandala**), and **Schedules & Wakeups** (Cancel).
- **`🛰` ApexNET, USB Courier & Exo-Brain Sheet:**
  - **4-Tier ApexNET Connectivity** (`full` / `degraded` / `minimal` / `isolated`) + **Tier-2a ESP32-S3 BLE Brainstem** telemetry (`radio #id`, air neighbors, `rx/tx` frames, outbox).
  - **Tier-4 USB Courier & Exo-Workspace Sticks** (`outbox_pending`, `delivered_count`, PSK status, and 1-tap **`⏏ Safe Eject`** via `POST /api/media/eject`).
  - **A2A Colony Inbox** (unread counts + 1-tap thread jump), **Colony Peers** (honoring `status === "dark"` downtime beacons before `has_token`, `UB-18`) + **6-Digit Pairing** (`pair/start` & `pair/redeem`), and **CerebroCortex-RS Exo-Brain** vitals (memory/link counts, **Micro-JEPA** `γ`, **Layer-5** `BTSP`/spines, and **Flag-Complex Topology** 4-simplices & cavities).
- **Topbar Vast.ai GPU Pill (`#vast-pill`, `UB-19`):** Displays live `$/hr` cloud GPU spend whenever Vast.ai is active and flashes red on `vast_tunnel_lost`.
