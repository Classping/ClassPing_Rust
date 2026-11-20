# Desktop sign-in contract

Phase 3c implements the native half. The behaviour source is the web repo's
`lib/desktop-auth.ts`, `lib/desktop-auth.test.ts`,
`app/(app)/desktop-auth/page.tsx`, and `app/api/desktop/ticket/route.ts`.

## Native flow

1. The app makes 32 bytes of OS randomness, holds the lowercase 64-character
   state in memory, and opens
   `https://classping.space/desktop-auth?state=…` in the system browser.
2. For phase 3 development, the student pastes the returned
   `classping-native://auth?ticket=…&state=…` URL into Settings. Phase 4c will
   register the scheme and hand that URL to the same parser automatically.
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

## Web PR still required

Do this in the web repo as its own PR; do not make it from the desktop repo.

- In `lib/desktop-auth.ts`, have `desktopCallbackUrl` return
  `classping-native://auth?...` instead of `classping://auth?...`.
- Update `lib/desktop-auth.test.ts` to expect the new scheme.
- In `app/(app)/desktop-auth/page.tsx`, accept only URLs beginning with
  `classping-native://` in the ticket response check.
- Keep `/api/desktop/ticket` shape validation, the 60-second ticket lifetime,
  explicit “Open ClassPing” press, authentication, and rate limit unchanged.
- Update the old Tauri flow deliberately: it currently registers and parses
  `classping://`. Either let it accept both schemes during migration or keep
  the server response selectable by client version. Do not silently break
  installed Tauri clients.

## Live blockers and checks

- Dashboard.md §5 must allow the `classping-native://auth` return before a
  real-account test can pass.
- Phase 4c must register the scheme in macOS Info.plist and the Windows
  installer before automatic return can be tested.
- Real Clerk redemption, token rotation, live Supabase RLS, and Windows
  Credential Manager remain unverified. Unit tests use a local HTTP server and
  never contain a real ticket, token, publishable key, or student data.
