#!/usr/bin/env bash
# Shared confinement for the root USB helpers (usb-mount / usb-umount / usb-prep).
#
# Laws:
#   1. MEDIA_ROOT is a real directory (lstat), not a symlink, uid 0.
#   2. The mountpoint is one safe APEX-* component under MEDIA_ROOT.
#   3. An unmounted mountpoint is a real directory, not a symlink, uid 0.
#   4. realpath(mountpoint) equals the constructed MEDIA_ROOT/label.
#   5. umount only if /proc/self/mountinfo has that exact TARGET (topmost mount),
#      and the SOURCE is the expected block device (or its LABEL matches).
#   6. /etc/agentd/env is NEVER sourced as bash by root — parsed line-by-line (H-25).
#   7. Block-device ancestry climbs recursively across partitions, LUKS, LVM, and
#      btrfs `[/@subvol]` suffixes (H-25).

# Line-oriented env key parser — NEVER executes shell syntax as root (H-25).
_usb_envval() {
  local file="${1:?}" key="${2:?}"
  [[ -f "$file" && ! -L "$file" ]] || return 0
  grep -aE "^[[:space:]]*(export[[:space:]]+)?${key}=" "$file" 2>/dev/null \
    | head -1 \
    | sed -E 's/^[^=]*=//; s/^["'"'"']//; s/["'"'"']$//' \
    | tr -d '\r\n' || true
}

# Kernel device name (sdb1, nvme0n1p1, mmcblk0p1). No slashes, no `..`.
safe_kernel_dev() {
  [[ "${1:-}" =~ ^[A-Za-z0-9][A-Za-z0-9._+-]*$ ]] || return 1
  [[ "$1" != *..* ]] || return 1
  return 0
}

# Filesystem label → one path component. Mirrors valid_exo_label.
safe_exo_label() {
  local raw="${1:-}"
  [[ "$raw" == APEX-* ]] || return 1
  local s
  s="$(printf '%s' "$raw" | tr -cd 'A-Za-z0-9._-')"
  [[ -n "$s" && "$s" == "$raw" && "$s" != *..* && "$s" != APEX- ]] || return 1
  [[ "${#s}" -le 64 ]] || return 1
  printf '%s' "$s"
}

usb_workspace() {
  if [[ -n "${APEXOS_USB_WORKSPACE:-}" ]]; then
    printf '%s' "${APEXOS_USB_WORKSPACE%/}"
    return 0
  fi
  local env_file="${APEXOS_AGENTD_ENV_FILE:-/etc/agentd/env}"
  local w
  w="$(_usb_envval "$env_file" AGENTD_WORKSPACE)"
  [[ -n "$w" ]] || w="/var/lib/agentd/workspace"
  printf '%s' "${w%/}"
}

usb_media_root() {
  printf '%s' "$(usb_workspace)/media"
}

# Strip btrfs/bind `[/@subvol]` suffixes from findmnt SOURCE values (H-25).
strip_mount_subvol() {
  local raw="${1:-}"
  printf '%s' "${raw%%\[*}"
}

