#!/usr/bin/env bash
# scripts/backup-apexos.sh — Non-secret host metadata + WAL-safe Cerebro backup capsule
# Usage: ./scripts/backup-apexos.sh [--tag <label>]
set -euo pipefail
umask 077

TAG="manual"
while [[ $# -gt 0 ]]; do
    case "$1" in
        --tag) TAG="${2:-manual}"; shift 2 ;;
        *) echo "Unknown arg: $1 (usage: $0 [--tag <label>])" >&2; exit 2 ;;
    esac
done

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CEREBRO_SIBLING="$(dirname "${REPO_ROOT}")/CerebroCortex-RS"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)-${TAG}"
BACKUP_BASE="${APEXOS_BACKUP_DIR:-$HOME/.backups/apexos-rs}"
DEST="${BACKUP_BASE}/${STAMP}"

mkdir -p "${DEST}/git" "${DEST}/docs"
chmod 700 "${BACKUP_BASE}" "${DEST}"

# 1. Delegate WAL-safe multi-brain SQLite backup to sibling CerebroCortex-RS when present.
if [[ -x "${CEREBRO_SIBLING}/scripts/backup-cerebro.sh" ]]; then
    "${CEREBRO_SIBLING}/scripts/backup-cerebro.sh" --tag "apexos-${TAG}" || {
        echo "WARN: direct backup-cerebro.sh returned non-zero (if /var/lib/agentd/cerebro/cerebro.db is 0600 agentd:agentd, run service-brain backup with sudo -u agentd)" >&2
    }
fi

# 2. Capture git bundle + non-secret host metadata (never reads or prints secret contents).
python3 -I - "${REPO_ROOT}" "${DEST}" <<'PY'
import datetime, glob, hashlib, json, os, pathlib, shutil, subprocess, sys

repo_root = pathlib.Path(sys.argv[1])
dest = pathlib.Path(sys.argv[2])

avail_gb = shutil.disk_usage(str(dest)).free / (1024 ** 3)
if avail_gb < 1.0:
    raise SystemExit(f"ABORT: low disk space ({avail_gb:.2f} GB free < 1.00 GB safety floor)")

def sha256_file(p: pathlib.Path) -> str:
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()

def stat_entry(p: pathlib.Path):
    try:
        st = p.lstat()
        return {
            "path": str(p),
            "exists": True,
            "mode_octal": oct(st.st_mode & 0o7777),
            "uid": st.st_uid,
            "gid": st.st_gid,
            "size_bytes": st.st_size,
            "mtime_utc": datetime.datetime.fromtimestamp(st.st_mtime, datetime.timezone.utc).isoformat(),
            "is_symlink": p.is_symlink(),
        }
    except PermissionError:
        return {"path": str(p), "exists": "permission_denied"}
    except FileNotFoundError:
        return {"path": str(p), "exists": False}

bundle = dest / "git" / "ApexOS-RS-all.bundle"
subprocess.run(["git", "-C", str(repo_root), "bundle", "create", str(bundle), "--all"],
               check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
subprocess.run(["git", "-C", str(repo_root), "bundle", "verify", str(bundle)],
               check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
os.chmod(bundle, 0o600)

etc_paths = [pathlib.Path("/etc/agentd")] + sorted(pathlib.Path(x) for x in glob.glob("/etc/agentd/*"))
var_probes = [
    pathlib.Path("/var/lib/agentd"),
    pathlib.Path("/var/lib/agentd/cerebro"),
    pathlib.Path("/var/lib/agentd/cerebro/cerebro.db"),
    pathlib.Path("/var/lib/agentd/workspace"),
    pathlib.Path("/var/lib/agentd/ui"),
    pathlib.Path("/var/lib/agentd/update"),
    pathlib.Path("/var/lib/agentd/update/health.json"),
]
bins = []
for b in (
    "/usr/local/bin/agentd",
    "/usr/local/bin/apexos-tools",
    "/usr/local/bin/apexos-rs-ui",
    "/usr/local/bin/apex-sensor-bridge",
    "/usr/local/bin/apexos-mesh-bridge",
    "/usr/local/bin/cerebro-mcp",
    "/usr/local/bin/cerebro-api",
    "/usr/local/bin/cerebro",
):
    bp = pathlib.Path(b)
    if bp.exists() and os.access(bp, os.R_OK):
        bins.append({**stat_entry(bp), "sha256": sha256_file(bp)})
    else:
        bins.append(stat_entry(bp))

health_public = None
hp = pathlib.Path("/var/lib/agentd/update/health.json")
if hp.exists() and os.access(hp, os.R_OK):
    try:
        raw = json.loads(hp.read_text())
        health_public = {k: raw.get(k) for k in ("status", "commit", "booted_at", "uptime_secs")}
    except Exception as e:
        health_public = {"error": str(e)}

units = {}
for u in ("agentd", "cerebro-api", "apexos-rs-ui", "apex-tts", "apex-stt", "apex-sensor-bridge", "apexos-tools-fs", "apexos-net", "apexos-dev"):
    res = subprocess.run(["systemctl", "is-active", u], capture_output=True, text=True)
    units[u] = res.stdout.strip() or res.stderr.strip()

for rel_doc in ("GEMINI.md", "BACKLOG.md", "docs/CHARTER.md", "docs/gotchas.md", "docs/MAKEOVER_AND_REVIEW_PLAN.md"):
    src_doc = repo_root / rel_doc
    if src_doc.exists():
        dst_doc = dest / "docs" / src_doc.name
        shutil.copy2(src_doc, dst_doc)
        os.chmod(dst_doc, 0o600)

meta = {
    "created_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
    "head_sha": subprocess.check_output(["git", "-C", str(repo_root), "rev-parse", "HEAD"], text=True).strip(),
    "branch": subprocess.check_output(["git", "-C", str(repo_root), "rev-parse", "--abbrev-ref", "HEAD"], text=True).strip(),
    "bundle_sha256": sha256_file(bundle),
    "systemd_units": units,
    "health_public": health_public,
    "etc_agentd_metadata": [stat_entry(p) for p in etc_paths],
    "var_lib_agentd_metadata": [stat_entry(p) for p in var_probes],
    "installed_binaries": bins,
}
out = dest / "HOST_METADATA.json"
out.write_text(json.dumps(meta, indent=2) + "\n")
os.chmod(out, 0o600)
print(f"OK: ApexOS-RS backup capsule verified at {dest}")
PY
