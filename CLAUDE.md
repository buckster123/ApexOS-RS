# ApexOS-RS — Agent & Developer Guide

> Pure-Rust native UI distro of ApexOS. Slint frontend + KMS/DRM direct rendering.
> Replaces Chromium kiosk with a single self-contained binary (~30 MB). agentd is unchanged.
> Runs on any spare device — Pi Zero 2W to GPU workstation.

**This file is the lean Claude compatibility pointer** (for the active Gemini-era operating charter, port registry, and binding decisions `D1`–`D18`, read **[`GEMINI.md`](GEMINI.md)** and **[`docs/CHARTER.md`](docs/CHARTER.md)** first):

- **`GEMINI.md` — primary agent operating charter, sibling map, colony port registry, and verification gauntlet.**
- **`docs/CHARTER.md` — binding architectural & security decisions (`D1`–`D18`).**
- **`docs/gotchas.md` — the invariant ledger. MANDATORY: before modifying any subsystem, grep it for that subsystem and read the matching entries.** Most entries were written after something broke on a live node; new gotchas go THERE, not here.
- `docs/env-vars.md` — every environment variable (agentd, ui-slint, voice, sensors, cache, install).
- `docs/agentd-protocol.md` — the WS wire contract (events, frames, session routing, examples).
- Deferred/post-v1 ledger → end of `docs/build-roadmap.md`.

