#!/usr/bin/env bash
# The values built into the app are readable by anyone who has the binary, so
# each must be PUBLIC: the Clerk publishable key, the Supabase project URL and
# anon key. Refuses anything that looks like a private credential.
# Reads CLASSPING_CLERK_PUBLISHABLE_KEY, CLASSPING_SUPABASE_URL and
# CLASSPING_SUPABASE_ANON_KEY from the environment; an empty one is allowed
# (that feature then says it isn't set up). Used by release.yml and
# scripts/release-local.sh.
set -euo pipefail

fail() { echo "error: $1" >&2; exit 1; }

URL="${CLASSPING_SUPABASE_URL:-}"
KEY="${CLASSPING_SUPABASE_ANON_KEY:-}"
CLERK="${CLASSPING_CLERK_PUBLISHABLE_KEY:-}"

if [ -n "$URL" ]; then
  [[ "$URL" =~ ^https://[A-Za-z0-9.-]+/?$ ]] \
    || fail "CLASSPING_SUPABASE_URL must be the project's https API URL (https://<ref>.supabase.co), never a database connection string"
fi
case "$KEY" in
  sb_secret_*) fail "the Supabase key is a secret key; use the publishable / anon key" ;;
esac
if [ -n "$KEY" ]; then
  # A legacy key is a JWT: decode its payload (base64url, unpadded).
  P="$(echo "$KEY" | cut -d. -f2 | tr '_-' '/+')"
  while [ $(( ${#P} % 4 )) -ne 0 ]; do P="$P="; done
  ROLE="$(echo "$P" | base64 -d 2>/dev/null | grep -o '"role" *: *"[a-z_]*"' | tr -d ' ' || true)"
  [ "$ROLE" != '"role":"service_role"' ] || fail "the Supabase key is the service_role key; use the anon key"
fi
case "$CLERK" in
  ""|pk_*) ;;
  *) fail "CLASSPING_CLERK_PUBLISHABLE_KEY must be the publishable key (pk_...), never a secret key" ;;
esac

state() { [ -n "$1" ] && echo set || echo MISSING; }
echo "Clerk key $(state "$CLERK"), Supabase URL $(state "$URL"), Supabase key $(state "$KEY")"
