#!/usr/bin/env bash
# Đo RAM (tổng RSS) của app và các tiến trình WebKit mới sinh ra.
# Dùng: measure-ram.sh [--hidden] <file chạy | gói .app | file .dmg>
# --hidden: đặt BF_START_HIDDEN=1 (không tạo cửa sổ, như sau khi người dùng đóng cửa sổ); khi đó không có tiến trình WebKit.
set -euo pipefail
# shellcheck source=app-path.sh
source "$(dirname "${BASH_SOURCE[0]}")/app-path.sh"
HIDDEN=0
if [ "${1:-}" = "--hidden" ]; then HIDDEN=1; shift; fi
APP_PID=""
trap 'stop_app "$APP_PID"; detach_app' EXIT
resolve_app "${1:?Cần đường dẫn app (file chạy, .app hoặc .dmg)}"
LIMIT_MB=110

DIR="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/bf-ram.XXXXXX")" && pwd -P)"
PORT="$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1]);s.close()')"
BASE="http://127.0.0.1:$PORT/v1"
export BF_DATA_DIR="$DIR" BF_API_PORT="$PORT"
[ "$HIDDEN" = 1 ] && export BF_START_HIDDEN=1

BEFORE="$(ps -axo pid= | tr -d ' ')"
"$APP" >/dev/null 2>&1 &
APP_PID=$!
# Chờ API sẵn sàng (tối đa 120 giây: người dùng có thể đang trả lời hộp thoại Keychain), rồi cho WebKit ổn định.
echo "Chờ app sẵn sàng (tối đa 120 giây; nếu macOS hiện hộp thoại Keychain, hãy trả lời nó)..." >&2
ready=0
for _ in $(seq 1 240); do
  kill -0 "$APP_PID" 2>/dev/null || { echo "app thoát sớm" >&2; exit 1; }
  if [ -s "$DIR/api-token" ]; then
    code="$(printf 'Authorization: Bearer %s\n' "$(cat "$DIR/api-token")" | curl -sS -m 5 -o /dev/null -w '%{http_code}' -H @- "$BASE/info" 2>/dev/null || true)"
    [ "$code" = "200" ] && { ready=1; break; }
  fi
  sleep 0.5
done
[ "$ready" = 1 ] || { echo "API không sẵn sàng sau 120 giây" >&2; exit 1; }
sleep 5
kill -0 "$APP_PID" 2>/dev/null || { echo "app thoát sớm" >&2; exit 1; }

rss_kb() { local v; v=$(ps -o rss= -p "$1" 2>/dev/null | tr -d ' '); echo "${v:-0}"; }
KB_APP=$(rss_kb "$APP_PID"); KB_APP=${KB_APP:-0}
KB_WC=0; KB_NET=0; KB_GPU=0; WC_COUNT=0

while read -r pid comm; do
  grep -qxF "$pid" <<<"$BEFORE" && continue
  case "$comm" in
    *com.apple.WebKit.WebContent*)    KB_WC=$(( KB_WC + $(rss_kb "$pid") )); WC_COUNT=$(( WC_COUNT + 1 )) ;;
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

stop_app "$APP_PID"
wait "$APP_PID" 2>/dev/null || true
if [ "$HIDDEN" = 1 ] && [ "$WC_COUNT" -gt 0 ]; then echo "CẢNH BÁO: --hidden nhưng vẫn thấy WebContent, cửa sổ chưa bị bỏ qua" >&2; exit 1; fi
if [ "$HIDDEN" = 0 ] && [ "$WC_COUNT" -eq 0 ]; then echo "CẢNH BÁO: không thấy tiến trình WebContent nào, số đo không đáng tin" >&2; exit 1; fi
if [ "$TOTAL_MB" -le "$LIMIT_MB" ]; then echo "RAM OK"; else echo "RAM QUÁ"; exit 1; fi
