#!/usr/bin/env bash
# ╔══════════════════════════════════════════════════════════════════════════╗
# ║              ApexOS-RS — One-shot installer                              ║
# ║  Pure Rust: agentd · cerebro-mcp · apexos-tools · ui-slint              ║
# ║  Runs on: Pi Zero 2W → Pi 5 → x86 mini-PC → GPU workstation             ║
# ╚══════════════════════════════════════════════════════════════════════════╝
#
# Quick install — UNATTENDED (recommended for fresh devices):
#   curl -fsSL https://raw.githubusercontent.com/buckster123/ApexOS-RS/main/install.sh | sudo bash
#   A piped install has no keyboard, so it runs fully hands-free: auto-detects the
#   hardware tier/mode and reads the API key + optional settings from a file named
#   apexos.env (or apexos.conf) dropped on a USB stick or the SD card's boot
#   partition. No menus to hang on. See "boot/USB provisioning" below.
#
# Interactive menus (TUI) — run from a real terminal, not a pipe:
#   curl -fsSLO https://raw.githubusercontent.com/buckster123/ApexOS-RS/main/install.sh
#   sudo bash install.sh                 # download-then-run → whiptail menus work
#   ...or force the TUI even when piped:  ... | sudo bash -s -- --tui
#
# Boot/USB provisioning file (apexos.env / apexos.conf), any of these lines:
#   GEMINI_API_KEY=AIza...
#   ANTHROPIC_API_KEY=sk-ant-...   (or just a bare sk-ant-... on its own line)
#   OPENROUTER_API_KEY=...         XAI_API_KEY=...         OAI_API_KEY=...
#   AGENTD_BACKEND=gemini|apexrouter|anthropic|openrouter|xai|ollama|vllm|oai
#   AGENTD_MODEL=...               AGENTD_OAI_BASE_URL=...
#
# API-key handling: a key is discovered from (in precedence) --api-key, a boot/USB
# apexos.env, an exported $ANTHROPIC_API_KEY (best-effort — sudo resets env), or
# typed in. Whatever the source, it's surfaced (masked + where it came from) and
# LIVE-VERIFIED against Anthropic (GET /v1/models — auth-only, costs nothing; an
# out-of-credits-but-valid key still passes). A rejected (invalid/revoked) key
# re-prompts interactively, or is kept-with-a-loud-warning under --yes. Offline →
# can't verify, kept with a note. An existing /etc/agentd/env key is preserved +
# re-verified on a key-less re-run.
#   APEXOS_MODE=kiosk|headless|desktop      APEXOS_TIER=nano|micro|standard|pro
#   APEXOS_NO_UI=1   APEXOS_NO_SENSOR=0   APEXOS_NO_CEREBRO_API=0   APEXOS_VOICE=1
#   APEXOS_IMAGINARIUM=1   APEXOS_SONUS=1   APEXOS_ADITUS=1   APEXOS_ASTRO=1   APEXOS_HADRON=1
#   APEXOS_CEREBRO_VULKAN=1
#
# Idempotency: the resolved choices are saved to /etc/agentd/install.conf and
# restored on every re-run, so `apexos-update` (a flag-forwarding, no-USB re-run) keeps the
# same deployment shape instead of re-auto-detecting (no headless→kiosk flip).
# Precedence: CLI flag > USB apexos.conf > install.conf > auto-detect. Change a
# node's shape with a flag, a fresh USB file, or by deleting install.conf.
#
# Options:
#   -y / --yes              Force unattended (also implied when stdin isn't a TTY)
#   --tui                   Force the interactive menus even under curl|bash
#   --no-ui                 Skip apexos-rs-ui (headless / server mode)
#   --no-cerebro-api        Skip cerebro-api REST dashboard
#   --no-sensor             Skip apex-sensor-bridge (no sensorhead attached)
#   --no-occipital          Skip the Occipital web cortex (clone + build of the sibling repo)
#   --imaginarium           Install Imaginarium-RS studio ($0 Audio/Visual Forge, Craft & BYOK media gen — opt-in)
#   --sonus                 Install Sonus-RS music generation (Suno via sunoapi.org, BYOK — opt-in)
#   --aditus                Install Aditus-RS third-party MCP/OpenAPI/skill airlock (opt-in)
#   --astro                 Install ApexAstro-RS astronomical discovery workbench (opt-in)
#   --hadron                Install Hadron-RS 4-ring cybernetic particle accelerator (opt-in)
#   --cerebro-vulkan        Build CerebroCortex-RS with opt-in CubeCL Vulkan UMA GPU acceleration (Micro+)
#   --no-voice              Skip whisper + piper wake-word
#   --api-key=KEY           Set ANTHROPIC_API_KEY non-interactively
#   --gemini-key=KEY        Set GEMINI_API_KEY non-interactively
#   --openrouter-key=KEY    Set OPENROUTER_API_KEY
#   --xai-key=KEY           Set XAI_API_KEY
#   --openai-key=KEY        Set OAI_API_KEY
#   --backend=NAME          Seed AGENTD_BACKEND (gemini|apexrouter|anthropic|openrouter|xai|ollama|vllm|oai)
#   --ollama-host=URL       Seed AGENTD_OAI_BASE_URL (e.g. http://192.168.0.42:11434/v1)
#   --tier=TIER             nano | micro | standard | pro (default: auto-detect)
#   --mode=MODE             kiosk | headless | desktop (default: auto)
#   --ui-as-root            Kiosk DRM fallback: run apexos-rs-ui as root (SA-13)
#   --ui-unpriv             Force the unprivileged kiosk user (clears APEXOS_UI_AS_ROOT)
#   --repo-dir=PATH         Use a local clone instead of fetching from GitHub

set -euo pipefail

# ── Log setup ──────────────────────────────────────────────────────────────────
LOG=/var/log/apexos-install.log
if mkdir -p "$(dirname "$LOG")" 2>/dev/null && touch "$LOG" 2>/dev/null; then
  exec > >(tee -a "$LOG") 2>&1
else
  LOG=/tmp/apexos-install.log
  exec > >(tee -a "$LOG") 2>&1
fi
echo "── ApexOS-RS install started $(date) ──"

# On failure: restore the terminal (whiptail may have left it in raw mode) then report.
trap 'stty sane </dev/tty 2>/dev/null || true; echo -e "\n${RED:-}  ✗ Install failed at line $LINENO — see $LOG${NC:-}" >&2' ERR

# ── Colours ────────────────────────────────────────────────────────────────────
if [[ -t 1 ]]; then
  RED='\033[0;31m'; GREEN='\033[0;32m'; YELLOW='\033[1;33m'
  CYAN='\033[0;36m'; BOLD='\033[1m'; DIM='\033[2m'; NC='\033[0m'
else
  RED=''; GREEN=''; YELLOW=''; CYAN=''; BOLD=''; DIM=''; NC=''
fi

ok()   { echo -e "${GREEN}  ✓${NC} $*"; }
info() { echo -e "${CYAN}  →${NC} $*"; }
warn() { echo -e "${YELLOW}  ⚠${NC} $*"; }
die()  { echo -e "${RED}  ✗${NC} $*" >&2; exit 1; }
hdr()  { echo -e "\n${CYAN}${BOLD}━━━  $*  ━━━${NC}\n"; }

# Ensure the handful of tools needed to even fetch + clone the repo. A freshly
# imaged Pi OS Lite has neither git nor (sometimes) curl, and the clone below runs
# BEFORE the main apt step — so without this, a one-shot `curl … | sudo bash` on a
# never-updated device dies on `git clone`. Installs only what is missing.
ensure_bootstrap_deps() {
  local need=()
  command -v git  &>/dev/null || need+=(git)
  command -v curl &>/dev/null || need+=(curl)
  [[ -e /etc/ssl/certs/ca-certificates.crt ]] || need+=(ca-certificates)
  (( ${#need[@]} )) || return 0
  info "Installing bootstrap tools: ${need[*]}"
  apt-get update -qq
  apt-get install -y --no-install-recommends "${need[@]}" >/dev/null \
    || die "Could not install ${need[*]} — check network/DNS and try again."
}

# ── Key-file discovery (USB stick / SD boot partition) ─────────────────────────
# Anthropic keys are ~100 chars of "alien glyphs" — typing them into a TUI is a
# typo nightmare. So we look for a pre-written key/env file on removable media
# first. Filenames we accept (case-insensitive), at the root or one dir deep:
KEYFILE_NAMES=(apexos.env apexos.conf apexos-rs.env agentd.env apex.env apexos.txt apexos-key.txt env.txt)

# Set by find_key_file on success — keys plus optional install settings:
FOUND_ANTHROPIC=""; FOUND_OPENROUTER=""; FOUND_KEY_SRC=""
FOUND_MODE=""; FOUND_TIER=""; FOUND_NO_UI=""; FOUND_NO_SENSOR=""
FOUND_NO_CEREBRO_API=""; FOUND_VOICE=""; FOUND_NO_OCCIPITAL=""; FOUND_IMAGINARIUM=""
FOUND_SONUS=""; FOUND_ADITUS=""; FOUND_ASTRO=""

# Resolved-choices record: written at the end of a successful install and restored
# on every re-run (load_persisted_config) so `apexos-update` keeps the same
# deployment shape instead of re-auto-detecting (which flips a headless node →
# kiosk). Lower precedence than a CLI flag or a freshly-plugged USB provisioning
# file, higher than auto-detect.
CONF_FILE=/etc/agentd/install.conf

# Echo the value of KEY= in an env-style file (handles `export `, quotes, CRLF).
_envval() {
  grep -aE "^[[:space:]]*(export[[:space:]]+)?$2=" "$1" 2>/dev/null \
    | head -1 | sed -E 's/^[^=]*=//; s/^["'"'"']//; s/["'"'"']$//' | tr -d ' \r' || true
}

# Truthy test for config flags: yes/y/1/true/on (case-insensitive).
_truthy() { [[ "$1" =~ ^([Yy]([Ee][Ss])?|1|[Tt][Rr][Uu][Ee]|[Oo][Nn])$ ]]; }

# Mask an API key for display — enough to recognize, never enough to leak.
mask_key() {
  local k="$1"
  if [[ ${#k} -le 14 ]]; then printf 'sk-ant-…'; else printf '%s…%s' "${k:0:11}" "${k: -4}"; fi
}

# Live-verify an Anthropic key WITHOUT spending a cent: GET /v1/models is auth-
# gated but free (listing models consumes no tokens), so it confirms the KEY is
# real regardless of credit balance — a valid-but-out-of-credits key still lists
# models (200). 401/403 = invalid or revoked. No network / server error = we
# simply can't verify (an offline-first install is legitimate). Convenience worth
# keeping (auto-discovery from the operator's existing env) without the dud-key
# footgun. Echoes: valid | invalid | offline.
check_anthropic_key() {
  local key="$1" code
  code=$(curl -sS -o /dev/null -w '%{http_code}' --max-time 12 \
    https://api.anthropic.com/v1/models \
    -H "x-api-key: ${key}" -H "anthropic-version: 2023-06-01" 2>/dev/null || true)
  case "$code" in
    200|429) echo valid   ;;   # 200 OK; 429 = valid key, just rate-limited
    401|403) echo invalid ;;   # authentication_error / permission denied
    *)       echo offline ;;   # '', 000 (timeout), 5xx, anything unexpected
  esac
}

# Surface a resolved key (masked + where it came from) and verify it live.
# Returns 0 when it's safe to use (valid, or unverifiable-offline); 1 when
# Anthropic rejected it, so the caller can re-prompt / warn.
vet_key() {
  local key="$1" src="${2:-provided}"
  info "Anthropic key $(mask_key "$key")  (from: ${src})"
  VET_RESULT="$(check_anthropic_key "$key")"   # global — finalize_key_check reads it
  case "$VET_RESULT" in
    valid)   ok   "Key verified with Anthropic ✓"; return 0 ;;
    offline) warn "Couldn't reach Anthropic to verify the key (offline?). Keeping it."; return 0 ;;
    *)       warn "Anthropic REJECTED this key — invalid or revoked ✗"; return 1 ;;
  esac
}

# Vet the currently-resolved $API_KEY and route the outcome: a rejected key is
# CLEARED in interactive mode (so the key menu re-prompts) but KEPT-with-warning
# under --yes (don't silently drop an operator's explicit unattended choice).
# Valid / unverifiable-offline → kept. No-op when no key is set.
finalize_key_check() {
  [[ -z "${API_KEY:-}" ]] && return 0
  if vet_key "$API_KEY" "${API_KEY_SRC:-provided}"; then
    if ! ${YES:-false}; then
      if [[ "${VET_RESULT:-}" == valid ]]; then
        tui_msg "Key verified ✓" \
          "Anthropic confirmed your key:\n\n  $(mask_key "$API_KEY")\n  from: ${API_KEY_SRC:-provided}"
      else
        tui_msg "Key not verified" \
          "Couldn't reach Anthropic to check this key (no internet yet?):\n\n  $(mask_key "$API_KEY")\n\nKeeping it — make sure it's valid before starting agentd."
      fi
    fi
    return 0
  fi
  if ${YES:-false}; then
    warn "Continuing with the rejected key (unattended). Update ANTHROPIC_API_KEY in /etc/agentd/env, then restart agentd."
    return 0
  fi
  tui_msg "Key rejected ✗" \
    "Anthropic rejected this key (invalid or revoked):\n\n  $(mask_key "$API_KEY")\n  from: ${API_KEY_SRC:-provided}\n\nLet's pick another one."
  API_KEY=""; API_KEY_SRC=""
  return 1
}

# Parse a provisioning file: API keys (or a bare sk-ant-… key) plus optional
# APEXOS_* install settings. Returns 0 if it carried anything we can use.
_parse_key_file() {
  local f="$1"
  FOUND_ANTHROPIC=$(_envval "$f" ANTHROPIC_API_KEY)
  FOUND_GEMINI=$(_envval "$f" GEMINI_API_KEY)
  [[ -z "$FOUND_GEMINI" ]] && FOUND_GEMINI=$(_envval "$f" GOOGLE_API_KEY)
  FOUND_OPENROUTER=$(_envval "$f" OPENROUTER_API_KEY)
  FOUND_XAI=$(_envval "$f" XAI_API_KEY)
  FOUND_OAI=$(_envval "$f" OAI_API_KEY)
  [[ -z "$FOUND_OAI" ]] && FOUND_OAI=$(_envval "$f" OPENAI_API_KEY)
  FOUND_BACKEND=$(_envval "$f" AGENTD_BACKEND)
  FOUND_MODEL=$(_envval "$f" AGENTD_MODEL)
  FOUND_OAI_URL=$(_envval "$f" AGENTD_OAI_BASE_URL)
  [[ -z "$FOUND_OAI_URL" ]] && FOUND_OAI_URL=$(_envval "$f" OLLAMA_HOST)
  if [[ -z "$FOUND_ANTHROPIC" ]]; then
    FOUND_ANTHROPIC=$(grep -aoE 'sk-ant-[A-Za-z0-9_-]+' "$f" 2>/dev/null | head -1 || true)
  fi
  FOUND_MODE=$(_envval "$f" APEXOS_MODE)
  FOUND_TIER=$(_envval "$f" APEXOS_TIER)
  FOUND_NO_UI=$(_envval "$f" APEXOS_NO_UI)
  FOUND_NO_SENSOR=$(_envval "$f" APEXOS_NO_SENSOR)
  FOUND_NO_CEREBRO_API=$(_envval "$f" APEXOS_NO_CEREBRO_API)
  FOUND_VOICE=$(_envval "$f" APEXOS_VOICE)
  FOUND_NO_OCCIPITAL=$(_envval "$f" APEXOS_NO_OCCIPITAL)
  FOUND_IMAGINARIUM=$(_envval "$f" APEXOS_IMAGINARIUM)
  FOUND_SONUS=$(_envval "$f" APEXOS_SONUS)
  FOUND_ADITUS=$(_envval "$f" APEXOS_ADITUS)
  FOUND_ASTRO=$(_envval "$f" APEXOS_ASTRO)
  FOUND_HADRON=$(_envval "$f" APEXOS_HADRON)
  FOUND_CEREBRO_VULKAN=$(_envval "$f" APEXOS_CEREBRO_VULKAN)
  [[ -n "${FOUND_ANTHROPIC}${FOUND_GEMINI}${FOUND_OPENROUTER}${FOUND_XAI}${FOUND_OAI}${FOUND_BACKEND}${FOUND_MODEL}${FOUND_OAI_URL}${FOUND_MODE}${FOUND_TIER}${FOUND_NO_UI}${FOUND_NO_SENSOR}${FOUND_NO_CEREBRO_API}${FOUND_VOICE}${FOUND_NO_OCCIPITAL}${FOUND_IMAGINARIUM}${FOUND_SONUS}${FOUND_ADITUS}${FOUND_ASTRO}${FOUND_HADRON}${FOUND_CEREBRO_VULKAN}" ]]
}

