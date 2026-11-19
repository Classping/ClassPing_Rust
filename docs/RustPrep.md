# ClassPing native Rust desktop preparation

Status: planning only · 2026-11-18 · Owner: Kelvin Wilch

## Goal and boundary

Build a real macOS and Windows ClassPing client whose screens, planner logic, storage, reminders, and desktop integration run locally. Launching, viewing, and editing a planner must work without `classping.space`, a local Next.js server, a WebView, JavaScript, or Tauri. Network access remains optional for sign-in, cross-device sync, imports, and account services. Keep the existing web, iOS, and Android apps and their shared server contract operational during the migration.

This is a new desktop client, not a change to Tauri's `frontendDist`: the current main window opens `https://classping.space/` (`src-tauri/src/lib.rs`), and `shell/index.html` is only a placeholder. The existing desktop release is Windows x64 NSIS only, despite macOS appearing in the Tauri capability list (`src-tauri/tauri.conf.json`, `.github/workflows/desktop-release.yml`).

## Proposed shape

| Layer | Preparation choice | Boundary |
| --- | --- | --- |
| Interface | Evaluate Slint first with a small Today/Week/editor prototype; use a native Rust GUI with no embedded web content. Confirm its license and accessibility fit before adoption. | UI calls application services; it does not own sync or persistence. |
| Domain | Rust crate with pure types and rules for classes, meetings, deadlines, tasks, grades, notes, plans, study sessions, reminders, GPA, progress, and imports. | Port behavior from the current TypeScript functions and tests, rather than translating React components. |
| Local data | SQLite through `rusqlite`, with app-owned schema migrations, transactions, foreign keys, and per-record revision/tombstone metadata. | A successful local transaction is the basis for “Saved on this device.” |
| Sync | Separate Rust adapter for the existing Clerk identity and Supabase planner contract. Store the acknowledged server snapshot separately from optimistic local rows. | Never claim “Synced” until the server acknowledges changes. |
| OS services | Small macOS and Windows adapters for notifications, tray, login startup, file dialogs, deep links, secure token storage, and installer updates. | Reminder scheduling must not depend on an open window or web notification bridge. |

