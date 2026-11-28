#!/bin/sh
# Start the Linux desktop app on each supported distro: install the .deb
# (apt resolves its WebKitGTK and GTK dependencies), run the AppImage as is,
# and require a "Dogubako" window that stays up. Runs in Docker on a virtual
# display; set SCREENSHOT_DIR to keep a screenshot of each window.
#
# An AppImage leaves out the libraries every graphical desktop has (X11/xcb,
# Wayland, Mesa, fontconfig, HarfBuzz, ...), so its containers get those
# first, as a desktop install would have them.
#
#   packaging/release/check-linux-desktop.sh Dogubako_<v>_amd64.deb Dogubako_<v>_amd64.AppImage
set -eu

deb="$(realpath "${1:?usage: $0 <.deb> <.AppImage>}")"
appimage="$(realpath "${2:?usage: $0 <.deb> <.AppImage>}")"
deb_images="${DEB_IMAGES-debian:12 debian:13 ubuntu:22.04 ubuntu:24.04}"
appimage_images="${APPIMAGE_IMAGES-debian:13 ubuntu:24.04 fedora:41}"
shots="${SCREENSHOT_DIR:-}"
[ -z "$shots" ] || { mkdir -p "$shots"; shots="$(realpath "$shots")"; }

# $1 image, $2 how the app is installed, $3 the command that starts it.
start_on() {
  name="$(echo "$1" | tr ':/' '--')-$4"
  echo "== $1: $4" >&2
  docker run --rm -v "$deb:/app.deb:ro" -v "$appimage:/app.AppImage:ro" ${shots:+-v "$shots:/shots"} \
    -e DEBIAN_FRONTEND=noninteractive -e APPIMAGE_EXTRACT_AND_RUN=1 \
    -e WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 "mirror.gcr.io/library/$1" sh -euc "
      # The web view's bubblewrap sandbox can't create namespaces inside Docker.
      if command -v apt-get >/dev/null; then
        apt-get update -qq
        apt-get install -y -qq --no-install-recommends xvfb xauth xdotool imagemagick >/dev/null
      else
        dnf install -y -q xorg-x11-server-Xvfb xdotool ImageMagick >/dev/null
      fi
      $2
      Xvfb :99 -screen 0 1280x800x24 >/dev/null 2>&1 &
      export DISPLAY=:99
      sleep 2
      $3 >/tmp/app.log 2>&1 &
      pid=\$!
      for _ in \$(seq 60); do
        xdotool search --name '^Dogubako\$' >/dev/null 2>&1 && break
        kill -0 \$pid 2>/dev/null || { cat /tmp/app.log; echo 'the app exited' >&2; exit 1; }
        sleep 1
      done
      xdotool search --name '^Dogubako\$' >/dev/null || { cat /tmp/app.log; echo 'no Dogubako window' >&2; exit 1; }
      sleep 10
      kill -0 \$pid || { cat /tmp/app.log; echo 'the app exited after opening its window' >&2; exit 1; }
      [ ! -d /shots ] || import -window root /shots/$name.png
      kill \$pid
      echo ok
    " >&2
}

for image in $deb_images; do
  start_on "$image" "apt-get install -y -qq /app.deb >/dev/null" \
    "\$(dpkg -L \$(dpkg-deb -f /app.deb Package) | grep '^/usr/bin/' | head -1)" deb
done
desktop_apt="libx11-6 libx11-xcb1 libxcb1 libwayland-client0 libegl1 libgl1 libgles2 libgbm1 libdrm2 libfontconfig1 \
  libfreetype6 libfribidi0 libharfbuzz0b libexpat1 libcom-err2 libgpg-error0 fonts-dejavu-core"
desktop_dnf="libX11 libX11-xcb libxcb libwayland-client mesa-libEGL mesa-libGL libglvnd-gles mesa-libgbm libdrm fontconfig \
  freetype fribidi harfbuzz expat libcom_err libgpg-error dejavu-sans-fonts"
for image in $appimage_images; do
  start_on "$image" "if command -v apt-get >/dev/null; then apt-get install -y -qq --no-install-recommends $desktop_apt >/dev/null; \
    else dnf install -y -q $desktop_dnf >/dev/null; fi" "/app.AppImage" appimage
done
echo "the desktop app starts on: deb: $deb_images; AppImage: $appimage_images" >&2
