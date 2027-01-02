#!/usr/bin/env bash
# Privileged TUN + zero-DNS-pollution helper for Home Agent (macOS).
# Launched ONCE via `osascript ... with administrator privileges` per session.
# Watches stop.flag, PARENT_PID, and EasyTier PID so Stop/Quit needs ZERO extra prompts
# and always restores original system DNS and temporary /32 bypass routes cleanly.

set -uo pipefail
export PATH="/usr/bin:/bin:/usr/sbin:/sbin"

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
ORIG_GW=""
ADDED_BYPASS_ROUTES=()
OWNER_UG=""

mkdir -p "$STATE_DIR"
OWNER_UG="$(stat -f '%u:%g' "$STATE_DIR" 2>/dev/null || true)"

fix_owner() {
  local target="$1"
  if [[ -n "$OWNER_UG" && -e "$target" ]]; then
    chown "$OWNER_UG" "$target" 2>/dev/null || true
  fi
}

touch "$LOG_FILE"
echo "$$" > "$HELPER_PID_FILE"
echo "starting" > "$HELPER_STATUS_FILE"
fix_owner "$LOG_FILE"
fix_owner "$HELPER_PID_FILE"
fix_owner "$HELPER_STATUS_FILE"

log() {
  printf '[%s] [tun-helper] %s\n' "$(date '+%H:%M:%S')" "$*" >> "$LOG_FILE"
}

