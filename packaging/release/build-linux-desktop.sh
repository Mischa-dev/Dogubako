#!/bin/sh
# Build the Linux x86-64 desktop app (.deb) inside an Ubuntu
# 22.04 container, without the shared model runner (ONNX Runtime needs a
# newer glibc and libstdc++; Remove Background uses rembg there). The app links against the glibc and WebKitGTK of the
# machine that built it, so building on the oldest supported distro is what
# lets it run on Debian 12+, Ubuntu 22.04+ and other current distros.
#
#   packaging/release/build-linux-desktop.sh [--debug] --target x86_64-unknown-linux-gnu
#
# Needs Docker and web/node_modules (`npm ci` in web/). Prints the .deb's path.
# The .deb uses the distro's WebKitGTK and GTK. No AppImage yet: it would ship
# Ubuntu's LGPL WebKitGTK inside, which the release's notices and engine
# sources don't cover. No RPM: rpm refuses the "-" in 0.1.0-alpha.3.
# Tauri writes the app version as the package Version; it is rewritten to
# `release.py deb-version` (0.1.0~alpha.3) so the stable 0.1.0 upgrades it.
set -eu

target=x86_64-unknown-linux-gnu
profile=release
debug=
while [ $# -gt 0 ]; do
  case "$1" in
    --debug) profile=debug; debug=--debug; shift ;;
    --target) target="${2:?--target needs a value}"; shift 2 ;;
    *) echo "usage: $0 [--debug] [--target x86_64-unknown-linux-gnu]" >&2; exit 2 ;;
  esac
done
[ "$target" = x86_64-unknown-linux-gnu ] || { echo "only x86_64-unknown-linux-gnu is supported" >&2; exit 2; }

image="${DOGUBAKO_LINUX_DESKTOP_IMAGE:-mirror.gcr.io/library/ubuntu:22.04}"
toolchain="${RUST_TOOLCHAIN:-stable}"
node="${NODE_VERSION:-22.12.0}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
version="$(python3 -I "$root/packaging/release/release.py" current)"
debv="$(python3 -I "$root/packaging/release/release.py" deb-version "$version")"
# Its own target dir: a host build's build scripts may need a newer glibc.
out="target/linux-desktop"
# Only this version's package: the bundle dir keeps the ones of earlier builds.
deb="$out/$target/$profile/bundle/deb/Dogubako_${version}_amd64.deb"

[ -d "$root/web/node_modules" ] || { echo "web/node_modules is missing: run 'npm ci' in web/ first" >&2; exit 1; }

docker run --rm -v "$root:/src" -w /src -e HOME=/tmp/home -e CARGO_TERM_COLOR \
  -e CARGO_TARGET_DIR="/src/$out" -e DEBIAN_FRONTEND=noninteractive \
  -e RUSTFLAGS=--cfg=dogubako_no_model_runner \
  "$image" sh -euc "
    apt-get update -qq
    apt-get install -y -qq --no-install-recommends build-essential ca-certificates curl file xz-utils \
      pkg-config libssl-dev libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libsoup-3.0-dev \
      libjavascriptcoregtk-4.1-dev libayatana-appindicator3-dev >/dev/null
    curl -fsSL https://nodejs.org/dist/v$node/node-v$node-linux-x64.tar.xz | tar -xJ -C /opt
    export PATH=/opt/node-v$node-linux-x64/bin:\$PATH
    curl -sSf https://sh.rustup.rs | sh -s -- -y --quiet --profile minimal --default-toolchain $toolchain
    . /tmp/home/.cargo/env
    cd apps/desktop/src-tauri
    npx --yes @tauri-apps/cli@2 build --ci $debug --target $target --bundles deb
    dpkg-deb -R /src/$deb /tmp/deb
    sed -i 's/^Version: .*/Version: $debv/' /tmp/deb/DEBIAN/control
    dpkg-deb --root-owner-group -Zxz -b /tmp/deb /src/$deb >/dev/null
    chown -R $(id -u):$(id -g) /src/$out /src/web/dist
  " >&2

ls "$root/$deb"
