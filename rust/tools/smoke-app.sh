#!/usr/bin/env bash
# Chạy thử app đã đóng gói với dữ liệu tạm. Dùng: smoke-app.sh <file chạy của app>
# Nếu đặt BF_ENGINES_DIR thì thử luôn mở hồ sơ ẩn và kiểm tra nó dừng khi app thoát.
set -euo pipefail
APP="${1:?Cần đường dẫn file chạy của app}"
[ -x "$APP" ] || { echo "Không chạy được: $APP" >&2; exit 2; }

DIR="$(mktemp -d "${TMPDIR:-/tmp}/bf-smoke.XXXXXX")"
PORT="$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1]);s.close()')"
BASE="http://127.0.0.1:$PORT/v1"
export BF_DATA_DIR="$DIR" BF_API_PORT="$PORT"

fail() { echo "SMOKE FAIL: $*" >&2; exit 1; }
api() { # api METHOD PATH [BODY]; token đọc thẳng vào header
  local method="$1" path="$2" body="${3:-}"
  if [ -n "$body" ]; then
    curl -sS -X "$method" -H "Authorization: Bearer $(cat "$DIR/api-token")" -H 'Content-Type: application/json' --data "$body" "$BASE$path"
  else
    curl -sS -X "$method" -H "Authorization: Bearer $(cat "$DIR/api-token")" "$BASE$path"
  fi
}
profile_procs() { pgrep -f "user-data-dir=$DIR" || true; }

"$APP" >/dev/null 2>&1 &
APP_PID=$!
cleanup() { kill -0 "$APP_PID" 2>/dev/null && kill -TERM "$APP_PID" 2>/dev/null || true; }
trap cleanup EXIT

ready=0
for _ in $(seq 1 40); do
  kill -0 "$APP_PID" 2>/dev/null || fail "app thoát sớm"
  if [ -s "$DIR/api-token" ]; then
    code="$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $(cat "$DIR/api-token")" "$BASE/info" || true)"
    [ "$code" = "200" ] && { ready=1; break; }
  fi
  sleep 0.5
done
[ "$ready" = 1 ] || fail "API không sẵn sàng sau 20 giây"

created="$(api POST /profiles '{"name":"smoke"}')"
ID="$(printf '%s' "$created" | python3 -c 'import json,sys;print(json.load(sys.stdin)["id"])')" || fail "tạo hồ sơ lỗi"
api GET /profiles | python3 -c 'import json,sys;d=json.load(sys.stdin);l=d if isinstance(d,list) else d.get("items",d.get("profiles",[]));sys.exit(0 if any(p.get("id")==sys.argv[1] for p in l) else 1)' "$ID" || fail "danh sách không có hồ sơ vừa tạo"

if [ -n "${BF_ENGINES_DIR:-}" ]; then
  api POST "/profiles/$ID/start" '{"headless":true}' >/dev/null
  sleep 3
  [ -n "$(profile_procs)" ] || fail "không thấy tiến trình nhân của hồ sơ"
fi

kill -TERM "$APP_PID"
for _ in $(seq 1 20); do
  kill -0 "$APP_PID" 2>/dev/null || break
  sleep 0.5
done
kill -0 "$APP_PID" 2>/dev/null && fail "app không thoát trong 10 giây sau SIGTERM"
[ -z "$(profile_procs)" ] || fail "còn tiến trình hồ sơ sau khi app thoát"
trap - EXIT
echo "SMOKE OK"
