# Imaginarium integration — the colony's image/video generator

Imaginarium-RS is a standalone pure-Rust sibling: a **local-first gateway to xAI's
Imagine API** (image + video generation) behind CLI / MCP / a LAN-token HTTP API /
an embedded browser studio. Repo:
[github.com/buckster123/Imaginarium-RS](https://github.com/buckster123/Imaginarium-RS).
It is **not** a workspace member — it ships and versions independently, exactly like
Occipital. ApexOS-RS consumes it as a **fat node spoken to over HTTP**, never by
linking its crates (the brief's non-goal #1: no xAI client inside agentd; and the
value-add UI crate is GPL-3.0 — the HTTP contract is the license-clean seam).

**The contract is `openapi/imaginarium-v1.yaml`** in the Imaginarium repo — kept
truthful as of the 2026-07-28 audit (PRs A/B/C). Build against it, not against
memory.

## Topology (node-local)

```
 imaginarium.service            — the ONE process holding XAI_API_KEY
   · User=imaginarium, data in /var/lib/imaginarium (library + jobs DB)
   · imaginarium serve --bind 127.0.0.1:8791
        ▲  Bearer IMAGINARIUM_TOKEN (minted at install)
   ┌────┴─────────────────────┬──────────────────────────┐
 agentd MCP plugin            ui-slint Imagine app        browser studio
 (`imaginarium mcp`,          (shipped — `#290`)          http://127.0.0.1:8791/
  PROXY mode via env)
```

Everything funnels through the daemon → **one library, one jobs list**: what the
agent generates, the human sees, and vice versa. Deployment is node-local for now
(the node + its agents). To serve the whole colony later: widen `--bind` in the
unit — the token gate already refuses a non-loopback bind without auth (agentd's
own posture), so nothing needs redesigning.

### Key isolation (the load-bearing property)

The **gen** `XAI_API_KEY` lives **only** in `/etc/imaginarium/env` (0600, read by
systemd for `imaginarium.service`). The MCP proxy child and UI hold only the LAN
token — never the gen key. That audit acceptance test holds **structurally** for
image/video.

**Separate consumer:** if the node LLM backend is `xai` (Grok chat via
`OaiProvider`), agentd may hold its *own* `XAI_API_KEY` in the LLM key-ring
slot (independent of OpenRouter / generic OAI keys) — same trust model as
Anthropic. Two files, two consumers; do not auto-copy from imaginarium → agentd.
See `docs/xai-provider.md`.

## Provisioning

Opt-in: `--imaginarium`, the TUI "Imaginarium" add-on, or a boot-file
`APEXOS_IMAGINARIUM=1`; persisted in `install.conf` like every add-on.
`install.sh` then:

1. installs **`libclang-dev`** (required at compile time by `signalsmith-stretch`'s
   `bindgen` build script) plus **`mesa-vulkan-drivers` & `libvulkan1`**
   (enabling Broadcom **`V3DV` hardware Vulkan** on Raspberry Pi 4/5 via
   `/dev/dri/renderD128` alongside `apexos-rs-ui`'s KMS display + Mesa
   `lavapipe` CPU Vulkan fallback for Visual Forge Mk2 `wgpu 30`), clones/pulls
   `Imaginarium-RS` beside the ApexOS-RS clone, builds `imaginarium-cli`
   (headless — the GPL slint app is never built), and installs
   `/usr/local/bin/imaginarium`;
2. creates the `imaginarium` system user (`video` + `render` groups) +
   `/var/lib/imaginarium` (+ `/var/lib/imaginarium/cache` for Mesa Vulkan shader
   caches under `ProtectSystem=strict`), plus `ffmpeg` (video-craft renders);
3. seeds `/etc/imaginarium/env` with a minted `IMAGINARIUM_TOKEN` (never
   overwritten) and optional `XAI_API_KEY=` / `GEMINI_API_KEY=` / `FAL_KEY=` slots;
4. mirrors `IMAGINARIUM_URL` + `IMAGINARIUM_TOKEN` into `/etc/agentd/env`
   (seed-if-absent) — the MCP proxy inherits them **only as the `imaginarium`
   plugin** (`env_clear` + id-gated extra inherit; finding 11);
5. installs and enables `deploy/imaginarium.service` + appends the MCP plugin
   block immediately — **`$0` local Audio Forge Mk2, Visual Forge Mk2, Craft,
   Tier-0 Video QA, and LAN Screening Room work out of the box with zero cloud
   API keys** (including on Raspberry Pi 4 & Pi 5!).

**Adding cloud generation keys later:** add `XAI_API_KEY` and/or `GEMINI_API_KEY`
to `/etc/imaginarium/env`, then run `sudo systemctl restart imaginarium` (no
rebuild required). Unconfigured cloud providers return an honest `503` missing-key
diagnostic while all local Forge/Craft tools run normally.

Best-effort like occipital: a clone/build failure warns and continues; the next
`apexos-update` retries.

## The agent's tools (MCP, policy-gated)

`imaginarium mcp` in proxy mode exposes 48 tools across Audio Forge Mk2, Visual
Forge Mk2, Craft, Video QA, Screening Room, and multi-provider cloud image/video/audio
generation; `config/policy.toml` seeds
explicit rules (live nodes gain them via `sync_policy_rules` on the next
`apexos-update`):

| Tool | Rule | Why |
|------|------|-----|
| `imaginarium_models` / `_estimate` / `_job_status` / `_job_wait` / `_jobs_list` | `allow` | free reads |
| `imaginarium_forge_*` (except `_plugin_load`) / `imaginarium_visual_*` (except `_io`) / `imaginarium_craft_*` / `imaginarium_video_qa` / `imaginarium_review_*` / `imaginarium_analyze_audio` / `imaginarium_slice_audio` / `imaginarium_extract_frame` / `imaginarium_import_media` | `allow` | `$0` local DSP, headless `wgpu` shaders, `ffmpeg`/SVG/Blender craft & Screening Room |
| `imaginarium_forge_plugin_load` / `imaginarium_visual_io` | `ask` | loads external CLAP `.clap` DSP binaries or drives LAN OSC/Art-Net/sACN/WLED lighting |
| `imaginarium_image_generate` / `_image_edit` / `_image_decompose` / `_image_upscale` | `allow` | cents per image (~$0.02–0.05); estimate first when unsure |
| `imaginarium_video_generate` / `_video_edit` / `_video_extend` / `imaginarium_music_generate` / `imaginarium_sfx_generate` / `imaginarium_speech_generate` | `ask` | spend-heavy cloud verbs — the `web_submit` footing; flip to `allow` per node once trusted |

Results carry the job id, status, and asset URLs on the node
(`/v1/library/{id}/content`). The proxy client is per-call, so agentd never
needs the daemon up at boot — a downed node is an honest per-call error.

### Proxy mode is not optional

The plugin block runs `imaginarium mcp` with **no args** — proxy mode
auto-activates from `IMAGINARIUM_URL`/`IMAGINARIUM_TOKEN` inherited only by
this plugin id. Do not
"simplify" it to local mode: that would fork a second library/jobs DB inside the
agentd child **and** require handing that child the xAI key — both halves of the
design undone in one line.

## The human surfaces

- **Browser studio** — already shipped by Imaginarium itself at
  `http://127.0.0.1:8791/` (including Live 60fps VJ Stage `/#/vj/:id` and LAN
  Screening Room `/#/reviews`).
