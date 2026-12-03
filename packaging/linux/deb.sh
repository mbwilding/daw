#!/usr/bin/env bash
# Make a .deb that puts daw in /usr/bin with its menu entry, icon and .daw file type. Its
# dependencies are the shared libraries the binary links, as dpkg-shlibdeps finds them.
set -euo pipefail
version=$1
asset=$2
arch=$(dpkg --print-architecture)
root=dist/deb/daw
rm -rf dist/deb
install -Dm755 target/release/daw "$root/usr/bin/daw"
install -Dm644 packaging/linux/daw.desktop "$root/usr/share/applications/daw.desktop"
install -Dm644 packaging/linux/daw.xml "$root/usr/share/mime/packages/daw.xml"
icon=$(ls -t target/release/build/daw-*/out/icon.png | head -1)
install -Dm644 "$icon" "$root/usr/share/icons/hicolor/256x256/apps/daw.png"
install -Dm644 "$icon" "$root/usr/share/icons/hicolor/256x256/mimetypes/application-x-daw-project.png"
install -Dm644 docs/README.md "$root/usr/share/doc/daw/README.md"
install -Dm644 LICENSE "$root/usr/share/doc/daw/copyright"
mkdir -p dist/deb/debian
printf 'Source: daw\n\nPackage: daw\nArchitecture: any\n' > dist/deb/debian/control
deps=$(cd dist/deb && dpkg-shlibdeps -O daw/usr/bin/daw | sed -n 's/^shlibs:Depends=//p')
size=$(du -sk "$root/usr" | cut -f1)
mkdir -p "$root/DEBIAN"
cat > "$root/DEBIAN/control" << CONTROL
Package: daw
Version: $version
Architecture: $arch
Maintainer: daw <daw@users.noreply.github.com>
Installed-Size: $size
Depends: $deps
Section: sound
Priority: optional
Homepage: https://github.com/${GITHUB_REPOSITORY:-}
Description: Digital audio workstation
 Records, edits and mixes audio and MIDI, hosts CLAP, VST3 and VST2 plugins,
 and can be driven by Claude over MCP.
CONTROL
dpkg-deb --build --root-owner-group "$root" "daw-v$version-$asset.deb"
