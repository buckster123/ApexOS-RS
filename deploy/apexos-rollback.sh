#!/bin/sh
# apexos-rollback.sh — probation crash-loop guard (self-update slice 5, C-17b hardened).
#
# Triggered by `agentd.service`'s `OnFailure=` when systemd's StartLimit trips.
# Reads the root-authoritative `$STATE_DIR/confirmed.json` written by
# `apexos-self-update.sh` (so an unprivileged agentd cannot forge or delete probation
# markers inside `/var/lib/agentd/update`) and writes `rolled-back.json` atomically
# without following symlinks.
set -u

UPDATE_DIR="${AGENTD_UPDATE_DIR:-/var/lib/agentd/update}"
STATE_DIR="${APEXOS_SELF_UPDATE_STATE_DIR:-/var/lib/apexos-self-update}"
BIN="${APEXOS_SELF_UPDATE_BIN:-/usr/local/bin/agentd}"
PREV="${BIN}.prev"
SYSTEMCTL="${APEXOS_SELF_UPDATE_SYSTEMCTL:-systemctl}"
PROBATION_WINDOW="${APEXOS_PROBATION_WINDOW:-600}"
CONFIRMED="$STATE_DIR/confirmed.json"

log()  { echo "[probation] $*"; }
now()  { date +%s; }
sctl() { "$SYSTEMCTL" "$@"; }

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

safe_write_file() { # $1=dir $2=basename $3=content
  _dir="$1"
  _base="$2"
  _dest="$_dir/$_base"
  [ ! -L "$_dir" ] && [ -d "$_dir" ] || return 1
  if [ -L "$_dest" ]; then
    rm -f "$_dest" 2>/dev/null || return 1
  fi
  [ ! -d "$_dest" ] || return 1
  _tmp=$(mktemp "$_dir/.rb.XXXXXX" 2>/dev/null) || return 1
  printf '%s\n' "$3" > "$_tmp" || { rm -f "$_tmp"; return 1; }
  chmod 0644 "$_tmp" 2>/dev/null || true
  mv -Tf "$_tmp" "$_dest" 2>/dev/null || { rm -f "$_tmp"; return 1; }
  return 0
}

# ── guards: only a RECENT root-owned confirmed self-update justifies rollback ──
[ ! -L "$CONFIRMED" ] && [ -f "$CONFIRMED" ] || {
  log "no root confirmed.json — not a self-update regression; leaving agentd to systemd"
  exit 0
}
[ ! -L "$PREV" ] && [ -f "$PREV" ] || {
  log "no agentd.prev to restore; leaving to systemd"
  exit 0
}

TS=$(jget "$CONFIRMED" ts || true)
case "$TS" in ""|*[!0-9]*) TS=0 ;; esac
AGE=$(( $(now) - TS ))
if [ "$AGE" -gt "$PROBATION_WINDOW" ]; then
  log "last confirm was ${AGE}s ago (> ${PROBATION_WINDOW}s) — not a fresh-update crash; leaving to systemd"
  exit 0
fi
TARGET=$(jget "$CONFIRMED" target_commit || true)
PREVC=$(jget "$CONFIRMED" prev_commit || true)

# Anti-loop: CONSUME the authoritative confirm marker first.
[ ! -L "$STATE_DIR/confirmed.superseded.json" ] || rm -f "$STATE_DIR/confirmed.superseded.json"
mv -Tf "$CONFIRMED" "$STATE_DIR/confirmed.superseded.json" 2>/dev/null || rm -f "$CONFIRMED"
# Mirror cleanup in UPDATE_DIR without following symlinks.
if [ ! -L "$UPDATE_DIR" ] && [ -d "$UPDATE_DIR" ]; then
  if [ ! -L "$UPDATE_DIR/confirmed.json" ] && [ -f "$UPDATE_DIR/confirmed.json" ]; then
    [ ! -L "$UPDATE_DIR/confirmed.superseded.json" ] || rm -f "$UPDATE_DIR/confirmed.superseded.json"
    mv -Tf "$UPDATE_DIR/confirmed.json" "$UPDATE_DIR/confirmed.superseded.json" 2>/dev/null \
      || rm -f "$UPDATE_DIR/confirmed.json"
  elif [ -L "$UPDATE_DIR/confirmed.json" ]; then
    rm -f "$UPDATE_DIR/confirmed.json" 2>/dev/null || true
  fi
fi

log "PROBATION ROLLBACK: agentd crash-looped ${AGE}s after confirming $TARGET — restoring agentd.prev ($PREVC)"
sctl stop agentd 2>/dev/null
[ ! -L "$BIN.rollback.$$" ] || rm -f "$BIN.rollback.$$"
if cp -f "$PREV" "$BIN.rollback.$$" && mv -Tf "$BIN.rollback.$$" "$BIN"; then
  sctl reset-failed agentd 2>/dev/null
  sctl start agentd 2>/dev/null
  _reason="probation crash-loop (latent crash ${AGE}s after a passing health probe)"
  _ts=$(now)
  if command -v jq >/dev/null 2>&1; then
    _json=$(jq -n \
      --arg outcome "rolled-back" \
      --arg reason "$_reason" \
      --arg target_commit "$TARGET" \
      --arg prev_commit "$PREVC" \
      --argjson ts "$_ts" \
      '{outcome:$outcome, reason:$reason, target_commit:$target_commit, prev_commit:$prev_commit, ts:$ts}')
  else
    _json="{
  \"outcome\": \"rolled-back\",
  \"reason\": \"$(json_escape "$_reason")\",
  \"target_commit\": \"$(json_escape "$TARGET")\",
  \"prev_commit\": \"$(json_escape "$PREVC")\",
  \"ts\": $_ts
}"
  fi
  safe_write_file "$STATE_DIR" "rolled-back.json" "$_json" || true
  safe_write_file "$UPDATE_DIR" "rolled-back.json" "$_json" || true
  log "restored known-good agentd.prev"
else
  rm -f "$BIN.rollback.$$" 2>/dev/null || true
  sctl reset-failed agentd 2>/dev/null
  sctl start agentd 2>/dev/null
  log "WARNING: restore of agentd.prev failed"
fi
exit 0
