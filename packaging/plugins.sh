#!/usr/bin/env bash
# Zip the built-in effects as plugins for this platform: daw.vst3 and daw.clap, each holding
# every effect. With the app's signing secrets they're signed as the app is (and on macOS
# notarised); without them, ad hoc on macOS and unsigned elsewhere.
set -euo pipefail
version=$1
asset=$2
stage=dist-plugins
rm -rf "$stage"
mkdir -p "$stage"
case "$asset" in
  *arm64*) cpu=arm64 ;;
  *) cpu=x86_64 ;;
esac
zip_name="daw-plugins-v$version-$asset.zip"

pack() {
  rm -f "$zip_name"
  if command -v zip > /dev/null; then
    (cd "$stage" && zip -qry "../$zip_name" .)
  elif command -v 7z > /dev/null; then
    7z a -tzip "$zip_name" "./$stage/*" > /dev/null
  else
    pwsh -NoProfile -Command "Compress-Archive -Path '$stage/*' -DestinationPath '$zip_name'"
  fi
}

case "$(uname -s)" in
  Darwin)
    for f in vst3 clap; do
      mkdir -p "$stage/daw.$f/Contents/MacOS"
      cp target/release/libdaw_plugins.dylib "$stage/daw.$f/Contents/MacOS/daw"
      sed -e "s/@VERSION@/$version/g" -e "s/@FORMAT@/$f/g" packaging/plugins/Info.plist > "$stage/daw.$f/Contents/Info.plist"
      printf 'BNDL????' > "$stage/daw.$f/Contents/PkgInfo"
      if [ -n "${MACOS_CERTIFICATE:-}" ]; then
        codesign --force --options runtime --timestamp --sign "$MACOS_SIGNING_IDENTITY" "$stage/daw.$f"
      else
        codesign --force --sign - "$stage/daw.$f"
      fi
    done
    cp packaging/plugins/README.txt "$stage/"
    pack
    if [ -n "${MACOS_CERTIFICATE:-}" ] && [ -n "${APPLE_ID:-}" ]; then
      xcrun notarytool submit "$zip_name" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD" --wait
      xcrun stapler staple "$stage/daw.vst3"
      xcrun stapler staple "$stage/daw.clap"
      pack
    fi
    ;;
  MINGW* | MSYS* | CYGWIN*)
    inner="$stage/daw.vst3/Contents/$cpu-win"
    mkdir -p "$inner"
    cp target/release/daw_plugins.dll "$inner/daw.vst3"
    cp target/release/daw_plugins.dll "$stage/daw.clap"
    pwsh -NoProfile -File packaging/windows/sign.ps1 "$inner/daw.vst3" "$stage/daw.clap"
    cp packaging/plugins/README.txt "$stage/"
    pack
    ;;
  *)
    linux=$([ "$cpu" = arm64 ] && echo aarch64 || echo x86_64)
    inner="$stage/daw.vst3/Contents/$linux-linux"
    mkdir -p "$inner"
    cp target/release/libdaw_plugins.so "$inner/daw.so"
    cp target/release/libdaw_plugins.so "$stage/daw.clap"
    cp packaging/plugins/README.txt "$stage/"
    pack
    ;;
esac
echo "Made $zip_name"
