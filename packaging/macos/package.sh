#!/usr/bin/env bash
# Build ClassPing.app (Apple Silicon + Intel in one binary) and a .dmg.
# Usage: packaging/macos/package.sh <version>   → dist/ClassPing-<version>-macOS.dmg
#
# MACOS_ARCHES (default "aarch64 x86_64") picks the slices. CI previews build
# Apple Silicon only, which halves the slowest step; releases keep both.
#
# Signing: with MACOS_SIGN_IDENTITY set (a "Developer ID Application: …"
# certificate in the keychain, phase 4e) the app and the .dmg are signed with
# the hardened runtime and a timestamp, ready for notarisation. Without it the
# app is ad-hoc signed: Apple Silicon refuses to run unsigned code at all, and
# ad-hoc is enough for that, but the first launch needs right-click → Open.
set -euo pipefail
VERSION="${1:?version, e.g. 0.1.0}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

ARCHES="${MACOS_ARCHES:-aarch64 x86_64}"
SLICES=()
for arch in $ARCHES; do
  rustup target add "$arch-apple-darwin" >/dev/null
  cargo build --release -p classping-app --target "$arch-apple-darwin"
  SLICES+=("target/$arch-apple-darwin/release/classping")
done

APP="dist/ClassPing.app"
rm -rf dist && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/classping" "${SLICES[@]}"
sed "s/__VERSION__/$VERSION/g" packaging/macos/Info.plist > "$APP/Contents/Info.plist"
cp packaging/macos/ClassPing.icns "$APP/Contents/Resources/"
if [[ -n "${MACOS_SIGN_IDENTITY:-}" ]]; then
  codesign --force --options runtime --timestamp --sign "$MACOS_SIGN_IDENTITY" "$APP"
  codesign --verify --strict --verbose=2 "$APP"
else
  codesign --force --deep --sign - "$APP"
fi

# The disk image: the app plus a shortcut to drag it into Applications.
STAGE="dist/dmg"
mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname "ClassPing" -srcfolder "$STAGE" -ov -format UDZO "dist/ClassPing-$VERSION-macOS.dmg"
rm -rf "$STAGE"
if [[ -n "${MACOS_SIGN_IDENTITY:-}" ]]; then
  codesign --force --timestamp --sign "$MACOS_SIGN_IDENTITY" "dist/ClassPing-$VERSION-macOS.dmg"
fi
echo "dist/ClassPing-$VERSION-macOS.dmg"