# Climb block-device PKNAME ancestry recursively (partitions, LUKS dm-crypt, LVM,
# /dev/mapper/* symlinks) up to 8 hops and print unique top-level kernel disk
# basenames (e.g. `nvme0n1`, `sda`), one per line (H-25).
top_disks_for_source() {
  local raw
  raw="$(strip_mount_subvol "${1:-}")"
  [[ -n "$raw" ]] || return 1

  local lsblk_bin="${APEXOS_LSBLK_CMD:-lsblk}"
  local resolved="$raw"
  if [[ -e "$raw" ]]; then
    resolved="$(realpath -e "$raw" 2>/dev/null || printf '%s' "$raw")"
  fi

  local -a queue=("$resolved")
  local -a tops=()
  local -A visited=()
  local depth=0

  while (( ${#queue[@]} > 0 && depth < 8 )); do
    local -a next_queue=()
    local cur parents p pdev
    for cur in "${queue[@]}"; do
      [[ -n "$cur" ]] || continue
      [[ -n "${visited[$cur]:-}" ]] && continue
      visited["$cur"]=1

      parents="$("$lsblk_bin" -ndo PKNAME "$cur" 2>/dev/null | awk 'NF {print $1}' || true)"
      if [[ -z "$parents" ]]; then
        tops+=("$(basename "$cur")")
      else
        while IFS= read -r p; do
          [[ -n "$p" ]] || continue
          if [[ "$p" == /* ]]; then pdev="$p"; else pdev="/dev/$p"; fi
          next_queue+=("$pdev")
        done <<< "$parents"
      fi
    done
    queue=("${next_queue[@]}")
    (( depth++ ))
  done

  # Fail closed if ancestry exceeded max depth without reaching a root disk.
  if (( ${#queue[@]} > 0 )); then
    return 1
  fi
  (( ${#tops[@]} > 0 )) || return 1
  printf '%s\n' "${tops[@]}" | awk '!seen[$0]++'
}

# lstat: refuse if the path is a symlink. `[ -d ]` follows — check -L first.
assert_not_symlink() {
  local p="${1:?}" what="${2:-path}"
  if [[ -L "$p" ]]; then
    echo "usb-confine: $what is a symlink: $p" >&2
    return 1
  fi
  return 0
}

# Real directory, not a symlink, owned by root. Fail closed if stat is missing.
assert_root_owned_dir() {
  local p="${1:?}" what="${2:-path}"
  assert_not_symlink "$p" "$what" || return 1
  if [[ ! -d "$p" ]]; then
    echo "usb-confine: $what is not a directory: $p" >&2
    return 1
  fi
  command -v stat >/dev/null 2>&1 || { echo "usb-confine: stat(1) required" >&2; return 1; }
  local u
  u="$(stat -c %u "$p" 2>/dev/null || true)"
  if [[ "$u" != 0 ]]; then
    echo "usb-confine: $what is not root-owned (uid=${u:-?}): $p" >&2
    return 1
  fi
  return 0
}

# String confine: $1 must be strictly under $2/ (prefix match on constructed path).
assert_under() {
  local path="${1:?}" root="${2:?}"
  case "$path" in
    "${root}/"*) return 0 ;;
    *) echo "usb-confine: $path is outside $root" >&2; return 1 ;;
  esac
}

# No symlink hop between MEDIA_ROOT and the mountpoint.
assert_canonical_mnt() {
  local mnt="${1:?}" expected="${2:?}"
  command -v realpath >/dev/null 2>&1 || { echo "usb-confine: realpath(1) required" >&2; return 1; }
  local got
  got="$(realpath -e "$mnt" 2>/dev/null || true)"
  if [[ -z "$got" || "$got" != "$expected" ]]; then
    echo "usb-confine: canonical path '$got' != '$expected'" >&2
    return 1
  fi
  return 0
}

# Exact TARGET lookup in mountinfo (kernel path, no symlink follow).
# Prints the TOPMOST (last matching) mount's SOURCE on success (M-24).
mountinfo_source_for() {
  local want="${1:?}"
  local mountinfo="${APEXOS_MOUNTINFO_PATH:-/proc/self/mountinfo}"
  [[ -r "$mountinfo" ]] || return 1
  local id parent majmin root target rest src last_src=""
  while read -r id parent majmin root target rest; do
    [[ "$target" == "$want" ]] || continue
    src="${rest#* - }"
    src="${src#* }"
    src="${src%% *}"
    [[ -n "$src" ]] && last_src="$src"
  done < "$mountinfo"
  [[ -n "$last_src" ]] || return 1
  printf '%s' "$last_src"
  return 0
}

# SOURCE matches the expected block device (path, realpath, or by-uuid/by-label).
source_is_dev() {
  local src
  src="$(strip_mount_subvol "${1:?}")"
  local dev="${2:?}"
  [[ "$src" == "$dev" ]] && return 0
  local rsrc rdev
  rdev="$(realpath -e "$dev" 2>/dev/null || true)"
  [[ -n "$rdev" && "$src" == "$rdev" ]] && return 0
  rsrc="$(realpath -e "$src" 2>/dev/null || true)"
  [[ -n "$rsrc" && -n "$rdev" && "$rsrc" == "$rdev" ]] && return 0
  return 1
}

# Reclaim / create MEDIA_ROOT as a root-owned real directory + sentinel so
# agentd cannot rmdir it (parent workspace is agentd-writable).
ensure_media_root() {
  local media="${1:?}"
  assert_not_symlink "$media" "media root" || return 1
  if [[ ! -e "$media" ]]; then
    local parent
    parent="$(dirname "$media")"
    assert_not_symlink "$parent" "workspace" || return 1
    [[ -d "$parent" ]] || { echo "usb-confine: workspace missing: $parent" >&2; return 1; }
    mkdir -m 0755 "$media" || return 1
  fi
  if [[ -d "$media" && ! -L "$media" ]]; then
    chown root:root "$media" 2>/dev/null || true
    chmod 0755 "$media" 2>/dev/null || true
  fi
  assert_root_owned_dir "$media" "media root" || return 1
  local sentinel="${media}/.apexos-media"
  if [[ -L "$sentinel" ]]; then
    echo "usb-confine: refusing symlink sentinel $sentinel" >&2
    return 1
  fi
  if [[ ! -e "$sentinel" ]]; then
    : > "$sentinel" || return 1
  fi
  chown root:root "$sentinel" 2>/dev/null || true
  chmod 0444 "$sentinel" 2>/dev/null || true
  return 0
}

# Create or reclaim one mountpoint under a verified media root. Prints MNT.
prepare_mountpoint() {
  local media="${1:?}" label="${2:?}"
  local mnt="${media}/${label}"
  assert_under "$mnt" "$media" || return 1
  assert_not_symlink "$mnt" "mountpoint" || return 1
  if [[ ! -e "$mnt" ]]; then
    mkdir -m 0755 "$mnt" || return 1
    chown root:root "$mnt" 2>/dev/null || true
  elif [[ -d "$mnt" ]] && ! mountinfo_source_for "$mnt" >/dev/null; then
    chown root:root "$mnt" 2>/dev/null || true
    chmod 0755 "$mnt" 2>/dev/null || true
  fi
  if ! mountinfo_source_for "$mnt" >/dev/null; then
    assert_root_owned_dir "$mnt" "mountpoint" || return 1
  else
    assert_not_symlink "$mnt" "mountpoint" || return 1
    [[ -d "$mnt" ]] || { echo "usb-confine: mountpoint is not a directory: $mnt" >&2; return 1; }
  fi
  local expected
  expected="$(realpath -e "$media")/${label}"
  assert_canonical_mnt "$mnt" "$expected" || return 1
  printf '%s' "$mnt"
}

# Ready to umount: not a symlink, exact TARGET in mountinfo, SOURCE ok.
# Prints SOURCE. Returns 1 if the path is hostile; 2 if not mounted.
assert_umount_ok() {
  local mnt="${1:?}" expected_dev="${2:-}" expected_label="${3:-}"
  assert_not_symlink "$mnt" "umount target" || return 1
  local src
  src="$(mountinfo_source_for "$mnt" || true)"
  if [[ -z "$src" ]]; then
    return 2
  fi
  if [[ -n "$expected_dev" ]]; then
    source_is_dev "$src" "$expected_dev" || {
      echo "usb-confine: mount at $mnt is $src, not $expected_dev" >&2
      return 1
    }
  fi
  if [[ -n "$expected_label" ]]; then
    local have
    have="$(blkid -s LABEL -o value "$(strip_mount_subvol "$src")" 2>/dev/null || true)"
    if [[ -n "$have" && "$have" != "$expected_label" ]]; then
      echo "usb-confine: mount at $mnt has label '$have', not '$expected_label'" >&2
      return 1
    fi
  fi
  printf '%s' "$src"
  return 0
}

# Remove an empty leftover mountpoint — never rm -f, never follow a symlink.
rmdir_mountpoint() {
  local mnt="${1:?}"
  [[ -L "$mnt" ]] && return 0
  [[ -d "$mnt" ]] || return 0
  local u
  u="$(stat -c %u "$mnt" 2>/dev/null || true)"
  [[ "$u" == 0 ]] || return 0
  rmdir "$mnt" 2>/dev/null || true
}
