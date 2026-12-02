#!/usr/bin/env bash
# Đo RAM (tổng RSS) của app và các tiến trình WebKit mới sinh ra.
# Dùng: measure-ram.sh <file chạy | gói .app | file .dmg>
set -euo pipefail
# shellcheck source=app-path.sh
source "$(dirname "${BASH_SOURCE[0]}")/app-path.sh"
resolve_app "${1:?Cần đường dẫn app (file chạy, .app hoặc .dmg)}"
LIMIT_MB=110

DIR="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/bf-ram.XXXXXX")" && pwd -P)"
PORT="$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1]);s.close()')"
export BF_DATA_DIR="$DIR" BF_API_PORT="$PORT"

BEFORE="$(ps -axo pid= | tr -d ' ')"
"$APP" >/dev/null 2>&1 &
APP_PID=$!
trap 'kill -TERM "$APP_PID" 2>/dev/null || true; detach_app' EXIT
sleep 15
kill -0 "$APP_PID" 2>/dev/null || { echo "app thoát sớm" >&2; exit 1; }

rss_kb() { local v; v=$(ps -o rss= -p "$1" 2>/dev/null | tr -d ' '); echo "${v:-0}"; }
KB_APP=$(rss_kb "$APP_PID"); KB_APP=${KB_APP:-0}
KB_WC=0; KB_NET=0; KB_GPU=0

while read -r pid comm; do
  grep -qxF "$pid" <<<"$BEFORE" && continue
  case "$comm" in
    *com.apple.WebKit.WebContent*)    KB_WC=$(( KB_WC + $(rss_kb "$pid") )) ;;
    *com.apple.WebKit.Networking*)    KB_NET=$(( KB_NET + $(rss_kb "$pid") )) ;;
    *com.apple.WebKit.GPU*)           KB_GPU=$(( KB_GPU + $(rss_kb "$pid") )) ;;
  esac
done < <(ps -axo pid=,command=)

printf '%-12s %5d MB\n' app "$(( KB_APP / 1024 ))"
printf '%-12s %5d MB\n' WebContent "$(( KB_WC / 1024 ))"
printf '%-12s %5d MB\n' Networking "$(( KB_NET / 1024 ))"
printf '%-12s %5d MB\n' GPU "$(( KB_GPU / 1024 ))"
TOTAL=$(( KB_APP + KB_WC + KB_NET + KB_GPU ))
TOTAL_MB=$(( TOTAL / 1024 ))
printf '%-12s %5d MB\n' "TỔNG" "$TOTAL_MB"

kill -TERM "$APP_PID" 2>/dev/null || true
for _ in $(seq 1 20); do
  kill -0 "$APP_PID" 2>/dev/null || break
  sleep 0.5
done
if kill -0 "$APP_PID" 2>/dev/null; then kill -KILL "$APP_PID" 2>/dev/null || true; fi
wait "$APP_PID" 2>/dev/null || true
if [ "$TOTAL_MB" -le "$LIMIT_MB" ]; then echo "RAM OK"; else echo "RAM QUÁ"; exit 1; fi