- **ui-slint "Imaginarium" Studio Mk2** (🖼, canonical slug `"imaginarium"` with
  backward-compatible `"imagine"` alias for saved reflexes/procedures, `U4`) —
  native 5-mode studio (`🖼 IMG`, `🎞 VID`, `🧊 CRAFT`, `🎛 FORGE`, `✂ CUT`):
  - **Dynamic Multi-Provider Catalog & `$0` Preflight Estimates:** Queries
    `GET /v1/models` dynamically (Nano Banana 3 1K–8K/RGBA/SVG, Gemini Omni 1.2,
    Grok 2.0 / Video 1.5 / 1.5-lite, MiniMax H3, self-hosted LTX-2.5/Wan 2.2),
    supports `21:9` anamorphic aspect ratios, and displays live `$0`
    `POST /v1/estimate` preflight cost pills (`D15`).
  - **Audio Rail, `?i=N` Layer Selector, Workspace Media Import & `imagine_save`:**
    Plays audio library jobs via `media_player.rs` (`MediaSurface::Imaginarium`),
    exposes `#1..#N` multi-asset / decomposed RGBA layer switching (`?i=N`) +
    `◇ LAYERS` (`POST /v1/images/decompose`), imports workspace files via
    `POST /v1/library/import`, auto-reveals latch-aware on `imaginarium_*` WS
    `ToolResult` events, and pulls any library asset into `<workspace>/imaginarium/`
    via **`💾 SAVE`** (`POST /api/imaginarium/save`) or the **`imagine_save`**
    supervisor virtual tool (`Beneath`-confined).
  - **`$0` Local Craft Deck, Forge Mk2 & Screening Room Inbox:** Drives local
    Blender 5.2 3D (`parallax_3d`, `motion_guide`, `audio_reactive`, `emblem_3d`,
    queued sequentially with `no_wait=true`) and Animated SVG (`lower_third`,
    `rubber_stamp`, `terminal_type`, `kinetic_lyrics`, `custom`, VP9 alpha WebM),
    Visual/Audio Forge Mk2 preset capture/render + 1-click VJ browser stage,
    native `/v1/reviews` A/B Screening Room candidate preview & voting, and
    Cutting Room v1.1 (`-96 dB` mute, `dip_black` / `flash_white` / `dissolve`
    transitions, and master-clock transparent `image_overlays`).

  **How the app gets its reach** (base URL + LAN token): env
  (`IMAGINARIUM_URL`/`IMAGINARIUM_TOKEN`) wins when set — dev shells can export.
  The kiosk unit does **not** load `/etc/agentd/env` (SA-13, token-only
  `ui.env`), so it uses the same path as desktop: the UI asks agentd via the
  token-gated `GET /api/imaginarium` (works with the admin token or a minted
  login session), which serves the systemd-parsed values from agentd's own env.
  Boot fetch + retry on ⟳, so login → open Imagine just works. The route never
  serves the xAI key.

## Env summary

| File | Holds | Read by |
|------|-------|---------|
| `/etc/imaginarium/env` | `XAI_API_KEY` (the only copy) + `IMAGINARIUM_TOKEN` | `imaginarium.service` |
| `/etc/agentd/env` | `IMAGINARIUM_URL` (`http://127.0.0.1:8791`) + `IMAGINARIUM_TOKEN` (mirror) | agentd → MCP proxy child (kiosk UI fetches via `GET /api/imaginarium`) |

Rotating the token = update **both** files (the agentd side is seed-if-absent),
then restart `imaginarium` and `agentd`. **The two files must agree** — the
daemon honors the token `/etc/imaginarium/env` seeds; agentd (and everything it
serves via `GET /api/imaginarium`) relays the one in `/etc/agentd/env`. A
"token rejected" that survives restarts is almost always this disagreement (or
a duplicate/quoted line from hand-editing — keep exactly one clean
`IMAGINARIUM_TOKEN=<hex>` per file). Imaginarium's own knobs
(`IMAGINARIUM_HOME`, config.toml, model defaults) are documented in its repo.
