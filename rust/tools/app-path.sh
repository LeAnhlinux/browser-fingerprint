# shellcheck shell=bash
# Dùng bằng `source`. resolve_app <đường dẫn> đặt APP là file chạy của app; nhận file chạy,
# gói .app hoặc file .dmg (gắn chỉ-đọc). Cài trap EXIT gọi detach_app TRƯỚC khi gọi resolve_app.
MOUNT_DIR=""
resolve_app() {
  local p="$1" m
  while [ "${#p}" -gt 1 ] && [ "${p%/}" != "$p" ]; do p="${p%/}"; done
  case "$p" in
    *.dmg)
      m="$(mktemp -d "${TMPDIR:-/tmp}/bf-mnt.XXXXXX")"
      MOUNT_DIR="$m"
      hdiutil attach -nobrowse -readonly -mountpoint "$m" "$p" >/dev/null 2>&1 || { echo "Không gắn được $p" >&2; detach_app; return 2; }
      local bundle
      for bundle in "$m"/*.app; do APP="$bundle/Contents/MacOS/bf-app"; break; done ;;
    *.app) APP="$p/Contents/MacOS/bf-app" ;;
    *) APP="$p" ;;
  esac
  [ -x "$APP" ] || { echo "Không chạy được: $APP" >&2; return 2; }
}
detach_app() {
  local m="$MOUNT_DIR" _
  [ -n "$m" ] || return 0
  MOUNT_DIR=""
  if [ -d "$m" ]; then
    for _ in 1 2 3; do
      hdiutil detach "$m" >/dev/null 2>&1 && break
      sleep 1
    done
    mount | grep -qF -- " on $m " && hdiutil detach -force "$m" >/dev/null 2>&1
    rmdir "$m" 2>/dev/null
  fi
  return 0
}
# stop_app <pid>: SIGTERM rồi chờ tối đa 10 giây cho app thoát (để volume không bận khi gỡ gắn), quá hạn thì SIGKILL.
stop_app() {
  local pid="${1:-}" _
  [ -n "$pid" ] || return 0
  kill -TERM "$pid" 2>/dev/null || return 0
  for _ in $(seq 1 20); do
    kill -0 "$pid" 2>/dev/null || return 0
    sleep 0.5
  done
  kill -KILL "$pid" 2>/dev/null || true
}
