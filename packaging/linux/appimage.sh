#!/usr/bin/env bash
# Make an AppImage: daw with the shared libraries it links that a distribution can't be relied
# on to have, its menu entry, and its icon, which file managers show on the file.
set -euo pipefail
version=$1
asset=$2
arch=$(uname -m)
rm -rf dist/appimage
mkdir -p dist/appimage/tools dist/appimage/icon
deploy=dist/appimage/tools/linuxdeploy
curl -fsSL -o "$deploy" "https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-$arch.AppImage"
chmod +x "$deploy"
icon=$(ls -t target/release/build/daw-*/out/icon.png | head -1)
cp "$icon" dist/appimage/icon/daw.png
export APPIMAGE_EXTRACT_AND_RUN=1 LDAI_OUTPUT="daw-v$version-$asset.AppImage"
"$deploy" --appdir dist/appimage/AppDir \
  --executable target/release/daw \
  --desktop-file packaging/linux/daw.desktop \
  --icon-file dist/appimage/icon/daw.png \
  --output appimage
test -f "$LDAI_OUTPUT"
