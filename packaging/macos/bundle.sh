#!/usr/bin/env bash
# Make daw.app and a .dmg to drag it into Applications from. With the MACOS_CERTIFICATE secrets
# it signs with a Developer ID and, with the APPLE_ID ones too, notarizes and staples the .dmg;
# without them it signs ad hoc.
set -euo pipefail
version=$1
asset=$2
stage=dist/dmg
app=$stage/daw.app
rm -rf dist
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/daw "$app/Contents/MacOS/daw"
sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"
icon=$(ls -t target/release/build/daw/*/out/icon-1024.png | head -1)
set=dist/daw.iconset
mkdir -p "$set"
for s in 16 32 128 256 512; do
  sips -z $s $s "$icon" --out "$set/icon_${s}x${s}.png" > /dev/null
  sips -z $((s * 2)) $((s * 2)) "$icon" --out "$set/icon_${s}x${s}@2x.png" > /dev/null
done
iconutil -c icns "$set" -o "$app/Contents/Resources/daw.icns"
rm -rf "$set"

if [ -n "${MACOS_CERTIFICATE:-}" ]; then
  keychain="$RUNNER_TEMP/daw.keychain-db"
  pass=$(uuidgen)
  security create-keychain -p "$pass" "$keychain"
  security set-keychain-settings -lut 21600 "$keychain"
  security unlock-keychain -p "$pass" "$keychain"
  echo "$MACOS_CERTIFICATE" | base64 --decode > "$RUNNER_TEMP/daw.p12"
  security import "$RUNNER_TEMP/daw.p12" -k "$keychain" -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
  rm "$RUNNER_TEMP/daw.p12"
  security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$pass" "$keychain" > /dev/null
  security list-keychains -d user -s "$keychain" $(security list-keychains -d user | tr -d '"')
  codesign --force --options runtime --timestamp --entitlements packaging/macos/entitlements.plist --sign "$MACOS_SIGNING_IDENTITY" "$app"
else
  echo "No MACOS_CERTIFICATE secret: signing ad hoc"
  codesign --force --sign - --entitlements packaging/macos/entitlements.plist "$app"
fi

ln -s /Applications "$stage/Applications"
dmg="daw-v$version-$asset.dmg"
hdiutil create -volname daw -srcfolder "$stage" -ov -format UDZO "$dmg"

if [ -n "${MACOS_CERTIFICATE:-}" ]; then
  codesign --force --timestamp --sign "$MACOS_SIGNING_IDENTITY" "$dmg"
  if [ -n "${APPLE_ID:-}" ]; then
    xcrun notarytool submit "$dmg" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD" --wait
    xcrun stapler staple "$dmg"
  else
    echo "No APPLE_ID secret: not notarizing"
  fi
fi
