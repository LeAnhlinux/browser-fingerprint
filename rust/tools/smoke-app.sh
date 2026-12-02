#!/usr/bin/env bash
# Chạy thử app đã đóng gói với dữ liệu tạm.
# Dùng: smoke-app.sh <file chạy | gói .app | file .dmg>
# Nếu đặt BF_ENGINES_DIR thì thử luôn mở hồ sơ ẩn và kiểm tra nó dừng khi app thoát.
set -euo pipefail
# shellcheck source=app-path.sh
source "$(dirname "${BASH_SOURCE[0]}")/app-path.sh"
APP_PID=""
cleanup() {
  stop_app "$APP_PID"
  detach_app
}
trap cleanup EXIT
resolve_app "${1:?Cần đường dẫn app (file chạy, .app hoặc .dmg)}"

DIR="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/bf-smoke.XXXXXX")" && pwd -P)"
PORT="$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1]);s.close()')"
BASE="http://127.0.0.1:$PORT/v1"
export BF_DATA_DIR="$DIR" BF_API_PORT="$PORT"

fail() { echo "SMOKE FAIL: $*" >&2; exit 1; }
# api METHOD PATH [BODY]: in "<mã http>" ở dòng cuối; token đi qua pipe, không nằm trên argv.
api() {
  local method="$1" path="$2" body="${3:-}"
  local args=(-sS -m 5 -X "$method" -H @- -w '\n%{http_code}')
  [ -n "$body" ] && args+=(-H 'Content-Type: application/json' --data "$body")
  printf 'Authorization: Bearer %s\n' "$(cat "$DIR/api-token")" | curl "${args[@]}" "$BASE$path"
}
# shellcheck disable=SC2009
profile_procs() { ps -axo pid=,command= | grep -F -- "user-data-dir=$DIR" | grep -v grep || true; }

"$APP" >/dev/null 2>&1 &
APP_PID=$!

echo "Chờ app sẵn sàng (tối đa 120 giây; nếu macOS hiện hộp thoại Keychain, hãy trả lời nó)..." >&2
ready=0
for _ in $(seq 1 240); do
  kill -0 "$APP_PID" 2>/dev/null || fail "app thoát sớm"
  if [ -s "$DIR/api-token" ]; then
    out="$(api GET /info 2>/dev/null || true)"
    [ "$(printf '%s' "$out" | tail -n1)" = "200" ] && { ready=1; break; }
  fi
  sleep 0.5
done
[ "$ready" = 1 ] || fail "API không sẵn sàng sau 120 giây (có hộp thoại Keychain đang chờ không?)"

out="$(api POST /profiles '{"name":"smoke"}')"
[ "$(printf '%s' "$out" | tail -n1)" = "201" ] || [ "$(printf '%s' "$out" | tail -n1)" = "200" ] || fail "tạo hồ sơ lỗi: $(printf '%s' "$out" | sed '$d')"
ID="$(printf '%s' "$out" | sed '$d' | python3 -c 'import json,sys;print(json.load(sys.stdin)["id"])')" || fail "không đọc được mã hồ sơ"
api GET /profiles | sed '$d' | python3 -c 'import json,sys;d=json.load(sys.stdin);l=d if isinstance(d,list) else d.get("items",d.get("profiles",[]));sys.exit(0 if any(p.get("id")==sys.argv[1] for p in l) else 1)' "$ID" || fail "danh sách không có hồ sơ vừa tạo"

if [ -n "${BF_ENGINES_DIR:-}" ]; then
  out="$(api POST "/profiles/$ID/start" '{"headless":true}')"
  code="$(printf '%s' "$out" | tail -n1)"
  case "$code" in 2??) ;; *) fail "mở hồ sơ lỗi ($code): $(printf '%s' "$out" | sed '$d')" ;; esac
  found=0
  for _ in $(seq 1 20); do
    [ -n "$(profile_procs)" ] && { found=1; break; }
    sleep 0.5
  done
  [ "$found" = 1 ] || fail "không thấy tiến trình nhân của hồ sơ sau 10 giây"
fi

kill -TERM "$APP_PID"
for _ in $(seq 1 20); do
  kill -0 "$APP_PID" 2>/dev/null || break
  sleep 0.5
done
kill -0 "$APP_PID" 2>/dev/null && fail "app không thoát trong 10 giây sau SIGTERM"
for _ in $(seq 1 10); do
  [ -z "$(profile_procs)" ] && break
  sleep 0.5
done
[ -z "$(profile_procs)" ] || fail "còn tiến trình hồ sơ sau khi app thoát"
echo "SMOKE OK"
