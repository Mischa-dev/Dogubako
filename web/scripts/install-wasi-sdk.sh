#!/usr/bin/env bash
# Install the pinned WASI SDK into a new directory. stdout is the SDK path.
set -euo pipefail
if [[ $# != 1 || -z "$1" ]]; then
  echo "Usage: $0 <new installation directory>" >&2
  exit 1
fi
dest=$1
if [[ -e "$dest" ]]; then
  echo "Choose a new directory, or use the existing SDK path as WASI_SDK_PATH: $dest" >&2
  exit 1
fi

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)  platform=x86_64-linux; digest=b761e3a0721dbae9c09a0059e5fdb2bf917d1b4a8a7b430fb3b5aafb0984b2c4 ;;
  Linux-aarch64) platform=arm64-linux;  digest=f7e243dff54d60bcc576e94d6166b69f410f2500ae4a9ceef34315be10e77971 ;;
  Darwin-x86_64) platform=x86_64-macos; digest=87d27fa8adc68dee59bfbf2e22a6d34ef717c34d6bf1d8af2a56fc929d9ce0eb ;;
  Darwin-arm64)  platform=arm64-macos;  digest=9c59398106b417f8f14913380fdf0097a8cc0ff4af9eb3ce0065a859e88d49e9 ;;
  *) echo 'Set WASI_SDK_PATH to the SDK for your system.' >&2; exit 1 ;;
esac
mkdir -p "$(dirname "$dest")"
stage=$(mktemp -d "$(dirname "$dest")/.wasi-sdk.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
archive="$stage/sdk.tar.gz"
url="https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-34/wasi-sdk-34.0-$platform.tar.gz"
curl --fail --location --retry 3 --output "$archive" "$url" >&2
if command -v sha256sum >/dev/null; then
  printf '%s  %s\n' "$digest" "$archive" | sha256sum --check - >&2
else
  printf '%s  %s\n' "$digest" "$archive" | shasum -a 256 --check - >&2
fi
mkdir "$stage/sdk"
tar -xzf "$archive" -C "$stage/sdk" --strip-components=1
"$stage/sdk/bin/clang" --version >&2
mv "$stage/sdk" "$dest"
(cd "$dest" && pwd)
