#!/usr/bin/env bash
# Dựng `bf` và chép thành sidecar của bf-app (rust/crates/bf-app/binaries/bf-<triple>[.exe]).
# build.rs của tauri-build cần file này, nên phải chạy trước cargo build/test/clippy cho bf-app.
# Dùng: prepare-sidecar.sh [release]   (mặc định build debug)
set -euo pipefail
export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TRIPLE="$(rustc -vV | sed -n 's/host: //p')"
EXT=""
case "$TRIPLE" in *windows*) EXT=".exe" ;; esac
PROFILE_DIR="debug"
FLAGS=()
if [ "${1:-}" = "release" ]; then PROFILE_DIR="release"; FLAGS=(--release); fi

cargo build ${FLAGS[@]+"${FLAGS[@]}"} --manifest-path "$ROOT/rust/Cargo.toml" -p bf-cli
mkdir -p "$ROOT/rust/crates/bf-app/binaries"
cp "$ROOT/rust/target/$PROFILE_DIR/bf$EXT" "$ROOT/rust/crates/bf-app/binaries/bf-$TRIPLE$EXT"
