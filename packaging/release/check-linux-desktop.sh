#!/bin/sh
# Install the Linux .deb on each supported distro (apt resolves its WebKitGTK
# and GTK dependencies), start it on a virtual display and require a
# "Dogubako" window that is still there 10 s later and shows more than a blank
# page. Runs in Docker; set SCREENSHOT_DIR to keep a screenshot per distro.
# For a pre-release, also check that apt upgrades it to the stable version
# (the same package with Version 0.1.0) without --allow-downgrades.
#
#   packaging/release/check-linux-desktop.sh Dogubako_<v>_amd64.deb
set -eu

deb="$(realpath "${1:?usage: $0 <.deb>}")"
images="${DEB_IMAGES:-debian:12 debian:13 ubuntu:22.04 ubuntu:24.04}"
upgrade_image="${UPGRADE_IMAGE:-debian:13}"
expected="$(python3 -I "$(dirname "$0")/release.py" deb-version)"
shots="${SCREENSHOT_DIR:-}"
[ -z "$shots" ] || { mkdir -p "$shots"; shots="$(realpath "$shots")"; }

for image in $images; do
  echo "== $image" >&2
  # The web view's bubblewrap sandbox can't create namespaces inside Docker.
  docker run --rm -v "$deb:/app.deb:ro" ${shots:+-v "$shots:/shots"} -e DEBIAN_FRONTEND=noninteractive \
    -e WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 -e SHOT="$(echo "$image" | tr ':/' '--').png" \
    "mirror.gcr.io/library/$image" sh -euc '
      apt-get update -qq
      apt-get install -y -qq --no-install-recommends xvfb xauth xdotool imagemagick /app.deb >/dev/null
      Xvfb :99 -screen 0 1280x800x24 >/dev/null 2>&1 &
      export DISPLAY=:99
      sleep 2
      "$(dpkg -L "$(dpkg-deb -f /app.deb Package)" | grep "^/usr/bin/" | head -1)" >/tmp/app.log 2>&1 &
      pid=$!
      fail() { cat /tmp/app.log; echo "$1" >&2; exit 1; }
      window() { xdotool search --name "^Dogubako\$" >/dev/null 2>&1; }
      for _ in $(seq 60); do
        window && break
        kill -0 $pid 2>/dev/null || fail "the app exited"
        sleep 1
      done
      window || fail "no Dogubako window"
      sleep 10
      kill -0 $pid 2>/dev/null || fail "the app exited after opening its window"
      window || fail "the Dogubako window closed"
      import -window root /tmp/shot.png
      [ ! -d /shots ] || cp /tmp/shot.png "/shots/$SHOT"
      colors="$(identify -format %k /tmp/shot.png)"
      [ "$colors" -gt 64 ] || fail "the window looks blank ($colors colours)"
      kill $pid
      echo "ok ($colors colours)"
    ' >&2
done
echo "the desktop app starts on: $images" >&2

echo "== $upgrade_image: upgrade to stable" >&2
docker run --rm -v "$deb:/app.deb:ro" -e DEBIAN_FRONTEND=noninteractive -e EXPECTED="$expected" \
  "mirror.gcr.io/library/$upgrade_image" sh -euc '
  v="$(dpkg-deb -f /app.deb Version)"
  stable="${v%%~*}"
  [ "$v" = "$EXPECTED" ] || { echo "Version is $v, expected $EXPECTED (release.py deb-version)" >&2; exit 1; }
  [ "$v" != "$stable" ] || { echo "$v is not a pre-release, nothing to upgrade"; exit 0; }
  dpkg --compare-versions "$v" lt "$stable" || { echo "$v does not sort below $stable" >&2; exit 1; }
  dpkg-deb -R /app.deb /tmp/stable
  sed -i "s/^Version: .*/Version: $stable/" /tmp/stable/DEBIAN/control
  dpkg-deb --root-owner-group -b /tmp/stable /tmp/stable.deb >/dev/null
  apt-get update -qq
  apt-get install -y -qq --no-install-recommends /app.deb >/dev/null
  apt-get install -y -qq --no-install-recommends /tmp/stable.deb >/dev/null
  [ "$(dpkg-query -W -f "\${Version}" "$(dpkg-deb -f /app.deb Package)")" = "$stable" ]
  echo "ok: $v -> $stable"
' >&2
