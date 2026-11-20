#!/usr/bin/env bash
# Build both installers on this Mac, without GitHub Actions:
#   dist/ClassPing-<version>-macOS.dmg              (Apple Silicon + Intel)
#   dist/ClassPing-<version>-Windows-x64-Setup.exe  (cross-compiled)
#   dist/SHA256SUMS.txt
#
# Usage: scripts/release-local.sh [--web <web repo>]
#   --web  also copies them into <web repo>/public/downloads under the
#          names /download links to, and sets DESKTOP_VERSION to match.
#
# Unsigned: the .dmg is ad-hoc signed (right-click → Open the first time),
# the Windows installer isn't signed (SmartScreen: More info → Run anyway).
# Signed builds still go through release.yml once the certificates exist.
#
# Built-in config (sign-in and sync): read from the file in
# $CLASSPING_RELEASE_ENV, else this repo's .env.local (gitignored), else
# ~/.classping-release.env. KEY=VALUE lines; only these three names are read,
# so anything else in the file (a Blob token) never reaches the app. The web app's names
# (NEXT_PUBLIC_CLERK_PUBLISHABLE_KEY, NEXT_PUBLIC_SUPABASE_URL,
# NEXT_PUBLIC_SUPABASE_ANON_KEY) or the CLASSPING_* ones. Public values only,
# checked by scripts/check-public-config.sh. A missing file builds an app
# that says sign-in and sync aren't set up.
#
# One-time setup (Homebrew + rustup):
#   rustup target add aarch64-apple-darwin x86_64-apple-darwin x86_64-pc-windows-msvc
#   brew install llvm lld makensis && cargo install --locked cargo-xwin
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

WEB=""
while [ $# -gt 0 ]; do
  case "$1" in
    --web) WEB="${2:?--web needs the web repo path}"; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

# cargo-xwin needs clang-cl, llvm-lib and lld-link, which Homebrew keeps off
# the PATH (they would shadow Apple's own clang).
export PATH="$HOME/.cargo/bin:/opt/homebrew/opt/llvm/bin:/opt/homebrew/opt/lld/bin:$PATH"
for tool in cargo cargo-xwin makensis clang-cl lld-link; do
  command -v "$tool" >/dev/null || { echo "missing $tool: see One-time setup at the top of $0" >&2; exit 1; }
done

# The app reports Cargo's version (About, the update check), so the files are
# named from it too.
VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)"
test -n "$VERSION"
# Windows file versions are four numbers: 0.2.0-preview → 0.2.0.0.
CORE="${VERSION%%-*}"
VERSION4="$CORE.0"
[[ "$VERSION4" =~ ^[0-9]+\.[0-9]+\.[0-9]+\.0$ ]] || { echo "can't make a Windows version from $VERSION" >&2; exit 1; }

# Read KEY=VALUE pairs without `source`, so the file can't run commands.
read_env() {
  local file="$1" name="$2"
  sed -n "s/^[[:space:]]*\(export[[:space:]]\{1,\}\)\{0,1\}$name[[:space:]]*=[[:space:]]*//p" "$file" \
    | tail -1 | sed -e 's/[[:space:]]*$//' -e 's/^"\(.*\)"$/\1/' -e "s/^'\(.*\)'$/\1/"
}
ENV_FILE="${CLASSPING_RELEASE_ENV:-}"
if [ -z "$ENV_FILE" ]; then
  ENV_FILE="$ROOT/.env.local"
  [ -f "$ENV_FILE" ] || ENV_FILE="$HOME/.classping-release.env"
fi
if [ -f "$ENV_FILE" ]; then
  pick() { local v; v="$(read_env "$ENV_FILE" "$1")"; [ -n "$v" ] || v="$(read_env "$ENV_FILE" "$2")"; echo "$v"; }
  CLASSPING_CLERK_PUBLISHABLE_KEY="$(pick CLASSPING_CLERK_PUBLISHABLE_KEY NEXT_PUBLIC_CLERK_PUBLISHABLE_KEY)"
  # The app adds /rest/v1 itself (crates/sync/src/client.rs), so a copied REST
  # endpoint URL is trimmed back to the project URL.
  CLASSPING_SUPABASE_URL="$(pick CLASSPING_SUPABASE_URL NEXT_PUBLIC_SUPABASE_URL | sed -E 's#/rest/v1/?$##')"
  CLASSPING_SUPABASE_ANON_KEY="$(pick CLASSPING_SUPABASE_ANON_KEY NEXT_PUBLIC_SUPABASE_ANON_KEY)"
  export CLASSPING_CLERK_PUBLISHABLE_KEY CLASSPING_SUPABASE_URL CLASSPING_SUPABASE_ANON_KEY
else
  echo "no $ENV_FILE: building without sign-in and sync"
fi
scripts/check-public-config.sh

echo "== ClassPing $VERSION for macOS"
# package.sh starts from an empty dist/, so it runs first.
packaging/macos/package.sh "$VERSION"

echo "== ClassPing $VERSION for Windows"
cargo xwin build --release -p classping-app --target x86_64-pc-windows-msvc
makensis -V2 -DVERSION="$VERSION" -DVERSION4="$VERSION4" packaging/windows/ClassPing.nsi

MAC="ClassPing-$VERSION-macOS.dmg"
WIN="ClassPing-$VERSION-Windows-x64-Setup.exe"
(cd dist && shasum -a 256 "$MAC" "$WIN" > SHA256SUMS.txt && cat SHA256SUMS.txt)

if [ -n "$WEB" ]; then
  DL="$WEB/public/downloads"
  LIB="$WEB/lib/desktop-downloads.ts"
  test -d "$DL" && test -f "$LIB" || { echo "$WEB doesn't look like the web repo" >&2; exit 1; }
  # The names lib/desktop-downloads.ts links to; they never change.
  cp "dist/$MAC" "$DL/ClassPing-macOS.dmg"
  cp "dist/$WIN" "$DL/ClassPing-Windows-Setup.exe"
  sed -i '' "s/^export const DESKTOP_VERSION = \".*\";/export const DESKTOP_VERSION = \"$VERSION\";/" "$LIB"
  grep -q "DESKTOP_VERSION = \"$VERSION\"" "$LIB" || { echo "couldn't set DESKTOP_VERSION in $LIB" >&2; exit 1; }
  echo "copied into $DL and set DESKTOP_VERSION = $VERSION: commit it on a branch in the web repo"
fi
