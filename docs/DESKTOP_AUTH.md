# Desktop sign-in contract

Phase 3c implements the native half. The behaviour source is the web repo's
`lib/desktop-auth.ts`, `lib/desktop-auth.test.ts`,
`app/(app)/desktop-auth/page.tsx`, and `app/api/desktop/ticket/route.ts`.

## Native flow

1. The app makes 32 bytes of OS randomness, holds the lowercase 64-character
   state in memory, and opens
   `https://classping.space/desktop-auth?state=…&client=native` in the system
   browser. `client=native` makes the web answer on `classping-native://`.
2. The browser opens `classping-native://auth?ticket=…&state=…`. Phase 4c
   registers the scheme (Info.plist, the Inno installer) and hands the link to
   the same parser automatically. Pasting it into Settings remains a fallback
   for unregistered development builds. On macOS, `scripts/dev-app.sh` makes a
   registered one (`ClassPing Dev.app`).
3. The parser accepts one ticket and one state only. The state expires after
   ten minutes, is compared in constant time, and is consumed once.
4. The app redeems the 60-second, single-use ticket through Clerk's public
   Frontend API (`POST /v1/client/sign_ins`, strategy `ticket`). It keeps
   Clerk's rotating device credential in Keychain on macOS or Credential
   Manager on Windows. Session JWTs are short-lived and memory-only.
5. Clerk session JWTs come from
   `POST /v1/client/sessions/{session_id}/tokens`. A returned rotating device
   credential is saved before the JWT is used. The JWT's `sub`, `sid`, and
   `exp` must match the saved account/session.

Only public build configuration is allowed:

- `CLASSPING_CLERK_PUBLISHABLE_KEY`
- `CLASSPING_SUPABASE_URL` (used by 3d)
- `CLASSPING_SUPABASE_ANON_KEY` (used by 3d)

## Web change (merged as PR #9)

Web repo branch `feat/desktop-native-callback`, merged in `e07e473`:

- `lib/desktop-auth.ts` adds `DesktopClient`, `parseDesktopClient` and
  `desktopCallbackScheme`. `desktopCallbackUrl`, `desktopAuthPath` and
  `emailSignInPath` take the client, defaulting to Tauri.
- `/desktop-auth` reads `client`, keeps it through Google, email and
  "Use another account" round trips, posts it to `/api/desktop/ticket`, and
  only follows a link on the scheme it asked for.
- `/api/desktop/ticket` picks the scheme from `client`; it grants nothing.
  Ticket lifetime, shape checks, explicit "Open ClassPing" press,
  authentication and the rate limit are unchanged.
- Installed Tauri clients send no `client`, so they still get `classping://`.
- Tests added; web typecheck, lint and 1418 tests pass.

## Live blockers and checks

- Dashboard §5: done by Kelvin (2026-11-19). Confirm the merged web change
  is deployed before a real-account test.
- Phase 4c registers the scheme. Automatic return with a real ticket still
  needs an installed build and a live end-to-end check.
- Real Clerk redemption, token rotation, live Supabase RLS, and Windows
  Credential Manager remain unverified. Unit tests use a local HTTP server and
  never contain a real ticket, token, publishable key, or student data.
