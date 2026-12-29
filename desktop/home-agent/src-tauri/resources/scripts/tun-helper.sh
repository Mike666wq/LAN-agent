#!/usr/bin/env bash
# Privileged TUN + zero-DNS-pollution helper for Home Agent (macOS).
# Launched ONCE via `osascript ... with administrator privileges` per session.
# Watches stop.flag, PARENT_PID, and EasyTier PID so Stop/Quit needs ZERO extra prompts
# and always restores original system DNS cleanly.

set -uo pipefail

STATE_DIR="${1:-}"
PARENT_PID="${2:-}"
CORE_BIN="${3:-}"
CLI_BIN="${4:-}"
GATEWAY_ET_IP="${5:-}"
RPC_PORTAL="${6:-127.0.0.1:15889}"

if [[ -z "$STATE_DIR" || -z "$PARENT_PID" || -z "$CORE_BIN" || -z "$CLI_BIN" || -z "$GATEWAY_ET_IP" ]]; then
  echo "Usage: tun-helper.sh <state_dir> <parent_pid> <core_bin> <cli_bin> <gateway_et_ip> [rpc_portal]" >&2
  exit 2
fi

LOG_FILE="$STATE_DIR/easytier.log"
PID_FILE="$STATE_DIR/easytier.pid"
ARGS_FILE="$STATE_DIR/args.list"
SECRET_FILE="$STATE_DIR/secret.env"
STOP_FILE="$STATE_DIR/stop.flag"
DNS_BACKUP_FILE="$STATE_DIR/dns_backup.json"
DNS_ACTIVE_FLAG="$STATE_DIR/dns_active.flag"
HELPER_STATUS_FILE="$STATE_DIR/helper.status"
HELPER_PID_FILE="$STATE_DIR/helper.pid"

ET_PID=""
DNS_CHANGED=0
BACKUP_SVC=""
FAILED_STATUS=""

mkdir -p "$STATE_DIR"
touch "$LOG_FILE"
echo "$$" > "$HELPER_PID_FILE"
echo "starting" > "$HELPER_STATUS_FILE"

log() {
  printf '[%s] [tun-helper] %s\n' "$(date '+%H:%M:%S')" "$*" >> "$LOG_FILE"
}

active_network_service() {
  local dev
  dev="$(route -n get default 2>/dev/null | awk '/interface:/{print $2; exit}')"
  if [[ -z "$dev" ]]; then
    return 1
  fi
  networksetup -listnetworkserviceorder 2>/dev/null | awk -v d="Device: $dev)" '
    /^\([0-9]+\)/ { name = $0; sub(/^\([0-9]+\) /, "", name) }
    index($0, d) { print name; exit }
  '
}

flush_dns_cache() {
  dscacheutil -flushcache >/dev/null 2>&1 || true
  killall -HUP mDNSResponder >/dev/null 2>&1 || true
}

restore_dns() {
  if [[ ! -f "$DNS_BACKUP_FILE" ]]; then
    rm -f "$DNS_ACTIVE_FLAG"
    return 0
  fi
  /usr/bin/python3 - "$DNS_BACKUP_FILE" <<'PY' >> "$LOG_FILE" 2>&1 || true
import json, subprocess, sys
path = sys.argv[1]
try:
    data = json.loads(open(path, "r", encoding="utf-8").read())
except Exception as e:
    print(f"restore_dns read error: {e}")
    sys.exit(0)
svc = (data.get("service") or "").strip()
servers = data.get("servers") or []
if not svc:
    sys.exit(0)
if not servers or (len(servers) == 1 and str(servers[0]).lower() == "empty"):
    cmd = ["networksetup", "-setdnsservers", svc, "Empty"]
else:
    cmd = ["networksetup", "-setdnsservers", svc] + [str(s) for s in servers]
r = subprocess.run(cmd, capture_output=True, text=True)
print(f"restore_dns ({svc}) rc={r.returncode} {r.stderr.strip()}")
PY
  flush_dns_cache
  rm -f "$DNS_BACKUP_FILE" "$DNS_ACTIVE_FLAG"
  log "Restored original macOS DNS settings."
}

cleanup() {
  set +e
  if [[ -z "$FAILED_STATUS" ]]; then
    echo "stopping" > "$HELPER_STATUS_FILE"
  fi
  if [[ -n "$ET_PID" ]] && kill -0 "$ET_PID" 2>/dev/null; then
    log "Stopping easytier-core (pid=$ET_PID)..."
    kill -TERM "$ET_PID" 2>/dev/null || true
    for _ in $(seq 1 10); do
      kill -0 "$ET_PID" 2>/dev/null || break
      sleep 0.2
    done
    if kill -0 "$ET_PID" 2>/dev/null; then
      kill -KILL "$ET_PID" 2>/dev/null || true
    fi
  fi
  if [[ "$DNS_CHANGED" -eq 1 || -f "$DNS_BACKUP_FILE" ]]; then
    restore_dns
  fi
  rm -f "$PID_FILE" "$SECRET_FILE" "$STOP_FILE" "$HELPER_PID_FILE"
  if [[ -n "$FAILED_STATUS" ]]; then
    echo "$FAILED_STATUS" > "$HELPER_STATUS_FILE"
  else
    echo "stopped" > "$HELPER_STATUS_FILE"
  fi
  log "TUN helper exited cleanly."
}
trap cleanup EXIT INT TERM

