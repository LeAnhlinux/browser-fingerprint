# shellcheck shell=bash
# Dùng bằng `source`. resolve_app <đường dẫn> đặt APP là file chạy của app; nhận file chạy,
# gói .app hoặc file .dmg (gắn chỉ-đọc, cần gọi detach_app trong trap EXIT).
MOUNT_DIR=""
resolve_app() {
  local p="$1" m
  case "$p" in
    *.dmg)
      m="$(mktemp -d "${TMPDIR:-/tmp}/bf-mnt.XXXXXX")"
      hdiutil attach -nobrowse -readonly -mountpoint "$m" "$p" >/dev/null 2>&1 || { echo "Không gắn được $p" >&2; return 2; }
      MOUNT_DIR="$m"
      local bundle
      for bundle in "$m"/*.app; do APP="$bundle/Contents/MacOS/bf-app"; break; done ;;
    *.app) APP="$p/Contents/MacOS/bf-app" ;;
    *) APP="$p" ;;
  esac
  [ -x "$APP" ] || { echo "Không chạy được: $APP" >&2; return 2; }
}
detach_app() {
  [ -n "$MOUNT_DIR" ] && hdiutil detach "$MOUNT_DIR" >/dev/null 2>&1 || true
}
