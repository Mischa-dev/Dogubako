#!/usr/bin/env bash
# Build the browser engine from the same pinned dependencies as the native tools.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

# Native codecs include C sources. Use a WASI compiler and archiver only for
# the cross target; host build scripts and the native app keep their compiler.
if [[ -n "${WASI_SDK_PATH:-}" ]]; then
  export CC_wasm32_wasip1="$WASI_SDK_PATH/bin/clang"
  export AR_wasm32_wasip1="$WASI_SDK_PATH/bin/llvm-ar"
fi
if [[ -z "${CC_wasm32_wasip1:-}" ]]; then
  if ! command -v clang >/dev/null || ! printf '#include <stdlib.h>\n' | clang --target=wasm32-wasip1 -x c -fsyntax-only - >/dev/null 2>&1; then
    echo "Set WASI_SDK_PATH to a WASI SDK. Run web/scripts/install-wasi-sdk.sh <directory> to install the pinned version." >&2
    exit 1
  fi
fi
cargo build --locked --profile browser --target wasm32-wasip1 -p dogubako-browser
engine_dir="$(cargo metadata --no-deps --format-version=1 | node -p 'JSON.parse(require("fs").readFileSync(0,"utf8")).target_directory')"
asset_dir="web/src/lib/browser/assets"
mkdir -p "$asset_dir"
cp "$engine_dir/wasm32-wasip1/browser/dogubako-browser.wasm" "$asset_dir/dogubako.wasm"
cargo metadata --locked --format-version=1 --filter-platform wasm32-wasip1 | node web/scripts/wasm-face-model.mjs
node web/scripts/wasm-catalog.mjs