# Special mode: --restore-only (for crash recovery)
if [[ "${1:-}" == "--restore-only" ]]; then
  exit 0
fi

# Read secret into env then immediately unlink secret.env
ET_NETWORK_SECRET=""
if [[ -f "$SECRET_FILE" ]]; then
  ET_NETWORK_SECRET="$(cat "$SECRET_FILE")"
  rm -f "$SECRET_FILE"
fi
export ET_NETWORK_SECRET

if [[ ! -f "$ARGS_FILE" ]]; then
  log "ERROR: Missing args file: $ARGS_FILE"
  FAILED_STATUS="error:missing_args"
  echo "$FAILED_STATUS" > "$HELPER_STATUS_FILE"
  exit 1
fi

ARGS=()
while IFS= read -r line || [[ -n "$line" ]]; do
  ARGS+=("$line")
done < "$ARGS_FILE"

if [[ "${#ARGS[@]}" -eq 0 ]]; then
  log "ERROR: Empty args file"
  FAILED_STATUS="error:empty_args"
  echo "$FAILED_STATUS" > "$HELPER_STATUS_FILE"
  exit 1
fi

log "Starting easytier-core (TUN mode, parent_pid=$PARENT_PID)..."
"$CORE_BIN" "${ARGS[@]}" >> "$LOG_FILE" 2>&1 &
ET_PID=$!
echo "$ET_PID" > "$PID_FILE"

# Wait up to 25s for gateway peer to appear in peer table before switching DNS
READY=0
for i in $(seq 1 50); do
  if [[ -f "$STOP_FILE" ]]; then
    log "Stop requested during startup."
    exit 0
  fi
  if ! kill -0 "$ET_PID" 2>/dev/null; then
    log "ERROR: easytier-core exited early during startup."
    FAILED_STATUS="error:core_exited"
    echo "$FAILED_STATUS" > "$HELPER_STATUS_FILE"
    exit 1
  fi
  if ! kill -0 "$PARENT_PID" 2>/dev/null; then
    log "Parent app exited during startup; aborting."
    exit 0
  fi
  PEER_OUT="$("$CLI_BIN" -p "$RPC_PORTAL" peer 2>/dev/null || true)"
  if printf '%s' "$PEER_OUT" | grep -qF "$GATEWAY_ET_IP"; then
    READY=1
    log "Gateway peer $GATEWAY_ET_IP detected after ~$((i / 2))s."
    break
  fi
  sleep 0.5
done

if [[ "$READY" -eq 1 ]]; then
  BACKUP_SVC="$(active_network_service || true)"
  if [[ -n "$BACKUP_SVC" ]]; then
    /usr/bin/python3 - "$DNS_BACKUP_FILE" "$BACKUP_SVC" <<'PY' >> "$LOG_FILE" 2>&1 || true
import json, subprocess, sys
out_path, svc = sys.argv[1], sys.argv[2]
r = subprocess.run(["networksetup", "-getdnsservers", svc], capture_output=True, text=True)
lines = [ln.strip() for ln in r.stdout.splitlines() if ln.strip()]
if not lines or any("aren't any dns servers" in ln.lower() for ln in lines):
    servers = ["Empty"]
else:
    servers = lines
with open(out_path, "w", encoding="utf-8") as f:
    json.dump({"service": svc, "servers": servers}, f, ensure_ascii=False)
print(f"backed up DNS for {svc}: {servers}")
PY
    if networksetup -setdnsservers "$BACKUP_SVC" "$GATEWAY_ET_IP" >> "$LOG_FILE" 2>&1; then
      DNS_CHANGED=1
      flush_dns_cache
      echo "$BACKUP_SVC" > "$DNS_ACTIVE_FLAG"
      log "Switched DNS for '$BACKUP_SVC' -> $GATEWAY_ET_IP (Mint zero-pollution DNS)."
    else
      log "WARN: Failed to switch DNS for '$BACKUP_SVC'; leaving original DNS untouched."
      rm -f "$DNS_BACKUP_FILE"
    fi
  else
    log "WARN: Could not detect active macOS network service; DNS not changed."
  fi
else
  log "WARN: Gateway peer $GATEWAY_ET_IP did not appear within 25s; DNS left untouched for safety."
fi

echo "running" > "$HELPER_STATUS_FILE"

# Watch loop: exits cleanly if stop.flag appears, parent exits, or easytier-core crashes.
while true; do
  if [[ -f "$STOP_FILE" ]]; then
    log "Stop flag received."
    break
  fi
  if ! kill -0 "$PARENT_PID" 2>/dev/null; then
    log "Parent app ($PARENT_PID) exited; tearing down TUN and restoring DNS."
    break
  fi
  if ! kill -0 "$ET_PID" 2>/dev/null; then
    log "easytier-core ($ET_PID) exited unexpectedly; restoring DNS."
    break
  fi
  sleep 0.5
done