is_public_ipv4() {
  local ip="$1"
  [[ "$ip" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || return 1
  local a b c d
  IFS='.' read -r a b c d <<< "$ip"
  (( a <= 255 && b <= 255 && c <= 255 && d <= 255 )) || return 1
  (( a == 0 || a == 10 || a == 127 )) && return 1
  (( a == 192 && b == 168 )) && return 1
  (( a == 172 && b >= 16 && b <= 31 )) && return 1
  (( a == 169 && b == 254 )) && return 1
  return 0
}

default_gateway_ip() {
  route -n get default 2>/dev/null | awk '/gateway:/{print $2; exit}'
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

add_peer_bypass_routes() {
  if [[ -z "$ORIG_GW" || ! -f "$ARGS_FILE" ]]; then
    return 0
  fi
  local prev=""
  local line=""
  local host=""
  while IFS= read -r line || [[ -n "$line" ]]; do
    if [[ "$prev" == "-p" ]]; then
      host="$(printf '%s' "$line" | sed -E 's#^[a-zA-Z0-9+.-]+://##; s#[/?].*$##; s#:[0-9]+$##')"
      if is_public_ipv4 "$host"; then
        local already=0
        if [[ "${#ADDED_BYPASS_ROUTES[@]}" -gt 0 ]]; then
          local existing
          for existing in "${ADDED_BYPASS_ROUTES[@]}"; do
            if [[ "$existing" == "$host" ]]; then
              already=1
              break
            fi
          done
        fi
        if [[ "$already" -eq 0 ]]; then
          if route -n add -host "$host" "$ORIG_GW" >> "$LOG_FILE" 2>&1; then
            ADDED_BYPASS_ROUTES+=("$host")
            log "Added /32 bypass route: $host via $ORIG_GW"
          else
            log "WARN: Could not add /32 bypass route for $host via $ORIG_GW (may already exist)."
          fi
        fi
      fi
    fi
    prev="$line"
  done < "$ARGS_FILE"
}

remove_peer_bypass_routes() {
  if [[ "${#ADDED_BYPASS_ROUTES[@]}" -eq 0 ]]; then
    return 0
  fi
  local host
  for host in "${ADDED_BYPASS_ROUTES[@]}"; do
    route -n delete -host "$host" >> "$LOG_FILE" 2>&1 || true
  done
  log "Removed ${#ADDED_BYPASS_ROUTES[@]} temporary /32 bypass route(s)."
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
  remove_peer_bypass_routes
  if [[ "$DNS_CHANGED" -eq 1 || -f "$DNS_BACKUP_FILE" ]]; then
    restore_dns
  fi
  rm -f "$PID_FILE" "$SECRET_FILE" "$STOP_FILE" "$HELPER_PID_FILE"
  if [[ -n "$FAILED_STATUS" ]]; then
    echo "$FAILED_STATUS" > "$HELPER_STATUS_FILE"
  else
    echo "stopped" > "$HELPER_STATUS_FILE"
  fi
  fix_owner "$HELPER_STATUS_FILE"
  fix_owner "$LOG_FILE"
  log "TUN helper exited cleanly."
}
trap cleanup EXIT INT TERM

# Special mode: --restore-only (for crash recovery)
if [[ "${1:-}" == "--restore-only" ]]; then
  exit 0
fi

if [[ ! -f "$CORE_BIN" || ! -x "$CORE_BIN" ]]; then
  log "ERROR: easytier-core missing or not executable: $CORE_BIN"
  FAILED_STATUS="error:core_not_executable"
  echo "$FAILED_STATUS" > "$HELPER_STATUS_FILE"
  fix_owner "$HELPER_STATUS_FILE"
  exit 1
fi

if [[ ! -f "$CLI_BIN" || ! -x "$CLI_BIN" ]]; then
  log "ERROR: easytier-cli missing or not executable: $CLI_BIN"
  FAILED_STATUS="error:cli_not_executable"
  echo "$FAILED_STATUS" > "$HELPER_STATUS_FILE"
  fix_owner "$HELPER_STATUS_FILE"
  exit 1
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
  fix_owner "$HELPER_STATUS_FILE"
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
  fix_owner "$HELPER_STATUS_FILE"
  exit 1
fi

# Capture physical default gateway and add /32 peer bypass routes BEFORE easytier-core installs /1 split routes.
ORIG_GW="$(default_gateway_ip || true)"
BACKUP_SVC="$(active_network_service || true)"
add_peer_bypass_routes

log "Starting easytier-core (TUN mode, parent_pid=$PARENT_PID, orig_gw=${ORIG_GW:-unknown}, svc=${BACKUP_SVC:-unknown})..."
"$CORE_BIN" "${ARGS[@]}" >> "$LOG_FILE" 2>&1 &
ET_PID=$!
echo "$ET_PID" > "$PID_FILE"
fix_owner "$PID_FILE"

# Wait up to 25s for gateway peer to appear in peer table before switching DNS
READY=0
for i in $(seq 1 50); do
  if [[ -f "$STOP_FILE" ]]; then
    log "Stop requested during startup."
    exit 0
  fi
  if ! kill -0 "$ET_PID" 2>/dev/null; then
    wait "$ET_PID" 2>/dev/null
    ET_RC=$?
    log "ERROR: easytier-core exited early during startup (code=$ET_RC)."
    if [[ "$ET_RC" -eq 137 ]]; then
      log "HINT: Exit code 137 (Killed: 9) on macOS usually means Gatekeeper/signing blocked the binary; move Home Agent.app to /Applications or check Privacy & Security."
    elif [[ "$ET_RC" -eq 126 ]]; then
      log "HINT: Exit code 126 means permission denied; ensure Home Agent.app is installed in /Applications (not ~/Downloads or a read-only DMG)."
    fi
    FAILED_STATUS="error:core_exited_${ET_RC}"
    echo "$FAILED_STATUS" > "$HELPER_STATUS_FILE"
    fix_owner "$HELPER_STATUS_FILE"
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
  if [[ "$i" -eq 10 ]]; then
    log "Still waiting for gateway peer $GATEWAY_ET_IP (5s elapsed)..."
  elif [[ "$i" -eq 30 ]]; then
    log "Still waiting for gateway peer $GATEWAY_ET_IP (15s elapsed)..."
  fi
  sleep 0.5
done

if [[ "$READY" -eq 1 ]]; then
  if [[ -z "$BACKUP_SVC" ]]; then
    BACKUP_SVC="$(active_network_service || true)"
  fi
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
    fix_owner "$DNS_BACKUP_FILE"
    if networksetup -setdnsservers "$BACKUP_SVC" "$GATEWAY_ET_IP" >> "$LOG_FILE" 2>&1; then
      DNS_CHANGED=1
      flush_dns_cache
      echo "$BACKUP_SVC" > "$DNS_ACTIVE_FLAG"
      fix_owner "$DNS_ACTIVE_FLAG"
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
fix_owner "$HELPER_STATUS_FILE"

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
