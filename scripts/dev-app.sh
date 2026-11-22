#!/usr/bin/env bash
# Build and open "ClassPing Dev.app": the debug build as a real app bundle, so
# browser sign-in can return to it (macOS only).
#
# Usage: scripts/dev-app.sh [--no-open] [app arguments, e.g. --sample]
#
# Why a bundle: macOS hands a classping-native:// link to an app whose
# Info.plist declares the scheme. `cargo run` starts a bare binary, so the link
# opens some other ClassPing instead, which refuses it: only the copy that
# started the sign-in knows its state.
#
# The scratch settings are written into the bundle (LSEnvironment), not passed
# at launch. A link can start this app by itself, with no shell around it, and
# it must still never open the real planner or the real Keychain entry.
#
#   CLASSPING_DB           planner to use (default target/dev/data/classping.sqlite)
#   CLASSPING_RELEASE_ENV  public sign-in config (default .env.local), the same
#                          file and names as scripts/release-local.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
[ "$(uname)" = Darwin ] || { echo "scripts/dev-app.sh only runs on macOS" >&2; exit 2; }

OPEN=1
if [ "${1:-}" = "--no-open" ]; then OPEN=0; shift; fi

# Compare real paths: ../ or a symlink must not slip past the check.
DB="${CLASSPING_DB:-$ROOT/target/dev/data/classping.sqlite}"
REAL_DIR="$HOME/Library/Application Support/space.classping.ClassPing"
mkdir -p "$(dirname "$DB")"
DB_DIR="$(cd "$(dirname "$DB")" && pwd -P)"
DB="$DB_DIR/$(basename "$DB")"
if [ -d "$REAL_DIR" ] && [ "$DB_DIR" -ef "$REAL_DIR" ]; then
  echo "refusing to use the real planner folder: $DB_DIR" >&2
  exit 1
fi

# Read KEY=VALUE pairs without `source`, so the file can't run commands. Only
# the public names are read, so a private token in the file stays out.
read_env() {
  sed -n "s/^[[:space:]]*\(export[[:space:]]\{1,\}\)\{0,1\}$2[[:space:]]*=[[:space:]]*//p" "$1" \
    | tail -1 | sed -e 's/[[:space:]]*$//' -e 's/^"\(.*\)"$/\1/' -e "s/^'\(.*\)'$/\1/"
}
ENV_FILE="${CLASSPING_RELEASE_ENV:-$ROOT/.env.local}"
if [ -f "$ENV_FILE" ]; then
  pick() { local v; v="$(read_env "$ENV_FILE" "$1")"; [ -n "$v" ] || v="$(read_env "$ENV_FILE" "$2")"; echo "$v"; }
  CLASSPING_CLERK_PUBLISHABLE_KEY="$(pick CLASSPING_CLERK_PUBLISHABLE_KEY NEXT_PUBLIC_CLERK_PUBLISHABLE_KEY)"
  CLASSPING_SUPABASE_URL="$(pick CLASSPING_SUPABASE_URL NEXT_PUBLIC_SUPABASE_URL | sed -E 's#/rest/v1/?$##')"
  CLASSPING_SUPABASE_ANON_KEY="$(pick CLASSPING_SUPABASE_ANON_KEY NEXT_PUBLIC_SUPABASE_ANON_KEY)"
  export CLASSPING_CLERK_PUBLISHABLE_KEY CLASSPING_SUPABASE_URL CLASSPING_SUPABASE_ANON_KEY
else
  echo "no $ENV_FILE: building without sign-in and sync"
fi
scripts/check-public-config.sh

# rustup's folder isn't on the PATH of every shell that runs this.
export PATH="$HOME/.cargo/bin:$PATH"
cargo build -p classping-app
TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"
VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)"

# Not in /tmp: macOS won't bind a URL scheme to an app in a temp folder.
APP="$ROOT/target/dev/ClassPing Dev.app"
if pgrep -qf "$APP/Contents/MacOS/classping"; then
  echo "ClassPing Dev is running: quit it first (tray icon, Quit)" >&2
  exit 1
fi
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$TARGET/debug/classping" "$APP/Contents/MacOS/"
cp packaging/macos/ClassPing.icns "$APP/Contents/Resources/"

# Start from the shipped Info.plist so the scheme can't drift from the release,
# with a bundle id of its own so macOS never mixes the two apps up.
PLIST="$APP/Contents/Info.plist"
sed "s/__VERSION__/$VERSION/g" packaging/macos/Info.plist > "$PLIST"
plist() { /usr/libexec/PlistBuddy -c "$1" "$PLIST"; }
plist "Set :CFBundleIdentifier space.classping.native.dev"
plist "Set :CFBundleName ClassPing Dev"
plist "Set :CFBundleDisplayName ClassPing Dev"
plist "Set :CFBundleURLTypes:0:CFBundleURLName space.classping.native.dev"
plist "Add :LSEnvironment dict"
# plutil takes the value as its own argument, so a path with spaces is safe.
plutil -replace LSEnvironment.CLASSPING_DB -string "$DB" "$PLIST"
plutil -replace LSEnvironment.CLASSPING_MEMORY_SECRETS -string 1 "$PLIST"
plutil -replace LSEnvironment.CLASSPING_NO_NOTICES -string 1 "$PLIST"
codesign --force --deep --sign - "$APP"

LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
"$LSREGISTER" -f "$APP"

# Say so when another copy would get the link, rather than taking it over: the
# default handler is the person's setting, not this script's.
HANDLER="$(osascript -l JavaScript -e 'ObjC.import("AppKit");
  const app = $.NSWorkspace.sharedWorkspace.URLForApplicationToOpenURL($.NSURL.URLWithString("classping-native://auth"));
  app.isNil() ? "" : ObjC.unwrap(app.path)')"
if [ -n "$HANDLER" ] && [ "$HANDLER" -ef "$APP" ]; then
  echo "sign-in links open: ClassPing Dev"
else
  echo "warning: sign-in links open '${HANDLER:-nothing}', not ClassPing Dev" >&2
fi
echo "$APP"
echo "planner: $DB"
if [ "$OPEN" = 1 ]; then open "$APP" --args "$@"; fi
