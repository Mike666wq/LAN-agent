#!/bin/bash
# pac-guard.sh —— 守护系统 PAC 设置
#
# 服务切换和代理应用都可能改变 PAC。日志记录状态，无法识别改写者。
# 这个脚本只做一件事：发现 PAC 被关或 URL 不对，就写回去。
# 不碰 Clash Verge，不碰 TUN，不碰 HTTP 代理开关。
#
# 用法：
#   pac-guard.sh          正常守护（由 LaunchAgent 每 60s 调一次）
#   pac-guard.sh --check  只报告状态，不修改
#   pac-guard.sh --once   执行一次修正后退出

set -uo pipefail

PAC_URL="${PAC_URL:-http://192.168.31.60:8080/proxy.pac}"
STATE_DIR="$HOME/.config/lan-agent/state"
LOG="$HOME/.config/lan-agent/logs/pac-guard.log"
mkdir -p "$STATE_DIR" "$(dirname "$LOG")"

log() {
  # 日志超过 512KB 就截断，避免无限增长
  if [ -f "$LOG" ] && [ "$(stat -f%z "$LOG" 2>/dev/null || echo 0)" -gt 524288 ]; then
    tail -n 500 "$LOG" > "$LOG.tmp" 2>/dev/null && mv "$LOG.tmp" "$LOG"
  fi
  printf '%s %s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$*" >> "$LOG"
}

# 找出当前默认路由对应的网络服务名（Ethernet / Wi-Fi ...）
active_service() {
  local dev
  dev="$(route -n get default 2>/dev/null | awk '/interface:/{print $2}')"
  [ -z "$dev" ] && return 1
  networksetup -listnetworkserviceorder 2>/dev/null \
    | awk -v d="Device: $dev)" '
        /^\([0-9]+\)/ { name = $0; sub(/^\([0-9]+\) /, "", name) }
        index($0,d) { print name; exit }
      '
}

# 读某个服务的 PAC 状态：输出 "<enabled> <url>"
pac_state() {
  local svc="$1" out enabled url
  out="$(networksetup -getautoproxyurl "$svc" 2>/dev/null)" || return 1
  enabled="$(printf '%s\n' "$out" | awk -F': ' '/^Enabled:/{print $2}')"
  url="$(printf '%s\n' "$out" | awk -F': ' '/^URL:/{print $2}')"
  printf '%s %s\n' "${enabled:-Unknown}" "${url:-}"
}

check_only=0
once=0
for arg in "$@"; do
  case "$arg" in
    --check) check_only=1 ;;
    --once)  once=1 ;;
  esac
done

svc="$(active_service)"
if [ -z "$svc" ]; then
  [ "$check_only" = 1 ] && echo "no active network service (no default route)"
  exit 0
fi

read -r enabled url <<<"$(pac_state "$svc")"

if [ "$check_only" = 1 ]; then
  echo "service: $svc"
  echo "enabled: ${enabled:-Unknown}"
  [ "$url" = "$PAC_URL" ] && echo "URL matches" || echo "URL differs"
  echo "wanted:  $PAC_URL"
  exit 0
fi

if [ "$enabled" = "Yes" ] && [ "$url" = "$PAC_URL" ]; then
  exit 0   # 一切正常，静默退出
fi

# 需要修正
if [ "$enabled" != "Yes" ] || [ "$url" != "$PAC_URL" ]; then
  # 避免 PAC 服务本身没起时把流量引到黑洞
  if ! curl -fs -o /dev/null -m 3 --noproxy '*' "$PAC_URL" 2>/dev/null; then
    log "SKIP: PAC unreachable at $PAC_URL (enabled=$enabled previous URL omitted)"
    exit 0
  fi

  networksetup -setautoproxyurl "$svc" "$PAC_URL" >/dev/null 2>&1
  networksetup -setautoproxystate "$svc" on >/dev/null 2>&1

  read -r new_enabled new_url <<<"$(pac_state "$svc")"
  if [ "$new_enabled" = "Yes" ] && [ "$new_url" = "$PAC_URL" ]; then
    log "RESTORED on '$svc' (was enabled=$enabled previous URL omitted)"
  else
    log "FAILED on '$svc' (now enabled=$new_enabled url=${new_url:-<empty>})"
  fi
fi

exit 0
