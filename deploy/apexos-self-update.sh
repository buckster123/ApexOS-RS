#!/bin/sh
# apexos-self-update.sh — the agentd self-update watchdog (docs/self-update.md, slice 2).
#
# Runs as ROOT (systemd oneshot, triggered by apexos-self-update.path the moment
# /var/lib/agentd/update/request.json appears). This is the SURVIVOR: deliberately
# simpler + more robust than the daemon it supervises — POSIX sh, no compilation,
# external tools limited to coreutils + systemctl (+ jq if present, safe escaped
# fallback otherwise). agentd (non-root) only ever *writes a request*; this privileged
# swap lives behind that boundary so a buggy/compromised agentd cannot brick the node.
#
# C-17b HARDENING:
#   1. Root-authoritative watchdog lock, phase state (`BACKED_UP` | `SWAPPED`), and
#      probation `confirmed.json` live in root-owned `STATE_DIR`
#      (`/var/lib/apexos-self-update`, mode 0700), outside agentd-writable `UPDATE_DIR`.
#   2. Every read/write inside `UPDATE_DIR` refuses symlinks (`[ ! -L ... ]`), unlinks
#      any planted symlink at outcome destinations, writes through `mktemp` (`O_EXCL`),
#      and renames via `mv -Tf` (never following destination symlinks).
#   3. Outcome JSON strings are escaped via `jq -n` (or control/quote-escaped fallback).

set -u

UPDATE_DIR="${AGENTD_UPDATE_DIR:-/var/lib/agentd/update}"
STATE_DIR="${APEXOS_SELF_UPDATE_STATE_DIR:-/var/lib/apexos-self-update}"
BIN="${APEXOS_SELF_UPDATE_BIN:-/usr/local/bin/agentd}"
PREV="${BIN}.prev"
SYSTEMCTL="${APEXOS_SELF_UPDATE_SYSTEMCTL:-systemctl}"
REQ="$UPDATE_DIR/request.json"
HEALTH="$UPDATE_DIR/health.json"
STATE="$STATE_DIR/state"            # root-owned phase marker: BACKED_UP | SWAPPED
LOCK="$STATE_DIR/watchdog.lock"     # root-owned flock file
STAGED="$UPDATE_DIR/agentd.staged"  # fixed staging path — never read from request.json
POLL_INTERVAL="${APEXOS_SELF_UPDATE_POLL:-2}"

log()  { echo "[self-update] $*"; }
now()  { date +%s; }
sctl() { "$SYSTEMCTL" "$@"; }

if [ -L "$STATE_DIR" ]; then
  log "REFUSING: STATE_DIR is a symlink ($STATE_DIR)"
  exit 1
fi
mkdir -p "$STATE_DIR" 2>/dev/null || { log "cannot create $STATE_DIR"; exit 1; }
chmod 0700 "$STATE_DIR" 2>/dev/null || true

if [ -L "$UPDATE_DIR" ] || [ ! -d "$UPDATE_DIR" ]; then
  log "REFUSING: UPDATE_DIR missing or symlink ($UPDATE_DIR)"
  exit 1
fi

# Read one flat string/number field from a non-symlink JSON file.
jget() { # $1=file $2=key
  [ ! -L "$1" ] && [ -f "$1" ] || return 1
  if command -v jq >/dev/null 2>&1; then
    jq -r --arg k "$2" '.[$k] // empty' "$1" 2>/dev/null
  else
    grep -m1 "\"$2\"" "$1" 2>/dev/null \
      | sed 's/^[^:]*:[[:space:]]*//; s/^"//; s/"\{0,1\},\{0,1\}[[:space:]]*$//'
  fi
}

json_escape() {
  printf '%s' "$1" | tr -d '\000-\037' | sed 's/\\/\\\\/g; s/"/\\"/g'
}

format_outcome_json() { # $1=outcome $2=reason $3=target $4=prev $5=ts
  if command -v jq >/dev/null 2>&1; then
    jq -n \
      --arg outcome "$1" \
      --arg reason "$2" \
      --arg target_commit "$3" \
      --arg prev_commit "$4" \
      --argjson ts "$5" \
      '{outcome:$outcome, reason:$reason, target_commit:$target_commit, prev_commit:$prev_commit, ts:$ts}'
  else
    cat <<EOF
{
  "outcome": "$(json_escape "$1")",
  "reason": "$(json_escape "$2")",
  "target_commit": "$(json_escape "$3")",
  "prev_commit": "$(json_escape "$4")",
  "ts": $5
}
EOF
  fi
}

