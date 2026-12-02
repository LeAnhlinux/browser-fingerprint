#!/usr/bin/env bash
# Đóng gói app Tauri kèm lệnh `bf`. Dùng: build-app.sh [beta]
# Trên máy cục bộ, bước làm đẹp .dmg gọi Finder qua AppleScript và có thể treo chờ quyền; đặt CI=true để bỏ bước đó.
set -euo pipefail
export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TRIPLE="$(rustc -vV | sed -n 's/host: //p')"

"$ROOT/rust/tools/prepare-sidecar.sh" release

cd "$ROOT/rust/crates/bf-app"
if [ "${1:-}" = "beta" ]; then
  "$ROOT/node_modules/.bin/tauri" build --config tauri.beta.conf.json
else
  "$ROOT/node_modules/.bin/tauri" build
fi

case "$TRIPLE" in
  *apple*) printf 'Đã tạo: %s\n' "$ROOT"/rust/target/release/bundle/dmg/*.dmg ;;
  *windows*) printf 'Đã tạo: %s\n' "$ROOT"/rust/target/release/bundle/nsis/*.exe ;;
esac
