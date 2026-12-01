#!/usr/bin/env bash
# rust/tools/golden-secrets/make-golden-macos.sh: sinh rust/crates/bf-core/tests/fixtures/secrets-macos.json
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
OUT="$ROOT/rust/crates/bf-core/tests/fixtures/secrets-macos.json"
TMP="$(mktemp -d)"
cleanup() { security delete-generic-password -s 'BF Golden Test Safe Storage' -a 'BF Golden Test Key' >/dev/null 2>&1 || true; rm -rf "$TMP"; }
trap cleanup EXIT
mkdir -p "$(dirname "$OUT")"
GOLDEN_OUT="$TMP/out.json" GOLDEN_USER_DATA="$TMP/ud" "$ROOT/packages/app/node_modules/.bin/electron" "$ROOT/rust/tools/golden-secrets/main.js"
PW="$(security find-generic-password -w -s 'BF Golden Test Safe Storage' -a 'BF Golden Test Key')"
node -e 'const fs=require("fs");const o=JSON.parse(fs.readFileSync(process.argv[1]));o.password=process.argv[2];fs.writeFileSync(process.argv[3],JSON.stringify(o,null,2)+"\n")' "$TMP/out.json" "$PW" "$OUT"
security delete-generic-password -s 'BF Golden Test Safe Storage' -a 'BF Golden Test Key' >/dev/null
echo "đã ghi $OUT và xoá mục Keychain tạm"
