#!/usr/bin/env bash
# Write and sign the update manifest for a release. The manifest stays at
# classping.space/desktop for installed apps; installers are public GitHub
# Release assets and do not need a second upload to the Blob store.
#
# Usage: scripts/write-update-manifest.sh <version> <dir>
#   <dir> holds ClassPing-<version>-macOS.dmg and
#   ClassPing-<version>-Windows-x64-Setup.exe; writes <dir>/native-latest.json
#   and <dir>/native-latest.json.minisig.
# Needs CLASSPING_UPDATE_SECRET_KEY and CLASSPING_UPDATE_KEY_PASSWORD.
# Used by release.yml and publish-update.yml; scripts/publish-update.mjs
# publishes only the signed manifest and signature.
set -euo pipefail

VERSION="${1:?usage: write-update-manifest.sh <version> <dir>}"
DIR="${2:?usage: write-update-manifest.sh <version> <dir>}"
BASE="https://github.com/Classping/ClassPing_Rust/releases/download/v$VERSION"
MAC="ClassPing-$VERSION-macOS.dmg"
WIN="ClassPing-$VERSION-Windows-x64-Setup.exe"

cargo run --release -q -p update-sign -- manifest "$DIR/native-latest.json" "$VERSION" \
  "Improvements and fixes for ClassPing." \
  "macos=$DIR/$MAC=$BASE/$MAC" "windows-x64=$DIR/$WIN=$BASE/$WIN"
cargo run --release -q -p update-sign -- sign "$DIR/native-latest.json"