# Scan mounted media + the SD boot partition, then probe UNmounted removable
# partitions (fresh Pi OS Lite doesn't auto-mount USB). Sets FOUND_* on success.
find_key_file() {
  FOUND_ANTHROPIC=""; FOUND_GEMINI=""; FOUND_OPENROUTER=""; FOUND_XAI=""; FOUND_OAI=""
  FOUND_BACKEND=""; FOUND_MODEL=""; FOUND_OAI_URL=""; FOUND_KEY_SRC=""
  local dir name f

  # 1) Already-mounted removable media + the FAT boot partition (mounts on any PC).
  local search_dirs=(/boot/firmware /boot /media /mnt /run/media)
  while IFS= read -r dir; do search_dirs+=("$dir"); done < <(
    awk '$2 ~ /^\/(media|mnt|run\/media)/ {print $2}' /proc/mounts 2>/dev/null || true)

  for dir in "${search_dirs[@]}"; do
    [[ -d "$dir" ]] || continue
    for name in "${KEYFILE_NAMES[@]}"; do
      while IFS= read -r f; do
        [[ -f "$f" ]] || continue
        if _parse_key_file "$f"; then FOUND_KEY_SRC="$f"; return 0; fi
      done < <(find "$dir" -maxdepth 2 -iname "$name" -type f 2>/dev/null || true)
    done
  done

  # 2) Probe unmounted removable partitions read-only (no `eval` as root — M-23).
  local mp=/run/apexos-usb
  mkdir -p "$mp"
  local NAME RM TYPE FSTYPE
  while read -r NAME RM TYPE FSTYPE; do
    [[ "${TYPE:-}" == "part" ]]   || continue
    [[ "${RM:-0}" == "1" ]]       || continue
    [[ -n "${FSTYPE:-}" ]]        || continue
    [[ "$NAME" == /dev/* ]]       || continue
    if findmnt -nS "$NAME" &>/dev/null; then continue; fi
    mount -o ro "$NAME" "$mp" 2>/dev/null || continue
    for name in "${KEYFILE_NAMES[@]}"; do
      while IFS= read -r f; do
        [[ -f "$f" ]] || continue
        if _parse_key_file "$f"; then
          FOUND_KEY_SRC="${NAME} → $(basename "$f")"
          umount "$mp" 2>/dev/null || true
          rmdir "$mp" 2>/dev/null || true
          return 0
        fi
      done < <(find "$mp" -maxdepth 2 -iname "$name" -type f 2>/dev/null || true)
    done
    umount "$mp" 2>/dev/null || true
  done < <(lsblk -rnpo NAME,RM,TYPE,FSTYPE 2>/dev/null || true)
  rmdir "$mp" 2>/dev/null || true
  return 1
}

# Config-first provisioning: load key + optional settings from a boot/USB file so a
# fully unattended install can be configured by dropping one file on the boot
# partition from any PC. Precedence: explicit CLI flags > boot file > auto-detect.
load_boot_provisioning() {
  find_key_file || return 0          # nothing on removable media — fine
  [[ -z "$API_KEY"        && -n "$FOUND_ANTHROPIC"  ]] && { API_KEY="$FOUND_ANTHROPIC"; API_KEY_SRC="boot/USB: ${FOUND_KEY_SRC}"; }
  [[ -z "$OPENROUTER_KEY" && -n "$FOUND_OPENROUTER" ]] && OPENROUTER_KEY="$FOUND_OPENROUTER"
  # A freshly-plugged USB file overrides a stored install.conf (deliberate re-
  # provisioning) but never a CLI flag — so gate on the *_CLI provenance markers,
  # not the "auto" sentinel (install.conf may already have filled MODE/TIER).
  [[ -n "$FOUND_TIER" ]] && ! $TIER_CLI && TIER="$FOUND_TIER"
  [[ -n "$FOUND_MODE" ]] && ! $MODE_CLI && MODE="$FOUND_MODE"
  [[ -n "$FOUND_NO_UI"          ]] && ! $NO_UI_CLI          && { _truthy "$FOUND_NO_UI"          && NO_UI=true          || NO_UI=false; }
  [[ -n "$FOUND_NO_SENSOR"      ]] && ! $NO_SENSOR_CLI      && { _truthy "$FOUND_NO_SENSOR"      && NO_SENSOR=true      || NO_SENSOR=false; }
  [[ -n "$FOUND_NO_CEREBRO_API" ]] && ! $NO_CEREBRO_API_CLI && { _truthy "$FOUND_NO_CEREBRO_API" && NO_CEREBRO_API=true || NO_CEREBRO_API=false; }
  [[ -n "$FOUND_NO_OCCIPITAL"   ]] && ! $NO_OCCIPITAL_CLI   && { _truthy "$FOUND_NO_OCCIPITAL"   && NO_OCCIPITAL=true   || NO_OCCIPITAL=false; }
  [[ -n "$FOUND_VOICE"          ]] && ! $NO_VOICE_CLI       && { _truthy "$FOUND_VOICE"          && NO_VOICE=false      || NO_VOICE=true; }
  [[ -n "$FOUND_IMAGINARIUM"    ]] && ! $IMAGINARIUM_CLI    && { _truthy "$FOUND_IMAGINARIUM"    && NO_IMAGINARIUM=false || NO_IMAGINARIUM=true; }
  [[ -n "$FOUND_SONUS"          ]] && ! $SONUS_CLI          && { _truthy "$FOUND_SONUS"          && NO_SONUS=false      || NO_SONUS=true; }
  [[ -n "$FOUND_ADITUS"         ]] && ! $ADITUS_CLI         && { _truthy "$FOUND_ADITUS"         && NO_ADITUS=false     || NO_ADITUS=true; }
  [[ -n "$FOUND_ASTRO"          ]] && ! $ASTRO_CLI          && { _truthy "$FOUND_ASTRO"          && NO_ASTRO=false      || NO_ASTRO=true; }
  [[ -n "$FOUND_HADRON"         ]] && ! $HADRON_CLI         && { _truthy "$FOUND_HADRON"         && NO_HADRON=false     || NO_HADRON=true; }
  [[ -n "$FOUND_CEREBRO_VULKAN" ]] && ! $CEREBRO_VULKAN_CLI && { _truthy "$FOUND_CEREBRO_VULKAN" && CEREBRO_VULKAN=true || CEREBRO_VULKAN=false; }
  local what="settings"; [[ -n "$FOUND_ANTHROPIC" ]] && what="key + settings"
  ok "Provisioned from ${FOUND_KEY_SRC} ($what)"
}

# Restore the resolved choices from a prior install so a re-run (`apexos-update`,
# which re-invokes this script with no flags and no USB) keeps the same deployment
# shape rather than re-auto-detecting — the bug that flipped a headless Pi → kiosk
# and a manually-enabled sensor head back off. Only fills knobs the user did not set
# on the command line; a freshly-plugged USB file (load_boot_provisioning, runs
# after) still overrides this. Precedence: CLI > USB file > install.conf > auto.
load_persisted_config() {
  if [[ ! -f "$CONF_FILE" ]]; then
    # No record yet. Either a truly fresh install (agentd not present → let auto-
    # detect run) OR a node deployed before install.conf existed — the first
    # `apexos-update` carrying this fix. For the latter, infer the live UI/API shape
    # from enabled services so THIS run is already idempotent (it persists below),
    # instead of re-auto-detecting and flipping a headless Pi → kiosk. The kiosk vs
    # headless axis is exactly what the old detect flipped; tiers re-detect harmlessly.
    if [[ -x /usr/local/bin/agentd ]]; then
      [[ "$MODE" == "auto" ]] && ! $MODE_CLI && { systemctl is-enabled apexos-rs-ui &>/dev/null && MODE="kiosk" || MODE="headless"; }
      ! $NO_CEREBRO_API_CLI && { systemctl is-enabled cerebro-api &>/dev/null && NO_CEREBRO_API=false || NO_CEREBRO_API=true; }
      info "No install.conf — inferred existing shape from services (mode=$MODE)"
    fi
    return 0
  fi
  local c_mode c_tier c_no_ui c_no_sensor c_no_api c_voice c_no_occipital c_imaginarium c_sonus c_aditus c_astro c_hadron c_cerebro_vulkan c_ui_root c_repo_dir
  c_mode=$(_envval "$CONF_FILE" APEXOS_MODE)
  c_tier=$(_envval "$CONF_FILE" APEXOS_TIER)
  c_no_ui=$(_envval "$CONF_FILE" APEXOS_NO_UI)
  c_no_sensor=$(_envval "$CONF_FILE" APEXOS_NO_SENSOR)
  c_no_api=$(_envval "$CONF_FILE" APEXOS_NO_CEREBRO_API)
  c_voice=$(_envval "$CONF_FILE" APEXOS_VOICE)
  c_no_occipital=$(_envval "$CONF_FILE" APEXOS_NO_OCCIPITAL)
  c_imaginarium=$(_envval "$CONF_FILE" APEXOS_IMAGINARIUM)
  c_sonus=$(_envval "$CONF_FILE" APEXOS_SONUS)
  c_aditus=$(_envval "$CONF_FILE" APEXOS_ADITUS)
  c_astro=$(_envval "$CONF_FILE" APEXOS_ASTRO)
  c_hadron=$(_envval "$CONF_FILE" APEXOS_HADRON)
  c_cerebro_vulkan=$(_envval "$CONF_FILE" APEXOS_CEREBRO_VULKAN)
  c_ui_root=$(_envval "$CONF_FILE" APEXOS_UI_AS_ROOT)
  c_repo_dir=$(_envval "$CONF_FILE" APEXOS_REPO_DIR)
  [[ -n "$c_mode" ]] && ! $MODE_CLI && MODE="$c_mode"
  [[ -n "$c_tier" ]] && ! $TIER_CLI && TIER="$c_tier"
  [[ -n "$c_repo_dir" && -d "$c_repo_dir" ]] && ! $REPO_DIR_CLI && REPO_DIR="$c_repo_dir"
  [[ -n "$c_no_ui"     ]] && ! $NO_UI_CLI          && { _truthy "$c_no_ui"     && NO_UI=true          || NO_UI=false; }
  # H-26c: upgrading a previously headless node via `--mode=desktop|kiosk` (without
  # an explicit `--no-ui`) must re-enable the native UI instead of staying stuck headless.
  if $MODE_CLI && ! $NO_UI_CLI && [[ "$MODE" == "desktop" || "$MODE" == "kiosk" ]]; then
    NO_UI=false
  fi
  [[ -n "$c_no_sensor" ]] && ! $NO_SENSOR_CLI      && { _truthy "$c_no_sensor" && NO_SENSOR=true      || NO_SENSOR=false; }
  [[ -n "$c_no_api"    ]] && ! $NO_CEREBRO_API_CLI && { _truthy "$c_no_api"    && NO_CEREBRO_API=true || NO_CEREBRO_API=false; }
  [[ -n "$c_no_occipital" ]] && ! $NO_OCCIPITAL_CLI && { _truthy "$c_no_occipital" && NO_OCCIPITAL=true || NO_OCCIPITAL=false; }
  [[ -n "$c_voice"     ]] && ! $NO_VOICE_CLI       && { _truthy "$c_voice"     && NO_VOICE=false      || NO_VOICE=true; }
  [[ -n "$c_imaginarium" ]] && ! $IMAGINARIUM_CLI  && { _truthy "$c_imaginarium" && NO_IMAGINARIUM=false || NO_IMAGINARIUM=true; }
  [[ -n "$c_sonus" ]] && ! $SONUS_CLI && { _truthy "$c_sonus" && NO_SONUS=false || NO_SONUS=true; }
  [[ -n "$c_aditus" ]] && ! $ADITUS_CLI && { _truthy "$c_aditus" && NO_ADITUS=false || NO_ADITUS=true; }
  [[ -n "$c_astro"  ]] && ! $ASTRO_CLI  && { _truthy "$c_astro"  && NO_ASTRO=false  || NO_ASTRO=true; }
  [[ -n "$c_hadron" ]] && ! $HADRON_CLI && { _truthy "$c_hadron" && NO_HADRON=false || NO_HADRON=true; }
  [[ -n "$c_cerebro_vulkan" ]] && ! $CEREBRO_VULKAN_CLI && { _truthy "$c_cerebro_vulkan" && CEREBRO_VULKAN=true || CEREBRO_VULKAN=false; }
  [[ -n "$c_ui_root" ]] && ! $UI_AS_ROOT_CLI && { _truthy "$c_ui_root" && UI_AS_ROOT=true || UI_AS_ROOT=false; }
  ok "Restored install choices from $CONF_FILE (mode=$MODE tier=$TIER)"
}

# ── Args ───────────────────────────────────────────────────────────────────────
YES=false; TUI_FORCE=false
# Sensor head OFF by default (most devices have no BME688/MLX90640 attached); a
# boot-file APEXOS_NO_SENSOR=false or the manual checklist turns it on.
NO_UI=false; NO_CEREBRO_API=false; NO_SENSOR=true; NO_VOICE=true
# Occipital (web reading cortex) defaults ON — a fresh install clones + builds the
# sibling repo and registers occipital-mcp. Skip with --no-occipital / a boot-file
# APEXOS_NO_OCCIPITAL=1. (OCC_FEATURES/OCCIPITAL_INSTALLED initialised for `set -u`.)
NO_OCCIPITAL=false; OCC_FEATURES=""; OCCIPITAL_INSTALLED=false
# Imaginarium-RS studio node defaults OFF — opt-in like voice: --imaginarium, the
# TUI add-on, or a boot-file APEXOS_IMAGINARIUM=1. Runs $0 local Audio Forge Mk2,
# Visual Forge Mk2 (wgpu V3DV/lavapipe Vulkan), Craft, Tier-0 Video QA & Screening
# Room immediately on install (INSTALLED == ACTIVE); optional upstream cloud keys
# (XAI_API_KEY / GEMINI_API_KEY / FAL_KEY) live ONLY in IMAG_ENV (0600 root:root).
NO_IMAGINARIUM=true; IMAGINARIUM_INSTALLED=false; IMAGINARIUM_ACTIVE=false; IMAGINARIUM_HAS_CLOUD_KEYS=false
IMAG_ENV=/etc/imaginarium/env
# Sonus (Suno music-gen MCP sibling, Sonus-RS) defaults OFF — BYOK paid key, so
# opt-in like imaginarium: --sonus, the TUI add-on, or APEXOS_SONUS=1.
# INSTALLED = binary + env file provisioned; ACTIVE = a SUNO_API_KEY present too,
# so the MCP plugin gets registered. No daemon here: the MCP child (agentd user)
# SELF-LOADS SONUS_ENV (root:agentd 0640) — the key stays out of every agentd env.
NO_SONUS=true; SONUS_INSTALLED=false; SONUS_ACTIVE=false
SONUS_ENV=/etc/sonus/env
# Aditus (third-party MCP/OpenAPI/skill airlock, Aditus-RS) defaults OFF — opt-in
# like sonus: --aditus / TUI add-on / APEXOS_ADITUS=1. INSTALLED = binary+dirs+knobs
# env; the plugin registers on install even with an empty catalog (search/inspect
# still work). INSTALLED ≠ ACTIVE is PER CATALOG ENTRY (operator allow then enable).
# HTTP token is NOT minted here. ADITUS_ENV is knobs only (0640 root:agentd).
NO_ADITUS=true; ADITUS_INSTALLED=false
ADITUS_ENV=/etc/aditus/env
# ApexAstro-RS (astronomical discovery workbench, sibling repo) defaults OFF —
# opt-in: --astro / --apex-astro / TUI add-on / APEXOS_ASTRO=1.
NO_ASTRO=true; ASTRO_INSTALLED=false
# Hadron-RS (4-ring cybernetic particle accelerator, sibling repo) defaults OFF —
# opt-in: --hadron / TUI add-on / APEXOS_HADRON=1.
NO_HADRON=true; HADRON_INSTALLED=false
HADRON_ENV=/etc/hadron/env
# CerebroCortex-RS opt-in CubeCL Vulkan UMA GPU acceleration (Micro+ only, D5/D18).
CEREBRO_VULKAN=false
API_KEY=""; GEMINI_KEY=""; OPENROUTER_KEY=""; XAI_KEY=""; OPENAI_KEY=""
SEED_BACKEND=""; SEED_MODEL=""; OLLAMA_HOST_URL=""; API_KEY_SRC=""
TIER="auto"; MODE="auto"; REPO_DIR=""
IS_DESKTOP=false   # MODE==desktop → build the UI but launch a winit window, not the kiosk service

# Provenance markers — which knobs were set explicitly on the command line. A CLI
# flag always wins; stored install.conf and USB provisioning only fill knobs the
# user did NOT pass. (Precedence: CLI > USB file > install.conf > auto-detect.)
MODE_CLI=false; TIER_CLI=false; REPO_DIR_CLI=false
NO_UI_CLI=false; NO_CEREBRO_API_CLI=false; NO_SENSOR_CLI=false; NO_VOICE_CLI=false
NO_OCCIPITAL_CLI=false; IMAGINARIUM_CLI=false; SONUS_CLI=false; ADITUS_CLI=false; ASTRO_CLI=false; HADRON_CLI=false
CEREBRO_VULKAN_CLI=false
# Kiosk DRM fallback (SA-13). Default is User=apexos-ui; persist via install.conf.
UI_AS_ROOT=false; UI_AS_ROOT_CLI=false

for arg in "$@"; do
  case "$arg" in
    -y|--yes)              YES=true ;;
    --tui)                 TUI_FORCE=true ;;
    --ui)                  NO_UI=false; NO_UI_CLI=true ;;
    --no-ui)               NO_UI=true; NO_UI_CLI=true ;;
    --ui-as-root)          UI_AS_ROOT=true;  UI_AS_ROOT_CLI=true ;;
    --ui-unpriv)           UI_AS_ROOT=false; UI_AS_ROOT_CLI=true ;;
    --no-cerebro-api)      NO_CEREBRO_API=true; NO_CEREBRO_API_CLI=true ;;
    --no-sensor)           NO_SENSOR=true; NO_SENSOR_CLI=true ;;
    --no-occipital)        NO_OCCIPITAL=true; NO_OCCIPITAL_CLI=true ;;
    --imaginarium)         NO_IMAGINARIUM=false; IMAGINARIUM_CLI=true ;;
    --no-imaginarium)      NO_IMAGINARIUM=true;  IMAGINARIUM_CLI=true ;;
    --sonus)               NO_SONUS=false; SONUS_CLI=true ;;
    --no-sonus)            NO_SONUS=true;  SONUS_CLI=true ;;
    --aditus)              NO_ADITUS=false; ADITUS_CLI=true ;;
    --no-aditus)           NO_ADITUS=true;  ADITUS_CLI=true ;;
    --astro|--apex-astro)  NO_ASTRO=false;  ASTRO_CLI=true ;;
    --no-astro|--no-apex-astro) NO_ASTRO=true; ASTRO_CLI=true ;;
    --hadron)              NO_HADRON=false; HADRON_CLI=true ;;
    --no-hadron)           NO_HADRON=true;  HADRON_CLI=true ;;
    --cerebro-vulkan)      CEREBRO_VULKAN=true;  CEREBRO_VULKAN_CLI=true ;;
    --no-cerebro-vulkan)   CEREBRO_VULKAN=false; CEREBRO_VULKAN_CLI=true ;;
    --no-voice)            NO_VOICE=true;  NO_VOICE_CLI=true ;;
    --voice)               NO_VOICE=false; NO_VOICE_CLI=true ;;
    --api-key=*|--anthropic-key=*) API_KEY="${arg#*=}"; API_KEY_SRC="--api-key flag" ;;
    --gemini-key=*)        GEMINI_KEY="${arg#*=}" ;;
    --openrouter-key=*)    OPENROUTER_KEY="${arg#*=}" ;;
    --xai-key=*)           XAI_KEY="${arg#*=}" ;;
    --openai-key=*|--oai-key=*) OPENAI_KEY="${arg#*=}" ;;
    --backend=*)           SEED_BACKEND="${arg#*=}" ;;
    --ollama-host=*)       OLLAMA_HOST_URL="${arg#*=}" ;;
    --tier=*)              TIER="${arg#*=}"; TIER_CLI=true ;;
    --mode=*)              MODE="${arg#*=}"; MODE_CLI=true ;;
    --repo-dir=*)          REPO_DIR="${arg#*=}"; REPO_DIR_CLI=true ;;
    *) warn "unknown option: $arg" ;;
  esac
done

[[ $EUID -eq 0 ]] || die "Run as root: sudo bash install.sh"

# Resolve the unprivileged build user (the rustup toolchain owner). Normally the
# invoking sudo user; when invoked as bare root (e.g. a UI "Update" button, or
# `apexos-update` run as root) fall back to the owner of an existing clone so we
# never try to build as root (root has no rustup toolchain).
BUILD_USER="${SUDO_USER:-}"
if [[ -z "$BUILD_USER" || "$BUILD_USER" == "root" ]] && [[ -d /opt/ApexOS-RS ]]; then
  BUILD_USER=$(stat -c '%U' /opt/ApexOS-RS 2>/dev/null || echo "")
fi
[[ -n "$BUILD_USER" ]] || BUILD_USER=root
BUILD_HOME=$(getent passwd "$BUILD_USER" | cut -d: -f6)

# ── Interactive or unattended? ─────────────────────────────────────────────────
# `curl … | sudo bash` has no keyboard on stdin (it's the script pipe), so an
# interactive TUI there just renders a box that can never read a keypress and
# hangs the console in raw mode. The robust default: if stdin isn't a real
# terminal (or --yes was passed), run FULLY unattended — auto-detect + boot/USB
# file, no prompts. A real terminal (download-then-run) gets the TUI; --tui forces
# it even when piped (uses </dev/tty for the keyboard).
if ! $TUI_FORCE && { $YES || ! [ -t 0 ]; }; then
  YES=true
fi

# ── TUI helpers (whiptail with plain-text fallback) ────────────────────────────
HAVE_WHIPTAIL=false
if ! $YES; then
  if ! command -v whiptail &>/dev/null; then
    # Install whiptail silently — it's tiny and on every Debian mirror
    apt-get update -qq && apt-get install -y --no-install-recommends whiptail &>/dev/null && \
      HAVE_WHIPTAIL=true || true
  else
    HAVE_WHIPTAIL=true
  fi
fi

# All TUI calls route through these wrappers.
# whiptail draws on /dev/tty (unaffected by the exec-tee on fd1/fd2) AND reads the
# keyboard from /dev/tty — critical under `curl … | sudo bash`, where the script's
# stdin is the pipe, not the terminal. Without `</dev/tty` whiptail renders the box
# but can never read a keypress, leaving the console in raw mode (^[[A on arrows).
H=20; W=72   # default dialog height/width

# Show a message box. $1=title $2=body
tui_msg() {
  if $HAVE_WHIPTAIL; then
    whiptail --title "$1" --msgbox "$2" $H $W 3>&1 1>/dev/tty 2>&3 </dev/tty || true
  else
    hdr "$1"; echo -e "$2"; echo
  fi
}

# Ask yes/no. Returns 0=yes 1=no. $1=title $2=body
tui_yesno() {
  if $HAVE_WHIPTAIL; then
    whiptail --title "$1" --yesno "$2" $H $W 3>&1 1>/dev/tty 2>&3 </dev/tty; return $?
  else
    hdr "$1"; echo -e "$2"
    local reply; read -r reply </dev/tty
    [[ "${reply:-y}" =~ ^[Yy]$ ]] && return 0 || return 1
  fi
}

# Single-select menu. Echoes selected tag. $1=title $2=prompt $3...=tag desc pairs
tui_menu() {
  local title="$1" prompt="$2"; shift 2
  if $HAVE_WHIPTAIL; then
    local choice
    choice=$(whiptail --title "$title" --menu "$prompt" $H $W $(( ($# / 2) + 1 )) "$@" \
      3>&1 1>/dev/tty 2>&3 </dev/tty) || true
    echo "$choice"
  else
    hdr "$title"; echo -e "$prompt"
    local i=1
    while [[ $# -ge 2 ]]; do
      echo "  $i) $2 ($1)"; shift 2; ((i++))
    done
    local reply; read -r reply </dev/tty; echo "${reply:-1}"
  fi
}

# Multi-select checklist. Echoes space-separated quoted tags. $1=title $2=prompt $3...=tag desc state triples
tui_checklist() {
  local title="$1" prompt="$2"; shift 2
  if $HAVE_WHIPTAIL; then
    whiptail --title "$title" --checklist "$prompt" $H $W $(( ($# / 3) + 1 )) "$@" \
      3>&1 1>/dev/tty 2>&3 </dev/tty || true
  else
    hdr "$title"; echo -e "$prompt"
    # Print items, auto-accept all ON items
    local result=""
    while [[ $# -ge 3 ]]; do
      local tag="$1" desc="$2" state="$3"; shift 3
      echo "  [$( [[ "$state" == "ON" ]] && echo "x" || echo " " )] $desc ($tag)"
      [[ "$state" == "ON" ]] && result="$result \"$tag\""
    done
    echo "  (auto-accepting defaults)"
    echo "$result"
  fi
}

# Password/text input. Echoes entered value. $1=title $2=prompt $3=type(text|password)
tui_input() {
  local title="$1" prompt="$2" type="${3:-text}"
  if $HAVE_WHIPTAIL; then
    local flag="--inputbox"
    [[ "$type" == "password" ]] && flag="--passwordbox"
    whiptail --title "$title" $flag "$prompt" 10 $W "" \
      3>&1 1>/dev/tty 2>&3 </dev/tty || true
  else
    echo -e "${BOLD}  ?${NC} $prompt"
    if [[ "$type" == "password" ]]; then
      local val; read -rs val </dev/tty; echo; echo "$val"
    else
      local val; read -r val </dev/tty; echo "$val"
    fi
  fi
}

# ── Banner ─────────────────────────────────────────────────────────────────────
echo ""
echo -e "${CYAN}${BOLD}"
echo "  ██████╗ ███████╗       ██████╗ ███████╗"
echo "  ██╔══██╗██╔════╝      ██╔══██╗██╔════╝"
echo "  ███████║███████╗ ████╗ ██████╔╝███████╗"
echo "  ██╔══██║╚════██║       ██╔══██╗╚════██║"
echo "  ██║  ██║███████║       ██║  ██║███████║"
echo "  ╚═╝  ╚═╝╚══════╝       ╚═╝  ╚═╝╚══════╝"
echo -e "${NC}"
echo -e "${DIM}  Pure-Rust agent OS — Pi Zero 2W → Titan${NC}"
echo ""

# ── Hardware auto-detect ───────────────────────────────────────────────────────
ARCH=$(uname -m)
RAM_MB=$(awk '/MemTotal/ { printf "%d", $2/1024 }' /proc/meminfo)
IS_PI=false
PI_MODEL="Unknown"
if [[ -f /proc/device-tree/model ]]; then
  PI_MODEL=$(tr -d '\0' < /proc/device-tree/model 2>/dev/null || echo "Unknown")
  echo "$PI_MODEL" | grep -qi "raspberry" && IS_PI=true
fi

# Restore prior resolved choices first (so apexos-update is idempotent — it won't
# re-auto-detect and flip the deployment shape), THEN let a freshly-plugged boot/USB
# file override them, THEN auto-detect fills any remaining gaps below.
# Precedence: CLI flags > USB provisioning file > /etc/agentd/install.conf > auto.
load_persisted_config
load_boot_provisioning

if [[ "$TIER" == "auto" ]]; then
  if   (( RAM_MB <  768 )); then TIER="nano"
  elif (( RAM_MB < 2048 )); then TIER="micro"
  elif (( RAM_MB < 8192 )); then TIER="standard"
  else                           TIER="pro"
  fi
fi

if [[ "$MODE" == "auto" ]]; then
  if $IS_PI; then
    # Lite-OS vs Desktop-OS Pi: a Pi whose OS boots to a graphical session (or is
    # being installed from inside one) gets DESKTOP mode — a native window on the
    # DE, like an x86 desktop install. Kiosk on a desktop-OS Pi is not just the
    # wrong default, it's a broken one: the kiosk service needs DRM master, which
    # the running compositor already holds, so the two fight over the display.
    # Plenty of Pi 5s daily-drive as desktops now; APEX joins them as a window.
    # Lite-OS Pis (multi-user.target, no session) keep the classic kiosk default.
    if [[ "$(systemctl get-default 2>/dev/null)" == "graphical.target" ]] \
       || [[ -n "${WAYLAND_DISPLAY:-}" ]] || [[ -n "${DISPLAY:-}" ]]; then
      MODE="desktop"
    else
      MODE="kiosk"
    fi
  else
    MODE="headless"
  fi
fi

TIER_DESC=""
case "$TIER" in
  nano)     TIER_DESC="Nano — FTS5 search only, ~23 MB RSS (no embeddings)" ;;
  micro)    TIER_DESC="Micro — bge-small embeddings, ~275 MB RSS" ;;
  standard) TIER_DESC="Standard — bge-small + local 7–13B models via Ollama" ;;
  pro)      TIER_DESC="Pro — bge-small + 30–70B local models (GPU)" ;;
esac

# ── TUI: Install style — the first thing anyone sees ──────────────────────────
# "auto"   = detect everything, ask only for the API key (the one unavoidable step)
# "manual" = the full picker flow (mode / components / tier / keys)
STYLE="auto"
if ! $YES; then
  STYLE=$(tui_menu "ApexOS-RS  ·  Welcome aboard 🚀" \
"Found this device:

  $PI_MODEL
  $ARCH  ·  ${RAM_MB} MB RAM  ·  tier '$TIER'  ·  '$MODE' mode

How would you like to set it up?" \
    "auto"   "Automatic — recommended, I'll handle everything" \
    "manual" "Manual    — let me pick mode, components & tier")
  [[ -z "$STYLE" ]] && STYLE="auto"
fi
# (Sensor head defaults OFF globally — see NO_SENSOR default — so a boot-file
#  APEXOS_NO_SENSOR=false or the manual checklist can switch it on; nothing here
#  clobbers a provisioned choice.)

# ── TUI: Welcome detail (manual only) ─────────────────────────────────────────
if ! $YES && [[ "$STYLE" == "manual" ]]; then
  WELCOME_MSG="Welcome to the ApexOS-RS installer.

This will install the pure-Rust agent OS on your device:
  • agentd       — AI agent daemon + WebSocket gateway
  • cerebro-mcp  — cognitive memory ($(echo "$TIER_DESC" | cut -d— -f1 | xargs))
  • apexos-tools — system tool plugins
  • apexos-rs-ui — native Slint UI (kiosk KMS/DRM, or desktop winit window)

Detected device:
  Model : $PI_MODEL
  Arch  : $ARCH
  RAM   : ${RAM_MB} MB
  Tier  : $TIER_DESC
  Mode  : $MODE

The build takes ~8 min on Pi 5, ~2 min on x86.
Full log → $LOG"
  tui_msg "ApexOS-RS Installer" "$WELCOME_MSG"
fi

# ── TUI: Mode picker (manual only — auto keeps the detected mode) ─────────────
if ! $YES && [[ "$STYLE" == "manual" ]]; then
  MODE_CHOICE=$(tui_menu "Deployment Mode" \
    "How will you use this device?" \
    "kiosk"    "Kiosk    — dedicated HDMI display (Pi + monitor)" \
    "headless" "Headless — browser/mobile UI, no local display" \
    "desktop"  "Desktop  — shared monitor, native window (x86 / Mac / desktop-OS Pi)")
  [[ -n "$MODE_CHOICE" ]] && {
    MODE="$MODE_CHOICE"
    ! $NO_UI_CLI && [[ "$MODE" == "kiosk" || "$MODE" == "desktop" ]] && NO_UI=false
  }
fi
# Headless = no local UI. Desktop = build the UI but run it as a winit window in the
# user's session (app-menu + autostart launcher), NOT the KMS/DRM kiosk service.
# Slice-3e auth means it shows a login screen → no token plumbing needed in the launcher.
[[ "$MODE" == "headless" ]] && NO_UI=true
[[ "$MODE" == "desktop"  ]] && IS_DESKTOP=true
info "Mode: $MODE | Tier: $TIER | Arch: $ARCH"

# ── TUI: Addon checklist (manual only — auto uses sensible defaults) ──────────
if ! $YES && [[ "$STYLE" == "manual" ]]; then
  SENSOR_STATE="ON";  $NO_SENSOR      && SENSOR_STATE="OFF"
  API_STATE="ON";     $NO_CEREBRO_API && API_STATE="OFF"
  UI_STATE="ON";      $NO_UI          && UI_STATE="OFF"
  OCC_STATE="ON";     $NO_OCCIPITAL   && OCC_STATE="OFF"
  IMAG_STATE="OFF";   $NO_IMAGINARIUM || IMAG_STATE="ON"
  SONUS_STATE="OFF";  $NO_SONUS       || SONUS_STATE="ON"
  ADITUS_STATE="OFF"; $NO_ADITUS      || ADITUS_STATE="ON"
  ASTRO_STATE="OFF";  $NO_ASTRO       || ASTRO_STATE="ON"
  HADRON_STATE="OFF"; $NO_HADRON      || HADRON_STATE="ON"
  VOICE_STATE="OFF";  $NO_VOICE       || VOICE_STATE="ON"

  ADDONS=$(tui_checklist "Components" \
    "Select the components to install:\n(Space to toggle, Enter to confirm)" \
    "ui"          "apexos-rs-ui     Native Slint UI — kiosk display / desktop window" "$UI_STATE" \
    "cerebro"     "Cerebro API      REST dashboard + memory UI on :8765"        "$API_STATE" \
    "occipital"   "Web Cortex       web_search/fetch + semantic recall"         "$OCC_STATE" \
    "imaginarium" "Imaginarium      xAI Imagine image/video gen (paid key)"     "$IMAG_STATE" \
    "sonus"       "Sonus            Suno music generation (paid key)"           "$SONUS_STATE" \
    "aditus"      "Aditus           Third-party MCP/OpenAPI/skill airlock"      "$ADITUS_STATE" \
    "astro"       "ApexAstro        Autonomous sky surveillance & triage"       "$ASTRO_STATE" \
    "hadron"      "Hadron           4-ring cybernetic particle accelerator"     "$HADRON_STATE" \
    "sensor"      "Sensor Head      BME688 air quality + MLX90640 thermal cam"  "$SENSOR_STATE" \
    "voice"       "Voice            Wake-word + whisper transcription"          "$VOICE_STATE")

  # Parse whiptail checklist output (space-separated quoted tags)
  echo "$ADDONS" | grep -q '"ui"'          || NO_UI=true
  echo "$ADDONS" | grep -q '"cerebro"'     || NO_CEREBRO_API=true
  echo "$ADDONS" | grep -q '"occipital"'   && NO_OCCIPITAL=false || NO_OCCIPITAL=true
  echo "$ADDONS" | grep -q '"imaginarium"' && NO_IMAGINARIUM=false || NO_IMAGINARIUM=true
  echo "$ADDONS" | grep -q '"sonus"'       && NO_SONUS=false || NO_SONUS=true
  echo "$ADDONS" | grep -q '"aditus"'      && NO_ADITUS=false || NO_ADITUS=true
  echo "$ADDONS" | grep -q '"astro"'       && NO_ASTRO=false || NO_ASTRO=true
  echo "$ADDONS" | grep -q '"hadron"'      && NO_HADRON=false || NO_HADRON=true
  echo "$ADDONS" | grep -q '"sensor"'      && NO_SENSOR=false || NO_SENSOR=true
  echo "$ADDONS" | grep -q '"voice"'       && NO_VOICE=false  || NO_VOICE=true
fi

# ── API keys ──────────────────────────────────────────────────────────────────
# Priority: --api-key flag  >  key file on USB/SD-boot  >  manual TUI entry.
# The key is ~100 chars of "alien glyphs", so a pre-written file beats typing it.

# Convenience: pick up an ANTHROPIC_API_KEY already exported in the environment
# (eases onboarding for operators who keep their key in their shell). Best-effort:
# `sudo` resets the environment by default, so this only fires under a root shell,
# `sudo -E`, or a non-sudo run. A deliberate --api-key / boot-USB key still wins.
if [[ -z "$API_KEY" && -n "${ANTHROPIC_API_KEY:-}" ]]; then
  API_KEY="$ANTHROPIC_API_KEY"; API_KEY_SRC="environment (\$ANTHROPIC_API_KEY)"
  info "Found ANTHROPIC_API_KEY in the environment."
fi
[[ -z "$GEMINI_KEY"     && -n "${GEMINI_API_KEY:-}"     ]] && GEMINI_KEY="$GEMINI_API_KEY"
[[ -z "$GEMINI_KEY"     && -n "${GOOGLE_API_KEY:-}"     ]] && GEMINI_KEY="$GOOGLE_API_KEY"
[[ -z "$OPENROUTER_KEY" && -n "${OPENROUTER_API_KEY:-}" ]] && OPENROUTER_KEY="$OPENROUTER_API_KEY"
[[ -z "$XAI_KEY"        && -n "${XAI_API_KEY:-}"        ]] && XAI_KEY="$XAI_API_KEY"
[[ -z "$OPENAI_KEY"     && -n "${OAI_API_KEY:-}"        ]] && OPENAI_KEY="$OAI_API_KEY"
[[ -z "$OPENAI_KEY"     && -n "${OPENAI_API_KEY:-}"     ]] && OPENAI_KEY="$OPENAI_API_KEY"
[[ -z "$SEED_BACKEND"   && -n "${AGENTD_BACKEND:-}"     ]] && SEED_BACKEND="$AGENTD_BACKEND"
[[ -z "$SEED_MODEL"     && -n "${AGENTD_MODEL:-}"       ]] && SEED_MODEL="$AGENTD_MODEL"
[[ -z "$OLLAMA_HOST_URL" && -n "${AGENTD_OAI_BASE_URL:-}" ]] && OLLAMA_HOST_URL="$AGENTD_OAI_BASE_URL"
[[ -z "$OLLAMA_HOST_URL" && -n "${OLLAMA_HOST:-}"       ]] && OLLAMA_HOST_URL="$OLLAMA_HOST"

# A key from --api-key / the environment / a boot file is surfaced + live-verified
# here; a rejected one is cleared (interactive) so the picker below re-prompts.
finalize_key_check

if [[ -z "$API_KEY" && -z "$GEMINI_KEY" && -z "$OPENROUTER_KEY" && -z "$XAI_KEY" && -z "$OPENAI_KEY" ]]; then
  info "Looking for a key file (apexos.env) on USB / SD-boot media …"
  if find_key_file; then
    [[ -z "$API_KEY" && -n "$FOUND_ANTHROPIC" ]] && { API_KEY="$FOUND_ANTHROPIC"; API_KEY_SRC="boot/USB: ${FOUND_KEY_SRC}"; }
    [[ -z "$GEMINI_KEY"     && -n "$FOUND_GEMINI"     ]] && GEMINI_KEY="$FOUND_GEMINI"
    [[ -z "$OPENROUTER_KEY" && -n "$FOUND_OPENROUTER" ]] && OPENROUTER_KEY="$FOUND_OPENROUTER"
    [[ -z "$XAI_KEY"        && -n "$FOUND_XAI"        ]] && XAI_KEY="$FOUND_XAI"
    [[ -z "$OPENAI_KEY"     && -n "$FOUND_OAI"        ]] && OPENAI_KEY="$FOUND_OAI"
    [[ -z "$SEED_BACKEND"   && -n "$FOUND_BACKEND"    ]] && SEED_BACKEND="$FOUND_BACKEND"
    [[ -z "$SEED_MODEL"     && -n "$FOUND_MODEL"      ]] && SEED_MODEL="$FOUND_MODEL"
    [[ -z "$OLLAMA_HOST_URL" && -n "$FOUND_OAI_URL"   ]] && OLLAMA_HOST_URL="$FOUND_OAI_URL"
    ok "Loaded provisioning settings from ${FOUND_KEY_SRC}"
    finalize_key_check   # surface (masked) + live-verify Anthropic key if present
  else
    info "No key file found on removable media."
  fi
fi

# Still no provider key or explicit local backend and we can ask interactively.
if [[ -z "$API_KEY" && -z "$GEMINI_KEY" && -z "$OPENROUTER_KEY" && -z "$XAI_KEY" && -z "$OPENAI_KEY" && -z "$SEED_BACKEND" ]] && ! $YES; then
  while true; do
    KEYCHOICE=$(tui_menu "Inference Provider & API Key" \
"Choose how this ApexOS-RS node connects to an LLM brain.

Easiest path (no typing):
  1. On any PC/phone, create a text file named  apexos.env
  2. Add GEMINI_API_KEY=..., ANTHROPIC_API_KEY=..., OPENROUTER_API_KEY=...,
     XAI_API_KEY=..., or AGENTD_BACKEND=ollama|apexrouter
  3. Save to a USB stick or the SD card's boot partition and choose 'Scan again'." \
      "scan"       "Scan USB / SD-boot for apexos.env again" \
      "gemini"     "Enter Google Gemini API Key (native v1beta)" \
      "anthropic"  "Enter Anthropic API Key (sk-ant-...)" \
      "openrouter" "Enter OpenRouter API Key" \
      "local"      "Use local Ollama / ApexRouter (no cloud key needed)" \
      "skip"       "Skip — configure later in :8787 Settings or /etc/agentd/env" \
      "abort"      "Abort the install")
    case "$KEYCHOICE" in
      scan)
        if find_key_file; then
          [[ -n "$FOUND_ANTHROPIC" ]] && { API_KEY="$FOUND_ANTHROPIC"; API_KEY_SRC="boot/USB: ${FOUND_KEY_SRC}"; }
          [[ -z "$GEMINI_KEY"     && -n "$FOUND_GEMINI"     ]] && GEMINI_KEY="$FOUND_GEMINI"
          [[ -z "$OPENROUTER_KEY" && -n "$FOUND_OPENROUTER" ]] && OPENROUTER_KEY="$FOUND_OPENROUTER"
          [[ -z "$XAI_KEY"        && -n "$FOUND_XAI"        ]] && XAI_KEY="$FOUND_XAI"
          [[ -z "$OPENAI_KEY"     && -n "$FOUND_OAI"        ]] && OPENAI_KEY="$FOUND_OAI"
          [[ -z "$SEED_BACKEND"   && -n "$FOUND_BACKEND"    ]] && SEED_BACKEND="$FOUND_BACKEND"
          finalize_key_check
          [[ -n "${API_KEY}${GEMINI_KEY}${OPENROUTER_KEY}${XAI_KEY}${OPENAI_KEY}${SEED_BACKEND}" ]] && break
        else
          tui_msg "Nothing found" \
            "Still no apexos.env on any USB or SD-boot partition.\n\nCheck the filename and that the device is plugged in,\nthen try again."
        fi ;;
      gemini)
        GEMINI_KEY=$(tui_input "Google Gemini API Key" \
          "Paste or type your GEMINI_API_KEY (AIza...):" "password") || true
        [[ -n "$GEMINI_KEY" ]] && { SEED_BACKEND="gemini"; break; } ;;
      anthropic)
        API_KEY=$(tui_input "Anthropic API Key" \
          "Paste or type your key (sk-ant-...):" "password") || true
        API_KEY_SRC="typed by hand"
        finalize_key_check; [[ -n "$API_KEY" ]] && break ;;
      openrouter)
        OPENROUTER_KEY=$(tui_input "OpenRouter API Key" \
          "Paste or type your OpenRouter key:" "password") || true
        [[ -n "$OPENROUTER_KEY" ]] && { SEED_BACKEND="openrouter"; break; } ;;
      local)
        SEED_BACKEND="ollama"; break ;;
      skip)  break ;;
      abort) die "Install aborted — no provider configured." ;;
      *)     break ;;
    esac
  done
fi

# OpenRouter (optional) — manual mode only, and only if not already supplied.
if ! $YES && [[ "$STYLE" == "manual" && -z "$OPENROUTER_KEY" ]]; then
  OPENROUTER_KEY=$(tui_input "OpenRouter API Key (optional)" \
    "Enter your OpenRouter key for access to alternative models\n(GPT-4o, Gemini, Llama, etc.).\n\nLeave blank to skip." \
    "password") || true
fi

# ── TUI: Pre-build summary + confirm ─────────────────────────────────────────
if ! $YES; then
  ADDONS_LIST=""
  ! $NO_UI          && ADDONS_LIST+="  ✓ apexos-rs-ui  ($($IS_DESKTOP && echo 'desktop window' || echo 'KMS/DRM display'))\n"
  ! $NO_CEREBRO_API && ADDONS_LIST+="  ✓ cerebro-api   (REST dashboard :8765)\n"
  OCC_RECALL="FTS5 keyword recall"
  case "$TIER" in micro|standard|pro) OCC_RECALL="semantic recall (bge-small)" ;; esac
  ! $NO_OCCIPITAL   && ADDONS_LIST+="  ✓ occipital     (web cortex — $OCC_RECALL)\n"
  ! $NO_IMAGINARIUM && ADDONS_LIST+="  ✓ imaginarium   (Audio/Visual Forge Mk2, Craft & image/video studio)\n"
  ! $NO_SONUS       && ADDONS_LIST+="  ✓ sonus         (Suno music generation)\n"
  ! $NO_ADITUS      && ADDONS_LIST+="  ✓ aditus        (third-party MCP/OpenAPI/skill airlock)\n"
  ! $NO_ASTRO       && ADDONS_LIST+="  ✓ apex-astro    (autonomous astronomical discovery workbench)\n"
  ! $NO_HADRON      && ADDONS_LIST+="  ✓ hadron        (4-ring cybernetic particle accelerator)\n"
  ! $NO_SENSOR      && ADDONS_LIST+="  ✓ sensor-head   (BME688 + MLX90640)\n"
  ! $NO_VOICE       && ADDONS_LIST+="  ✓ voice         (whisper transcription)\n"
  KEY_STATUS=""
  [[ -n "$GEMINI_KEY" ]]     && KEY_STATUS+="Gemini key: set\n  "
  [[ -n "$API_KEY" ]]        && KEY_STATUS+="Anthropic key: set\n  "
  [[ -n "$OPENROUTER_KEY" ]] && KEY_STATUS+="OpenRouter key: set\n  "
  [[ -n "$XAI_KEY" ]]        && KEY_STATUS+="xAI key: set\n  "
  [[ -n "$OPENAI_KEY" ]]     && KEY_STATUS+="OpenAI/OAI key: set\n  "
  [[ -n "$SEED_BACKEND" ]]   && KEY_STATUS+="Backend: ${SEED_BACKEND}\n  "
  [[ -z "$KEY_STATUS" ]]     && KEY_STATUS="No cloud key set (configure later or use local Ollama/ApexRouter)"
  KEY_STATUS="${KEY_STATUS%$'\n  '}"

  CONFIRM_MSG="Ready to install ApexOS-RS:

  Device : $PI_MODEL ($ARCH)
  Tier   : $TIER_DESC
  Mode   : $MODE

Components:
  ✓ agentd + cerebro-mcp + apexos-tools (always)
${ADDONS_LIST}
API keys:
  ${KEY_STATUS}

Build time: ~8 min on Pi 5, ~2 min on x86
Log: $LOG

Proceed with installation?"

  tui_yesno "Confirm Installation" "$CONFIRM_MSG" || {
    echo "Installation cancelled."
    exit 0
  }
fi

# ── Repo ───────────────────────────────────────────────────────────────────────
hdr "Repository"

if [[ -z "$REPO_DIR" ]]; then
  REPO_DIR=/opt/ApexOS-RS
  ensure_bootstrap_deps          # git/curl/ca-certs must exist before we can clone
  # The clone runs as root (needs to write under /opt), but the build runs as
  # $BUILD_USER (the rustup toolchain owner). Cargo must write target/ + Cargo.lock,
  # so $BUILD_USER has to OWN the tree — otherwise: Permission denied (os error 13)
  # at .../target. Chown BEFORE pulling so an existing root-owned clone (left by a
  # prior run) can be updated as $BUILD_USER without git "dubious ownership".
  if [[ -d "$REPO_DIR/.git" ]]; then
    [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$REPO_DIR"
    info "Updating existing clone at $REPO_DIR …"
    GIT_RUN=(git -C "$REPO_DIR")
    [[ "$BUILD_USER" != "root" ]] && GIT_RUN=(sudo -u "$BUILD_USER" git -C "$REPO_DIR")
    "${GIT_RUN[@]}" checkout -- Cargo.lock 2>/dev/null || true
    "${GIT_RUN[@]}" pull --ff-only
  else
    info "Cloning ApexOS-RS …"
    git clone --depth=1 https://github.com/buckster123/ApexOS-RS "$REPO_DIR"
    [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$REPO_DIR"
  fi
fi
[[ -f "$REPO_DIR/Cargo.toml" ]] || die "Cargo.toml not found in $REPO_DIR"
ok "Repo at $REPO_DIR (owner: $(stat -c '%U' "$REPO_DIR"))"

# ── System deps ────────────────────────────────────────────────────────────────
hdr "System dependencies"

# ffmpeg (ffprobe + ffplay) — runtime dep for the audio tools + Audio Editor
# (/api/audio/* analyze/waveform/process) and Sonus playback (/api/sonus/play).
# avahi-daemon + avahi-utils — mesh discovery (mDNS): avahi-daemon advertises this
# node's _apexos._tcp service (see the service file dropped below) and avahi-utils
# provides avahi-browse, which agentd's discovery loop + /api/mesh/nodes shell out to.
# Both halves are mode-independent — a headless inference node still joins the mesh.
# jq: the self-update watchdog parses request.json/health.json with it (sed fallback
# exists, but jq makes the recovery path robust — see docs/self-update.md).
PKGS=(curl git pkg-config build-essential libssl-dev whiptail ffmpeg avahi-daemon avahi-utils jq)
if ! $NO_UI; then
  PKGS+=(libfontconfig1-dev libgbm-dev libegl-dev libudev-dev libinput-dev libxkbcommon-dev fonts-dejavu-core)
fi

apt-get update -qq
apt-get install -y --no-install-recommends "${PKGS[@]}" 2>&1 \
  | grep -E "(installed|upgraded|error)" || true
if ! $NO_UI; then
  apt-get install -y --no-install-recommends fonts-dejavu-mono >/dev/null 2>&1 || true
fi
ok "System packages installed"

# Camera eyes: USB/laptop webcams are captured via ffmpeg's V4L2 input (installed
# above). The Raspberry Pi CSI camera needs rpicam-apps (older name: libcamera-apps).
# Best-effort + separate from the main install so a generic Debian without the RPi
# package feed can't fail the whole run — APEX just falls back to a USB cam there.
if $IS_PI; then
  apt-get install -y --no-install-recommends rpicam-apps >/dev/null 2>&1 \
    || apt-get install -y --no-install-recommends libcamera-apps >/dev/null 2>&1 \
    || warn "rpicam-apps not installed — Pi CSI camera unavailable until 'apt install rpicam-apps'"
fi

# Sensor head (BME688 + MLX90640): provision the I2C prerequisite on a Pi when the
# sensor head was selected. The sensors live on the ARM I2C bus, read by an EXTERNAL
# SensorHead dashboard (not -RS itself — see the sensor-head gotcha in docs/gotchas.md), so
# here we only enable the bus + tools the dashboard needs. Pi-5 gotcha: `dtparam=
# i2c_arm=on` enables the controller but leaves NO /dev/i2c-* until the i2c-dev module
# loads (raspi-config's do_i2c adds both; a manual config.txt edit does not) — so we
# do both. Idempotent; needs a reboot to take effect. (Default installs skip this:
# NO_SENSOR defaults true.)
SENSOR_I2C_PROVISIONED=false
if $IS_PI && ! $NO_SENSOR; then
  I2C_CFG=/boot/firmware/config.txt; [[ -f "$I2C_CFG" ]] || I2C_CFG=/boot/config.txt
  if [[ -f "$I2C_CFG" ]]; then
    if grep -qE '^[[:space:]]*dtparam=i2c_arm=on' "$I2C_CFG"; then
      :                                                   # already enabled
    elif grep -qE '^[[:space:]]*#[[:space:]]*dtparam=i2c_arm=on' "$I2C_CFG"; then
      sed -i -E 's/^[[:space:]]*#[[:space:]]*dtparam=i2c_arm=on.*/dtparam=i2c_arm=on/' "$I2C_CFG"
    else
      printf '\n# ApexOS-RS: enable I2C for the SensorHead (BME688 + MLX90640)\ndtparam=i2c_arm=on\n' >> "$I2C_CFG"
    fi
    echo i2c-dev > /etc/modules-load.d/i2c-dev.conf      # load the bus driver at boot
    apt-get install -y --no-install-recommends i2c-tools >/dev/null 2>&1 || true
    SENSOR_I2C_PROVISIONED=true
    ok "I2C enabled for the SensorHead (reboot required to activate /dev/i2c-*)"
  else
    warn "Sensor head selected but no Pi config.txt found — enable I2C manually"
  fi
fi

# Mesh advertisement (mDNS): drop the _apexos._tcp service file so avahi-daemon
# advertises THIS node. Without it the node browses an empty mesh — nothing to find.
# avahi watches /etc/avahi/services live, so a reload (not restart) picks it up.
if systemctl list-unit-files avahi-daemon.service &>/dev/null; then
  mkdir -p /etc/avahi/services
  install -m 644 "$REPO_DIR/deploy/avahi/apexos-rs.service" /etc/avahi/services/apexos-rs.service
  systemctl enable --now avahi-daemon >/dev/null 2>&1 || true
  systemctl reload avahi-daemon >/dev/null 2>&1 \
    || systemctl restart avahi-daemon >/dev/null 2>&1 || true
  ok "Mesh advertisement registered (_apexos._tcp)"
else
  warn "avahi-daemon unavailable — this node won't appear on the mesh"
fi

# Monochrome emoji font for the native UI (📊 ☺ ツ render; the smiley/pictograph
# set too). ui-slint renders with femtovg, which can't rasterize colour-bitmap
# emoji fonts (outline glyphs only) — so we ship the OFL monochrome "Noto Emoji"
# and ui-slint rejects the colour font for its own process (see
# ensure_mono_emoji_fontconfig). Installed wherever fontconfig is present (kiosk +
# desktop); a bare headless node has nothing to render, so the skip is harmless.
if command -v fc-cache >/dev/null 2>&1; then
  install -d /usr/local/share/fonts/apexos-rs
  install -m 644 "$REPO_DIR/deploy/fonts/NotoEmoji-mono.ttf" \
    /usr/local/share/fonts/apexos-rs/NotoEmoji-mono.ttf
  fc-cache -f /usr/local/share/fonts/apexos-rs >/dev/null 2>&1 || true
  ok "Monochrome emoji font installed (native UI)"
fi

# ── Rust toolchain ─────────────────────────────────────────────────────────────
hdr "Rust toolchain"

CARGO="$BUILD_HOME/.cargo/bin/cargo"
if [[ ! -x "$CARGO" ]]; then
  info "Installing Rust for $BUILD_USER …"
  sudo -u "$BUILD_USER" bash -c \
    'curl -fsSL https://sh.rustup.rs | sh -s -- -y --no-modify-path' \
    2>&1 | grep -E "(stable|installed|error)" || true
fi
[[ -x "$CARGO" ]] || die "Rust install failed — cargo not found at $CARGO"
CARGO_VER=$(sudo -u "$BUILD_USER" "$CARGO" --version 2>/dev/null || echo "unknown")
ok "Rust: $CARGO_VER"

# ── User + groups ──────────────────────────────────────────────────────────────
hdr "User and permissions"

id agentd &>/dev/null || useradd -r -s /sbin/nologin -d /var/lib/agentd agentd

# Finding 11 uid split: tools workers are sibling units, not children of agentd.
# Shared group for workspace + /run/apexos sockets. Distinct uids so video
# does not leak onto run_command.
getent group apexos-workspace >/dev/null || groupadd -r apexos-workspace
for tu in apexos-tools apexos-net apexos-dev; do
  id "$tu" &>/dev/null \
    || useradd -r -s /sbin/nologin -d /var/lib/agentd/workspace "$tu"
  usermod -aG apexos-workspace "$tu" || true
done
usermod -aG apexos-workspace agentd || true
getent group video >/dev/null && usermod -aG video apexos-dev || true
getent group input >/dev/null && usermod -aG input apexos-dev || true
getent group gpio  >/dev/null && usermod -aG gpio  apexos-dev || true
getent group i2c   >/dev/null && usermod -aG i2c   apexos-dev || true

# audio: TTS (/api/speak) + Sonus playback (/api/sonus/play) open the ALSA device
# directly. video: camera eyes (camera_capture tool + /api/snapshot) read /dev/video*
# and the Pi CSI camera. Both are display-independent — a headless laptop/USB-cam node
# needs them too — so they are NOT gated behind the UI.
for grp in audio video dialout; do
  getent group "$grp" &>/dev/null && usermod -aG "$grp" agentd || true
done

if ! $NO_UI; then
  # render + input: KMS/DRM display only.
  for grp in render input; do
    getent group "$grp" &>/dev/null && usermod -aG "$grp" agentd || true
  done
elif $CEREBRO_VULKAN; then
  # Headless CubeCL Vulkan UMA node: grant /dev/dri/renderD* access without input.
  getent group render &>/dev/null && usermod -aG render agentd || true
fi

# Kiosk UI account (SA-13) — dedicated, nologin. Desktop/headless skip the unit.
if ! $NO_UI && ! $IS_DESKTOP; then
  getent group apexos-ui >/dev/null || groupadd -r apexos-ui
  id apexos-ui &>/dev/null \
    || useradd -r -s /sbin/nologin -d /var/lib/apexos-ui -g apexos-ui apexos-ui
  install -d -o apexos-ui -g apexos-ui -m 750 /var/lib/apexos-ui
  for grp in video render input tty; do
    getent group "$grp" &>/dev/null && usermod -aG "$grp" apexos-ui || true
  done
fi

mkdir -p /etc/agentd /var/lib/agentd/{workspace,events,ui,cerebro/models,update}
# Do not chown media/ — USB helpers require a root-owned mountpoint, and mounted
# FAT32/exFAT removable drives reject POSIX chown with EPERM. -xdev also ensures
# we never cross into any mounted filesystem under /var/lib/agentd.
find /var/lib/agentd -xdev \
  \( -path '/var/lib/agentd/workspace/media' -o -path '/var/lib/agentd/workspace/media/*' \) -prune \
  -o -exec chown -h agentd:agentd {} +
# Workspace is the only tree the tools users may write (2770 setgid).
chown agentd:apexos-workspace /var/lib/agentd/workspace
chmod 2770 /var/lib/agentd/workspace
install -d -o agentd -g apexos-workspace -m 2770 /var/lib/agentd/usb-eject
install -d -o agentd -g agentd -m 0700 /var/lib/agentd/usb-prep
install -d -o root -g root -m 0700 /var/lib/apexos-self-update
touch /var/lib/agentd/notifications.jsonl
chown agentd:apexos-workspace /var/lib/agentd/notifications.jsonl
chmod 660 /var/lib/agentd/notifications.jsonl
# Existing workspace files keep owner; flip group so the fs worker can write.
if [[ -d /var/lib/agentd/workspace ]]; then
  find /var/lib/agentd/workspace -xdev -mindepth 1 \( -path '/var/lib/agentd/workspace/media' -o -path '/var/lib/agentd/workspace/media/*' \) -prune -o -exec chgrp -h apexos-workspace {} + 2>/dev/null || true
  find /var/lib/agentd/workspace -xdev -mindepth 1 \( -path '/var/lib/agentd/workspace/media' -o -path '/var/lib/agentd/workspace/media/*' \) -prune -o -exec chmod g+rwX {} + 2>/dev/null || true
fi
install -d -o agentd -g apexos-workspace -m 2770 /var/lib/agentd/workspace/notes
# Self-update: the watchdog consumes ONLY /var/lib/agentd/update/agentd.staged
# (hard-coded). request.json must never carry a staged path.
# 751 = tools uids can traverse to workspace without listing .api_key (750 → CHDIR 200).
# /var/lib/agentd/cerebro is 0700 agentd:agentd so sibling tool uids cannot read cerebro.db (D4).
chmod 751 /var/lib/agentd
chmod 0700 /var/lib/agentd/cerebro
[[ -d /var/lib/agentd/cerebro/models ]] && chmod 0700 /var/lib/agentd/cerebro/models || true
ok "User and directories ready"

# ── polkit power rule ──────────────────────────────────────────────────────────
mkdir -p /etc/polkit-1/rules.d
cat > /etc/polkit-1/rules.d/49-agentd-power.rules << 'EOF'
polkit.addRule(function(action, subject) {
    if (subject.user == "agentd" &&
        (action.id == "org.freedesktop.login1.reboot" ||
         action.id == "org.freedesktop.login1.reboot-multiple-sessions" ||
         action.id == "org.freedesktop.login1.power-off" ||
         action.id == "org.freedesktop.login1.power-off-multiple-sessions")) {
        return polkit.Result.YES;
    }
});
EOF
systemctl try-restart polkit 2>/dev/null || true

# ── Build ──────────────────────────────────────────────────────────────────────
hdr "Building ApexOS-RS (this takes ~8 min on Pi 5, ~2 min on x86)"

cd "$REPO_DIR"

# --locked: build strictly against the committed Cargo.lock so cargo never rewrites
# it (which would dirty the deploy tree and break the next `git pull --ff-only`). A
# genuinely stale lock now fails loudly here instead of silently — commit the lock.
BUILD_ARGS="--release --workspace --locked"
if $NO_UI; then
  BUILD_ARGS+=" --exclude ui-slint"
  info "Skipping ui-slint (headless/desktop mode)"
fi

# Temporary build swap — on a low-RAM UI node, guarantee enough headroom that a capped
# rustc still can't be OOM-killed mid-compile. Created only if existing swap is thin, and
# torn down after the build (no persistent change). The EXIT trap covers the die/ERR paths.
BUILD_SWAP=""
remove_build_swap() {
  [[ -n "$BUILD_SWAP" ]] || return 0
  sudo swapoff "$BUILD_SWAP" 2>/dev/null || true
  sudo rm -f "$BUILD_SWAP" 2>/dev/null || true
  info "Removed temporary build swap ($BUILD_SWAP)"
  BUILD_SWAP=""
}
trap remove_build_swap EXIT
ensure_build_swap() {                                   # $1 = desired AVAILABLE non-zram headroom (KB; default 10 GiB)
  local need_kb=${1:-10485760} avail_ram_kb free_swap_kb have_kb deficit_kb sz_mb free_mb
  # Measure real AVAILABLE headroom against whatever is already taken:
  #   MemAvailable (/proc/meminfo) + free disk-backed swap (Size - Used in /proc/swaps).
  # Ignore /dev/zram*: zram lives inside the very RAM it relieves (~⅓–½ stays resident
  # as compressed pages), so counting zram under-sizes the file on 2–4 GB boards.
  avail_ram_kb=$(awk '/^MemAvailable:/{print $2}' /proc/meminfo 2>/dev/null || echo 0)
  free_swap_kb=$(awk '$1 !~ /^\/dev\/zram/ && NR > 1 {s += ($3 - $4)} END {print (s > 0 ? s : 0)}' /proc/swaps 2>/dev/null || echo 0)
  have_kb=$(( avail_ram_kb + free_swap_kb ))
  if [[ "$have_kb" -ge "$need_kb" ]]; then
    info "Available build headroom ($((have_kb / 1024)) MB = $((avail_ram_kb / 1024)) MB free RAM + $((free_swap_kb / 1024)) MB free disk swap) meets $((need_kb / 1024)) MB target"
    return 0
  fi
  # If a smaller temporary build swapfile is already active, tear it down cleanly before resizing.
  if [[ -n "$BUILD_SWAP" ]] || grep -q "^/var/tmp/apexos-build-swap[[:space:]]" /proc/swaps 2>/dev/null; then
    sudo swapoff /var/tmp/apexos-build-swap 2>/dev/null || true
    sudo rm -f /var/tmp/apexos-build-swap 2>/dev/null || true
    BUILD_SWAP=""
    avail_ram_kb=$(awk '/^MemAvailable:/{print $2}' /proc/meminfo 2>/dev/null || echo 0)
    free_swap_kb=$(awk '$1 !~ /^\/dev\/zram/ && NR > 1 {s += ($3 - $4)} END {print (s > 0 ? s : 0)}' /proc/swaps 2>/dev/null || echo 0)
    have_kb=$(( avail_ram_kb + free_swap_kb ))
    [[ "$have_kb" -ge "$need_kb" ]] && return 0
  fi
  deficit_kb=$(( need_kb - have_kb ))
  sz_mb=$(( (deficit_kb + 1023) / 1024 + 256 ))
  # Never fill the disk for swap: keep ≥2 GB free; under 512 MB of allocatable
  # swap isn't worth the disk pressure — skip and let the build take its chances.
  free_mb=$(df -Pm /var/tmp 2>/dev/null | awk 'NR==2{print $4}')
  if [[ -n "$free_mb" && "$sz_mb" -gt $(( free_mb - 2048 )) ]]; then
    sz_mb=$(( free_mb - 2048 ))
    if [[ "$sz_mb" -lt 512 ]]; then
      warn "Low disk on /var/tmp (${free_mb} MB free) — skipping build-swap top-up"
      return 0
    fi
    warn "Build swap capped to ${sz_mb} MB by free disk on /var/tmp"
  fi
  BUILD_SWAP="/var/tmp/apexos-build-swap"
  sudo rm -f "$BUILD_SWAP" 2>/dev/null || true
  warn "Adding ${sz_mb} MB temporary build swap ($BUILD_SWAP) so free RAM ($((avail_ram_kb / 1024)) MB) + disk swap reaches ~$((need_kb / 1024)) MB — removed when the build finishes"
  if ! sudo fallocate -l "${sz_mb}M" "$BUILD_SWAP" 2>/dev/null; then
    sudo dd if=/dev/zero of="$BUILD_SWAP" bs=1M count="$sz_mb" status=none 2>/dev/null \
      || { warn "Could not allocate build swap (low disk?) — continuing without it"; BUILD_SWAP=""; return 0; }
  fi
  sudo chmod 600 "$BUILD_SWAP" || true
  if ! sudo mkswap "$BUILD_SWAP" >/dev/null 2>&1 || ! sudo swapon "$BUILD_SWAP" 2>/dev/null; then
    warn "Could not enable build swap — continuing without it"
    sudo rm -f "$BUILD_SWAP" 2>/dev/null || true; BUILD_SWAP=""
  fi
}

# Low-memory build guard. The ui-slint compile (the single heaviest unit in the workspace)
# peaks well past available RAM on sub-4 GB / 4 GB boards — without 10 GiB of combined
# available RAM + disk swap, the kernel OOM-killer SIGKILLs rustc (signal 9). We bound peak
# compiler memory (-j1/-j2, opt-level 2, LTO off, codegen-units 16) AND top up temporary
# disk swap so available non-zram headroom hits 10 GiB (10485760 KB) against whatever is
# already taken (e.g. 5 GiB available -> grabs ~5.25 GiB swap -> ~10.25 GiB usable).
BUILD_HEADROOM_KB=10485760
BUILD_ENV=()
RAM_KB=$(awk '/^MemTotal:/{print $2}' /proc/meminfo 2>/dev/null || echo 0)
if [[ "$RAM_KB" -gt 0 && "$RAM_KB" -lt 6291456 ]] && { ! $NO_UI || [[ "$RAM_KB" -lt 4718592 ]]; }; then
  BUILD_JOBS=2
  [[ "$RAM_KB" -lt 4718592 ]] && BUILD_JOBS=1                          # ≤ 4 GiB (incl. headless Pis, M-23) → serialize
  warn "Low-RAM node ($((RAM_KB / 1024)) MB) — build capped: -j$BUILD_JOBS, opt-level 2, LTO off, 10 GiB headroom target"
  BUILD_ENV=(
    CARGO_BUILD_JOBS="$BUILD_JOBS"
    CARGO_PROFILE_RELEASE_OPT_LEVEL=2
    CARGO_PROFILE_RELEASE_LTO=off
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
  )
  ensure_build_swap "$BUILD_HEADROOM_KB"
else
  AVAIL_KB=$(awk '/^MemAvailable:/{print $2}' /proc/meminfo 2>/dev/null || echo 0)
  if ! $NO_UI && [[ "$AVAIL_KB" -gt 0 && "$AVAIL_KB" -lt "$BUILD_HEADROOM_KB" ]]; then
    ensure_build_swap "$BUILD_HEADROOM_KB"
  fi
fi

# Shared sibling build helper (H-26a, M-23): applies low-RAM bounds on 1-6 GB nodes,
# re-ensures 10 GiB available build headroom (even if remove_build_swap ran earlier),
# captures the real cargo exit status via PIPESTATUS[0] (never swallowed by grep || true),
# and verifies the target binary exists after a clean compile.
run_sibling_cargo_build() { # $1=label $2=grep_regex $3...=cargo args
  local label="$1" filter="$2"; shift 2
  local sib_env=("${BUILD_ENV[@]}")
  if [[ "$RAM_KB" -gt 0 && "$RAM_KB" -lt 6291456 ]]; then
    if [[ ${#sib_env[@]} -eq 0 ]]; then
      local sjobs=2
      [[ "$RAM_KB" -lt 4718592 ]] && sjobs=1
      sib_env=(
        CARGO_BUILD_JOBS="$sjobs"
        CARGO_PROFILE_RELEASE_OPT_LEVEL=2
        CARGO_PROFILE_RELEASE_LTO=off
        CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
      )
    fi
    ensure_build_swap "$BUILD_HEADROOM_KB"
  else
    local _sib_avail
    _sib_avail=$(awk '/^MemAvailable:/{print $2}' /proc/meminfo 2>/dev/null || echo 0)
    if [[ "$_sib_avail" -gt 0 && "$_sib_avail" -lt "$BUILD_HEADROOM_KB" ]]; then
      ensure_build_swap "$BUILD_HEADROOM_KB"
    fi
  fi
  local slog
  slog=$(mktemp "/tmp/apexos-${label}-build.XXXXXX.log")
  set +e
  sudo -u "$BUILD_USER" env "${sib_env[@]}" "$CARGO" "$@" 2>&1 \
    | tee "$slog" \
    | grep --line-buffered -E "$filter"
  local rc=${PIPESTATUS[0]}
  set -e
  if (( rc != 0 )) || grep -q "^error" "$slog"; then
    grep -E "(^error|signal: 9)" "$slog" | head -8 || true
    warn "$label cargo build failed (exit $rc) — see $slog"
    return 1
  fi
  rm -f "$slog"
  return 0
}

BUILD_LOG=$(mktemp /tmp/apexos-cargo-build.XXXXXX.log)
info "Build log → $BUILD_LOG"

set +e
sudo -u "$BUILD_USER" env "${BUILD_ENV[@]}" "$CARGO" build $BUILD_ARGS 2>&1 \
  | tee "$BUILD_LOG" \
  | grep --line-buffered -E "(^Compiling (agentd|apexos|ui-slint|apex)|Finished|^error)"
BUILD_RC=${PIPESTATUS[0]}
set -e

if (( BUILD_RC != 0 )) || grep -q "^error" "$BUILD_LOG"; then
  grep "^error" "$BUILD_LOG" | head -5 || true
  if grep -q "signal: 9" "$BUILD_LOG"; then
    warn "rustc was OOM-killed (signal 9) despite the low-RAM guard — the temporary build"
    warn "swap likely failed to allocate (check free disk on /var/tmp), or other load is"
    warn "competing for RAM (stop agentd and re-run)."
  fi
  die "Build failed (exit $BUILD_RC) — see $BUILD_LOG for full output"
fi

ok "Workspace build complete"
cp "$BUILD_LOG" "$LOG.build" 2>/dev/null || true

# ── Install binaries ───────────────────────────────────────────────────────────
hdr "Installing workspace binaries"

BIN_DIR="$REPO_DIR/target/release"

install_bin() {
  local name="$1" dest="${2:-/usr/local/bin/$1}"
  [[ -x "$BIN_DIR/$name" ]] || die "$name not found in $BIN_DIR — build may have failed"
  install -m 755 "$BIN_DIR/$name" "$dest"
  ok "$name → $dest ($(du -sh "$BIN_DIR/$name" | cut -f1))"
}

install_bin agentd
install_bin apexos-tools
install_bin apex-sensor-bridge
install_bin apexos-mesh-bridge
# Commissioning one-shot (PSK reader). Optional: the daemon is PSK-free.
if [[ -x "$BIN_DIR/apexos-brainstem-provision" ]]; then
  install_bin apexos-brainstem-provision
fi

# ── CerebroCortex-RS (mandatory cognitive memory substrate — D4, D5) ─────────
# Unbundled into its standalone sibling repo (github.com/buckster123/CerebroCortex-RS).
# Nano (512 MB) builds `--no-default-features` (lean ~23 MB FTS5 + flag-complex topology);
# Micro+ builds pure-Rust `cerebro-infer` (`embeddings`: Separated Q8_0 mmap SIMD +
# Micro-JEPA + Layer-5 + topology, plus optional `--features vulkan` CubeCL UMA).
# Mandatory core component: any clone/build/install failure aborts loudly via `die`.
hdr "CerebroCortex-RS (cognitive memory substrate)"
CEREBRO_DIR="$(dirname "$REPO_DIR")/CerebroCortex-RS"
CEREBRO_FEATURES=()
if [[ "$TIER" == "nano" ]]; then
  CEREBRO_FEATURES=(--no-default-features)
elif $CEREBRO_VULKAN; then
  CEREBRO_FEATURES=(--features vulkan)
fi
CEREBRO_PKGS=(-p cerebro-mcp -p cerebro-cli)
! $NO_CEREBRO_API && CEREBRO_PKGS+=(-p cerebro-api)

cerebro_provision() {
  ensure_bootstrap_deps
  if [[ -d "$CEREBRO_DIR/.git" ]]; then
    [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$CEREBRO_DIR"
    info "Updating CerebroCortex-RS clone at $CEREBRO_DIR …"
    local GIT_CC=(git -C "$CEREBRO_DIR")
    [[ "$BUILD_USER" != "root" ]] && GIT_CC=(sudo -u "$BUILD_USER" git -C "$CEREBRO_DIR")
    "${GIT_CC[@]}" checkout -- Cargo.lock 2>/dev/null || true
    "${GIT_CC[@]}" pull --ff-only || warn "CerebroCortex-RS git pull --ff-only skipped — building existing checkout"
  else
    info "Cloning CerebroCortex-RS …"
    git clone --depth=1 https://github.com/buckster123/CerebroCortex-RS "$CEREBRO_DIR" \
      || die "Failed to clone CerebroCortex-RS into $CEREBRO_DIR"
    [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$CEREBRO_DIR"
  fi

  local CC_BUILD_ENV=("${BUILD_ENV[@]}")
  if [[ "$RAM_KB" -gt 0 && "$RAM_KB" -lt 6291456 ]]; then
    if [[ ${#CC_BUILD_ENV[@]} -eq 0 ]]; then
      local cc_jobs=2
      [[ "$RAM_KB" -lt 4718592 ]] && cc_jobs=1
      warn "Low-RAM node ($((RAM_KB / 1024)) MB) — capping CerebroCortex-RS build (-j$cc_jobs, opt-level 2, LTO off)"
      CC_BUILD_ENV=(
        CARGO_BUILD_JOBS="$cc_jobs"
        CARGO_PROFILE_RELEASE_OPT_LEVEL=2
        CARGO_PROFILE_RELEASE_LTO=off
        CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
      )
    fi
    ensure_build_swap "$BUILD_HEADROOM_KB"
  fi

  local cc_log
  cc_log=$(mktemp /tmp/apexos-cerebro-build.XXXXXX.log)
  info "Building CerebroCortex-RS (${CEREBRO_PKGS[*]}${CEREBRO_FEATURES:+ ${CEREBRO_FEATURES[*]}}) → $cc_log"
  set +e
  sudo -u "$BUILD_USER" env "${CC_BUILD_ENV[@]}" "$CARGO" build --release \
    "${CEREBRO_PKGS[@]}" "${CEREBRO_FEATURES[@]}" --locked \
    --manifest-path "$CEREBRO_DIR/Cargo.toml" 2>&1 \
    | tee "$cc_log" \
    | grep --line-buffered -E "(^[[:space:]]*Compiling cerebro|Finished|^error)"
  local cc_rc=${PIPESTATUS[0]}
  set -e
  if (( cc_rc != 0 )) || grep -q "^error" "$cc_log"; then
    grep -E "(^error|signal: 9)" "$cc_log" | head -10 || true
    die "CerebroCortex-RS build failed (exit $cc_rc) — see $cc_log"
  fi

  local cc_bin="$CEREBRO_DIR/target/release"
  local b
  local required_bins=(cerebro-mcp cerebro)
  ! $NO_CEREBRO_API && required_bins+=(cerebro-api)
  for b in "${required_bins[@]}"; do
    [[ -x "$cc_bin/$b" ]] || die "$b missing from $cc_bin after CerebroCortex-RS build"
    install -m 755 "$cc_bin/$b" "/usr/local/bin/$b"
    ok "$b → /usr/local/bin/$b ($(du -sh "$cc_bin/$b" | cut -f1))"
  done
  install -d -o agentd -g agentd -m 0700 /var/lib/agentd/cerebro
  chmod 0700 /var/lib/agentd/cerebro
  if [[ "$TIER" != "nano" ]]; then
    install -d -o agentd -g agentd -m 0700 /var/lib/agentd/cerebro/models
    chmod 0700 /var/lib/agentd/cerebro/models
  fi
}
cerebro_provision
remove_build_swap

if ! $NO_UI; then
  install_bin ui-slint
  install -m 755 "$BIN_DIR/ui-slint" /usr/local/bin/apexos-rs-ui
  ok "apexos-rs-ui → /usr/local/bin/apexos-rs-ui"
  if $IS_DESKTOP; then
    # Desktop mode: a winit window in the user's session (app menu + autostart),
    # NOT the KMS kiosk service. The same binary, launched differently. Both
    # launcher writes are best-effort — the binary is already installed, so a
    # launcher hiccup shouldn't abort the whole install.
    install -Dm 644 "$REPO_DIR/deploy/apexos-rs-ui.desktop" /usr/share/applications/apexos-rs-ui.desktop \
      && ok "Desktop launcher → app menu (ApexOS-RS)" \
      || warn "Could not install the app-menu launcher — launch /usr/local/bin/apexos-rs-ui manually"
    DESK_HOME=$(getent passwd "$BUILD_USER" 2>/dev/null | cut -d: -f6)
    if [[ -n "$DESK_HOME" && -d "$DESK_HOME" && "$BUILD_USER" != "root" ]]; then
      if install -Dm 644 "$REPO_DIR/deploy/apexos-rs-ui.desktop" \
           "$DESK_HOME/.config/autostart/apexos-rs-ui.desktop"; then
        chown -hR "$BUILD_USER":"$BUILD_USER" "$DESK_HOME/.config/autostart" 2>/dev/null || true
        ok "Autostart for $BUILD_USER (rm ~/.config/autostart/apexos-rs-ui.desktop to disable)"
      fi
    fi
  fi
fi

# ── Web UI (browser + PWA) ────────────────────────────────────────────────────
# The browser + mobile-PWA frontend agentd serves at http://<node>:8787/ — login
# (3e session-token auth), streaming chat, tool cards + inline approvals. -RS owns
# this now: a fresh, lean, installable PWA (NOT the legacy ../ApexOS web app).
# Deployed to AGENTD_UI (/var/lib/agentd/ui) on EVERY node, headless included — on a
# headless node it's the *only* human interface. Copy-always (these are -RS-owned
# static assets, like a binary, not seed-if-absent config), so an apexos-update
# refreshes the web client too.
hdr "Installing web UI (browser + PWA)"
WEB_DST=/var/lib/agentd/ui
if [[ -d "$REPO_DIR/web" ]]; then
  for f in index.html style.css app.js sw.js manifest.json icon.svg; do
    [[ -f "$REPO_DIR/web/$f" ]] && install -Dm 644 "$REPO_DIR/web/$f" "$WEB_DST/$f"
  done
  if [[ -d "$REPO_DIR/web/lib" ]]; then
    install -d -m 755 "$WEB_DST/lib"
    for lf in "$REPO_DIR/web/lib"/*.js "$REPO_DIR/web/lib"/*.css; do
      [[ -f "$lf" ]] && install -Dm 644 "$lf" "$WEB_DST/lib/$(basename "$lf")"
    done
  fi
  chown -hR agentd:agentd "$WEB_DST" 2>/dev/null || true
  ok "Web UI → $WEB_DST (open http://<node>:8787/ — log in with your profile)"
else
  warn "web/ not found in repo — browser/PWA UI not installed"
fi

# ── USB exo-workspace (removable portable workspace) ──────────────────────────────
# A USB stick prepared as an ApexOS exo-workspace (filesystem LABEL APEX-*, see
# docs/usb-workspace.md) is claimed on plug and own-mounted UNDER the agent workspace
# at <workspace>/media/<label>, so the agent + Explorer + desktop apps reach it.
# Marker-gated: ONLY APEX-* sticks are claimed — every other USB is left to the DE
# (desktop) / ignored (kiosk), so this is safe on a daily-driver laptop. Uniform
# across modes. Provisioned on every node; harmless where no exo-stick is ever used.
hdr "Installing USB exo-workspace support"
if [[ -d "$REPO_DIR/deploy/usb" ]]; then
  # Helper scripts (all root-run by the systemd units — never via sudo).
  install -Dm 644 "$REPO_DIR/deploy/usb/usb-confine.sh"        /usr/local/lib/apexos/usb-confine.sh
  install -Dm 755 "$REPO_DIR/deploy/usb/usb-mount"             /usr/local/lib/apexos/usb-mount
  install -Dm 755 "$REPO_DIR/deploy/usb/usb-umount"            /usr/local/lib/apexos/usb-umount
  install -Dm 755 "$REPO_DIR/deploy/usb/usb-eject-drain"       /usr/local/lib/apexos/usb-eject-drain
  install -Dm 755 "$REPO_DIR/deploy/usb/usb-prep"              /usr/local/lib/apexos/usb-prep
  install -Dm 755 "$REPO_DIR/deploy/usb/usb-prep-drain"        /usr/local/lib/apexos/usb-prep-drain
  install -Dm 755 "$REPO_DIR/deploy/usb/apexos-workspace-init" /usr/local/bin/apexos-workspace-init
  # Relabel tools for "Use this drive" (exFAT preferred; FAT fallback). Best-effort.
  apt-get install -y --no-install-recommends exfatprogs dosfstools >/dev/null 2>&1 || true
  # udev rule (claim APEX-* sticks + defer udisks) + the templated mount service.
  install -Dm 644 "$REPO_DIR/deploy/udev/99-apexos-usb.rules"  /etc/udev/rules.d/99-apexos-usb.rules
  install -Dm 644 "$REPO_DIR/deploy/systemd/apexos-usb-mount@.service" /etc/systemd/system/apexos-usb-mount@.service
  # UI/agent eject = privilege separation, NOT sudo: agentd runs NoNewPrivileges=true so
  # the kernel blocks setuid sudo. Instead it drops an APEX-<label> request file into the
  # (agentd-owned) eject dir; the path unit fires the root drain service that umounts it.
  install -Dm 644 "$REPO_DIR/deploy/systemd/apexos-usb-eject.path"    /etc/systemd/system/apexos-usb-eject.path
  install -Dm 644 "$REPO_DIR/deploy/systemd/apexos-usb-eject.service" /etc/systemd/system/apexos-usb-eject.service
  # "Use this drive" prep = the same privilege-separated pattern: agentd drops a *.req file,
  # the root drain runs usb-prep (which re-validates the device — USB, never a system disk).
  install -Dm 644 "$REPO_DIR/deploy/systemd/apexos-usb-prep.path"     /etc/systemd/system/apexos-usb-prep.path
  install -Dm 644 "$REPO_DIR/deploy/systemd/apexos-usb-prep.service"  /etc/systemd/system/apexos-usb-prep.service
  # The old sudoers drop-in is now dead (sudo can't escalate under NoNewPrivileges) — remove it.
  rm -f /etc/sudoers.d/apexos-usb
  # media/ is the root helper's mount parent — root-owned so agentd cannot
  # replace it (or an APEX-* child) with a symlink the helpers would follow.
  # Request dirs stay agentd-owned (the daemon only drops files there).
  _media=/var/lib/agentd/workspace/media
  if [[ -L "$_media" ]]; then
    rm -f "$_media"
  fi
  install -d -o root -g root -m 0755 "$_media"
  chown root:root "$_media"
  chmod 0755 "$_media"
  if [[ -L "$_media/.apexos-media" ]]; then
    rm -f "$_media/.apexos-media"
  fi
  install -o root -g root -m 0444 /dev/null "$_media/.apexos-media"
  # Reclaim leftover unmounted APEX-* dirs; drop planted symlinks. Never
  # recurse into a live mount (that would chown the stick).
  for _d in "$_media"/APEX-*; do
    [[ -e "$_d" || -L "$_d" ]] || continue
    if [[ -L "$_d" ]]; then
      rm -f "$_d"
    elif [[ -d "$_d" ]] && ! mountpoint -q "$_d" 2>/dev/null; then
      chown root:root "$_d"
      chmod 0755 "$_d"
    fi
  done
  # Keep 2770 agentd:apexos-workspace on usb-eject so apexos-tools-fs can drop eject
  # markers (H-25), while usb-prep stays 0700 agentd:agentd (Owner gateway only).
  install -d -o agentd -g apexos-workspace -m 2770 /var/lib/agentd/usb-eject
  chown agentd:apexos-workspace /var/lib/agentd/usb-eject
  chmod 2770 /var/lib/agentd/usb-eject
  install -d -o agentd -g agentd -m 0700 /var/lib/agentd/usb-prep
  chown agentd:agentd /var/lib/agentd/usb-prep
  chmod 0700 /var/lib/agentd/usb-prep
  systemctl daemon-reload >/dev/null 2>&1 || true
  udevadm control --reload >/dev/null 2>&1 || true
  # Arm the eject + prep watchers now (idempotent on re-runs); the dirs above must exist first.
  systemctl enable --now apexos-usb-eject.path >/dev/null 2>&1 || true
  systemctl enable --now apexos-usb-prep.path  >/dev/null 2>&1 || true
  ok "USB exo-workspace ready (or use the Explorer 'Use this drive' button on a plugged stick)"
else
  warn "deploy/usb not found — USB exo-workspace support not installed"
fi

# ── Occipital (web reading cortex) ───────────────────────────────────────────────
# The agent's reading cortex — web_search / web_fetch / web_recall / web_save /
# web_forget — lives in a SEPARATE sibling repo (github.com/buckster123/Occipital-RS),
# NOT a workspace member, so the build above doesn't produce it. Clone + build + deploy
# occipital-mcp alongside the workspace binaries (the plugin block is enabled in the
# Config section below, only on success). Default ON; skip with --no-occipital.
# Tier split mirrors cerebro's: Micro+ build `--features embeddings` for bge-small
# semantic recall (web_recall by meaning); Nano stays FTS5 keyword recall (no ONNX).
# Best-effort: a clone/build failure WARNS and continues — occipital is an enhancement,
# not core (agentd runs fine without it), and apexos-update retries next run.
if ! $NO_OCCIPITAL; then
  hdr "Occipital (web reading cortex)"
  OCCIPITAL_DIR="$(dirname "$REPO_DIR")/Occipital-RS"   # sibling of the ApexOS-RS clone
  case "$TIER" in
    micro|standard|pro) OCC_FEATURES="--features embeddings" ;;   # semantic recall
    *)                  OCC_FEATURES="" ;;                        # nano → FTS5 only
  esac

  occipital_provision() {
    ensure_bootstrap_deps
    if [[ -d "$OCCIPITAL_DIR/.git" ]]; then
      [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$OCCIPITAL_DIR"
      info "Updating Occipital-RS clone at $OCCIPITAL_DIR …"
      local GIT_OCC=(git -C "$OCCIPITAL_DIR")
      [[ "$BUILD_USER" != "root" ]] && GIT_OCC=(sudo -u "$BUILD_USER" git -C "$OCCIPITAL_DIR")
      "${GIT_OCC[@]}" checkout -- Cargo.lock 2>/dev/null || true
      "${GIT_OCC[@]}" pull --ff-only || warn "Occipital-RS git pull --ff-only skipped — building existing checkout"
    else
      info "Cloning Occipital-RS …"
      git clone --depth=1 https://github.com/buckster123/Occipital-RS "$OCCIPITAL_DIR" || return 1
      [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$OCCIPITAL_DIR"
    fi
    info "Building occipital-mcp${OCC_FEATURES:+ ($OCC_FEATURES)} …"
    local occ_args=(build --release -p occipital-mcp)
    [[ -n "$OCC_FEATURES" ]] && occ_args+=(--features embeddings)
    occ_args+=(--manifest-path "$OCCIPITAL_DIR/Cargo.toml")
    run_sibling_cargo_build "occipital" "(^[[:space:]]*Compiling occipital|Finished|^error)" "${occ_args[@]}" || return 1
    [[ -x "$OCCIPITAL_DIR/target/release/occipital-mcp" ]] \
      || { warn "occipital-mcp build produced no binary"; return 1; }
    install -m 755 "$OCCIPITAL_DIR/target/release/occipital-mcp" /usr/local/bin/occipital-mcp
    install -d -o agentd -g agentd /var/lib/agentd/occipital
    [[ -n "$OCC_FEATURES" ]] && install -d -o agentd -g agentd /var/lib/agentd/occipital/models
    ok "occipital-mcp → /usr/local/bin/occipital-mcp ($([[ -n "$OCC_FEATURES" ]] && echo 'semantic recall' || echo 'FTS5 keyword recall'))"
    return 0
  }

  if occipital_provision; then
    OCCIPITAL_INSTALLED=true
  else
    warn "Occipital not installed — agentd runs without the web cortex; apexos-update retries"
  fi
fi

# ── Voice (Kokoro TTS sidecar) ────────────────────────────────────────────────
# apex-tts: the Kokoro-82M neural voice that replaces robotic piper for /api/speak.
# A workspace-EXCLUDED crate (its own Cargo.lock pins a different ort rc than
# cerebro's fastembed — see tools/crates/apex-tts/Cargo.toml), so it's built
# separately here, like occipital. Voice is opt-in (default OFF): the TUI add-on,
# a boot/USB APEXOS_VOICE=1, or --voice. Best-effort — a build/download failure
# WARNS and continues; /api/speak then falls back to espeak-ng, so the node still
# talks. This is what finally makes the long-inert --no-voice/voice flag *do* something.
VOICE_INSTALLED=false; STT_INSTALLED=false
if ! $NO_VOICE; then
  hdr "Voice (Kokoro TTS)"
  KOKORO_DIR=/var/lib/agentd/kokoro
  KOKORO_MODEL_URL="${KOKORO_MODEL_URL:-https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/kokoro-v1.0.int8.onnx}"
  KOKORO_VOICES_URL="${KOKORO_VOICES_URL:-https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/voices-v1.0.bin}"

  voice_provision() {
    ensure_bootstrap_deps                              # git/curl/ca-certs (idempotent)
    # espeak-ng is BOTH Kokoro's phonemizer (apex-tts shells it) and the final
    # /api/speak fallback — needed either way.
    apt-get install -y --no-install-recommends espeak-ng >/dev/null 2>&1 \
      || warn "espeak-ng install failed — Kokoro phonemization + the TTS fallback need it"

    info "Building apex-tts (Kokoro sidecar; pulls onnxruntime — first build is heavy) …"
    run_sibling_cargo_build "apex-tts" "(^[[:space:]]*Compiling (apex-tts|tts-rs|ort)|Finished|^error)" \
      build --release --manifest-path "$REPO_DIR/tools/crates/apex-tts/Cargo.toml" || return 1
    local bin="$REPO_DIR/tools/crates/apex-tts/target/release/apex-tts"
    [[ -x "$bin" ]] || { warn "apex-tts build produced no binary"; return 1; }
    install -m 755 "$bin" /usr/local/bin/apex-tts
    install -d -o agentd -g agentd "$KOKORO_DIR"

    # Fetch the int8 model (~92MB) + voices (~28MB) if absent (idempotent; atomic via .tmp).
    local onnx="$KOKORO_DIR/kokoro-v1.0.int8.onnx" voices="$KOKORO_DIR/voices-v1.0.bin"
    if [[ ! -f "$onnx" ]]; then
      info "Downloading Kokoro model (~92MB) …"
      curl -fSL --retry 3 -o "$onnx.tmp" "$KOKORO_MODEL_URL" \
        && mv "$onnx.tmp" "$onnx" || { rm -f "$onnx.tmp"; warn "Kokoro model download failed"; return 1; }
    fi
    if [[ ! -f "$voices" ]]; then
      info "Downloading Kokoro voices (~28MB) …"
      curl -fSL --retry 3 -o "$voices.tmp" "$KOKORO_VOICES_URL" \
        && mv "$voices.tmp" "$voices" || { rm -f "$voices.tmp"; warn "Kokoro voices download failed"; return 1; }
    fi
    chown -hR agentd:agentd "$KOKORO_DIR" 2>/dev/null || true
    ok "apex-tts → /usr/local/bin/apex-tts (Kokoro model in $KOKORO_DIR)"
    return 0
  }

  if voice_provision; then
    VOICE_INSTALLED=true
  else
    warn "Voice not installed — /api/speak uses espeak-ng; apexos-update retries"
  fi

  # Local STT (apex-stt Whisper sidecar) — independent of the TTS build above, so a
  # failure of one doesn't sink the other. whisper.cpp has no ort, so its excluded
  # workspace is purely for build isolation + a resident model.
  WHISPER_DIR=/var/lib/agentd/whisper
  WHISPER_GGML_URL="${WHISPER_GGML_URL:-https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en.bin}"

  stt_provision() {
    info "Building apex-stt (Whisper sidecar; compiles whisper.cpp — heavy first build) …"
    run_sibling_cargo_build "apex-stt" "(^[[:space:]]*Compiling (apex-stt|whisper-rs)|Finished|^error)" \
      build --release --manifest-path "$REPO_DIR/tools/crates/apex-stt/Cargo.toml" || return 1
    local bin="$REPO_DIR/tools/crates/apex-stt/target/release/apex-stt"
    [[ -x "$bin" ]] || { warn "apex-stt build produced no binary"; return 1; }
    install -m 755 "$bin" /usr/local/bin/apex-stt
    install -d -o agentd -g agentd "$WHISPER_DIR"

    # Fetch the ggml model (base.en ~148MB) if absent (idempotent; atomic via .tmp).
    local model="$WHISPER_DIR/ggml-base.en.bin"
    if [[ ! -f "$model" ]]; then
      info "Downloading Whisper model (base.en, ~148MB) …"
      curl -fSL --retry 3 -o "$model.tmp" "$WHISPER_GGML_URL" \
        && mv "$model.tmp" "$model" || { rm -f "$model.tmp"; warn "Whisper model download failed"; return 1; }
    fi
    chown -hR agentd:agentd "$WHISPER_DIR" 2>/dev/null || true
    ok "apex-stt → /usr/local/bin/apex-stt (Whisper model in $WHISPER_DIR)"
    return 0
  }

  if stt_provision; then
    STT_INSTALLED=true
  else
    warn "Local STT not installed — /api/transcribe needs whisper-cpp or cloud STT; apexos-update retries"
  fi
fi

# ── Imaginarium (Audio/Visual Forge Mk2, Craft & media studio node) ──────────
# Imaginarium-RS is a standalone sibling repo (github.com/buckster123/Imaginarium-RS):
# one fat-node daemon (`imaginarium serve`, loopback :8791) powers $0 local Audio Forge
# Mk2 (20 pure-Rust synths + signalsmith-stretch + MIR), Visual Forge Mk2 (headless
# wgpu 30 Vulkan via Pi 4/5 Broadcom V3DV / Mesa lavapipe), Craft (ffmpeg/Blender/SVG),
# Tier-0 Video QA & LAN Screening Room, plus optional BYOK cloud media providers.
# agentd registers the same binary as an MCP plugin in PROXY mode, and ui-slint speaks
# the same HTTP contract — one shared library & jobs DB. KEY ISOLATION IS STRUCTURAL:
# upstream cloud keys live ONLY in /etc/imaginarium/env (0600 root:root); agentd, the
# MCP child and the UI hold only the minted IMAGINARIUM_TOKEN.
if ! $NO_IMAGINARIUM; then
  hdr "Imaginarium (Audio/Visual Forge, Craft & media studio)"
  IMAGINARIUM_DIR="$(dirname "$REPO_DIR")/Imaginarium-RS"   # sibling of the ApexOS-RS clone

  imaginarium_provision() {
    ensure_bootstrap_deps
    # signalsmith-stretch v0.1.3 (Audio Forge sample/time-stretch DSP) runs bindgen in
    # build.rs, which loads libclang.so (absent on Raspberry Pi OS Lite by default).
    info "Ensuring Imaginarium build & Vulkan runtime dependencies (libclang-dev, mesa-vulkan-drivers) …"
    if ! apt-get install -y --no-install-recommends libclang-dev >/dev/null 2>&1; then
      apt-get update -qq >/dev/null 2>&1 || true
      apt-get install -y --no-install-recommends libclang-dev >/dev/null 2>&1 \
        || { warn "libclang-dev install failed — required by signalsmith-stretch (bindgen)"; return 1; }
    fi
    # Broadcom V3DV hardware Vulkan on Pi 4/5 + Mesa lavapipe CPU Vulkan fallback so
    # headless wgpu 30 Visual Forge Mk2 renders shaders alongside KMS apexos-rs-ui.
    apt-get install -y --no-install-recommends mesa-vulkan-drivers libvulkan1 >/dev/null 2>&1 \
      || warn "mesa-vulkan-drivers install skipped — Visual Forge wgpu needs a Vulkan ICD (V3DV or lavapipe)"

    if [[ -d "$IMAGINARIUM_DIR/.git" ]]; then
      [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$IMAGINARIUM_DIR"
      info "Updating Imaginarium-RS clone at $IMAGINARIUM_DIR …"
      local GIT_IMAG=(git -C "$IMAGINARIUM_DIR")
      [[ "$BUILD_USER" != "root" ]] && GIT_IMAG=(sudo -u "$BUILD_USER" git -C "$IMAGINARIUM_DIR")
      "${GIT_IMAG[@]}" checkout -- Cargo.lock 2>/dev/null || true
      "${GIT_IMAG[@]}" pull --ff-only || warn "Imaginarium-RS git pull --ff-only skipped — building existing checkout"
    else
      info "Cloning Imaginarium-RS …"
      git clone --depth=1 https://github.com/buckster123/Imaginarium-RS "$IMAGINARIUM_DIR" || return 1
      [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$IMAGINARIUM_DIR"
    fi
    info "Building imaginarium (headless CLI — the slint app is not built) …"
    run_sibling_cargo_build "imaginarium" "(^[[:space:]]*Compiling imaginarium|Finished|^error)" \
      build --release -p imaginarium-cli --manifest-path "$IMAGINARIUM_DIR/Cargo.toml" || return 1
    [[ -x "$IMAGINARIUM_DIR/target/release/imaginarium" ]] \
      || { warn "imaginarium build produced no binary"; return 1; }
    install -m 755 "$IMAGINARIUM_DIR/target/release/imaginarium" /usr/local/bin/imaginarium

    # Dedicated system user + data home — the daemon (and upstream keys) never run
    # as the agentd user. Library, jobs DB, and Mesa Vulkan shader caches live here.
    id -u imaginarium &>/dev/null \
      || useradd --system --home /var/lib/imaginarium --shell /usr/sbin/nologin imaginarium
    install -d -o imaginarium -g imaginarium /var/lib/imaginarium
    install -d -o imaginarium -g imaginarium /var/lib/imaginarium/cache

    # ffmpeg powers video-craft & Visual Forge MP4 renders — best-effort.
    apt-get install -y --no-install-recommends ffmpeg >/dev/null 2>&1 \
      || warn "ffmpeg install failed — video craft renders need it"

    # /etc/imaginarium/env — the ONE file that ever holds upstream cloud keys. 0600
    # root:root; systemd (pid 1) reads it for the unit, the daemon runs unprivileged.
    # The node LAN token is minted here once (never overwritten) and mirrored into
    # /etc/agentd/env below so the MCP proxy + UI can authenticate.
    install -d /etc/imaginarium
    if [[ ! -f "$IMAG_ENV" ]]; then
      local _itok
      _itok=$(openssl rand -hex 24 2>/dev/null || true)
      [[ -n "$_itok" ]] || _itok=$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')
      {
        echo "# Imaginarium node env — upstream API keys live HERE and only here."
        echo "# agentd / the MCP proxy / the UI never see them; they use IMAGINARIUM_TOKEN."
        echo "# Audio Forge Mk2, Visual Forge Mk2, Craft, Video QA & Screening Room run"
        echo "# locally with zero cloud keys; add optional keys below + restart imaginarium:"
        echo "IMAGINARIUM_TOKEN=${_itok}"
        echo "XAI_API_KEY="
        echo "# GEMINI_API_KEY="
        echo "# FAL_KEY="
      } > "$IMAG_ENV"
      chmod 600 "$IMAG_ENV"; chown root:root "$IMAG_ENV"
      ok "IMAGINARIUM_TOKEN generated → $IMAG_ENV"
    elif ! grep -q "^IMAGINARIUM_TOKEN=" "$IMAG_ENV" 2>/dev/null; then
      local _itok
      _itok=$(openssl rand -hex 24 2>/dev/null || true)
      [[ -n "$_itok" ]] || _itok=$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')
      echo "IMAGINARIUM_TOKEN=${_itok}" >> "$IMAG_ENV"
      ok "IMAGINARIUM_TOKEN generated → $IMAG_ENV"
    fi
    ok "imaginarium → /usr/local/bin/imaginarium (data: /var/lib/imaginarium)"
    return 0
  }

  if imaginarium_provision; then
    IMAGINARIUM_INSTALLED=true
    IMAGINARIUM_ACTIVE=true
    for _ig in video render; do
      getent group "$_ig" &>/dev/null && usermod -aG "$_ig" imaginarium 2>/dev/null || true
    done
    # ProtectHome=yes hides ~/.../blender from User=imaginarium: expose system-wide
    # /opt/blender in /usr/local/bin automatically when present on workstation/GPU nodes.
    if [[ -x /opt/blender/blender && ! -x /usr/local/bin/blender ]]; then
      ln -sfn /opt/blender/blender /usr/local/bin/blender
      [[ -x /opt/blender/blender-thumbnailer && ! -x /usr/local/bin/blender-thumbnailer ]] \
        && ln -sfn /opt/blender/blender-thumbnailer /usr/local/bin/blender-thumbnailer || true
      ok "Blender exposed for imaginarium.service (/usr/local/bin/blender → /opt/blender/blender)"
    fi
    if [[ -n "$(_envval "$IMAG_ENV" XAI_API_KEY)" \
       || -n "$(_envval "$IMAG_ENV" GEMINI_API_KEY)" \
       || -n "$(_envval "$IMAG_ENV" GOOGLE_API_KEY)" \
       || -n "$(_envval "$IMAG_ENV" FAL_KEY)" \
       || -n "$(_envval "$IMAG_ENV" OPENAI_API_KEY)" ]]; then
      IMAGINARIUM_HAS_CLOUD_KEYS=true
    else
      info "No cloud provider keys in $IMAG_ENV — enabling Imaginarium in \$0 local Audio/Visual Forge & Craft mode"
    fi
  else
    warn "Imaginarium not installed — node runs without Forge/media studio; apexos-update retries"
  fi
fi

# ── Sonus (Suno music generation) ─────────────────────────────────────────────
# Pure-Rust drop-in for the Python hermes-sonus plugin: sonus-mcp from the
# Sonus-RS sibling repo, same tool names, no venv. UNLIKE imaginarium there is
# NO daemon — the MCP child itself talks to sunoapi.org, so key isolation works
# differently: SUNO_API_KEY lives ONLY in /etc/sonus/env (root:agentd 0640) and
# the sonus-mcp binary SELF-LOADS that file (process env wins, empty vars don't
# shadow). agentd's env and plugins.toml never carry the key. Opt-in (BYOK paid
# key); best-effort like the other siblings: a failure warns + continues.
# CUTOVER NOTE: the Python launcher lived at /usr/local/bin/sonus-mcp too — on a
# node with the legacy stanza already live, installing this binary over that
# path IS the cutover (the stanza's cmd is unchanged; agentd restart picks it up).
if ! $NO_SONUS; then
  hdr "Sonus (Suno music generation)"
  SONUS_DIR="$(dirname "$REPO_DIR")/Sonus-RS"   # sibling of the ApexOS-RS clone

  sonus_provision() {
    ensure_bootstrap_deps
    if [[ -d "$SONUS_DIR/.git" ]]; then
      [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$SONUS_DIR"
      info "Updating Sonus-RS clone at $SONUS_DIR …"
      local GIT_SONUS=(git -C "$SONUS_DIR")
      [[ "$BUILD_USER" != "root" ]] && GIT_SONUS=(sudo -u "$BUILD_USER" git -C "$SONUS_DIR")
      "${GIT_SONUS[@]}" checkout -- Cargo.lock 2>/dev/null || true
      "${GIT_SONUS[@]}" pull --ff-only || warn "Sonus-RS git pull --ff-only skipped — building existing checkout"
    else
      info "Cloning Sonus-RS …"
      git clone --depth=1 https://github.com/buckster123/Sonus-RS "$SONUS_DIR" || return 1
      [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$SONUS_DIR"
    fi
    info "Building sonus-mcp …"
    run_sibling_cargo_build "sonus" "(^[[:space:]]*Compiling sonus|Finished|^error)" \
      build --release -p sonus-mcp --manifest-path "$SONUS_DIR/Cargo.toml" || return 1
    [[ -x "$SONUS_DIR/target/release/sonus-mcp" ]] \
      || { warn "sonus-mcp build produced no binary"; return 1; }
    install -m 755 "$SONUS_DIR/target/release/sonus-mcp" /usr/local/bin/sonus-mcp

    # Downloads land inside the agent workspace so the Sonus player app and the
    # Imagine SCORE picker see them with zero further wiring.
    install -d -o agentd -g agentd /var/lib/agentd/workspace/sonus 2>/dev/null || true

    # /etc/sonus/env — the ONE file that ever holds the Suno key. root:agentd
    # 0640 (NOT 0600 root:root like imaginarium): there's no daemon for systemd
    # to feed it to — the MCP child runs as the agentd user and reads the file
    # itself. Seed-if-absent; perms re-asserted on every run.
    install -d /etc/sonus
    if [[ ! -f "$SONUS_ENV" ]]; then
      {
        echo "# Sonus node env — the Suno key lives HERE and only here."
        echo "# The sonus-mcp plugin child self-loads this file; agentd never sees the key."
        echo "# Add your sunoapi.org key to activate the agent tools, then re-run apexos-update:"
        echo "SUNO_API_KEY="
      } > "$SONUS_ENV"
      ok "Sonus env seeded → $SONUS_ENV (add SUNO_API_KEY to activate)"
    fi
    chmod 640 "$SONUS_ENV"; chown root:agentd "$SONUS_ENV"
    ok "sonus-mcp → /usr/local/bin/sonus-mcp (library: workspace/sonus)"
    return 0
  }

  if sonus_provision; then
    SONUS_INSTALLED=true
    # ACTIVE only when the operator has dropped a Suno key in. A keyless
    # sonus-mcp stays up and answers honestly, but registering it would hand
    # the agent 16 tools that all say "no key" — same INSTALLED ≠ ACTIVE
    # stance as imaginarium. Add the key + re-run apexos-update to activate.
    if [[ -n "$(_envval "$SONUS_ENV" SUNO_API_KEY)" ]]; then
      SONUS_ACTIVE=true
    else
      warn "No SUNO_API_KEY in $SONUS_ENV yet — sonus installed but not registered."
      info "Add the key there, then re-run apexos-update to activate the agent tools."
    fi
  else
    warn "Sonus not installed — node runs without music gen; apexos-update retries"
  fi
fi

# ── Aditus (third-party MCP/OpenAPI/skill airlock) ────────────────────────────
# Standalone sibling (github.com/buckster123/Aditus-RS). One stdio plugin; the
# agent never talks to third-party origins. Opt-in; best-effort clone/build.
# INSTALLED ≠ ACTIVE is PER CATALOG ENTRY (operator allow then enable) — so we
# register the plugin as soon as the binary is installed, even with an empty
# catalog (search/inspect still useful). Do NOT mint /etc/aditus/token here
# (first `aditus serve` mints it 0600 as the serve uid; agentd must not open it).
if ! $NO_ADITUS; then
  hdr "Aditus (third-party MCP/OpenAPI/skill airlock)"
  ADITUS_DIR="$(dirname "$REPO_DIR")/Aditus-RS"

  aditus_provision() {
    ensure_bootstrap_deps
    if [[ -d "$ADITUS_DIR/.git" ]]; then
      [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$ADITUS_DIR"
      info "Updating Aditus-RS clone at $ADITUS_DIR …"
      local GIT_ADITUS=(git -C "$ADITUS_DIR")
      [[ "$BUILD_USER" != "root" ]] && GIT_ADITUS=(sudo -u "$BUILD_USER" git -C "$ADITUS_DIR")
      "${GIT_ADITUS[@]}" checkout -- Cargo.lock 2>/dev/null || true
      "${GIT_ADITUS[@]}" pull --ff-only || warn "Aditus-RS git pull --ff-only skipped — building existing checkout"
    else
      info "Cloning Aditus-RS …"
      git clone --depth=1 https://github.com/buckster123/Aditus-RS "$ADITUS_DIR" || return 1
      [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$ADITUS_DIR"
    fi
    info "Building aditus-mcp + aditus CLI …"
    run_sibling_cargo_build "aditus" "(^[[:space:]]*Compiling aditus|Finished|^error)" \
      build --release -p aditus-mcp -p aditus-cli --manifest-path "$ADITUS_DIR/Cargo.toml" || return 1
    [[ -x "$ADITUS_DIR/target/release/aditus-mcp" ]] \
      || { warn "aditus-mcp build produced no binary"; return 1; }
    install -m 755 "$ADITUS_DIR/target/release/aditus-mcp" /usr/local/bin/aditus-mcp
    [[ -x "$ADITUS_DIR/target/release/aditus" ]] \
      && install -m 755 "$ADITUS_DIR/target/release/aditus" /usr/local/bin/aditus \
      || warn "aditus CLI binary missing — MCP plugin still usable"

    install -d -o agentd -g agentd /var/lib/aditus
    install -d -o agentd -g agentd /var/lib/aditus/store
    install -d -o agentd -g agentd -m 700 /var/lib/aditus/secrets

    install -d /etc/aditus
    if [[ ! -f "$ADITUS_ENV" ]]; then
      {
        echo "# Aditus knobs — NEVER put ADITUS_TOKEN here."
        echo "# HTTP Bearer lives in /etc/aditus/token (0600, serve uid), minted by"
        echo "# first \`aditus serve\`. MCP self-loads this file and skips ADITUS_TOKEN."
        echo "# ADITUS_ALLOW_PRIVATE=0"
        echo "# ADITUS_ALLOW_SPEND=0"
        echo "# ADITUS_SKILLSPECTOR=auto"
      } > "$ADITUS_ENV"
      ok "Aditus env seeded → $ADITUS_ENV (knobs only; no token)"
    fi
    chmod 640 "$ADITUS_ENV"; chown root:agentd "$ADITUS_ENV"
    # Explicitly do not create /etc/aditus/token.
    ok "aditus-mcp → /usr/local/bin/aditus-mcp (data: /var/lib/aditus)"
    return 0
  }

  if aditus_provision; then
    ADITUS_INSTALLED=true
  else
    warn "Aditus not installed — node runs without the third-party airlock; apexos-update retries"
  fi
fi

# ── ApexAstro-RS (autonomous astronomical discovery workbench, opt-in) ────────
# Pure-Rust sibling repo (github.com/buckster123/ApexAstro-RS). Always applies
# low-RAM build bounds + temporary disk-backed build swap on 4 GB / 8 GB boards
# so rustc cannot OOM-kill mid-compile even when agentd/cerebro are resident.
if ! $NO_ASTRO; then
  hdr "ApexAstro-RS (autonomous sky surveillance & triage)"
  ASTRO_DIR="$(dirname "$REPO_DIR")/ApexAstro-RS"

  astro_provision() {
    ensure_bootstrap_deps
    if [[ -d "$ASTRO_DIR/.git" ]]; then
      [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$ASTRO_DIR"
      info "Updating ApexAstro-RS clone at $ASTRO_DIR …"
      local GIT_ASTRO=(git -C "$ASTRO_DIR")
      [[ "$BUILD_USER" != "root" ]] && GIT_ASTRO=(sudo -u "$BUILD_USER" git -C "$ASTRO_DIR")
      "${GIT_ASTRO[@]}" checkout -- Cargo.lock 2>/dev/null || true
      "${GIT_ASTRO[@]}" pull --ff-only || warn "ApexAstro-RS git pull --ff-only skipped — building existing checkout"
    else
      info "Cloning ApexAstro-RS …"
      git clone --depth=1 https://github.com/buckster123/ApexAstro-RS "$ASTRO_DIR" || return 1
      [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$ASTRO_DIR"
    fi

    info "Building astro-mcp + apex-astro CLI …"
    local ASTRO_LOCK=()
    [[ -f "$ASTRO_DIR/Cargo.lock" ]] && ASTRO_LOCK=(--locked)
    run_sibling_cargo_build "astro" "(^[[:space:]]*Compiling astro|Finished|^error)" \
      build --release "${ASTRO_LOCK[@]}" --bin astro-mcp --bin apex-astro \
      --manifest-path "$ASTRO_DIR/Cargo.toml" || { remove_build_swap; return 1; }
    remove_build_swap

    [[ -x "$ASTRO_DIR/target/release/astro-mcp" ]] \
      || { warn "astro-mcp build produced no binary"; return 1; }
    install -m 755 "$ASTRO_DIR/target/release/astro-mcp" /usr/local/bin/astro-mcp
    [[ -x "$ASTRO_DIR/target/release/apex-astro" ]] \
      && install -m 755 "$ASTRO_DIR/target/release/apex-astro" /usr/local/bin/apex-astro \
      || warn "apex-astro CLI binary missing — MCP plugin still usable"

    install -d -o agentd -g agentd /var/lib/apex-astro
    install -d -o agentd -g agentd /var/lib/apex-astro/artifacts
    install -d -o agentd -g agentd /var/lib/apex-astro/policies
    install -d -o agentd -g agentd /var/lib/apex-astro/digests
    ok "astro-mcp + apex-astro → /usr/local/bin/ (data: /var/lib/apex-astro)"
    return 0
  }

  if astro_provision; then
    ASTRO_INSTALLED=true
  else
    warn "ApexAstro-RS not installed — node runs without astronomy tools; apexos-update retries"
  fi
fi

# ── Hadron-RS (4-ring cybernetic particle accelerator, opt-in --hadron) ──────
# Pure-Rust sibling repo (github.com/buckster123/Hadron-RS). Uses 0640 root:agentd
# /etc/hadron/env (`HADRON_ENV_FILE`) so RF Cavity keys and `CEREBRO_API_TOKEN`
# (`CerebroMode::Auto` 0 MB duplicate BGE RSS) never traverse agentd's `plugin_env`
# `NEVER` denylist, while `/etc/hadron` stays masked in tool/UI systemd units and
# excluded from `hadron-sandbox` Landlock `ro_paths` (`UB-22`).
if ! $NO_HADRON; then
  hdr "Hadron-RS (cybernetic particle accelerator)"
  HADRON_DIR="$(dirname "$REPO_DIR")/Hadron-RS"

  hadron_provision() {
    ensure_bootstrap_deps
    if [[ -d "$HADRON_DIR/.git" ]]; then
      [[ "$BUILD_USER" != "root" ]] && chown -hR "$BUILD_USER:" "$HADRON_DIR"
      info "Updating Hadron-RS clone at $HADRON_DIR …"
      local GIT_HADRON=(git -C "$HADRON_DIR")
      [[ "$BUILD_USER" != "root" ]] && GIT_HADRON=(sudo -u "$BUILD_USER" git -C "$HADRON_DIR")
      "${GIT_HADRON[@]}" checkout -- Cargo.lock 2>/dev/null || true
      "${GIT_HADRON[@]}" pull --ff-only || warn "Hadron-RS git pull --ff-only skipped — building existing checkout"
    else
      info "Cloning Hadron-RS …"
      git clone --depth=1 https://github.com/buckster123/Hadron-RS "$HADRON_DIR" || return 1
      [[ "$BUILD_USER" != "root" ]] && chown -hR "$HADRON_DIR"
    fi

    local HADRON_PKGS=(-p hadron-mcp)
    if [[ "$TIER" == "nano" ]]; then
      HADRON_PKGS+=(--no-default-features)
      info "Building hadron-mcp (Nano lean profile) …"
    else
      HADRON_PKGS+=(-p hadron-cli)
      info "Building hadron-mcp + hadron CLI (with 3D observatory :7520) …"
    fi
    local HADRON_LOCK=()
    [[ -f "$HADRON_DIR/Cargo.lock" ]] && HADRON_LOCK=(--locked)
    run_sibling_cargo_build "hadron" "(^[[:space:]]*Compiling hadron|Finished|^error)" \
      build --release "${HADRON_LOCK[@]}" "${HADRON_PKGS[@]}" \
      --manifest-path "$HADRON_DIR/Cargo.toml" || { remove_build_swap; return 1; }
    remove_build_swap

    [[ -x "$HADRON_DIR/target/release/hadron-mcp" ]] \
      || { warn "hadron-mcp build produced no binary"; return 1; }
    install -m 755 "$HADRON_DIR/target/release/hadron-mcp" /usr/local/bin/hadron-mcp
    if [[ -x "$HADRON_DIR/target/release/hadron" ]]; then
      install -m 755 "$HADRON_DIR/target/release/hadron" /usr/local/bin/hadron
    fi

    install -d -o agentd -g agentd /var/lib/agentd/hadron
    install -d -o agentd -g agentd /var/lib/agentd/hadron/runs

    install -d -m 750 -o root -g agentd /etc/hadron
    if [[ ! -f "$HADRON_ENV" ]]; then
      {
        echo "# Hadron-RS node env (0640 root:agentd) — self-loaded via HADRON_ENV_FILE."
        echo "# Masked from apexos-tools-*, apexos-rs-ui, and Landlock test children (UB-22)."
        echo "CEREBRO_URL=http://127.0.0.1:8765"
        echo "HADRON_DATA_DIR=/var/lib/agentd/hadron"
      } > "$HADRON_ENV"
    fi
    chmod 640 "$HADRON_ENV"
    chown root:agentd "$HADRON_ENV"
    ok "hadron-mcp → /usr/local/bin/ (data: /var/lib/agentd/hadron, env: $HADRON_ENV)"
    return 0
  }

  if hadron_provision; then
    HADRON_INSTALLED=true
  else
    warn "Hadron-RS not installed — node runs without accelerator tools; apexos-update retries"
  fi
fi

# ── Config ─────────────────────────────────────────────────────────────────────
hdr "Configuration"

# plugins.toml
# bge-small (384-dim) for every embed-enabled tier — it's the only model cerebro
# wires through and is plenty accurate for memory recall. (nano stays FTS5-only.)
# bge-large was set for pro but cerebro rejected it → embeddings silently disabled;
# see cerebro vector.rs. Revisit if/when a larger model is actually wired in.
EMBED_MODEL=""
case "$TIER" in
  micro|standard|pro) EMBED_MODEL="BAAI/bge-small-en-v1.5" ;;
esac

# Seed from the template only if absent. `apexos-update` re-runs this script, and
# agentd self-evolution can register_mcp_server into the live plugins.toml at
# runtime — re-installing the template every update would silently drop those
# entries. Same seed-if-absent contract as policy.toml / soul.md / peers.toml below.
# C-17a: ALWAYS stamp `CEREBRO_EMBED_MODEL = "$EMBED_MODEL"` even when `""` (Nano)
# because CerebroCortex-RS Config::from_env() defaults an UNSET CEREBRO_EMBED_MODEL
# to "BAAI/bge-small-en-v1.5"!
if [[ ! -f /etc/agentd/plugins.toml ]]; then
  install -m 644 "$REPO_DIR/config/plugins.toml" /etc/agentd/plugins.toml
  sed -i "/FASTEMBED_CACHE_DIR/a CEREBRO_EMBED_MODEL = \"$EMBED_MODEL\"" /etc/agentd/plugins.toml
fi

ensure_cerebro_embed_model() {
  local f=/etc/agentd/plugins.toml
  [[ -f "$f" ]] || return 0
  local out
  out=$(python3 - "$f" "$EMBED_MODEL" <<'PY'
import pathlib, re, sys
path = pathlib.Path(sys.argv[1])
embed_model = sys.argv[2]
text = path.read_text()
parts = re.split(r"(?=^\[\[plugin\]\])", text, flags=re.M)
out, changed = [], False
for block in parts:
    if not re.search(r'^id\s*=\s*"cerebro"\s*$', block, re.M):
        out.append(block)
        continue
    new = block
    if not re.search(r"^CEREBRO_MODEL_DIR\s*=", new, re.M):
        if re.search(r"^CEREBRO_DATA_DIR\s*=.*$", new, re.M):
            new = re.sub(
                r"^(CEREBRO_DATA_DIR\s*=.*\n)",
                r"\1" + 'CEREBRO_MODEL_DIR   = "/var/lib/agentd/cerebro/models"\n',
                new,
                count=1,
                flags=re.M,
            )
        elif re.search(r"^\[plugin\.env\]\s*$", new, re.M):
            new = re.sub(
                r"^(\[plugin\.env\]\s*\n)",
                r"\1" + 'CEREBRO_MODEL_DIR   = "/var/lib/agentd/cerebro/models"\n',
                new,
                count=1,
                flags=re.M,
            )
        changed = True
    if not re.search(r"^CEREBRO_EMBED_MODEL\s*=", new, re.M):
        if re.search(r"^FASTEMBED_CACHE_DIR\s*=.*$", new, re.M):
            new = re.sub(
                r"^(FASTEMBED_CACHE_DIR\s*=.*\n)",
                r"\1" + f'CEREBRO_EMBED_MODEL = "{embed_model}"\n',
                new,
                count=1,
                flags=re.M,
            )
        elif re.search(r"^CEREBRO_MODEL_DIR\s*=.*$", new, re.M):
            new = re.sub(
                r"^(CEREBRO_MODEL_DIR\s*=.*\n)",
                r"\1" + f'CEREBRO_EMBED_MODEL = "{embed_model}"\n',
                new,
                count=1,
                flags=re.M,
            )
        elif re.search(r"^\[plugin\.env\]\s*$", new, re.M):
            new = re.sub(
                r"^(\[plugin\.env\]\s*\n)",
                r"\1" + f'CEREBRO_EMBED_MODEL = "{embed_model}"\n',
                new,
                count=1,
                flags=re.M,
            )
        else:
            new = new.rstrip() + f'\n[plugin.env]\nCEREBRO_MODEL_DIR   = "/var/lib/agentd/cerebro/models"\nCEREBRO_EMBED_MODEL = "{embed_model}"\n'
        changed = True
    out.append(new)
if changed:
    path.write_text("".join(out))
    print("changed")
PY
)
  if [[ "$out" == *changed* ]]; then
    ok "plugins.toml pinned CEREBRO_EMBED_MODEL=\"$EMBED_MODEL\" (D5 / C-17a)"
  fi
}
ensure_cerebro_embed_model

# Finding 11 net/no-net split: pin the shell worker to --class=fs and register
# the net sibling. Idempotent. Live nodes seed-if-absent'd the old empty-args
# stanza — without this, http_fetch would vanish once the binary defaults to fs
# *or* both processes would advertise the net tools (first claim wins).
ensure_tools_net_split() {
  local f=/etc/agentd/plugins.toml
  [[ -f "$f" ]] || return 0
  local tmp; tmp=$(mktemp "${f}.XXXXXX")
  awk '
    BEGIN { in_tools=0; pinned=0 }
    /^\[\[plugin\]\]/ { in_tools=0 }
    /^id[[:space:]]*=[[:space:]]*"apexos-tools"/ { in_tools=1 }
    in_tools && /--class/ { pinned=1 }
    in_tools && /^args[[:space:]]*=/ && !pinned {
      print "args    = [\"--class\", \"fs\"]"
      pinned=1
      next
    }
    { print }
  ' "$f" > "$tmp"
  if ! cmp -s "$f" "$tmp"; then
    chmod --reference="$f" "$tmp" 2>/dev/null || chmod 644 "$tmp"
    chown --reference="$f" "$tmp" 2>/dev/null || true
    mv "$tmp" "$f"
    ok "apexos-tools pinned to --class=fs (finding 11 net split)"
  else
    rm -f "$tmp"
  fi
  if ! grep -qE '^[[:space:]]*id[[:space:]]*=[[:space:]]*"apexos-net"' "$f"; then
    {
      echo ""
      echo "# Finding 11: net-class worker (http_fetch / screenshot / notify / ui_query)."
      echo "[[plugin]]"
      echo 'id        = "apexos-net"'
      echo 'cmd       = "/usr/local/bin/apexos-tools"'
      echo 'args      = ["--class", "net"]'
      echo 'transport = "unix"'
      echo 'socket    = "/run/apexos/net/tools.sock"'
      echo 'restart   = "always"'
    } >> "$f"
    ok "apexos-net plugin registered (finding 11 net/no-net split)"
  fi
  if ! grep -qE '^[[:space:]]*id[[:space:]]*=[[:space:]]*"apexos-dev"' "$f"; then
    {
      echo ""
      echo "# Finding 11: device-class worker (camera_capture + gpio_*)."
      echo "[[plugin]]"
      echo 'id        = "apexos-dev"'
      echo 'cmd       = "/usr/local/bin/apexos-tools"'
      echo 'args      = ["--class", "dev"]'
      echo 'transport = "unix"'
      echo 'socket    = "/run/apexos/dev/tools.sock"'
      echo 'restart   = "always"'
    } >> "$f"
    ok "apexos-dev plugin registered (finding 11 device split)"
  fi
}
ensure_tools_uid_split() {
  local f=/etc/agentd/plugins.toml
  [[ -f "$f" ]] || return 0
  # Print "changed" on stdout; always exit 0. A non-zero python status under
  # `set -e` aborted apexos-update on apex1 (2026-08-17) after rewriting
  # plugins.toml and before the units were installed.
  local out
  out=$(python3 - "$f" <<'PY'
import pathlib, re, sys
path = pathlib.Path(sys.argv[1])
text = path.read_text()
sockets = {
    "apexos-tools": "/run/apexos/fs/tools.sock",
    "apexos-net": "/run/apexos/net/tools.sock",
    "apexos-dev": "/run/apexos/dev/tools.sock",
}
parts = re.split(r"(?=^\[\[plugin\]\])", text, flags=re.M)
out, changed = [], False
for block in parts:
    m = re.search(r'^id\s*=\s*"(apexos-tools|apexos-net|apexos-dev)"', block, re.M)
    if not m:
        out.append(block)
        continue
    sock = sockets[m.group(1)]
    new = block
    if re.search(r"^transport\s*=", new, re.M):
        new = re.sub(r'^transport\s*=\s*".*"', 'transport = "unix"', new, count=1, flags=re.M)
    else:
        insert = 'transport = "unix"\n'
        if re.search(r"^args\s*=", new, re.M):
            new = re.sub(r"^(args\s*=.*\n)", r"\1" + insert, new, count=1, flags=re.M)
        else:
            new = new.rstrip() + "\n" + insert
    if re.search(r"^socket\s*=", new, re.M):
        new = re.sub(r'^socket\s*=\s*".*"', f'socket    = "{sock}"', new, count=1, flags=re.M)
    else:
        new = re.sub(
            r'^(transport\s*=\s*"unix"\n)',
            r"\1" + f'socket    = "{sock}"\n',
            new,
            count=1,
            flags=re.M,
        )
    if new != block:
        changed = True
    out.append(new)
if changed:
    path.write_text("".join(out))
    print("changed")
PY
)
  if [[ "$out" == *changed* ]]; then
    ok "plugins.toml pinned to unix tools sockets (finding 11 uid split)"
  fi
}
ensure_tools_net_split
ensure_tools_uid_split

# Enable the Occipital plugin only when occipital-mcp actually installed — the
# template ships the block COMMENTED so agentd is never pointed at a missing binary.
# Additive + idempotent: the grep is anchored to an UNcommented `id = "occipital"`,
# so it skips both the commented template line AND a prior run / an APEX
# register_mcp_server entry (preserving the seed-if-absent + self-evolution contract).
# This is what brings the web cortex to already-deployed nodes on apexos-update.
if $OCCIPITAL_INSTALLED && [[ -f /etc/agentd/plugins.toml ]] \
   && ! grep -qE '^[[:space:]]*id[[:space:]]*=[[:space:]]*"occipital"' /etc/agentd/plugins.toml; then
  {
    echo ""
    echo "[[plugin]]"
    echo 'id      = "occipital"'
    echo 'cmd     = "/usr/local/bin/occipital-mcp"'
    echo "args    = []"
    echo 'restart = "always"'
    echo "[plugin.env]"
    echo 'OCCIPITAL_DB        = "/var/lib/agentd/occipital/occipital.db"'
    echo 'OCCIPITAL_KEYS_FILE = "/var/lib/agentd/occipital/keys.toml"'
    echo 'RUST_LOG            = "warn"'
    if [[ -n "$OCC_FEATURES" ]]; then
      echo 'OCCIPITAL_EMBED_MODEL = "BAAI/bge-small-en-v1.5"'
      echo 'FASTEMBED_CACHE_DIR   = "/var/lib/agentd/occipital/models"'
    fi
  } >> /etc/agentd/plugins.toml
  ok "Occipital plugin registered in /etc/agentd/plugins.toml"
fi

# Enable the Imaginarium MCP plugin whenever provisioned (ACTIVE == INSTALLED:
# Audio/Visual Forge Mk2, Craft, Video QA & Screening Room run $0 locally even
# without cloud keys). The plugin invokes `imaginarium mcp` with no proxy arg:
# PROXY mode auto-activates from IMAGINARIUM_URL + IMAGINARIUM_TOKEN in
# /etc/agentd/env, inherited only by this plugin id after spawn_plugin env_clear
# (finding 11). Upstream keys stay out of every agentd-side process.
if $IMAGINARIUM_ACTIVE && [[ -f /etc/agentd/plugins.toml ]] \
   && ! grep -qE '^[[:space:]]*id[[:space:]]*=[[:space:]]*"imaginarium"' /etc/agentd/plugins.toml; then
  {
    echo ""
    echo "[[plugin]]"
    echo 'id      = "imaginarium"'
    echo 'cmd     = "/usr/local/bin/imaginarium"'
    echo 'args    = ["mcp"]'
    echo 'restart = "always"'
    echo "[plugin.env]"
    echo 'RUST_LOG = "warn"'
  } >> /etc/agentd/plugins.toml
  ok "Imaginarium plugin registered in /etc/agentd/plugins.toml"
fi

# Enable the Sonus MCP plugin only when ACTIVE (binary built AND a Suno key in
# /etc/sonus/env — the binary self-loads that file, so the stanza carries no
# key). Same anchored-grep idempotency as occipital/imaginarium: skips the
# commented template AND a prior run / a legacy Python-era stanza / an APEX
# register_mcp_server entry. On legacy nodes whose uncommented python stanza
# already points at /usr/local/bin/sonus-mcp, the binary install above IS the
# cutover and this append correctly no-ops.
if $SONUS_ACTIVE && [[ -f /etc/agentd/plugins.toml ]] \
   && ! grep -qE '^[[:space:]]*id[[:space:]]*=[[:space:]]*"sonus"' /etc/agentd/plugins.toml; then
  {
    echo ""
    echo "[[plugin]]"
    echo 'id      = "sonus"'
    echo 'cmd     = "/usr/local/bin/sonus-mcp"'
    echo "args    = []"
    echo 'restart = "always"'
    echo "[plugin.env]"
    echo 'SUNO_DOWNLOAD_DIR = "/var/lib/agentd/workspace/sonus"'
    echo 'RUST_LOG          = "warn"'
  } >> /etc/agentd/plugins.toml
  ok "Sonus plugin registered in /etc/agentd/plugins.toml"
fi

# Enable the Aditus MCP plugin when the binary installed. Empty catalog is OK
# (INSTALLED ≠ ACTIVE is per catalog *entry*). Same anchored-grep idempotency.
# Never put ADITUS_TOKEN in this stanza.
if $ADITUS_INSTALLED && [[ -f /etc/agentd/plugins.toml ]] \
   && ! grep -qE '^[[:space:]]*id[[:space:]]*=[[:space:]]*"aditus"' /etc/agentd/plugins.toml; then
  {
    echo ""
    echo "[[plugin]]"
    echo 'id      = "aditus"'
    echo 'cmd     = "/usr/local/bin/aditus-mcp"'
    echo "args    = []"
    echo 'restart = "always"'
    echo "[plugin.env]"
    echo 'ADITUS_DB       = "/var/lib/aditus/aditus.db"'
    echo 'ADITUS_STORE    = "/var/lib/aditus/store"'
    echo 'ADITUS_ENV_FILE = "/etc/aditus/env"'
    echo 'RUST_LOG        = "warn"'
  } >> /etc/agentd/plugins.toml
  ok "Aditus plugin registered in /etc/agentd/plugins.toml"
fi

# Enable the ApexAstro-RS MCP plugin when the binary installed. Anchored-grep
# idempotency matches aditus/sonus; data dir owned by agentd at /var/lib/apex-astro.
if $ASTRO_INSTALLED && [[ -f /etc/agentd/plugins.toml ]] \
   && ! grep -qE '^[[:space:]]*id[[:space:]]*=[[:space:]]*"astro"' /etc/agentd/plugins.toml; then
  {
    echo ""
    echo "[[plugin]]"
    echo 'id      = "astro"'
    echo 'cmd     = "/usr/local/bin/astro-mcp"'
    echo "args    = []"
    echo 'restart = "always"'
    echo "[plugin.env]"
    echo 'APEX_ASTRO_DATA_DIR = "/var/lib/apex-astro"'
    echo "APEX_TIER           = \"$TIER\""
    echo 'RUST_LOG            = "warn"'
  } >> /etc/agentd/plugins.toml
  ok "ApexAstro plugin registered in /etc/agentd/plugins.toml"
fi

# Enable the Hadron-RS MCP plugin when installed (`--hadron` / `APEXOS_HADRON=1`).
if $HADRON_INSTALLED && [[ -f /etc/agentd/plugins.toml ]] \
   && ! grep -qE '^[[:space:]]*id[[:space:]]*=[[:space:]]*"hadron"' /etc/agentd/plugins.toml; then
  {
    echo ""
    echo "[[plugin]]"
    echo 'id      = "hadron"'
    echo 'cmd     = "/usr/local/bin/hadron-mcp"'
    echo "args    = []"
    echo 'restart = "always"'
    echo "[plugin.env]"
    echo 'HADRON_DATA_DIR     = "/var/lib/agentd/hadron"'
    echo 'HADRON_ENV_FILE     = "/etc/hadron/env"'
    echo 'CEREBRO_URL         = "http://127.0.0.1:8765"'
    echo 'FASTEMBED_CACHE_DIR = "/var/lib/agentd/cerebro/models"'
    echo 'RUST_LOG            = "warn"'
  } >> /etc/agentd/plugins.toml
  ok "Hadron plugin registered in /etc/agentd/plugins.toml"
fi

# ── policy-sync ───────────────────────────────────────────────────────────────
# policy.toml is seed-if-absent (self-evolved rules must survive updates), which
# meant a rule shipped AFTER a node's first install never reached it — the tool
# then gates "unknown → ask" in suggest mode on approvals nobody watches (the
# 2026-07 sweep found live nodes missing 27–35 rules each). sync_policy_rules
# closes that gap ADDITIVELY on every run: a [rules] key present in the shipped
# config but absent from the live file is appended (inside [rules], before the
# next section header); an existing key is NEVER touched — the split is: soul =
# self-evolved, policy = follows the repo additively, self-evolved values win.
# Best-effort TOML validation (python3 ≥3.11 tomllib; absent → accept). A file
# that fails this makes agentd fall back to defaults = EVERY tool gates ask.
policy_toml_valid() {
  command -v python3 >/dev/null 2>&1 || return 0
  python3 - "$1" 2>/dev/null <<'PYEOF'
import sys
try:
    import tomllib
except ImportError:
    sys.exit(0)  # too old to validate — accept
try:
    tomllib.load(open(sys.argv[1], "rb"))
except Exception:
    sys.exit(1)
PYEOF
}

# Drop LATER duplicate rule keys PER TOML SECTION (L-13), quote-insensitively.
policy_dedupe() {
  awk '
    /^[[:space:]]*\[[^]]+\]/ {
      sec = $0
      sub(/^[[:space:]]*/, "", sec); sub(/[[:space:]]*$/, "", sec)
    }
    /^[[:space:]]*"?[A-Za-z_0-9.*-]+"?[[:space:]]*=/ {
      k = $0
      sub(/^[[:space:]]*/, "", k); sub(/[[:space:]]*=.*$/, "", k); gsub(/"/, "", k)
      if (k != "mode" && seen[sec SUBSEP k]++) next
    }
    { print }
  ' "$1" > "$2"
}

sync_policy_rules() {
  # $3 = the TOML section rules live in (default "rules"; connectivity.toml
  # uses "tools" — same additive discipline, different table).
  local shipped="$1" live="$2" section="${3:-rules}"
  [[ -f "$shipped" && -f "$live" ]] || return 0

  # 0) HEAL duplicate keys first. The pre-2026-07-20 sync greped only for the
  #    QUOTED key form, so a rule the node self-evolved in (bare key, via
  #    toml_edit) was re-appended quoted → TOML duplicate-key → the whole file
  #    refused to parse → agentd fell back to gate-EVERYTHING (seen live on the
  #    colony 2026-07-19: 10 duped keys per node). Keep-first, validate, only
  #    then commit; a failed repair leaves the file untouched.
  local deduped; deduped=$(mktemp)
  policy_dedupe "$live" "$deduped"
  if ! cmp -s "$live" "$deduped"; then
    if policy_toml_valid "$deduped"; then
      cat "$deduped" > "$live"   # cat-over keeps owner + mode
      ok "policy-repair: removed duplicate [rules] keys from $live"
    else
      warn "policy-repair: dedupe still doesn't parse — leaving $live untouched"
    fi
  fi
  rm -f "$deduped"

  # 1) Missing-scan, quote-insensitive on the live side (a rule counts whether
  #    written \"key\" = or key =); shipped keys may carry . and * (patterns).
  local missing=() key esc
  while IFS= read -r key; do
    esc=$(printf '%s' "$key" | sed 's/[][().*+?^$|\\{}]/\\&/g')
    grep -qE "^[[:space:]]*\"?${esc}\"?[[:space:]]*=" "$live" || missing+=("$key")
  done < <(grep -oE '^"[a-z_0-9.*-]+"' "$shipped" | tr -d '"')
  if [[ ${#missing[@]} -eq 0 ]]; then
    policy_toml_valid "$live" || warn "policy.toml does NOT parse — agentd gates EVERY tool as ask until it is repaired"
    return 0
  fi

  local block; block=$(mktemp)
  {
    echo ""
    echo "# --- rules added by apexos policy-sync $(date -u +%F) (new in this release; existing values never touched) ---"
    for key in "${missing[@]}"; do
      esc=$(printf '%s' "$key" | sed 's/[][().*+?^$|\\{}]/\\&/g')
      grep -E "^\"${esc}\"[[:space:]]*=" "$shipped" | head -1
    done
  } > "$block"

  # 2) Build the candidate: insert inside [rules] — before the first section
  #    header after it, else EOF. (A degenerate live file with no [rules] gets
  #    the header appended first.) The candidate is validated BEFORE it lands;
  #    an append that would break the file is dropped with a loud warn.
  local cand; cand=$(mktemp)
  cat "$live" > "$cand"
  local rules_ln next_ln=""
  rules_ln=$(grep -n "^\[${section}\]" "$cand" | head -1 | cut -d: -f1 || true)
  if [[ -n "$rules_ln" ]]; then
    next_ln=$(awk -v s="$rules_ln" 'NR>s && /^\[/{print NR; exit}' "$cand")
  else
    printf '\n[%s]' "$section" >> "$cand"
  fi
  if [[ -n "$next_ln" ]]; then
    local tmp; tmp=$(mktemp)
    head -n $((next_ln-1)) "$cand" > "$tmp"
    cat "$block" >> "$tmp"
    echo "" >> "$tmp"
    tail -n +"$next_ln" "$cand" >> "$tmp"
    cat "$tmp" > "$cand"
    rm -f "$tmp"
  else
    cat "$block" >> "$cand"
  fi
  rm -f "$block"

  if policy_toml_valid "$cand"; then
    cat "$cand" > "$live"   # cat-over keeps the live file's owner + mode
    ok "policy-sync: ${#missing[@]} new rule(s) → $live (${missing[*]})"
  else
    warn "policy-sync: appending ${missing[*]} would break $live — skipped (file left untouched)"
  fi
  rm -f "$cand"
}

# policy.toml (don't overwrite an existing policy — but DO additively sync new rules)
if [[ ! -f /etc/agentd/policy.toml ]]; then
  install -m 644 "$REPO_DIR/config/policy.toml" /etc/agentd/policy.toml
else
  sync_policy_rules "$REPO_DIR/config/policy.toml" /etc/agentd/policy.toml
fi

# connectivity.toml (ApexNET §6.3 tool gating) — same additive discipline as
# policy: seed once, then sync new repo rules while a node's local edits win.
if [[ ! -f /etc/agentd/connectivity.toml ]]; then
  install -m 644 "$REPO_DIR/config/connectivity.toml" /etc/agentd/connectivity.toml
else
  sync_policy_rules "$REPO_DIR/config/connectivity.toml" /etc/agentd/connectivity.toml tools
  # P5d: a2a must survive radio-only (Minimal). Additive sync never overwrites
  # an existing key, so bump the P5a "degraded" floor once.
  if grep -qE '^[[:space:]]*"?send_to_agent"?[[:space:]]*=[[:space:]]*"degraded"' \
      /etc/agentd/connectivity.toml 2>/dev/null; then
    sed -i 's/\("send_to_agent"[[:space:]]*=[[:space:]]*\)"degraded"/\1"minimal"/' \
      /etc/agentd/connectivity.toml
    ok "connectivity: send_to_agent floor → minimal (BLE a2a when LAN dies)"
  fi
fi

# soul.md — APEX's identity / system prompt (created from the default if missing).
if [[ ! -f /etc/agentd/soul.md ]]; then
  install -m 644 "$REPO_DIR/config/soul.md" /etc/agentd/soul.md
fi

# parts/inventory.toml — EDK on-hand parts inventory (docs/edk.md). agentd READS it for
# the embodiment "Extensions on hand" hint; operator-curated, so don't overwrite edits.
# Root-owned + world-readable is fine — the daemon only reads it (no self-write path yet).
mkdir -p /etc/agentd/parts
if [[ ! -f /etc/agentd/parts/inventory.toml ]]; then
  install -m 644 "$REPO_DIR/config/parts/inventory.toml" /etc/agentd/parts/inventory.toml
fi

# peers.toml — mesh registry (agentd writes it at runtime; seed empty if missing).
# Holds per-peer a2a tokens (secrets), so keep it owner-only (0600); agentd re-clamps
# the mode on every save() too.
if [[ ! -f /etc/agentd/peers.toml ]]; then
  echo "# ApexOS mesh peers" > /etc/agentd/peers.toml
fi
chmod 600 /etc/agentd/peers.toml

# Agent-mutable configs must be owned by the agentd user so the daemon can rewrite
# them: Settings save (soul), and self-evolution (update_system_prompt / update_policy_rule
# / register_mcp_server) writing soul.md, policy.toml, plugins.toml, peers.toml.
# /etc/agentd itself stays root-owned so the env file (auth token, 600 root:root) is
# protected — we chown the individual files, not the directory. (write_atomic falls
# back to an in-place write when the root-owned dir blocks the temp+rename path.)
chown agentd:agentd /etc/agentd/soul.md /etc/agentd/policy.toml \
                    /etc/agentd/plugins.toml /etc/agentd/peers.toml
# Identity registry (multi-agent boot flow, docs/agent-identity.md): agentd seeds
# + the identity API writes identities.toml and per-agent souls/. Pre-create &
# chown so the root-owned /etc/agentd dir doesn't block those writes.
touch /etc/agentd/identities.toml
mkdir -p /etc/agentd/souls
chown agentd:agentd /etc/agentd/identities.toml
chown -hR agentd:agentd /etc/agentd/souls

# install.conf — persist the resolved deployment shape so a re-run restores it
# (load_persisted_config above) instead of re-auto-detecting. Non-secret (mode/tier/
# component flags), so root-owned 0644. Rewritten every install: a manual mode/
# component change here becomes the new sticky default for the next apexos-update.
write_install_conf() {
  local tmp; tmp=$(mktemp "${CONF_FILE}.XXXXXX")
  {
    echo "# ApexOS-RS resolved install choices — written by install.sh."
    echo "# apexos-update re-reads this so a re-run keeps the same deployment shape"
    echo "# (no re-auto-detect → a headless node won't flip to kiosk). Override with a"
    echo "# CLI flag, a freshly-plugged apexos.conf on USB, or by deleting this file."
    echo "APEXOS_MODE=$MODE"
    echo "APEXOS_TIER=$TIER"
    echo "APEXOS_NO_UI=$NO_UI"
    echo "APEXOS_NO_SENSOR=$NO_SENSOR"
    echo "APEXOS_NO_OCCIPITAL=$NO_OCCIPITAL"
    echo "APEXOS_NO_CEREBRO_API=$NO_CEREBRO_API"
    echo "APEXOS_VOICE=$( $NO_VOICE && echo false || echo true )"
    echo "APEXOS_IMAGINARIUM=$( $NO_IMAGINARIUM && echo false || echo true )"
    echo "APEXOS_SONUS=$( $NO_SONUS && echo false || echo true )"
    echo "APEXOS_ADITUS=$( $NO_ADITUS && echo false || echo true )"
    echo "APEXOS_ASTRO=$( $NO_ASTRO && echo false || echo true )"
    echo "APEXOS_HADRON=$( $NO_HADRON && echo false || echo true )"
    echo "APEXOS_CEREBRO_VULKAN=$CEREBRO_VULKAN"
    echo "APEXOS_UI_AS_ROOT=$UI_AS_ROOT"
    [[ -n "$REPO_DIR" && "$REPO_DIR" != "/opt/ApexOS-RS" ]] && echo "APEXOS_REPO_DIR=$REPO_DIR"
  } > "$tmp"
  chmod 644 "$tmp"; chown root:root "$tmp"
  mv "$tmp" "$CONF_FILE"
  ok "Install choices saved → $CONF_FILE (mode=$MODE tier=$TIER)"
}
write_install_conf

# env file — API keys (don't overwrite existing keys)
ENV_FILE=/etc/agentd/env
touch "$ENV_FILE"; chmod 600 "$ENV_FILE"; chown root:root "$ENV_FILE"

write_env_key() {
  local key="$1" val="$2"
  [[ -z "$val" ]] && return
  # Rewrite via a temp file so the value can contain any character (sed-special
  # chars like '|' or '&' in API keys would corrupt an in-place s/// otherwise).
  local tmp; tmp=$(mktemp "${ENV_FILE}.XXXXXX")
  chmod 600 "$tmp"; chown root:root "$tmp"
  grep -v "^${key}=" "$ENV_FILE" 2>/dev/null > "$tmp" || true
  echo "${key}=${val}" >> "$tmp"
  mv "$tmp" "$ENV_FILE"
}

write_env_key_allow_empty() {
  local key="$1" val="$2"
  local tmp; tmp=$(mktemp "${ENV_FILE}.XXXXXX")
  chmod 600 "$tmp"; chown root:root "$tmp"
  grep -v "^${key}=" "$ENV_FILE" 2>/dev/null > "$tmp" || true
  echo "${key}=${val}" >> "$tmp"
  mv "$tmp" "$ENV_FILE"
}

# C-17a: cerebro-api.service & cerebro CLI load /etc/agentd/env (not plugins.toml).
# Seed CEREBRO_EMBED_MODEL explicitly — including empty "" on Nano — so Config::from_env()
# never silently falls back to "BAAI/bge-small-en-v1.5" on a 512 MB Nano board.
if ! grep -q "^CEREBRO_EMBED_MODEL=" "$ENV_FILE" 2>/dev/null; then
  write_env_key_allow_empty "CEREBRO_EMBED_MODEL" "$EMBED_MODEL"
  ok "CEREBRO_EMBED_MODEL=${EMBED_MODEL:-<empty: FTS5-only>} seeded in $ENV_FILE"
fi
  # Generate gateway token once — never overwrite an existing one
if ! grep -q "^AGENTD_TOKEN=" "$ENV_FILE" 2>/dev/null; then
  # openssl/xxd aren't guaranteed on a minimal image; od is coreutils (always present).
  _tok=$(openssl rand -hex 32 2>/dev/null || true)
  [[ -n "$_tok" ]] || _tok=$(head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')
  write_env_key "AGENTD_TOKEN" "$_tok"
  ok "AGENTD_TOKEN generated (bearer auth enabled)"
fi

# ApexNET colony PSK (Tier-4 courier + future radio tiers, docs/apexnet.md §8) —
# minted once per COLONY, never overwritten. This node mints one if absent; to
# join an existing colony, copy the first node's /etc/agentd/apexnet.psk here
# (Tier 1/USB distribution only — never over radio). Courier crypto is disabled
# honestly until the file exists and matches the colony's.
APEXNET_PSK="/etc/agentd/apexnet.psk"
if [[ ! -f "$APEXNET_PSK" ]]; then
  _psk=$(openssl rand -hex 32 2>/dev/null || true)
  [[ -n "$_psk" ]] || _psk=$(head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')
  printf '%s\n' "$_psk" > "$APEXNET_PSK"
  chown agentd:agentd "$APEXNET_PSK" 2>/dev/null || true
  chmod 0600 "$APEXNET_PSK"
  ok "ApexNET colony PSK minted ($APEXNET_PSK — copy it to other nodes to share a colony)"
fi

# MESH_BRIDGE_TOKEN — auth for /mesh-bridge (ApexNET P5c). MUST be seeded here:
# the bind below is 0.0.0.0, and that is only safe because every route is
# token-gated. /mesh-bridge has its own scheme and treats an EMPTY token as
# "no auth" — which on a LAN-bound node would let anyone connect as a bridge,
# read every outbound mesh frame, and make the radio lane report itself
# healthy. Minted, not defaulted.
if ! grep -q "^MESH_BRIDGE_TOKEN=" "$ENV_FILE" 2>/dev/null; then
  _mbt=$(openssl rand -hex 24 2>/dev/null || true)
  [[ -n "$_mbt" ]] || _mbt=$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')
  printf 'MESH_BRIDGE_TOKEN=%s\n' "$_mbt" >> "$ENV_FILE"
  ok "mesh-bridge token minted (pass it to apexos-mesh-bridge as MESH_BRIDGE_TOKEN)"
fi

# SENSOR_BRIDGE_TOKEN — auth for /sensor-bridge. Same empty-token-means-no-auth
# scheme as /mesh-bridge, but an unauthenticated sensor socket used to
# deserialize the full Event enum (ToolRequested + UserApproval = LAN-to-shell).
# Minted into the shared env file so apex-sensor-bridge (EnvironmentFile) and
# agentd pick it up together on the next restart. agentd refuses a non-loopback
# bind while this is absent.
if ! grep -q "^SENSOR_BRIDGE_TOKEN=" "$ENV_FILE" 2>/dev/null; then
  _sbt=$(openssl rand -hex 24 2>/dev/null || true)
  [[ -n "$_sbt" ]] || _sbt=$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')
  printf 'SENSOR_BRIDGE_TOKEN=%s\n' "$_sbt" >> "$ENV_FILE"
  ok "sensor-bridge token minted (apex-sensor-bridge reads it from this env file)"
fi

# AGENTD_BIND — default the gateway to the LAN (0.0.0.0) so mesh peers can reach
# this node. A mesh listener on loopback is never useful for multi-node operation
# (it silently breaks inbound a2a / pairing — the peer connects out but nothing
# routes back). Safe here because tokens are ALWAYS generated above: every /api +
# /ws route is bearer-gated, SENSOR_BRIDGE_TOKEN gates /sensor-bridge, and
# agentd's bind gate refuses a non-loopback bind without AGENTD_TOKEN *and*
# SENSOR_BRIDGE_TOKEN. The agentd *code* default stays loopback (protects a
# token-less raw `cargo run`); install.sh is the layer that guarantees tokens,
# so it's where the LAN default belongs. Seed-if-absent: an operator who pinned
# 127.0.0.1 for a deliberately-private node is preserved, and an already-deployed
# loopback-only node gains LAN reach on its next `apexos-update`.
if ! grep -q "^AGENTD_BIND=" "$ENV_FILE" 2>/dev/null; then
  write_env_key "AGENTD_BIND" "0.0.0.0:8787"
  ok "AGENTD_BIND=0.0.0.0:8787 (mesh-reachable; token-gated)"
fi

# Imaginarium reach for agentd-side consumers: the node URL + LAN token (NEVER the
# xAI key) mirror into this file so the MCP proxy plugin (env inherited from agentd)
# authenticates to the local daemon. The kiosk UI does NOT load this file (SA-13);
# it fetches reach via token-gated GET /api/imaginarium after connecting.
# Seed-if-absent — a rotated token in /etc/imaginarium/env must be updated here too
# (or delete both lines and re-run apexos-update).
if $IMAGINARIUM_INSTALLED; then
  _imag_tok=$(_envval "$IMAG_ENV" IMAGINARIUM_TOKEN)
  if [[ -n "$_imag_tok" ]]; then
    _imag_wrote=false
    grep -q "^IMAGINARIUM_URL="   "$ENV_FILE" 2>/dev/null || { write_env_key "IMAGINARIUM_URL" "http://127.0.0.1:8791"; _imag_wrote=true; }
    grep -q "^IMAGINARIUM_TOKEN=" "$ENV_FILE" 2>/dev/null || { write_env_key "IMAGINARIUM_TOKEN" "$_imag_tok"; _imag_wrote=true; }
    if $_imag_wrote; then ok "Imaginarium URL + token mirrored into $ENV_FILE"; fi
  fi
fi

write_env_key "ANTHROPIC_API_KEY"  "$API_KEY"
write_env_key "GEMINI_API_KEY"     "$GEMINI_KEY"
write_env_key "OPENROUTER_API_KEY" "$OPENROUTER_KEY"
write_env_key "XAI_API_KEY"        "$XAI_KEY"
write_env_key "OAI_API_KEY"        "$OPENAI_KEY"

if [[ -n "$OLLAMA_HOST_URL" ]]; then
  case "$OLLAMA_HOST_URL" in
    http://*|https://*) _oai_seed="$OLLAMA_HOST_URL" ;;
    *)                  _oai_seed="http://${OLLAMA_HOST_URL}" ;;
  esac
  [[ "$_oai_seed" == */v1 ]] || _oai_seed="${_oai_seed%/}/v1"
  write_env_key "AGENTD_OAI_BASE_URL" "$_oai_seed"
fi
[[ -n "$SEED_MODEL" ]] && write_env_key "AGENTD_MODEL" "$SEED_MODEL"

# Auto-seed AGENTD_BACKEND when not explicitly set and a non-Anthropic provider
# key was supplied without an Anthropic key (`H-26b`).
if [[ -n "$SEED_BACKEND" ]]; then
  write_env_key "AGENTD_BACKEND" "$SEED_BACKEND"
elif ! grep -q "^AGENTD_BACKEND=" "$ENV_FILE" 2>/dev/null; then
  _have_ant=$(_envval "$ENV_FILE" ANTHROPIC_API_KEY)
  _have_gem=$(_envval "$ENV_FILE" GEMINI_API_KEY)
  _have_or=$(_envval "$ENV_FILE" OPENROUTER_API_KEY)
  _have_xai=$(_envval "$ENV_FILE" XAI_API_KEY)
  _have_oai=$(_envval "$ENV_FILE" OAI_API_KEY)
  if [[ -z "$_have_ant" ]]; then
    if   [[ -n "$_have_gem" ]]; then write_env_key "AGENTD_BACKEND" "gemini"
    elif [[ -n "$_have_or"  ]]; then write_env_key "AGENTD_BACKEND" "openrouter"
    elif [[ -n "$_have_xai" ]]; then write_env_key "AGENTD_BACKEND" "xai"
    elif [[ -n "$_have_oai" ]]; then write_env_key "AGENTD_BACKEND" "oai"
    elif [[ -n "$OLLAMA_HOST_URL" ]]; then write_env_key "AGENTD_BACKEND" "ollama"
    fi
  fi
fi

# Surface preserved Anthropic key validity if present; never warn about missing
# Anthropic keys on Gemini/OpenRouter/xAI/Ollama/ApexRouter nodes (`H-26b`).
if [[ -z "$API_KEY" ]]; then
  _existing=$(_envval "$ENV_FILE" ANTHROPIC_API_KEY)
  if [[ -n "$_existing" ]]; then
    info "Keeping the existing Anthropic key in ${ENV_FILE}: $(mask_key "$_existing")"
    [[ "$(check_anthropic_key "$_existing")" == invalid ]] && \
      warn "…but Anthropic REJECTED that existing key (invalid/revoked). Update ANTHROPIC_API_KEY in ${ENV_FILE}."
  elif [[ -z "$(_envval "$ENV_FILE" GEMINI_API_KEY)$(_envval "$ENV_FILE" OPENROUTER_API_KEY)$(_envval "$ENV_FILE" XAI_API_KEY)$(_envval "$ENV_FILE" OAI_API_KEY)$(_envval "$ENV_FILE" AGENTD_BACKEND)" ]]; then
    warn "No inference key or local backend configured yet. Configure via :8787 Settings or $ENV_FILE."
  fi
fi

ok "Config written"

# Kiosk credential split (SA-13): /etc/agentd/ui.env carries ONLY AGENTD_TOKEN +
# AGENTD_WS. Rewritten every run so a rotated gateway token propagates. The full
# /etc/agentd/env (provider keys, mesh/sensor tokens) stays 0600 root and is
# InaccessiblePaths in the unit.
write_ui_env() {
  local dest=/etc/agentd/ui.env
  local tok ws tmp
  tok=$(_envval "$ENV_FILE" AGENTD_TOKEN)
  ws=$(_envval "$ENV_FILE" AGENTD_WS)
  [[ -z "$ws" ]] && ws="ws://localhost:8787/ws"
  tmp=$(mktemp "${dest}.XXXXXX")
  {
    echo "# ApexOS-RS kiosk UI credentials — minted by install.sh (SA-13)."
    echo "# ONLY the gateway token + WS URL. Never copy /etc/agentd/env here."
    echo "AGENTD_WS=${ws}"
    [[ -n "$tok" ]] && echo "AGENTD_TOKEN=${tok}"
  } > "$tmp"
  chmod 0640 "$tmp"
  if id apexos-ui &>/dev/null; then
    chown root:apexos-ui "$tmp"
  else
    chown root:root "$tmp"
  fi
  mv "$tmp" "$dest"
}

if ! $NO_UI && ! $IS_DESKTOP; then
  write_ui_env
  ok "Kiosk UI env → /etc/agentd/ui.env (token + WS only)"
fi

# Finding 11 uid split: non-secret knobs for the sibling tools units.
# Never copy AGENTD_TOKEN / PSK / provider keys. Notify tokens go only to
# tools-net.env (0640 root:apexos-net).
write_tools_env() {
  local dest=/etc/agentd/tools.env
  local tmp
  tmp=$(mktemp "${dest}.XXXXXX")
  {
    echo "# ApexOS-RS tools workers — non-secret knobs. Never copy /etc/agentd/env."
    echo "AGENTD_WORKSPACE=/var/lib/agentd/workspace"
    echo "AGENTD_LOG=/var/lib/agentd/events"
    echo "AGENTD_USB_EJECT_DIR=/var/lib/agentd/usb-eject"
    echo "AGENTD_USB_PREP_DIR=/var/lib/agentd/usb-prep"
    echo "RUST_LOG=warn"
    local k
    for k in AGENTD_READ_ROOTS AGENTD_GIT_ROOTS APEXOS_CAMERA_DEVICE APEXOS_CAMERA_CMD \
             APEX_GPIO_RESERVED APEXOS_UI_SNAPSHOT_URL APEXOS_UI_STATE_URL \
             AGENTD_HTTP_FETCH_MODE AGENTD_HTTP_FETCH_ALLOWLIST AGENTD_EE_CONNECTORS \
             APEXOS_LANDLOCK; do
      local v
      v=$(_envval "$ENV_FILE" "$k")
      [[ -n "$v" ]] && echo "${k}=${v}"
    done
  } > "$tmp"
  chmod 0640 "$tmp"
  chown root:apexos-workspace "$tmp"
  mv "$tmp" "$dest"

  dest=/etc/agentd/tools-net.env
  tmp=$(mktemp "${dest}.XXXXXX")
  {
    echo "# Notify keys for apexos-net only. Never AGENTD_TOKEN."
    local k
    for k in TELEGRAM_BOT_TOKEN TELEGRAM_CHAT_ID NTFY_TOPIC PIPER_MODEL; do
      local v
      v=$(_envval "$ENV_FILE" "$k")
      [[ -n "$v" ]] && echo "${k}=${v}"
    done
  } > "$tmp"
  chmod 0640 "$tmp"
  if id apexos-net &>/dev/null; then
    chown root:apexos-net "$tmp"
  else
    chown root:apexos-workspace "$tmp"
  fi
  mv "$tmp" "$dest"
}
write_tools_env
ok "Tools worker env → /etc/agentd/tools.env (+ tools-net.env)"

# ── Systemd services ───────────────────────────────────────────────────────────
hdr "Systemd services"

install_svc() {
  local name="$1"
  local svc_file="$REPO_DIR/deploy/$name.service"
  [[ -f "$svc_file" ]] || die "Service file not found: $svc_file"
  install -m 644 "$svc_file" "/etc/systemd/system/$name.service"
  # Disable first so systemctl enable re-creates the symlink in the correct target.wants/
  systemctl disable "$name" 2>/dev/null || true
  ok "Service: $name.service installed"
}

# DRM-master escape hatch: a drop-in flips User=root + restores the two caps
# drmSetMaster/VT ioctls need. The token-only EnvironmentFile and ProtectSystem
# stay on the main unit. Cleared when APEXOS_UI_AS_ROOT is false.
apply_kiosk_ui_identity() {
  local dir=/etc/systemd/system/apexos-rs-ui.service.d
  local dropin="$dir/as-root.conf"
  if $UI_AS_ROOT; then
    install -d -m 755 "$dir"
    cat > "$dropin" << 'EOF'
# DRM-master escape hatch (SA-13). Written by install.sh when
# APEXOS_UI_AS_ROOT=true (operator flag or auto-fallback after a failed
# unprivileged start). The unit still loads only /etc/agentd/ui.env.
[Service]
User=root
Group=root
# uid 0 with an empty bounding set cannot drmSetMaster (capable() fails).
CapabilityBoundingSet=CAP_SYS_ADMIN CAP_SYS_TTY_CONFIG
EOF
    chmod 644 "$dropin"
    ok "Kiosk UI identity: root (APEXOS_UI_AS_ROOT — DRM fallback)"
  else
    rm -f "$dropin"
    rmdir "$dir" 2>/dev/null || true
  fi
}

install -D -m 644 "$REPO_DIR/deploy/tmpfiles.d/apexos.conf" /usr/lib/tmpfiles.d/apexos.conf
systemd-tmpfiles --create /usr/lib/tmpfiles.d/apexos.conf >/dev/null 2>&1 || true

install_svc agentd
install_svc apexos-tools-fs
install_svc apexos-net
install_svc apexos-dev
install_svc apex-sensor-bridge
install_svc apexos-mesh-bridge
! $NO_CEREBRO_API && install_svc cerebro-api   || true
# The KMS/DRM kiosk service is kiosk-mode only; desktop mode launches the UI
# as a user-session winit window (the .desktop launcher above), never this service.
if ! $NO_UI && ! $IS_DESKTOP; then
  install_svc apexos-rs-ui
  apply_kiosk_ui_identity
fi
# apex-tts only when voice provisioned (binary + model present) — else the service
# would crash-loop on a missing model.
$VOICE_INSTALLED && install_svc apex-tts || true
$STT_INSTALLED   && install_svc apex-stt || true
# imaginarium: unit installed & enabled whenever provisioned ($0 local Forge/Craft
# mode runs with zero cloud keys; optional cloud keys live in /etc/imaginarium/env).
$IMAGINARIUM_INSTALLED && install_svc imaginarium || true
if $HADRON_INSTALLED && [[ -x /usr/local/bin/hadron ]]; then
  install_svc hadron-viz || true
  # Sync CEREBRO_API_TOKEN (and initial provider keys if unset) into /etc/hadron/env
  # so `CerebroMode::Auto` attaches to cerebro-api :8765 with 0 MB duplicate BGE RSS.
  if [[ -f "$HADRON_ENV" && -f "$ENV_FILE" ]]; then
    _cb_tok=$(_envval "$ENV_FILE" CEREBRO_API_TOKEN)
    [[ -z "$_cb_tok" ]] && _cb_tok=$(_envval "$ENV_FILE" AGENTD_TOKEN)
    for _hk in CEREBRO_API_TOKEN GEMINI_API_KEY ANTHROPIC_API_KEY OPENROUTER_API_KEY OAI_API_KEY; do
      _cur_hv=$(_envval "$HADRON_ENV" "$_hk")
      if [[ "$_hk" == "CEREBRO_API_TOKEN" && -n "$_cb_tok" ]]; then
        _htmp=$(mktemp "${HADRON_ENV}.XXXXXX")
        chmod 640 "$_htmp"; chown root:agentd "$_htmp"
        grep -v "^CEREBRO_API_TOKEN=" "$HADRON_ENV" 2>/dev/null > "$_htmp" || true
        printf 'CEREBRO_API_TOKEN=%s\n' "$_cb_tok" >> "$_htmp"
        mv "$_htmp" "$HADRON_ENV"
      elif [[ -z "$_cur_hv" ]]; then
        _src_v=$(_envval "$ENV_FILE" "$_hk")
        if [[ -n "$_src_v" ]]; then
          _htmp=$(mktemp "${HADRON_ENV}.XXXXXX")
          chmod 640 "$_htmp"; chown root:agentd "$_htmp"
          grep -v "^${_hk}=" "$HADRON_ENV" 2>/dev/null > "$_htmp" || true
          printf '%s=%s\n' "$_hk" "$_src_v" >> "$_htmp"
          mv "$_htmp" "$HADRON_ENV"
        fi
      fi
    done
  fi
fi

systemctl daemon-reload

systemctl enable --now apexos-tools-fs apexos-net apexos-dev >/dev/null 2>&1 || true
systemctl enable agentd apex-sensor-bridge apexos-mesh-bridge
! $NO_CEREBRO_API && systemctl enable cerebro-api  || true
! $NO_UI && ! $IS_DESKTOP && systemctl enable apexos-rs-ui || true
$VOICE_INSTALLED && systemctl enable --now apex-tts || true
$STT_INSTALLED   && systemctl enable --now apex-stt || true
$IMAGINARIUM_ACTIVE && systemctl enable imaginarium || true

ok "Services enabled"

# ── Self-update watchdog ────────────────────────────────────────────────────────
# The privileged (root) half of the daemon self-update loop (docs/self-update.md).
# agentd (non-root) can only WRITE request.json + agentd.staged in
# /var/lib/agentd/update/; the .path unit notices request.json and runs the
# watchdog as root. The watchdog never reads a staged path from the JSON.
# Pre-installed + fixed here so the privileged code is auditable, never agent-authored.
hdr "Self-update watchdog"
install -d /usr/local/lib/apexos
install -m 755 "$REPO_DIR/deploy/apexos-self-update.sh"      /usr/local/lib/apexos/self-update.sh
install -m 644 "$REPO_DIR/deploy/apexos-self-update.service" /etc/systemd/system/apexos-self-update.service
install -m 644 "$REPO_DIR/deploy/apexos-self-update.path"    /etc/systemd/system/apexos-self-update.path
# Probation crash-loop guard (slice 5): agentd.service OnFailure → this rollback,
# fired when systemd's StartLimit trips on a latent post-confirm crash-loop.
install -m 755 "$REPO_DIR/deploy/apexos-rollback.sh"         /usr/local/lib/apexos/rollback.sh
install -m 644 "$REPO_DIR/deploy/apexos-rollback.service"    /etc/systemd/system/apexos-rollback.service
systemctl daemon-reload
# enable --now arms the .path watcher immediately (and idempotently on re-runs).
systemctl enable --now apexos-self-update.path >/dev/null 2>&1 || true
ok "Self-update watchdog + probation rollback installed"

# The opt-in provisioning command (option B — agentd-owned toolchain + repo). NOT
# run automatically: it installs ~1.5 GB of Rust toolchain and is Standard+ only.
# An operator runs `sudo apexos-provision-selfupdate` once on a node meant to
# self-evolve; then APEX can `apply_daemon_update`. See docs/self-update.md.
install -m 755 "$REPO_DIR/deploy/apexos-provision-selfupdate.sh" /usr/local/bin/apexos-provision-selfupdate
ok "Self-update provisioning command available (run: apexos-provision-selfupdate)"

# ── Self-update command ────────────────────────────────────────────────────────
# Drop an `apexos-update` so updates need zero cargo/git knowledge: it just re-runs
# this installer against the existing clone (pull → rebuild → hot-swap → restart).
# Self-escalates with sudo, so a normal user (or the UI as root) can invoke it.
hdr "Update command"
cat > /usr/local/bin/apexos-update <<'UPD'
#!/usr/bin/env bash
# ApexOS-RS self-update — pull latest, rebuild, hot-swap binaries + restart.
set -euo pipefail
if [[ $EUID -ne 0 ]]; then exec sudo -E "$0" "$@"; fi
echo "── ApexOS-RS update — pulling, building, hot-swapping… ──"
_custom_repo=""
if [[ -f /etc/agentd/install.conf ]]; then
  _custom_repo=$(grep -aE '^[[:space:]]*APEXOS_REPO_DIR=' /etc/agentd/install.conf 2>/dev/null \
    | head -1 | sed -E 's/^[^=]*=//; s/^["'"'"']//; s/["'"'"']$//' | tr -d '\r\n' || true)
fi
_has_repo_flag=false
for _a in "$@"; do
  [[ "$_a" == --repo-dir=* ]] && _has_repo_flag=true
done
if ! $_has_repo_flag && [[ -n "$_custom_repo" && -f "$_custom_repo/install.sh" ]]; then
  exec bash "$_custom_repo/install.sh" --repo-dir="$_custom_repo" "$@"
fi
curl -fsSL https://raw.githubusercontent.com/buckster123/ApexOS-RS/main/install.sh | bash -s -- "$@"
UPD
chmod 755 /usr/local/bin/apexos-update
ok "apexos-update installed — run 'apexos-update' anytime to pull + rebuild"

# ── cerebro-infer embedding pre-warm ──────────────────────────────────────────
if [[ "$TIER" != "nano" && -n "$EMBED_MODEL" ]]; then
  hdr "Embedding model pre-warm (cerebro-infer)"
  info "Pre-warming $EMBED_MODEL (~33 MB Separated Q8_0 weights on first run) …"

  CEREBRO_ENV=(
    CEREBRO_DATA_DIR=/var/lib/agentd/cerebro
    CEREBRO_MODEL_DIR=/var/lib/agentd/cerebro/models
    FASTEMBED_CACHE_DIR=/var/lib/agentd/cerebro/models
    CEREBRO_EMBED_MODEL="$EMBED_MODEL"
    RUST_LOG=warn
  )

  PREWARM_OUT=$(
    printf '%s\n%s\n' \
      '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"prewarm","version":"0.1"}}}' \
      '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"recall","arguments":{"query":"install prewarm embedding model warmup"}}}' \
    | sudo -u agentd env "${CEREBRO_ENV[@]}" /usr/local/bin/cerebro-mcp 2>/dev/null || true
  )
  if echo "$PREWARM_OUT" | grep -q '"result"' \
     && ! echo "$PREWARM_OUT" | grep -q '"isError":true' \
     && find /var/lib/agentd/cerebro/models \( -name '*.safetensors' -o -name '*.onnx' \) -print -quit 2>/dev/null | grep -q .; then
    ok "Embedding model cached (cerebro-infer Q8_0/safetensors verified in /var/lib/agentd/cerebro/models)"
  else
    warn "Pre-warm incomplete or fell back to FTS5 (no model weights in /var/lib/agentd/cerebro/models) — model will retry download on next start"
  fi
fi

# ── Start services ─────────────────────────────────────────────────────────────
hdr "Starting services"

svc_start() {
  local name="$1" label="${2:-$1}"
  systemctl restart "$name"
  local tries=0
  while (( tries < 8 )); do
    systemctl is-active "$name" &>/dev/null && { ok "$label running"; return 0; }
    sleep 1; (( tries++ ))
  done
  warn "$label failed to start — check: journalctl -u $name -n 20 --no-pager"
  return 1
}

# Restart privilege-separated tool workers & voice sidecars BEFORE agentd so
# `apexos-update` swaps live worker processes onto the new binary and isolated
# `/run/apexos/{fs,net,dev}/tools.sock` sockets (`systemctl enable --now` is a
# no-op on already-running units!). Remove stale pre-S2g flat sockets too.
rm -f /run/apexos/tools-fs.sock /run/apexos/tools-net.sock /run/apexos/tools-dev.sock 2>/dev/null || true
svc_start apexos-tools-fs "apexos-tools (fs)"
svc_start apexos-net      "apexos-net"
svc_start apexos-dev      "apexos-dev"
$VOICE_INSTALLED && { svc_start apex-tts "apex-tts" || true; }
$STT_INSTALLED   && { svc_start apex-stt "apex-stt" || true; }
# imaginarium before agentd so the MCP proxy's first calls find the daemon up
# (not load-bearing — the proxy client is per-call — just tidy).
$IMAGINARIUM_ACTIVE && { svc_start imaginarium "imaginarium" || true; }
svc_start agentd            "agentd"
$NO_SENSOR || svc_start apex-sensor-bridge "sensor-bridge"
svc_start apexos-mesh-bridge "mesh-bridge" || true
$NO_CEREBRO_API || svc_start cerebro-api   "cerebro-api"
if ! $NO_UI && ! $IS_DESKTOP; then
  if svc_start apexos-rs-ui "apexos-rs-ui"; then
    :
  elif $UI_AS_ROOT; then
    warn "kiosk UI failed even as root — journalctl -u apexos-rs-ui -n 40"
  else
    # Seatless linuxkms could not take DRM master as apexos-ui. Fall back once,
    # persist so the next apexos-update does not flap, keep token-only env.
    warn "kiosk UI failed as apexos-ui — retrying as root (APEXOS_UI_AS_ROOT)"
    UI_AS_ROOT=true
    apply_kiosk_ui_identity
    write_install_conf
    systemctl daemon-reload
    svc_start apexos-rs-ui "apexos-rs-ui (root DRM fallback)" \
      || warn "kiosk UI still down — journalctl -u apexos-rs-ui -n 40"
  fi
fi

# ── Health check ──────────────────────────────────────────────────────────────
hdr "Health check"

HEALTH_PASS=0; HEALTH_FAIL=0
check() {
  local label="$1" result="$2"
  if [[ "$result" == "pass" ]]; then
    ok "$label"; (( HEALTH_PASS++ ))
  else
    warn "$label — $result"; (( HEALTH_FAIL++ ))
  fi
}

# agentd WebSocket responds — pass token if set
_hc_token=$(grep "^AGENTD_TOKEN=" "$ENV_FILE" 2>/dev/null | cut -d= -f2 || true)
_hc_auth=()
[[ -n "$_hc_token" ]] && _hc_auth=(-H "Authorization: Bearer $_hc_token")
if curl -sf --max-time 4 -o /dev/null \
    "${_hc_auth[@]}" \
    -H "Upgrade: websocket" -H "Connection: Upgrade" \
    -H "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==" \
    -H "Sec-WebSocket-Version: 13" \
    "http://localhost:8787/ws" 2>/dev/null \
   || systemctl is-active agentd &>/dev/null; then
  check "agentd WS on :8787" "pass"
else
  check "agentd WS on :8787" "not responding"
fi

# cerebro tools loaded — check journal
if systemctl is-active agentd &>/dev/null; then
  TOOLS=$(journalctl -u agentd -n 30 --no-pager 2>/dev/null | grep -oP "\d+ tools" | head -1)
  [[ -n "$TOOLS" ]] \
    && check "cerebro-mcp ($TOOLS loaded)" "pass" \
    || check "cerebro-mcp tools" "not confirmed — check journalctl -u agentd"
fi

$NO_SENSOR      || { systemctl is-active apex-sensor-bridge &>/dev/null \
    && check "apex-sensor-bridge" "pass" \
    || check "apex-sensor-bridge" "not running"; }

{ systemctl is-active apexos-mesh-bridge &>/dev/null \
    && check "apexos-mesh-bridge" "pass" \
    || check "apexos-mesh-bridge" "not running"; }

$NO_CEREBRO_API || { systemctl is-active cerebro-api &>/dev/null \
    && check "cerebro-api on :8765" "pass" \
    || check "cerebro-api on :8765" "not running"; }

# imaginarium: /health is the one unauthenticated route — a clean liveness probe.
if $IMAGINARIUM_ACTIVE; then
  if curl -sf --max-time 4 -o /dev/null http://127.0.0.1:8791/health 2>/dev/null; then
    if $IMAGINARIUM_HAS_CLOUD_KEYS; then
      check "imaginarium node on :8791 (Forge + cloud gen)" "pass"
    else
      check "imaginarium node on :8791 (\$0 local Forge/Craft mode)" "pass"
    fi
  else
    check "imaginarium node on :8791" "not responding"
  fi
fi

{ $NO_UI || $IS_DESKTOP; } || { systemctl is-active apexos-rs-ui &>/dev/null \
    && check "apexos-rs-ui (KMS display)" "pass" \
    || check "apexos-rs-ui (KMS display)" "not running"; }
$IS_DESKTOP && { [[ -x /usr/local/bin/apexos-rs-ui ]] \
    && check "apexos-rs-ui (desktop window — launch from app menu)" "pass" \
    || check "apexos-rs-ui (desktop)" "binary missing"; } || true

API_CHECK=""
_cfg_backend=$(_envval "$ENV_FILE" AGENTD_BACKEND)
if [[ -n "$(_envval "$ENV_FILE" GEMINI_API_KEY)" \
   || -n "$(_envval "$ENV_FILE" ANTHROPIC_API_KEY)" \
   || -n "$(_envval "$ENV_FILE" OPENROUTER_API_KEY)" \
   || -n "$(_envval "$ENV_FILE" XAI_API_KEY)" \
   || -n "$(_envval "$ENV_FILE" OAI_API_KEY)" \
   || "$_cfg_backend" == "ollama" \
   || "$_cfg_backend" == "apexrouter" \
   || "$_cfg_backend" == "vllm" ]]; then
  check "Inference substrate (${_cfg_backend:-configured})" "pass"
else
  API_CHECK="not set"
  check "Inference API key / backend" "not set — configure in :8787 Settings or $ENV_FILE"
fi

# ── Done ───────────────────────────────────────────────────────────────────────
echo ""
echo -e "${GREEN}${BOLD}  ✓ ApexOS-RS installed — tier: $TIER / mode: $MODE${NC}"
echo -e "  ${DIM}Health: ${HEALTH_PASS} passed, ${HEALTH_FAIL} warnings${NC}"
echo ""
echo -e "  ${DIM}Agent UI:         http://$(hostname -I | awk '{print $1}'):8787${NC}"
! $NO_CEREBRO_API && echo -e "  ${DIM}Cerebro dash:     http://localhost:8765${NC}" || true
! $NO_UI          && echo -e "  ${DIM}Display:          KMS/DRM on /dev/tty7 (1920×1080)${NC}" || true
[[ -n "$API_CHECK" ]] && \
  echo -e "  ${YELLOW}  ⚠  Set key in :8787 Settings or echo 'GEMINI_API_KEY=...' >> $ENV_FILE${NC}" || true
if $IMAGINARIUM_INSTALLED && ! $IMAGINARIUM_HAS_CLOUD_KEYS; then
  echo -e "  ${DIM}  🖼  Imaginarium: \$0 local Audio/Visual Forge & Craft live (:8791); add XAI_API_KEY / GEMINI_API_KEY to $IMAG_ENV + restart imaginarium for cloud gen${NC}"
fi
echo ""
echo -e "  ${DIM}Logs:    sudo journalctl -u agentd -f${NC}"
echo -e "  ${DIM}Install: $LOG${NC}"
echo -e "  ${DIM}Update:  apexos-update   (pull + rebuild + hot-swap)${NC}"
echo ""
if $SENSOR_I2C_PROVISIONED; then
  echo -e "  ${YELLOW}  🌡  Sensor head: I2C enabled — ${BOLD}reboot${NC}${YELLOW} to activate /dev/i2c-*.${NC}"
  echo -e "  ${DIM}     BME688/MLX90640 readings also need the external SensorHead dashboard"
  echo -e "       (github.com/buckster123/SensorHead) running + SENSORHEAD_URL set on the"
  echo -e "       bridge — see the sensor-head recipe in docs/gotchas.md.${NC}"
  echo ""
fi

# ── TUI: Final summary ────────────────────────────────────────────────────────
if ! $YES && $HAVE_WHIPTAIL; then
  STATUS_BODY="ApexOS-RS is live on your device!\n\n"
  STATUS_BODY+="Health: ${HEALTH_PASS} checks passed"
  (( HEALTH_FAIL > 0 )) && STATUS_BODY+=", ${HEALTH_FAIL} warnings" || STATUS_BODY+="."
  STATUS_BODY+="\n\nAccess points:\n"
  STATUS_BODY+="  • Agent UI:  http://$(hostname -I | awk '{print $1}'):8787\n"
  ! $NO_CEREBRO_API && STATUS_BODY+="  • Cerebro:   http://localhost:8765\n" || true
  ! $NO_UI          && STATUS_BODY+="  • Display:   KMS/DRM on HDMI (auto-started)\n" || true
  [[ -n "$API_CHECK" ]] && STATUS_BODY+="\n⚠  Configure an API key or local backend in\n   :8787 Settings or $ENV_FILE." || true
  $SENSOR_I2C_PROVISIONED && STATUS_BODY+="\n\n🌡  Sensor head: I2C enabled — REBOOT to activate.\n   BME688/MLX90640 also need the external SensorHead\n   dashboard + SENSORHEAD_URL (see CLAUDE.md)." || true
  STATUS_BODY+="\n\nInstall log: $LOG"
  tui_msg "Installation Complete" "$STATUS_BODY"
fi

echo "── ApexOS-RS install finished $(date) ──"
# Give the tee pipe time to flush before the process exits
sleep 1