# Atomically write JSON to $1/$2 without following any symlink in $1 (C-17b).
safe_write_file() { # $1=dir $2=basename $3=content
  _dir="$1"
  _base="$2"
  _dest="$_dir/$_base"
  [ ! -L "$_dir" ] && [ -d "$_dir" ] || return 1
  if [ -L "$_dest" ]; then
    rm -f "$_dest" 2>/dev/null || return 1
  fi
  if [ -d "$_dest" ]; then
    log "REFUSING: outcome destination is a directory ($_dest)"
    return 1
  fi
  _tmp=$(mktemp "$_dir/.wd.XXXXXX" 2>/dev/null) || return 1
  printf '%s\n' "$3" > "$_tmp" || { rm -f "$_tmp"; return 1; }
  chmod 0644 "$_tmp" 2>/dev/null || true
  mv -Tf "$_tmp" "$_dest" 2>/dev/null || { rm -f "$_tmp"; return 1; }
  return 0
}

write_outcome() { # $1=basename(confirmed.json|rolled-back.json|rejected.json) $2=reason
  _ts=$(now)
  _json=$(format_outcome_json "${1%.json}" "$2" "${TARGET:-}" "${PREVC:-}" "$_ts")
  # Authoritative root-owned marker for probation rollback (apexos-rollback.sh).
  if [ "$1" = "confirmed.json" ]; then
    safe_write_file "$STATE_DIR" "confirmed.json" "$_json" || true
  elif [ "$1" = "rolled-back.json" ]; then
    rm -f "$STATE_DIR/confirmed.json" 2>/dev/null || true
    safe_write_file "$STATE_DIR" "rolled-back.json" "$_json" || true
  fi
  # Agent-readable mirror inside UPDATE_DIR (guarded against planted symlinks).
  safe_write_file "$UPDATE_DIR" "$1" "$_json" || log "WARNING: could not mirror $1 into $UPDATE_DIR"
}

finish() {
  rm -f "$STAGED" "$REQ" "$STATE" "$UPDATE_DIR/state" 2>/dev/null || true
}

is_sha256() {
  printf '%s' "$1" | grep -Eq '^[0-9a-fA-F]{64}$'
}

# Regular file, not a symlink, same uid as request.json.
staged_file_ok() {
  [ ! -L "$REQ" ] && [ -f "$REQ" ] || return 1
  [ -e "$STAGED" ] || return 1
  [ ! -L "$STAGED" ] || return 1
  [ -f "$STAGED" ] || return 1
  if command -v stat >/dev/null 2>&1; then
    _ru=$(stat -c %u "$REQ" 2>/dev/null) || return 1
    _su=$(stat -c %u "$STAGED" 2>/dev/null) || return 1
    [ "$_ru" = "$_su" ] || return 1
  fi
  return 0
}

is_healthy_target() {
  [ ! -L "$HEALTH" ] && [ -f "$HEALTH" ] || return 1
  _st=$(jget "$HEALTH" status) || return 1
  _cm=$(jget "$HEALTH" commit) || return 1
  _ba=$(jget "$HEALTH" booted_at) || return 1
  [ "$_st" = "healthy" ] || return 1
  [ "$_cm" = "$TARGET" ] || return 1
  [ -n "$_ba" ] || return 1
  [ "$_ba" -ge "$CREATED" ] 2>/dev/null || return 1
  return 0
}

poll_health() {
  _deadline=$(( $(now) + TIMEOUT ))
  while [ "$(now)" -lt "$_deadline" ]; do
    is_healthy_target && return 0
    if [ "$(sctl is-active agentd 2>/dev/null)" = "failed" ]; then
      log "agentd unit failed during probe"
      return 1
    fi
    sleep "$POLL_INTERVAL"
  done
  return 1
}

swap_in() { # $1=source binary  $2=optional expected sha256
  [ ! -L "$1" ] && [ -f "$1" ] || return 1
  [ ! -L "$BIN.new.$$" ] || rm -f "$BIN.new.$$"
  cp -f "$1" "$BIN.new.$$" || return 1
  if [ -n "${2:-}" ]; then
    _got=$(sha256sum "$BIN.new.$$" 2>/dev/null | cut -d' ' -f1)
    if [ "$_got" != "$2" ]; then
      rm -f "$BIN.new.$$"
      return 1
    fi
  fi
  mv -Tf "$BIN.new.$$" "$BIN"
}

rollback() { # $1=reason
  log "ROLLBACK: $1"
  if [ ! -L "$PREV" ] && [ -f "$PREV" ]; then
    sctl stop agentd 2>/dev/null
    if swap_in "$PREV"; then
      sctl start agentd 2>/dev/null
      write_outcome rolled-back.json "$1"
      log "restored known-good agentd.prev ($PREVC)"
    else
      sctl start agentd 2>/dev/null
      write_outcome rolled-back.json "$1 (restore mv failed!)"
      log "WARNING: restore of agentd.prev failed"
    fi
  else
    write_outcome rolled-back.json "$1 (no agentd.prev to restore!)"
    log "WARNING: no agentd.prev present — cannot restore"
  fi
  finish
}