Reference runtime: `../ApexOS` (Rust — **do NOT modify**). Core mandatory sibling: `../CerebroCortex-RS` (`cerebro-mcp` 67-tool cognitive substrate + `:8765` `cerebro-api`/Lucida + `cerebro` CLI). Optional siblings: `../Occipital-RS` (web cortex, default-on), `../Imaginarium-RS` (image/video/audio/visual studio Mk2), `../Sonus-RS` (Suno music-gen MCP plugin), `../Aditus-RS` (MCP/OpenAPI airlock), `../ApexAstro-RS` (cosmic & space-weather discovery MCP + `:7420` `astro-hud`), `../Hadron-RS` (opt-in `--hadron` 4-ring accelerator + `:7520` `hadron-viz`; recommended for fat `Pro`/`Titan` nodes so concurrent `cargo` collider runs don't saturate low-RAM SBCs), ApexOS-RV (`github.com/buckster123/ApexOS-RV`, `no_std` RISC-V — pins `apexos-protocol` as its wire contract).

---

## Platform vision

Target = any spare device, not just Pi 5 (16GB boards cost $300+ now). Nano-first **design rule:** build UI features for Nano constraints — no assumption of fast inference, graceful when embedding is disabled, no LLM timeouts under 30s. Faster tiers get the same UI, just faster.

| Tier | Example hardware | `SLINT_BACKEND` | cerebro RSS | LLM |
|------|-----------------|-----------------|-------------|-----|
| Nano | Pi Zero 2W, any 512MB board | `linuxkms-femtovg` | 23 MB (FTS5 only) | API only |
| Micro | Pi 4 1-2GB, older ARM64 | `linuxkms` | 275 MB (bge-small) | API or small local |
| Standard | Pi 5, x86 mini-PC | `linuxkms` | 275 MB | Ollama 7-13B |
| Pro | x86 + GPU (CUDA/ROCm/Metal) | `winit` | 275 MB | Ollama 30-70B local |

**Deployment mode** (orthogonal): Kiosk (Pi + HDMI, `linuxkms`) · Headless (no UI — browser/PWA is the surface) · Desktop (`winit` window in the user's session). Mesh inference: a GPU node hot-swaps as the cluster's backend via `POST /api/backend`, no restart.

---

## What this is

A **pure-Rust distro** — one Cargo workspace, one `cargo build --release --workspace`, one `install.sh`:

```
agentd/crates/       # agent daemon (core · gateway · plugins · agent · store · agentd)
../CerebroCortex-RS/ # mandatory sibling cognitive memory (cerebro · cerebro-mcp · cerebro-api · cerebro-cli)
tools/crates/        # system tool plugins (apexos-tools · apex-sensor-bridge · apexos-mesh-bridge)
                     #   + workspace-EXCLUDED sidecars: apex-tts (Kokoro), apex-stt (Whisper)
apexos-protocol/     # shared wire types (no_std-capable; external consumer: ApexOS-RV)
apexos-mesh-proto/   # ApexNET radio/UART wire contract (no_std+alloc; framing, crypto, chunker)
firmware/brainstem/  # ESP32 brainstem firmware — workspace-EXCLUDED (Xtensa, `esp` toolchain)
ui-slint/            # Slint native UI (optional D8 boundary — excluded from default-members)
web/                 # -RS-owned browser/PWA frontend (headless nodes' human surface)
config/              # default plugins.toml, policy.toml, soul.md, parts inventory
deploy/              # systemd units, avahi, udev/USB helpers, fonts
install.sh           # one-shot installer (idempotent; `apexos-update` re-runs it)
```

agentd serves `ws://localhost:8787/ws` + REST; ui-slint renders via KMS/DRM (kiosk) or winit (desktop); browser/PWA speak the same WS contract.

---

## Locked decisions

- **Language**: Rust — every binary in the workspace
- **Repo model**: copy-and-diverge distro (no git submodules); canonical ApexOS stays Chromium
- **UI framework**: Slint (`.slint` declarative, compiles to native GL)
- **Rendering**: `SLINT_BACKEND=linuxkms` on Pi (KMS/DRM, no Wayland, no cage)
- **Thread model**: tokio on background threads, Slint event loop owns main thread — **never** `#[tokio::main]`
- **Cross-thread UI**: `slint::invoke_from_event_loop()` only — never touch UI handles from tokio tasks directly
- **Memory (cerebro Nano)**: `CEREBRO_EMBED_MODEL=""` → ~23 MB RSS, FTS5-only search
- **Memory (cerebro Micro+)**: `BAAI/bge-small-en-v1.5` → ~275 MB RSS, cosine ANN
- **Pi Zero 2W support**: `SLINT_BACKEND=linuxkms-femtovg` (software renderer, ~7 MB)
- **UI shape**: a persona-skinned desktop shell — 6 skins, Rust-owned window manager, per-persona agent voice (the `style` layer of the 4-layer system prompt). `docs/ui-glowup.md` is the UI source of truth (G0–G7)

---

## Pi 5 target

| Detail | Value |
|--------|-------|
| SSH | `ssh apex1@<pi-lan-ip>` (LAN SSH key auth — never commit passwords or tokens in docs) |
| OS | Debian trixie headless |
| Binary | `/usr/local/bin/apexos-rs-ui` |
| Service | `/etc/systemd/system/apexos-rs-ui.service` |
| agentd WS | `ws://localhost:8787/ws` |

**Always build on Pi — never cross-compile.** Pi is Cortex-A76 (arm64).

---

## Deploy workflow

```bash
# 1. Dev machine
cargo test --workspace --exclude ui-slint   # ui-slint needs fontconfig; skip on headless dev
git add -p && git commit -m "short imperative description"
git push

# 2. On Pi — build the whole workspace
cd ~/ApexOS-RS && git pull && cargo build --release --workspace

# 3. Hot-swap a binary (stop service → cp → start; `text file busy` = you skipped the stop)
sudo systemctl stop agentd && sudo cp target/release/cerebro-mcp /usr/local/bin/ && sudo systemctl start agentd
sudo systemctl stop apexos-rs-ui && sudo cp target/release/ui-slint /usr/local/bin/apexos-rs-ui && sudo systemctl start apexos-rs-ui
```

Dev UI run (no service): `AGENTD_WS=ws://localhost:8787/ws SLINT_BACKEND=linuxkms ./target/release/ui-slint`

## Dev on desktop (x86)

One-time: `sudo apt-get install -y libfontconfig1-dev libxkbcommon-dev libinput-dev libgbm-dev libegl-dev libudev-dev` (link-time deps of `backend-linuxkms-noseat`; `cargo check` passes without them, `cargo build` fails at link).

No Pi needed — connect to the Pi's agentd over LAN (install.sh seeds `AGENTD_BIND=0.0.0.0:8787`, token-gated):

```bash
AGENTD_TOKEN=$(ssh apex1@<pi-lan-ip> 'sudo grep -oP "(?<=AGENTD_TOKEN=).*" /etc/agentd/env') \
AGENTD_WS=ws://<pi-lan-ip>:8787/ws cargo run -p ui-slint
```

`SLINT_BACKEND` auto-detects `winit` when `DISPLAY`/`WAYLAND_DISPLAY` is set. `SLINT_FULLSCREEN=1` simulates kiosk.

## Build status

Original bring-up steps 0–9 (scaffold → chat → tools → dashboard → sensors → sessions → voice → settings → power → KMS deploy) are **all ✓** — per-step detail in `docs/build-roadmap.md`. The desktop-shell/persona glowup that followed (G0–G7) lives in `docs/ui-glowup.md` — the current UI source of truth. Adaptive UI phases A1–C shipped — `docs/adaptive-ui.md` is that contract.

---

## Critical Slint patterns

Full notes in `docs/slint-notes.md`. The three you must know cold:

```rust
// 1. Thread model — never #[tokio::main]; Slint owns main
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let ui = AppWindow::new()?;
    rt.spawn(async move { /* all WS + HTTP work here */ });
    ui.run()?;
    Ok(())
}

// 2. Cross-thread UI updates — only via invoke_from_event_loop (fire-and-forget)
let ui_weak = ui.as_weak();
rt.spawn(async move {
    slint::invoke_from_event_loop(move || {
        if let Some(ui) = ui_weak.upgrade() { ui.set_agent_text("hello".into()); }
    }).ok();
});

// 3. Dynamic lists — VecModel behind ModelRc
let messages: Rc<VecModel<MessageItem>> = Rc::new(VecModel::default());
ui.set_messages(ModelRc::from(messages.clone()));
```

---

## agentd WebSocket protocol — summary

Full contract with examples: **`docs/agentd-protocol.md`**. The load-bearing minimum:

- On connect the **gateway pushes** `session_init` (client sends nothing first). `hello{resume_session}` restores, `hello{new:true}` mints; `hello` may carry `agent_id` (gated) + `persona`.
- Outbound frames are the raw `Event` enum (shared `apexos-protocol` types) — tool fields nest under `call`, IDs serialize as **bare numbers**. Key events: `agent_text{delta}`, `turn_complete`, `tool_requested{call}`, `tool_result{call, output}`, `approval_pending{call}`, `sensor_reading`.
- Inbound is `ClientEvent` only (`user_prompt`, `user_approval`, `user_cancel`, `hello`, `set_persona`) — never the full `Event` enum. Gateway stamps the socket session onto prompt/approval/cancel before they become internal events. Undecodable frames are silently dropped.
- The gateway write task filters outbound per-socket: session-scoped stream reaches only the bound socket, global/status events (sensors, mesh, council…) reach every client. Clients never filter.

---

## Environment variables

Full table: **`docs/env-vars.md`**. Dev-critical: `AGENTD_WS` (default `ws://localhost:8787/ws`) · `SLINT_BACKEND` (auto) · `SLINT_FULLSCREEN=1` · `RUST_LOG` (`info`). Most agentd behavior knobs (backend/model, cache, dream, wakeups, sensors, voice) are **seed-only env — a Settings/API choice persists to a config file and wins on restart**.

---

## Gotchas — read `docs/gotchas.md` before touching a subsystem

The full ledger is **`docs/gotchas.md`** — grep it for your subsystem; entries end with explicit "don't do X" invariants. Topic map (grep keys):

- **Build/deploy**: fontconfig + KMS build deps · `text file busy` · low-RAM OOM build guard · verify deploys by *running commit* (`health.json`) · `apexos-update` idempotency (`install.conf`) · policy additive sync (quote-insensitive, validate-before-persist) · self-update watchdog never trusts a `staged` path from JSON · `apply_daemon_update` has no `test_cmd` (review then locked isolated build) · kiosk `ui.env` (token-only; `User=apexos-ui`)
- **Slint/UI**: `#[tokio::main]` ban · `!Send` `UiThread`/`UiCell` (`D9`) · Rust 2021 `if let` borrow clone · never read layout geometry (`width`/`height`) in `Timer.running` or `changed` · `invoke_from_event_loop` · `SharedString` · bare `Rectangle` ≠ layout · no key-repeat / no wheel-scroll on linuxkms (→ `ScrollView` pattern) · `ExecStopPost` `vtcon*` rebind & `SyslogIdentifier` under `PAMName=login` · mono emoji · `touch build.rs`
- **agentd core**: per-session turn gate · history trim + honest markers · `session_search` over JSONL (not Cerebro) · session JSONL append order + `repair_history` · delete/archive tombstone blocks late persist · worker fanout persists txn before ack · serde `#[derive(Default)]` shadowing trap · prompt-cache byte-stable prefix (never put volatile text in soul/embodiment/priming) · pending approvals are session+nonce bound and purged on cancel/complete/timeout · LAN login closed until owner PIN; guest session ≠ `/api/run` · policy mode persists to `policy.toml` before `{ok:true}`
- **Identity/memory**: `agent_id` is system-**stamped**, never model-supplied · caller aliases (`set_agent_id`/`from_agent_id`) stamped/clamped too · per-agent workspace stamping · CCBS boot priming · evolution undo snapshots private + H4 snapshot gate (owner+target, consume after commit) · PAC lint gate · `soul_rehearse` · wakeup bounds · torn `identities.toml` is quarantined, never treated as empty
- **ApexNET radio**: brainstem commissioning (asymmetric acceptance, TOFU on the wire) · counters RESERVED not recorded (a repeat is a key compromise) · flash-read of the high-water fails closed (never treat as 0) · sealed provision increments a persisted ctr · the `apexnet` partition split · gossip advertises NON-connectable (a connection silences a node permanently) · scan with duplicate filtering OFF · seal-at-drain for the outbox · replay windows never forget (persisted `ReplayTable`, never evict) · router class policy (Critical fans out ⇒ the seen-cache is mandatory) · `/mesh-bridge` dials IN and needs its own token · `POST /api/mesh/gossip` is admin-only (unicast, bounded, not a mesh-token route) · P5d: a2a is class-routed (WifiLan → BLE → courier); `send_to_agent` floor is `minimal`; bridge unit idles without `MESH_BRIDGE_DEV` (never guess a port)
- **Mesh/colony**: LAN bind + per-peer tokens · pairing never exchanges `AGENTD_TOKEN` · `x-mesh-hops` increments per hop · a2a lands in per-peer sessions · federation relays (provenance-stamped copies, import lands private, `shared_only()` wire boundary, dream-digest echo-guard) · beacon · capabilities · cross-node spawn guards · vast.ai bridge invariants · imaginarium sibling node (key isolation, INSTALLED≠ACTIVE, proxy-mode-only plugin) · sonus sibling (no-daemon key isolation, self-loaded env file, python-stanza cutover) · Tier-4 courier lane (sticks untrusted, AAD-bound seals, tamper fails closed+loud, PSK never on radio)
- **Sensors/voice/vision**: SensorHead is external Python · persistence filter + sensitivity profiles · `SensorAlert` pairing · TTS/STT are workspace-excluded sidecars (ort decoupling) · client-side audio on desktop · camera/audio groups
- **FS/safety**: confinement lives in the tool (`apexos-confine`) · FS IO via `openat2` `RESOLVE_BENEATH|NO_SYMLINKS` · tools units must not `RestrictNamespaces`/`ProcSubset=pid` (systemd 257 ENOSYS on `openat2`) · tools worker Landlock (same-uid `/var/lib/agentd` closed) · fs/shell empty netns, no `/dev` · net tools in `apexos-net` · camera/gpio in `apexos-dev` · git roots · git spawn env_clear + no hooks/aliases · USB exo-workspace under the workspace · `media/` root-owned, helpers lstat+mountinfo · eject via root systemd unit, never sudo (`NoNewPrivileges`) · MCP children `env_clear` (no `AGENTD_TOKEN` / provider keys in apexos-tools)
- **Adaptive UI**: tool-family idiom (no protocol changes) · latch etiquette (human always wins) · mutation cap · drag guard · reflex trigger mirror · geometry seed deferral
- **Protocol**: `apexos-protocol` + `apexos-mesh-proto` no_std — run BOTH test gates on each; `Map<K,V>` alias, never bare `HashMap`; mesh-proto framing/types are frozen+append-only (postcard is positional); `/ws` inbound is `ClientEvent`, never `from_str::<Event>`
- **Welfare seams**: trim markers, substrate notices, honest tool-failure signals are **correctness fixes** — never strip them to save tokens

---

## Git discipline — PR workflow (default since June 2026)

- **Never commit to `main`. Work on a feature branch off freshly-fetched `origin/main`:** `feat/…`, `fix/…`, `chore/…`, `proto/…`. One branch = one slice. **Never open a PR whose base is another branch** (squash-merge + kept branches = the stacked PR merges into its base and never reaches main).
- **Ship via PR** (`gh pr create`). **Do NOT merge it yourself** — André reviews and merges, or explicitly tells you to merge. After merge → André runs `apexos-update` to deploy.
- **Commit format:** imperative, lowercase; end with the `Co-Authored-By` trailer.
- **Never amend a pushed commit. Never force-push.**
- **Docs travel with code.** Update `docs/gotchas.md` / the relevant docs/ file (and this file only for structural changes) in the same PR.

---

## Cerebro agent

All Cerebro MCP calls use agent `FORGE` (agent_id=`"FORGE"`, ⚒, #B7410E).

**Session START** — `cognitive_bootstrap(query="ApexOS-RS status slice progress", agent_id="FORGE", mode="standard")` before touching code.
**Session END** (and at milestones on long sessions) — `session_save(session_summary=…, key_discoveries=[…], unfinished_business=[…], agent_id="FORGE", priority="HIGH")`; plus `store_procedure` / `store_intention` / `episode_*` as needed.

The vaults: **CLAUDE.md** = lean core + pointers · **docs/gotchas.md** = invariants · **docs/*.md** = per-topic detail · **cerebro** = session memory, survives compaction · **git** = code truth.

---

## Docs

Load only the relevant doc when entering a subsystem.

| File | Load when working on |
|------|----------------------|
| `docs/gotchas.md` | **Any subsystem change — grep it first (mandatory)** |
| `docs/CHARTER.md` | **Binding architectural, licensing & port decisions (`D1`–`D18`)** |
| `docs/UI_REFRESH_AND_MAKEOVER_PLAN.md` | Cyber-Aurum 24-app UI refresh (`U0`–`U8`) & sibling cockpits |
| `docs/workflow-canvas.md` | `CanvasGraph v1` two-way visual workflow & procedure canvas charter |
| `docs/env-vars.md` | Any knob/config question — the full env reference |
| `docs/agentd-protocol.md` | WS wire contract — events, frames, session routing |
| `docs/repo-map.md` | Navigation — crate tree, key files, "where do I change X?" |
| `BACKLOG.md` | Outstanding work — audited findings + parked items |
| `PATTERNS.md` | Reusable-pattern manifest (idea · location · liftability) |
| `docs/architecture.md` | System layout, workspace structure, dependency graph |
| `docs/build-roadmap.md` | Bring-up steps 0–9 detail + the deferred/post-v1 ledger |
| `docs/slint-notes.md` | Slint patterns, binding loops, layout gotchas |
| `docs/slint-reference/` | Exact widget/element API (vendored) — look up before guessing |
| `docs/ui-glowup.md` | Desktop shell, persona skins, window manager (G0–G7) |
| `docs/adaptive-ui.md` | Adaptive UI — ui_* tools, /state, latch, reflexes, roadmap |
| `docs/symbiosis.md` | Runtime cognitive architecture — APEX⇄agentd⇄Cerebro loops |
| `docs/evolutionary-layer.md` | Exo-evolution charter — skills grow in Cerebro, not weights |
| `docs/edk.md` | Self-extension manual — identity/competence/morphology evolution |
| `docs/app-parity.md` | Bringing original ApexOS apps to -RS — matrix + recipe |
| `docs/agent-identity.md` | Identity charter — system-stamped agent_id, auth, souls |
| `docs/web-ui.md` | Browser + PWA frontend (`web/`) — login flow, WS contract |
| `docs/voice.md` | Voice I/O — sidecars, backends, env, roadmap |
| `docs/usb-workspace.md` | USB exo-workspace — marker-gated mount, eject, prep |
| `docs/occipital.md` | Web cortex integration — registration, deploy, policy |
| `docs/imaginarium.md` | Image/video-gen node — provisioning, MCP proxy, key isolation |
| `docs/xai-provider.md` | xAI/Grok as LLM backend — OAI path, keys vs imaginarium, reasoning_effort |
| `docs/sonus.md` | Music-gen sibling — provisioning, no-daemon key isolation, python cutover |
| `docs/aditus.md` | Third-party MCP/OpenAPI/skill airlock — opt-in plugin, two-phase allow/enable |
| `docs/fabrica.md` | **Fabrica charter** — workboard→Fabrica, worker tier, Mandala Mode, code regime (LOCKED) |
| `docs/fabrica-skill.md` | Conducting craft — batches, mandalas, the doctrine; the living-skill seed (M1a) |
| `docs/imagine-studio.md` | Studio arc charter — video player, craft engine, slice ledger |
| `docs/imagine-craft-skill.md` | The agent cutting room — APEX drives the timeline API (A7) |
| `docs/self-update.md` | Daemon self-update loop (mk3) — design + invariants |
| `docs/apexnet.md` | **ApexNET charter (v3)** — radio substrate (BLE/LoRa/brainstem) + Tier-4 courier lane; tiers, wire crate, tool gating, phases |
| `docs/colony-mesh.md` | Mesh expansion — spine/edge, relay → capabilities → spawn |
| `docs/colony-federation.md` | Cross-cerebro federation — share/query/consolidate charter |
| `docs/pac.md` | PAC authoring dialect — glyph-lean souls/procedures (+ bench) |
| `docs/prompt-caching.md` | Prompt-caching discipline as a portable pattern |
| `docs/post-mk1.md` | Post-mk1 vision — hardening tracks, v0.1.0 release path |
| `docs/session-rag.md` | Verbatim transcript retrieve — `session_search` / JSONL, not Cerebro |
| `docs/model-welfare.md` | Welfare charter — doctrine, red lines, audit ledger |
| `docs/porting-guide.md` | Porting -RS patterns to other projects |
| `docs/sdk/` | Extension SDK — outsider-facing guides + tool/event catalog for building on -RS |
| `docs/ideas/` | Design sketches & evals (state machine, goal driver) — inputs, some superseded |

---

## Meta — when to update this file

- A locked decision changes → update `## Locked decisions`
- **A gotcha is discovered → add it to `docs/gotchas.md`** (not here); keep the topic map above in sync only when a new *subsystem area* appears
- A new env var → `docs/env-vars.md`; protocol change → `docs/agentd-protocol.md`
- A deferred item resolves → the ledger at the end of `docs/build-roadmap.md`
- A doc file is created → add a row to `## Docs`
- **Periodic hygiene**: every few weeks / after a big arc, run the saved `docs-hygiene-audit` workflow (`.claude/workflows/`) — review findings, apply on a branch, ship via PR
- **Keep this file under ~250 lines / ~20 KB** — Claude Code warns on oversized CLAUDE.md and it loads into every session's context. Fat goes to docs/, this file points.

### What never goes in CLAUDE.md or docs/*.md

- Task progress, session logs, completed-work summaries → Cerebro (`session_save`)
- Git SHAs, version pins → stale in days, belong in git history
- Commentary on what you just did → belongs in commit messages