Slint supports Rust desktop applications on macOS and Windows, but its license options need an explicit product decision before implementation. `rusqlite` can bundle SQLite to avoid relying on an installed system library. These are candidates, not dependency pins; verify their current versions, licenses, accessibility, and packaging in the prototype. Sources: [Slint platforms and licensing](https://slint.dev/faqs), [Slint licensing choices](https://slint.dev/get-started), [rusqlite documentation](https://docs.rs/crate/rusqlite/latest).

Suggested layout: `desktop/Cargo.toml` workspace; `desktop/crates/domain`, `storage`, `sync`, `integrations`, and `app`; `desktop/ui`; `desktop/tests/fixtures`; `desktop/packaging/macos` and `desktop/packaging/windows`. Keep the native client isolated from `src-tauri` so an unfinished port cannot break installed users.

## Contracts to inventory and freeze first

1. Build a feature matrix from `app/(app)`, `components`, `lib/store.tsx`, `SPEC.md`, and the mobile behavior references. Include Today, Week, classes and online check-ins, tasks and recurrence, grades/GPA, notes, study timer, settings, search, deletion/recovery, backup/restore, and every import path. Mark each item local, optional online, or server-only. Do not call the port complete while a shipped desktop feature is silently missing.
2. Define versioned Rust models against `lib/store.tsx`, `lib/supabase/columns.ts`, `lib/supabase/map.ts`, `docs/SCHEMA.md`, and `supabase/migrations`. Preserve UUIDs, Clerk text user IDs, Monday=0 day indexes, nullable and additive columns, class modality, online check-in intervals, task deadline date versus local wall-clock time, soft deletes, and the 30-day recovery rule. Capture golden JSON fixtures from the web app, including older schema versions.
3. Port the semantics of `lib/merge.ts`, `lib/sync.ts`, `lib/recovery.ts`, `lib/backup.ts`, `lib/reminders.ts`, `lib/deadline.ts`, `lib/ics-reconcile.ts`, and the related tests. Preserve the initial successful pull gate, three-way merge, conflict copies for notes, retry behavior, and truthful saved/offline/synced states. C-8 in the project decisions calls for a per-device planner storage switch; desktop should implement it while retaining always-synced profile/progress for signed-in users.
4. Decide which existing server endpoints the native app still calls. Keep server-only secrets, privileged Postgres access, cron, email, push, Clerk webhooks, AI requests, Classroom token handling, and avatar uploads on the server. Replace browser-only parsing or export with local Rust code only where the input and privacy promises can be preserved. Use bounded network input and the existing SSRF protections for fetched calendar URLs.

## Identity and data migration

- Local-only use must be available without sign-in. For cloud sync, use the system browser and a short-lived, state-checked return link; investigate a native Clerk-supported token exchange that yields the JWT expected by Supabase RLS. Keep tokens in Keychain on macOS and Windows Credential Manager, never in SQLite, logs, or the repository. Do not embed a service-role key or Neon credentials. Validate this flow with a real account before committing to the auth architecture.
- Account-scoped SQLite data, snapshots, and pending operations must be isolated. Opening another account must stop old network work before loading its rows. Explicitly handle anonymous-to-account adoption and sign-out, with a user-visible choice to avoid unintended cross-account uploads.
- The web backup format is at version 4 (`lib/backup.ts`) and covers classes, tasks, grades, notes, plans, study sessions, profile, and progress. Make Rust import/export read this format, preview additions/collisions, preserve IDs and timestamps, refuse unsupported future versions, and avoid awarding XP again on restore. Existing backups omit sync snapshots and device subscriptions, so a restore needs a conservative first pull before any push.
- Installed Tauri users may have unsynced data in the remote site's WebView storage. Offer two migration paths: sign in and confirm the server has acknowledged all changes, or export a backup from the old app and import it into the native app. For a one-click transfer, add a narrowly scoped export flow to the *old* shell/web app first, with a preview and explicit user action. Do not assume the new native process can read WebView localStorage directly. Keep the old installer and site usable through the transition.
- Test old backup files, offline edits, conflicting edits on another device, deleted records, account switching, failed disk writes, and an interrupted import. An interrupted import must leave either the old database or the fully migrated database, never half a planner.

## Port sequence and exit gates

| Phase | Deliverable | Gate before the next phase |
| --- | --- | --- |
| 0. Baseline | Feature and server-contract inventory, golden fixtures, backup samples, current installer behavior, and a decision on Slint licensing/accessibility. | A signed-off parity list and a native UI prototype on both OSes. |
| 1. Local core | Domain crate, SQLite schema/migrations, backup import/export, Today/Week, class/task editors, and local-only startup. | Offline create/edit/relaunch and backup round trip pass on macOS and Windows. |
| 2. Planner parity | Grades, notes, plans, study timer, recurrence, recovery, progress, theming, keyboard and accessibility behavior. | Golden behavioral cases match the web contract; each shipped desktop journey is accounted for. |
| 3. Sync and integrations | Browser sign-in, account scoping, Supabase pull/merge/push, storage switch, import adapters, profile/progress, and honest status UI. | Real-account sync, two-device conflict, long-offline, logout, and RLS tests pass; no server secrets ship in binaries. |
| 4. Desktop services | Native reminders, tray/startup policy, links, secure storage, signed updates, installer packaging. | Reminders work with the window closed; update/rollback and clean install pass on both OSes. |
| 5. Migration release | Old-to-new backup or acknowledged-sync transfer, documentation, staged distribution, support window. | A representative existing Windows user can move without data loss; macOS first-install flow is checked. |

Build on actual macOS and Windows runners. Test at least macOS Apple Silicon and Intel where supported, and Windows x64; choose Windows ARM support explicitly after a compatibility check. Include code signing and notarization for macOS, Windows signing/reputation strategy, accessibility checks, and installer upgrade/uninstall behavior. A release must test an offline first launch, timezone/DST boundaries, duplicate reminder prevention, sleep/wake, and denied notification permission. Keep updates signed and fail safely when an update check is offline.

## Tauri wrap cleanup plan

**While the native client is incomplete:** keep `src-tauri`, `shell`, and the current `desktop-v*` Windows release path working. Fix only a proven security or data-loss bug there. Avoid changing the meaning of its existing updater manifest or reusing its signed channel for an incompatible binary until upgrade behavior is tested.

**After the migration release passes:**

1. Publish an old-shell notice linking to the native installer and the data-transfer instructions. Keep `https://classping.space/desktop/latest.json`, the stable Windows installer, and the download route available for existing installations until the support window ends; plan an explicit last shell update if the old app must direct users to migrate.
2. Remove old-shell entry points from the web app only after confirming no supported shell needs them: `lib/shell.ts`, `lib/desktop-auth.ts`, `lib/desktop-update.ts`, their tests and UI references, `app/(app)/desktop-auth`, `app/api/desktop/ticket`, and shell-specific download/update copy. Keep ordinary web sign-in and web download information as needed.
3. Remove `src-tauri/` (Rust shell, JS injection bridges, permissions, capabilities, icons, config, lockfile) and `shell/` (placeholder/splash). Remove `@tauri-apps/*` dependencies and unused scripts from `package.json`, then update the lockfile. Search for `__CLASSPING_SHELL__`, `window.__TAURI__`, `classping://`, `desktop-v`, and `src-tauri` references before deleting each path.
4. Replace `.github/workflows/desktop-release.yml`, `scripts/publish-desktop-release.mjs`, and `lib/desktop-release.ts` with the native build/sign/publish pipeline. Update `next.config.ts` rewrite, `/download`, `README.md`, `SPEC.md`, `docs/DEVELOPMENT.md`, and release docs to distinguish old-shell compatibility URLs from new-client distribution. Retire the old rewrite only after its supported installed versions no longer need it.
5. Run web lint/typecheck/tests/build, Rust format/lint/tests, both OS builds, installer smoke tests, backup migration, and a final reference search. Archive old-shell release instructions and signing-key custody notes; remove obsolete CI secrets only when no supported old-shell release remains.

Do not delete `src-tauri` at the beginning: it is the only current desktop implementation and contains the running updater and sign-in path. Keep any shared brand assets or server endpoints the new client still needs.

## Decisions to make during phase 0

- Native UI toolkit after the macOS/Windows prototype: visual fidelity, keyboard access, screen readers, text input, licensing, and packaging decide it.
- Whether the native desktop installer replaces the Tauri app in place or installs alongside it. Existing identifier `space.classping.desktop` and Windows installer identity need an upgrade experiment before reuse.
- Exact offline feature set for AI, Google Classroom, Brightspace, OCR, and remote calendar feeds. Each online feature needs a clear offline state and no secret embedded in the client.
- Distribution and update channel ownership for each OS, including how long old Tauri users remain supported.

This document authorizes preparation and prototyping, not retirement of the currently shipped desktop release.