# ── serialize concurrent triggers (inside root-owned STATE_DIR) ────────────────
if command -v flock >/dev/null 2>&1; then
  [ ! -L "$LOCK" ] || rm -f "$LOCK"
  exec 9>"$LOCK"
  flock -n 9 || { log "another watchdog run holds the lock — exiting"; exit 0; }
fi

if [ -L "$REQ" ]; then
  log "REFUSING: request.json is a symlink — unlinking"
  rm -f "$REQ"
  exit 0
fi
[ -f "$REQ" ] || { log "no request.json — nothing to do"; exit 0; }

TARGET=""; PREVC=""
STAGED_SHA=$(jget "$REQ" staged_sha256 || true)
TARGET=$(jget "$REQ" target_commit || true)
PREVC=$(jget "$REQ" prev_commit || true)
CREATED=$(jget "$REQ" created_at || true)
TIMEOUT=$(jget "$REQ" timeout || true)
[ -n "$TIMEOUT" ] || TIMEOUT=120

reject() { # $1=log  $2=outcome reason
  log "$1 — rejecting, daemon untouched"
  write_outcome rejected.json "$2"
  finish
  exit 0
}

if ! is_sha256 "$STAGED_SHA"; then
  reject "staged_sha256 missing or not 64 hex" "staged_sha256 required"
fi
if [ -z "$TARGET" ]; then
  reject "target_commit missing" "target_commit required"
fi
printf '%s' "$CREATED" | grep -Eq '^[0-9]+$' || reject "created_at not numeric" "created_at required"
printf '%s' "$TIMEOUT" | grep -Eq '^[0-9]+$' || reject "timeout not numeric" "timeout required"

PHASE=""
if [ ! -L "$STATE" ] && [ -f "$STATE" ]; then
  PHASE=$(cat "$STATE" 2>/dev/null)
fi
log "request: target=$TARGET prev=$PREVC timeout=${TIMEOUT}s phase='${PHASE:-fresh}'"

# ── reconciliation: post-swap power loss ────────────────────────────────────────
if [ "$PHASE" = "SWAPPED" ] && is_healthy_target; then
  write_outcome confirmed.json "healthy after swap (reconciled at boot)"
  log "confirmed (reconciled): $TARGET healthy"
  finish
  exit 0
fi

if [ "$PHASE" = "SWAPPED" ]; then
  log "resuming post-swap health poll for $TARGET"
  if poll_health; then
    write_outcome confirmed.json "healthy after swap"
    log "confirmed: $TARGET healthy"
    finish
  else
    rollback "health timeout after swap"
  fi
  exit 0
fi

# ── stage A: verify staged binary (PRE-SWAP — live daemon untouched on failure) ──
if ! staged_file_ok; then
  reject "staged binary missing, symlink, or wrong owner ($STAGED)" "staged binary missing or unsafe"
fi
actual=$(sha256sum "$STAGED" 2>/dev/null | cut -d' ' -f1)
if [ "$actual" != "$STAGED_SHA" ]; then
  reject "sha256 mismatch (want=$STAGED_SHA got=$actual)" "staged sha256 mismatch"
fi
log "staged sha256 verified"

# ── stage B: back up the current known-good binary (FRESH runs only) ─────────────
if [ "$PHASE" != "BACKED_UP" ]; then
  [ ! -L "$PREV" ] || rm -f "$PREV"
  if ! cp -f "$BIN" "$PREV"; then
    log "backup of live binary failed — rejecting, daemon untouched"
    write_outcome rejected.json "backup failed"
    finish; exit 0
  fi
  safe_write_file "$STATE_DIR" "state" "BACKED_UP" || {
    write_outcome rejected.json "state write failed"
    finish; exit 0
  }
  log "backed up current binary → agentd.prev"
fi

# ── stage C: swap (stop → atomic rename → start) + mark SWAPPED ──────────────────
sctl stop agentd 2>/dev/null
if ! swap_in "$STAGED" "$STAGED_SHA"; then
  log "swap failed — restoring backup"
  swap_in "$PREV"
  sctl start agentd 2>/dev/null
  write_outcome rolled-back.json "swap failed"
  finish; exit 0
fi
safe_write_file "$STATE_DIR" "state" "SWAPPED" || true
sctl start agentd 2>/dev/null
log "swapped in staged binary; polling health (timeout ${TIMEOUT}s)"

# ── stage D: health-gated confirm / rollback ─────────────────────────────────────
if poll_health; then
  write_outcome confirmed.json "healthy after swap"
  log "confirmed: $TARGET healthy"
  finish
else
  rollback "health timeout"
fi
exit 0
