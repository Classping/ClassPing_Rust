---
title: " Phases: the work plan"
date: 2026-11-19
generated_by: skills-for-architects
---

# Phases: the work plan

The signed-in storage direction changed on 2026-11-20. See
[ONLINE_FIRST_PLAN.md](ONLINE_FIRST_PLAN.md) for the active cloud-authoritative
planner plan. The older local-first and per-device storage decisions below
document the migration baseline; new signed-in desktop installations now
default to account planner sync.

The step-by-step plan for the native app's phases 1–5. The goal, each
phase's exit gate and the Tauri cleanup plan (from the original plan,
RustPrep) are under [Background](#background) at the end. Each step is one
branch → one PR → CI green → merged into `main`. Later local releases and
follow-up features are recorded in the log below.

**The contract** (decision C-1): the ClassPing web app
(`github.com/perzival-22/ClassPing`, private) defines behaviour. Port rules
from its `lib/*.ts` *with their tests*, name the source file at the top of each
Rust module, and copy the web's test cases. When the two disagree, the Rust is
wrong. The design source is `app/globals.css` plus the page components.

**Every step must:** keep logic in `crates/domain` (pure, takes `now`), keep
`.slint` layout-only, add tests, pass `cargo fmt --check`, `clippy -D
warnings`, `cargo test --workspace` and a release build, and leave the app
launching (`CLASSPING_SNAPSHOT` render check). Never touch the user's real
database; use `CLASSPING_DB`.

Status: ☐ to do · ◐ in progress · ☑ done · ⛔ blocked on Dashboard

## Pick up here

Updated 2026-11-20. Where the next session starts:

1. Phases 3a–4e, the visual Notes editor, Word export, print action, and
   profile photo sync are on `main`. Account planner sync is the default for
   new signed-in installations. Follow
   [ONLINE_FIRST_PLAN.md](ONLINE_FIRST_PLAN.md) for the unfinished durable
   outbox, server revisions, and cross-device release gates.
2. Check a real signed-in web ↔ desktop profile photo round trip, the Notes
   print dialog and exported file in Word, and the Windows installer on a
   Windows machine.
3. Complete VoiceOver / Narrator and keyboard-only passes before release.

---

## Phase 1: local core (finish)

Done: workspace, Today, SQLite v1, sample week, theme/accent, packaging, v0.1.0.

- ☑ **1a. Navigation and screen shell.** A screen enum in Rust instead of the
  integer; sidebar New menu (New class / New task); keyboard shortcuts
  (⌘/Ctrl+N new task, ⌘/Ctrl+1–4 screens, Esc closes sheets). Web: `components/Sidebar.tsx`,
  `components/NewMenu.tsx`.
- ☑ **1b. Class editor.** Add/edit a class: name, short code, colour (the 9
  subject colours), days, start/end, room, extra meetings, reminder lead,
  archived. Validation identical to `lib/class-meetings.ts` (`meetingError`).
  Web: `components/ClassForm.tsx`, `components/MeetingFields.tsx`.
- ☑ **1c. Task editor.** Add/edit a task: title, class or Inbox, kind, due
  date + optional time, estimate, notes, subtasks. Web: `app/(app)/tasks/new`,
  `lib/deadline.ts` (`makeDeadline`), `lib/estimate.ts`.
- ☑ **1d. Soft delete and Recently Deleted.** Delete moves to Recently Deleted
  (`deleted_at`), restore, purge after 30 days. Web: `lib/recovery.ts` + tests.
  Migration 0002 if columns are needed.
- ☑ **1e. Tasks screen.** Open / Done / Reminders tabs, buckets Overdue /
  Today / Upcoming / No deadline, filter by class, tick with Undo. Web:
  `app/(app)/tasks/page.tsx`, `components/TaskFilterBar.tsx`.
- ☑ **1f. Backup import/export (format v4).** Read and write the web's backup
  JSON exactly (`lib/backup.ts` + tests): preview additions/collisions,
  preserve ids and timestamps, refuse future versions, all-or-nothing import.
  Use golden fixtures in `tests/fixtures/` exported from the web code.
- ☑ **1g. Settings: you and the term.** Name, term start/end, finals date,
  attention window 3/4, theme, accent. Web: `app/(app)/settings`.

## Phase 2: planner parity

- ☑ **2a. Notes.** (PR #1) Web: `lib/notes.ts`, `components/NoteEditor.tsx`,
  `components/NoteReader.tsx`.
  - ☑ SQLite rows (schema v3), class filters and search, recovery, 30-day
    purge and backup v4 round trips.
  - ☑ All of `lib/notes.ts` except the DOM-only `htmlToMd`/`noteColorOf`,
    in `crates/domain/src/notes/` (`mod.rs`, `markdown.rs`): typed block and
    inline parser, `safeHref`, tables, columns, pens, budget, normalize,
    merge, day labels, plain-text projections. Every non-DOM test in
    `lib/notes.test.ts` is ported (the `mdToHtml` ones through a test-only
    HTML oracle, so the web's expected strings match verbatim); the
    `htmlToMd` tests are skipped because they need a DOM.
  - ☑ Reader (`notes/reader.rs`, `ui/notes.slint`): headings, lists,
    checklists that tick and save, quotes, code, columns, tables, links
    (re-checked with `safe_href`, opened by the OS), pen inks from theme
    tokens. Rendered in light and dark with `CLASSPING_SNAPSHOT`.
  - ☑ Native editor (`notes/editor.rs`, `ui/notes.slint`): accessible multiline
    input, toolbar for every web command except emoji, Ctrl/Cmd+B/I/U/S, Tab
    between table cells, budget footer, print and `.docx` export. Preview renders
    the saved Markdown as a visual document. See [ARCHITECTURE.md](ARCHITECTURE.md).
  - ☐ Windows hands-on check: the cross compile passes; verify the
    `ShellExecuteW` default-app opener, Ctrl shortcuts, print, and Word export
    on a Windows machine.
  - ☑ Click-through on macOS (2026-11-19, scratch database): reader,
    links, toolbar, shortcuts and tables reported working. The checkbox
    retest passed: a tick saves at once and is still there after a fresh
    launch. The database is in WAL mode, so read it with its `-wal` file.
  - Remaining gaps from the original 2a list: no phone-style highlight bar
    in the reader, "New page" button, emoji menu, or table row/column delete.
    The later visual editor added highlight backgrounds, inline code styling,
    autosave, print, and Word export.
- ☑ **2b. Grades and GPA.** (PR #3) Grades per class, weights, scales
  (standard, simple, custom), goals, what-if. Web: `lib/gpa.ts` + tests,
  `app/(app)/grades`.
  - ☑ `domain::gpa` (lib/gpa.ts and its tests), schema v4 grade rows,
    recovery and backup round trips.
  - ☑ Grades screen as data (`domain::grade_view`), goals, delete with Undo.
  - ☑ Grade sheet (add, edit, Save & add another) and the scale setting
    (standard, simple, custom editor) via `domain::grade_form`.
- ☑ **2c. Recurrence.** (PR #2) Weekly/monthly repeat, spawn next on
  completion, `repeatUntil`, no duplicate spawn. Web: `lib/store.tsx`
  (`setTaskDone`), tests.
  - ☑ `domain::recurrence`, the tick spawn in one transaction, the editor's
    Repeat and Repeat until fields.
  - ☑ Rebased onto `main` after 2b; Kelvin's click-through (2026-11-19).
- ☑ **2d. Study timer.** (PR #4) Focus/break timer and study sessions. Web:
  `components/StudyTimer.tsx`, `lib/study.ts`, `lib/planning.ts`.
  - ☑ `domain::study`: plans and Pomodoro rules (every `lib/study.test.ts`
    case ported), `StudySession`, `normalizeStudySessions`, `studyMinutes`,
    and the timer itself (wall-clock deadline, one block per tick, focus
    blocks credited as they end).
  - ☑ Schema v5 `study_sessions` rows (Supabase column names), migrated from
    the kept JSON; backup v4 round trips.
  - ☑ Study sheet from a saved task ("Start studying"): one block or
    Pomodoro, ring, round dots, Pause/Stop, focus mode, "Mark it done";
    the task sheet shows "Focused: 40 min recorded". Rendered in light and
    dark with `CLASSPING_SHEET=study|study-run|study-zen`.
  - ☑ Kelvin's click-through (2026-11-19).
  - Known gaps: no ambient sounds (needs an audio crate), no OS notification
    when a block ends until 4a's notifier, no XP (gamification is off on
    desktop), no progress bar in focus mode.
- ☑ **2e. Week grid.** (PR #5) The full week planner. Web: `app/(app)/week`.
  - ☑ `domain::week`: week labels, a grid that hugs the timetable, blocks
    per column (term days only), the now line, "starts soon" banner,
    "Not yet scheduled", the out-of-term note and the class sheet's rows.
  - ☑ Week screen ("Planner" on Today's week strip; Today stays lit in the
    sidebar, as on the web) and the class sheet with Edit class. Rendered
    with `CLASSPING_SCREEN=week` and `CLASSPING_SHEET=class-detail`.
  - ☑ Kelvin's click-through (2026-11-19).
  - Known gaps: the class editor has no Teacher or Note field yet, so the
    sheet shows them when a backup brought them but can't add them; the
    Join banner and live dot are 2f.
- ☑ **2f. Recent pings and online classes.** (PR #6) `recentPings`, `pingsReadAt`,
  Join button window (`lib/today.ts`, `lib/online-class.ts`).
  - ☑ `domain::pings` (recentPings, pingAge, the read marker: normalize,
    merge, the five-minute clamp) and the join window in `domain::online`
    (meetingProvider, joinLabel, isJoinOpen, joinableNow), web tests ported.
  - ☑ Today: the bell shows an unread dot and opens Recent pings as a sheet
    (a ping opens its task, or a new assignment for a class that ended);
    "Mark all read" saves `pingsReadAt` on the profile (epoch ms, as synced).
  - ☑ Join: the Next class card, the week's Join banner, the live dot on a
    block and the class sheet's Join or "Meeting link" line. Links are
    re-checked with `normalize_meeting_url` before the OS opens them.
    Checked on a scratch database with a Zoom link five minutes out.
  - ☑ Kelvin's click-through (2026-11-19).
  - Not here: check-in reminders for self-paced classes go with 4a.
- ☑ **2g. Accessibility pass.** (PR #7) Every control reachable by keyboard with a
  visible focus ring, accessible names on all controls, reduced-motion
  respected, contrast tokens checked against `lib/contrast-tokens.test.ts`.
  - ☑ `domain::contrast` (lib/contrast.ts) and a test that reads the real
    `ui/theme.slint` and checks every text pair in all four theme/accent
    combinations (AA 4.5:1), plus 3:1 for the focus ring and status dots.
    It caught two: "Esc to close" on the light veil (1.95:1, now dark ink)
    and an 80% subject ink on week blocks (now full strength).
  - ☑ Reduced motion: `integrations::reduce_motion()` reads macOS Reduce
    motion / Windows animation effects at launch (`CLASSPING_REDUCE_MOTION`
    overrides); every `animate` drops to 0ms.
  - ☑ Audit: every Pressable-based control is Tab-reachable with the focus
    ring and has an accessible name; every text field has one; new rows
    (pings, week blocks) say unread/live in words, not colour alone.
  - ☐ Kelvin's check with VoiceOver / Narrator and the keyboard only.
  - Known gaps: sheets don't trap focus (Tab can reach the screen behind;
    Slint has no inert/modal for in-window overlays yet) and focus isn't
    moved into a sheet when it opens; the notes toolbar buttons aren't Tab
    stops on purpose (focus would drop the selection; their shortcuts work).

## Phase 3: sync and integrations

- ☑ **3a. Sync engine, offline.** Port `lib/merge.ts`, `lib/sync.ts`
  (three-way merge, conflict copies for notes, retry delays, `matchesBase`
  additive columns, initial-pull gate) as pure code, tested against fixtures.
  Store the acknowledged snapshot separately from local rows (migration).
  - ☑ `sync::hash` (cyrb53, checked byte-for-byte against fixtures from the
    web's own `hashRow`: `tests/fixtures/sync-hash-vectors.json`),
    `sync::row` (ordered columns; whole numbers written bare so a server
    `90` and a local `90.0` hash the same), `sync::merge` (`matchesBase`,
    `mergeWithServer`, the post-pull snapshot, the push plan with purges,
    the singleton rule; every `lib/merge.test.ts` case ported),
    `sync::notes` (conflicted copies) and the status rules (`syncDetail`,
    `relativeTime`, retry delays, error wording, the stale-device message,
    the initial-pull gate). `recovery::is_cache_stale` added.
  - ☑ Schema v6: `sync_snapshot` and `sync_state`, per account and apart
    from the planner rows; replace after a pull, acknowledge after a push,
    forget on sign-out. Upgrade checked on a v5 scratch database.
  - Merged into `main`; the row mappers followed in 3b.
- ☑ **3b. Supabase client.** PostgREST using the column lists in
  the web's `lib/supabase/columns.ts`; bounded responses; tested against a
  local mock server. No service-role key ever.
  - ☑ `sync::columns` (TABLE_COLUMNS, ADDITIVE_COLUMNS, `scopeRows`) and
    `sync::map` (every `*ToRow` / `rowTo*` in `lib/supabase/map.ts` and the
    normalizers they call). Golden test: `tests/fixtures/sync-rows.json`,
    17 cases produced by the web's own mapper (bundled with the web repo's
    Vite and run in Node), same columns, same order, same values, both ways.
  - ☑ `sync::planner`: the desktop's types as rows and back, lossless and
    hash-stable (a server echo never looks like an edit).
  - ☑ `sync::client` on `ureq` (blocking, rustls; no async runtime):
    paged reads (500 rows, ordered, so Supabase's 1000-row cap can't
    truncate silently), scoped upserts with `merge-duplicates`, purges in
    batches of 100, the out-of-band `tz` write, 8 MB and 20 s limits, and a
    guard that refuses `sb_secret_` and service-role JWTs. Tested against a
    scripted local HTTP server (`sync::mock`).
  - ☑ `sync::engine`: `pull` (every table merged, note conflict copies,
    profile and progress singletons, all-or-nothing) and `push` (profile
    first, step-by-step acknowledgements), `pending_count`. Two-device
    tests on an in-memory server: offline work kept, purges propagate,
    conflicted notes keep both bodies, profile rules.
  - Known (as on the web): a purge made offline returns on the next pull,
    to Recently Deleted. The order is push after each change, pull on
    start/reconnect.
  - App wiring and per-account storage followed in 3c/3d; all are now on
    `main`. Live account checks remain open.
- ◐ **3c. Sign-in.** System browser → `classping.space/desktop-auth` →
  `classping-native://auth?ticket=…&state=…` (W-2 design: 256-bit state,
  10-minute TTL, single use, constant-time compare). Tokens in the OS keychain
  (`keyring` crate). The native flow and the web callback PR are merged;
  live account and installed-build checks remain open.
  - ☑ `sync::auth` ports the web state/ticket shapes and the old shell's state
    lifecycle: 256-bit OS randomness, strict callback parsing, constant-time
    comparison, ten-minute expiry and single use. Every relevant
    `lib/desktop-auth.test.ts` / `src-tauri/src/desktop_auth.rs` case is ported.
  - ☑ Clerk's native Frontend API exchange is bounded and tested against a
    scripted local server: ticket → rotating device credential → short-lived
    session JWT; `sub`, `sid` and `exp` are validated and refresh starts 15
    seconds early.
  - ☑ `integrations::SystemSecretStore` uses `keyring` 4.2: Keychain on macOS,
    Credential Manager on Windows. The rotating credential is saved there;
    session JWTs stay in memory and nothing auth-related enters SQLite.
  - ☑ Settings has an Account card with Sign in, the signed-in account and
    Sign out. Phase 4c registers the scheme; a development field also accepts
    the return URL. Ticket exchange runs off the UI thread.
  - ☑ The web callback change merged as PR #9; see
    [DESKTOP_AUTH.md](DESKTOP_AUTH.md).
  - ☐ Not verified live: a real Clerk account, automatic deep-link return,
    and Windows Credential Manager on a Windows machine.
- ☑ **3d. Planner storage switch (C-8)** and account scoping (sign-out stops
  sync, separate data per account, anonymous → account adoption asks first).
  - ☑ `sync::engine::{pull_scoped,push_scoped,pending_count_scoped}` leaves
    planner lists and their common ancestor untouched in device-only mode,
    while profile and progress always travel. Its in-memory server test proves
    no list read or write occurs in that mode.
  - ☑ `app::sync_driver` runs blocking PostgREST work away from Slint, posts
    results back through the event loop, pulls before the first push, retries
    with the web's backoff, refreshes auth once, and follows a successful push
    with a pull. An 800 ms UI timer coalesces local writes.
  - ☑ Every pull snapshot and every individual push acknowledgement is written
    before it is called settled. The status chip and Settings detail now show
    Saved, Syncing, Synced, Offline with its derived waiting count, or Error.
  - ☑ Schema v7 adds installation-only `device_settings`; a v6 upgrade test
    proves planner rows survive. Settings offers “Sync across devices” or
    “This device only”.
  - ☑ R-5 account boundary: anonymous and account planners are separate sibling
    SQLite files; a new sign-in must choose Bring this planner or Start fresh.
    Generation guards cancel stale workers, sign-out reopens anonymous data,
    and tests prove anonymous/account A/account B files do not inherit rows.
  - Known web behavior retained: an offline purge can return on the reconnect
    pull in Recently Deleted; normal reconnect order is retry push, then pull.
  - Not verified: a real Clerk/Supabase account, a live reconnect, or Windows
    Credential Manager and Windows network behavior. Local mock-server tests
    and macOS scratch-DB renders are the evidence for this step.
- ◐ **3e. Imports.** ICS file import and feeds (`lib/ics-import.ts`,
  `lib/ics-reconcile.ts`), CSV import. Server-backed imports call the existing
  API with the user's session.
  - ☑ `domain::imports` ports ICS/CSV parsing, the import plan, saved feeds on
    the profile's `feeds` key, fresh ids (tasks fall back to the first
    imported class) and the semester-date offer (only when no term is set).
  - ☑ `sync::imports` ports `ics-reconcile`: a feed owns only schedule fields;
    conflicts, withdrawals and missing rows are never pre-ticked; deleted rows
    are never resurrected. `feed_rows` applies accepted updates over the
    student's copy.
  - ☑ `Database::apply_import` commits a reviewed import in one transaction;
    removals share one stamp and take a class's tasks, notes and grades, so
    Recently Deleted restores them together. A failed write changes nothing.
  - ☑ Settings: Choose ICS / Choose CSV (3 MB cap), saved feeds with Refresh
    and Remove, a tickable review, Apply and Cancel. The feed request runs
    off the UI thread with the session JWT (one forced refresh on 401) and
    stale answers are dropped. `webcal://` is saved as https so the web's
    `normalizeFeeds` keeps it. `CLASSPING_IMPORT=<file>` previews a file for
    snapshots; `CLASSPING_WEB_URL` points at a local web server.
  - Differences: no free-plan cap on the desktop (no entitlement source yet,
    and the class editor isn't capped); no XP credit for a first import (the
    desktop has no XP yet); a removed task's `task_plans` entry is not pruned.
  - Not yet: Google Classroom (client method exists, no UI or OAuth hand-off)
    and photo schedule import (route client only). Live feed fetch is
    unverified. Checked: ICS and CSV previews rendered on a
    scratch DB; Apply was not clicked by hand.

## Phase 4: desktop services

- ☑ **4a. Reminders.** Port `lib/reminders.ts` (leads, exam ladder, quiet
  hours, snooze, survivesQuietHours) as pure scheduling; a background scheduler
  that fires OS notifications with the window closed. Notifier adapters for
  macOS and Windows behind `integrations::Notifier`.
  - ☑ `domain::reminders` ports `lib/reminders.ts`, the check-in schedule from
    `lib/online-class.ts` and the store's loop (`due_now`: class alarms ring
    through quiet hours; after-class nudge, check-ins and task nags wait).
    Every `reminders.test.ts` and check-in case is ported.
  - ☑ A 30 s timer on the event loop (not the window) fires due reminders.
    Fired keys live per installation in `device_settings`, saved before
    showing, so a crash can miss one notice but never repeat it.
  - ☑ `integrations::SystemNotifier` (notify-rust): Notification Center on
    macOS, toasts on Windows with the installer's AppUserModelID.
  - ☑ Settings: quiet hours (22:00–07:00) and the after-class nudge.
  - Not here: lead-time and snooze pickers in the task editor (the rules and
    their synced fields exist; the web's UI isn't ported yet), and clicking a
    notification to join an online class.
  - Checked: a bundled build shows macOS's ClassPing notification prompt and
    records the fired key. Windows toasts are compile-only.
- ☑ **4b. Tray / menu-bar icon and launch at login** (opt-in), single instance.
  - ☑ Closing the window hides it to the menu bar / tray (and the Dock icon
    on macOS); the event loop runs until Quit, so reminders keep firing.
    Tray menu: Open ClassPing, Open at login, Quit. Windows left-click opens.
  - ☑ "Open at login" (off by default) in Settings and the tray: a LaunchAgent
    on macOS, the per-user Run key on Windows (path quoted), launching with
    `--hidden`. The uninstaller removes the Run value.
  - ☑ `integrations::instance`: one copy per planner folder through a
    loopback port and a random token in the app-data folder; a later launch
    forwards "show" or a link and exits. Stale records are replaced.
  - Checked on macOS: menu-bar icon shows; a second launch hands off and
    exits. Not checked by script: close-to-tray and the menu clicks (no
    accessibility access), the login item on a real login, and all of Windows.
- ☑ **4c. Deep links**: register `classping-native://` in Info.plist and the
  Inno Setup installer.
  - ☑ Info.plist `CFBundleURLTypes`; Inno `[Registry]` under
    `HKCU\Software\Classes\classping-native` (removed on uninstall).
  - ☑ macOS: an Apple Event (GURL) handler, the project's only `unsafe`,
    confined to `integrations::deep_link::mac`. Windows: the link in argv,
    forwarded to the running copy by 4b's channel.
  - ☑ `classping-native://auth?…` fills the sign-in return and finishes
    sign-in through the same strict state check; other links are ignored.
  - Checked on macOS: an Apple Event link to the bundled app opened Profile
    and was refused as stale (no sign-in pending), as it should be. macOS
    won't bind a scheme to an app in a temp folder, so the `open <link>`
    route needs the app in /Applications. Windows is unverified.
- ☑ **4d. Self-update.** Signed manifest (minisign/ed25519) on
  classping.space, check on launch, never auto-install without consent, fail
  safe offline.
  - ☑ `sync::update`: fetch `classping.space/desktop/native-latest.json` and
    its `.minisig`, verify against the public key built in by CI
    (`CLASSPING_UPDATE_PUBLIC_KEY`), parse only verified bytes, offer only a
    newer semver with this platform's installer from github.com or
    classping.space. Downloads are size-capped, SHA-256 checked against the
    signed manifest, and deleted on mismatch.
  - ☑ About: quiet check 5 s after launch and every 6 h while running
    (offline says nothing), "Check for
    updates", and "Download and open" which saves to Downloads, verifies, and
    opens the DMG / installer for the student. One OS notification per new
    version. A build without the key says updates aren't set up.
  - ☑ `update-sign` tool (not shipped): `keygen` (encrypted key, refuses to
    overwrite), `manifest`, `sign`. Its test signs a manifest the app accepts.
  - Checked: a debug build against a locally served manifest signed with a
    throwaway key offered 9.9.9; a one-byte edit was refused. Not checked: a
    real download, a real release, Windows.
  - The signed manifest remains at the Blob-backed classping.space URL for
    existing installations. Since the Rust repo became public, new manifests
    point to the public GitHub Release installers directly.
- ◐ **4e. Signing and notarisation** in `release.yml`, used only when the
  Dashboard §3/§4 secrets exist (skip cleanly otherwise).
  - ☑ Mac: imports the Developer ID into a job-only keychain, `package.sh`
    signs app and DMG with the hardened runtime, `notarytool` + `stapler`.
  - ☑ Windows: Azure Trusted Signing signs `ClassPing.exe` and the installer.
  - ☑ Release: with the update key, writes and signs `native-latest.json`,
    attaches it to the release and publishes the small manifest to Blob last.
    Installers are served by the public GitHub Release.
  - The 0.2.5 release published a signed manifest. Mac and Windows code
    signing remain optional until the Dashboard §3/§4 credentials exist.

## Phase 5: migration release

- ☐ **5a.** Import a backup exported from the old Tauri app (it is the web
  app, so format v4) with a guided first-run "Bring your planner over".
- ☐ **5b.** Release notes, README, docs; tag the next `v*`; update the web
  repo's `public/downloads` files and `lib/desktop-downloads.ts`
  `DESKTOP_VERSION` via a web PR.
- ⛔ **5c.** Tauri retirement steps ([Tauri wrap cleanup plan](#tauri-wrap-cleanup-plan)):
  only after Dashboard §2 works, so old installs can be told to move.

---

## Blocked on Dashboard

"Dashboard §N" is a step only Kelvin can do, kept in the wiki note
`Projects/ClassPing/ClassPing Desktop Dashboard.md` (moved out of this repo
on 2026-11-19, numbers unchanged).

| Step | Needs |
|---|---|
| 4e signing | Dashboard §3 (Apple) and §4 (Windows) |
| 4d live updates | Dashboard §7 (update key) and §2 (Blob store) |
| 5c Tauri retirement | Dashboard §2 (update channel) |

## Releasing desktop packages

GitHub packages are built from a version tag by `.github/workflows/release.yml`.
Do not upload a locally built installer over an older release: bump the patch
version, merge that exact commit to `main`, then tag it. The workflow builds on
real macOS and Windows runners, writes `SHA256SUMS.txt`, creates the GitHub
release, and publishes the signed updater manifest when its Dashboard secrets
are configured.

Replace `0.2.2` below with the next version. Start on a release branch:

```sh
git switch main
git pull --ff-only origin main
git switch -c release/0.2.2

# Edit workspace.package.version in Cargo.toml, then refresh Cargo.lock.
cargo check --workspace

CLASSPING_DB=/private/tmp/classping-release-check.sqlite cargo fmt --all --check
CLASSPING_DB=/private/tmp/classping-release-check.sqlite cargo clippy --workspace --all-targets -- -D warnings
CLASSPING_DB=/private/tmp/classping-release-check.sqlite cargo test --workspace
cargo build --release -p classping-app
```

Build both unsigned packages locally for a hands-on smoke test. The optional
`--web` form also replaces the website's stable download filenames and updates
its displayed desktop version; commit those web-repo changes on their own
branch and deploy them only after the GitHub packages pass.

```sh
scripts/release-local.sh
# Or, when also preparing classping.space/download:
scripts/release-local.sh --web ../classpingweb/ClassPing

shasum -a 256 -c dist/SHA256SUMS.txt
```

Commit and merge the release branch before making the tag. A tag made from an
unmerged branch can publish code that is not on `main`.

```sh
git add Cargo.toml Cargo.lock docs/PHASES.md README.md
git commit -m "Prepare desktop 0.2.2 release"
git push -u origin release/0.2.2
gh pr create --base main --head release/0.2.2 --title "Release desktop 0.2.2" --body "Build and publish the current macOS and Windows apps."

# After the PR is green and merged:
git switch main
git pull --ff-only origin main
test "$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)" = "0.2.2"
git tag -a v0.2.2 -m "ClassPing 0.2.2"
git push origin v0.2.2
```

Watch the tag workflow and verify the published assets rather than assuming a
green source push produced installers:

```sh
RUN_ID="$(gh run list --workflow Release --limit 1 --json databaseId --jq '.[0].databaseId')"
gh run watch "$RUN_ID" --exit-status
gh release view v0.2.2 --json tagName,publishedAt,url,assets

RELEASE_DIR="$(mktemp -d)"
gh release download v0.2.2 --dir "$RELEASE_DIR"
(cd "$RELEASE_DIR" && shasum -a 256 -c SHA256SUMS.txt)
```

Smoke-test one write and read in each installer. Rollback is a new patch release
that reverts the faulty commit; never replace already downloaded bytes under an
existing version tag. Update the website's stable package files only with the
verified artifacts, then confirm their live byte sizes and hashes.

## Log

Newest first. One line per merged PR: date, step, PR, what was checked.

- 2026-12-11: On `feat/page-transitions` (not merged): page transitions. One
  brand pill glides between the sidebar tabs (260ms ease-in-out) and the new
  screen arrives along the same axis: down the column it rises 14px into
  place, up the column it settles from above (240ms ease-out, 180ms fade).
  `nav::entrance` decides the direction from each screen's place in the
  column (tested); ⌘1–4 and ⌘, arrive instantly, and Reduce motion keeps only
  the fade. Format, strict Clippy, workspace tests, release build and
  Today/Tasks/Grades/Profile snapshots passed. The motion itself still needs
  a by-eye check in the running app.
  Then the New menu became the iOS SpeedDial: the + turns to ×, pills are
  dealt down out of the button (nearest first, 45ms apart, tilted, from
  behind the pill above) and go back in reverse on close. More keeps the
  existing pills (`rows::keep`) so only the new ones slide out. Menu
  snapshots (open, closed) checked.
- 2026-12-06: Desktop 0.2.8, PR #24 (`feat/profile-settings-redesign`). Profile now
  opens with a Student Pass and grouped destinations. Semester shows editable
  dates, a timeline, current classes and finals; Reminders groups desktop
  nudges with the existing account email switches. Your data links to an Edit
  profile page where name and photo are changed on the pass, followed by
  backup, restore, Recently Deleted, clear data, sign out and delete account.
  Screenshot/PDF schedule import and Google Classroom open the web import
  section until those parsers are native. Light, dark, wide and narrow
  snapshots were reviewed; format, strict Clippy, workspace tests and the
  macOS release build passed.
  A real signed-in email preference round trip and Windows click-through
  remain to check.
- 2026-12-05: `fix/sync-signed-out`: the desktop had not synced since
  2026-11-25. Supabase was fine (every column the desktop writes exists;
  the logs had no desktop requests at all): an ended Clerk session was
  reported as a network error, so the app showed "Offline" forever. Now a
  4xx from Clerk's token refresh is `SignedOut`: sync stops, the chip and
  Account say to sign in again, and the same account signing back in skips
  adoption and pulls, then pushes what waited. Same PR: the Brightspace
  review became tables, a Classes to import table and one work-and-grades
  table per class with each grade on its work's row
  (`domain::brightspace::review`). Format, strict Clippy, 807 workspace
  tests and demo snapshots of both steps passed. Not checked: a real
  expired session signing back in, and a real UMS semester in the tables.
- 2026-12-05: `ci/warm-cache`: every CI and release run compiled from cold
  (the cache restore found nothing: saves lived on PR and tag refs, which no
  other ref may read, and filled the 10 GB limit). CI now also runs on main
  and only main saves, under one `desktop` key that releases restore; PR Mac
  previews build Apple Silicon only (`MACOS_ARCHES`); docs-only changes skip
  CI. Checked locally: YAML parses, an arm64-only `package.sh` run.
- 2026-12-05: On `feat/brightspace-import` (not merged): UMS Brightspace
  import, ported from iOS (D-014) and extended from grades to a whole
  semester. Domain rules in `domain::brightspace` (course titles, semester
  grouping, meeting times from calendar events, descriptions or a paste,
  exam events, the additive import plan), a read-only client in
  `sync::brightspace`, grades saved with the import's transaction, and the
  sheet in `app/brightspace.rs` + `ui/brightspace.slint`. The sign-in is a
  wry web view and reads run through the signed-in page (R-7). Format,
  strict Clippy, all workspace tests and a release build passed. Live on
  macOS: the release app opened the sign-in, followed UMS's SAML chain to the
  Microsoft page and never crashed. Not checked: a signed-in account
  (reading real courses and importing), and Windows/WebView2.
- 2026-12-01: On `feat/blob-update-downloads` (PR #20, not merged): after the
  Rust repo became public, future signed manifests use GitHub Release
  installer URLs while the manifest stays at classping.space for installed
  clients. CI runs once per PR update and omits test debug symbols; release
  builds use eight codegen units without cross-crate LTO. Local checks: fmt,
  strict Clippy, workspace tests, release build, publisher tests and YAML.
  A real Actions run and an installed-app upgrade remain to be checked.
- 2026-11-30: Release 0.2.4 on `release/0.2.4`: ships automatic signed
  updates (`be63dd5`) and the updater state machine (PR #16). Workspace
  version 0.2.3 → 0.2.4. Tag `v0.2.4` starts `release.yml` for the Mac and
  Windows builds and the signed `native-latest.json` manifest.
- 2026-11-27: On `fix/update-gaps` (not merged): finishes the local half of
  `docs/AUTO_UPDATE_PLAN.md` step 2-3 after the 2026-11-26 automatic-download
  commit (which went straight to `main`). The update lifecycle is now a pure
  state machine in `crates/app/src/update.rs` with 12 tests; `main.rs` only
  runs workers. Adds download percentage, keeps "ready" after a same-version
  re-check, "Restart to install" on Windows, re-download when the cache was
  cleared, a size-scaled download time limit, and cache cleanup (old
  installers after a good download, `.part` files at each check, everything
  once up to date). Format, strict Clippy, all workspace tests and a release
  build passed locally; no CI run. Live updates still need Dashboard §7 and §2.
- 2026-11-23: Release 0.2.3 on `release/0.2.3`: ships `feat/ios-feature-parity`
  (both halves below) and the per-branch Mac `.dmg` CI job. Workspace version
  0.2.2 → 0.2.3. Format, strict Clippy, all 716 workspace tests and a release
  build passed. The installers come from the `v0.2.3` GitHub release, and the
  website's download files were replaced with those verified assets.
- 2026-11-22: On `feat/ios-feature-parity` (not merged): the design half. The
  iOS app's look compared with the desktop screen by screen and the gaps built
  ([audit](design/ios-design-audit.md)): accent typing wells in place of the
  std fields, icons inside buttons, the class book, Tasks as widgets or a list
  and Notes as widgets or covers (both remembered on this device), a notebook
  page per class, week dots, class cards that open in place, Plan study on Up
  first, the semester timeline, settings rows with icon tiles, a two-step
  Recently Deleted, the grade dial as a ring of the score, and short springs
  on sheets, the New menu and Undo (a fade with Reduce motion). New tokens are
  all AA-tested. Lists are now updated in place, so the 30-second clock no
  longer drops keyboard focus. No schema, sync, backup or server change.
- 2026-11-22: On `feat/ios-feature-parity` (not merged): the iOS features the
  desktop lacked, each row with its commit or its reason for being skipped in
  [the audit](design/ios-feature-audit.md). Task detail, Quick add (Smart
  Capture V3), post-class prompt and grade check-in, class details and the term
  question, paste a timetable, calendar file and grade report, note tidy and
  review outline, handout import, clear all data, email switches, review and
  account deletion, tasks by class. Schema v9 (`grades.task_id`, on this device
  only). No server or Supabase column changes. The account routes are tested
  against a mock server, never the live one. Skipped: Brightspace (needs an
  embedded web view) and reading scans (needs OCR).
- 2026-11-21: Today and Notes rebuilt from the iOS app
  (`docs/design/ios-desktop-redesign.md` §4–§5). Today: a status card for the
  picked day, Up first (soonest open task; Later skips it for the session;
  Open for an exam before its day), Exams ahead tiles with finals last, and
  My classes chips; the Next class and Finals cards fold into these, the dead
  search button is gone and "Log it" now opens a new assignment. Notes: with
  no note open, Up next, Recently edited and notebook covers. Rules live in
  the new `domain::home`; Tasks and Restore use PillPickers. Format, strict
  Clippy, all 531 workspace tests, a release build and snapshots (Today at
  1360 and 960, Notes home light and dark-ocean) passed.
- 2026-11-21: Profile rebuilt as the desktop version of the iOS hub described
  in the wiki (`docs/design/ios-desktop-redesign.md` §3): a hero card with the
  term bar, four pastel tiles (Grades, Term & finals, Appearance, Reminders),
  pill pickers, and the Student Pass back in Account, which also restores
  changing and removing the photo (no control called them after `0707ad4`).
  From a 1100px window the hub and the open section sit side by side; below,
  the section replaces the hub and Esc or ⌘[ goes back. Tile and hero text
  comes from the new `domain::profile_hub`. New tokens are AA-checked in
  `contrast.rs`; the `Chip` on-state moved to `hero-from` (white on the raw
  pink was 3.30:1). Format, strict Clippy, all 523 workspace tests, a release
  build and snapshots at 1360 and 960 in light/dark, pink/ocean passed.
  Dev switches `CLASSPING_SECTION` and `CLASSPING_SIZE` added for snapshots.
- 2026-11-21: On `feat/swift-style-desktop-pages`, Profile, Tasks, and the
  Add Grade sheet were restyled from the current iOS SwiftUI hierarchy for a
  keyboard-first desktop layout. Profile now uses grouped destination rows,
  Tasks consolidates filters behind view options, and Add Grade is a
  score-first two-column sheet. Format, strict Clippy, all 517 workspace tests,
  a release build, and light/true-black dark snapshots passed. No Windows
  installer was built; packaging waits for the remaining design and bug pass.
- 2026-11-20: Desktop 0.2.1 is live on classping.space/download (web PR #11,
  old Tauri `ClassPing-Setup.exe` copy removed in #12). Live files match the
  build's SHA-256 (`.dmg` `e2c89251…`, `.exe` `e622c192…`); format, Clippy
  and 516 workspace tests passed. Kelvin installs both by hand.
- 2026-11-20: Desktop 0.2.1 packages the visual Notes editor with print and
  Word export, plus profile photos that sync across signed-in devices. The
  website release replaces both macOS and Windows installers after local and
  web release checks pass.
- 2026-11-20: Visual Notes editing, print, Word export, and profile photo sync
  were fast-forwarded to `main` (`267c346`, `9173673`). Format, Clippy,
  workspace tests, macOS release builds, Windows cross checks, and populated
  screenshots passed. Real-account photo sync and hands-on print/Word checks
  remain open.
- 2026-11-20: Local release without CI: `scripts/release-local.sh` builds
  the unsigned 0.2.0 `.dmg` and an NSIS Windows installer cross-compiled on
  the Mac (static C runtime, icon embedded, built-in keys checked public).
  Not yet run on Windows: the installer, toasts (shortcut AUMID) and links.

- 2026-11-19: 2g Accessibility, PR #7: theme contrast test (all four
  themes), reduced motion from the OS. Screen-reader pass still open.
- 2026-11-19: 2f Recent pings and Join, PR #6: web tests ported; Join
  checked on a scratch DB with a Zoom link five minutes out.
- 2026-11-19: 2e Week grid, PR #5: snapshots light and dark.
- 2026-11-19: 2d Study timer, PR #4: lib/study.ts tests ported, schema v5;
  "Mark it done" spawns a repeating task's next copy.
- 2026-11-19: 2c Recurrence merged, PR #2, after a rebase onto 2b.
- All of 2c–2g: CI green on macOS and Windows; Kelvin's click-through.

- 2026-11-19: 2b Grades merged, PR #3: GPA port with the web's tests,
  grade sheet, goals, custom scales.
- 2026-11-19: 2a Notes merged, PR #1. CI green on macOS and Windows;
  checkbox tick verified to survive a relaunch; Windows hands-on check
  still open.
- 2026-11-19: 2a Notes PR opened (not merged): notes port, reader, editor;
  216 tests; macOS click-through passed, Windows not yet checked.
- 2026-11-19: Phase 1 start, Today screen, packaging, v0.1.0 released.

---

## Background

Kept from the original plan (`docs/RustPrep.md`, 2026-11-18), which this file
replaced on 2026-11-19.

### Goal

Build a real macOS and Windows ClassPing client whose screens, planner logic, storage, reminders, and desktop integration run locally. Launching, viewing, and editing a planner must work without `classping.space`, a local Next.js server, a WebView, JavaScript, or Tauri. Network access remains optional for sign-in, cross-device sync, imports, and account services. Keep the existing web, iOS, and Android apps and their shared server contract operational during the migration.

### Phase exit gates

| Phase | Deliverable | Gate before the next phase |
| --- | --- | --- |
| 0. Baseline | Feature and server-contract inventory, golden fixtures, backup samples, current installer behavior, and a decision on Slint licensing/accessibility. | A signed-off parity list and a native UI prototype on both OSes. |
| 1. Local core | Domain crate, SQLite schema/migrations, backup import/export, Today/Week, class/task editors, and local-only startup. | Offline create/edit/relaunch and backup round trip pass on macOS and Windows. |
| 2. Planner parity | Grades, notes, plans, study timer, recurrence, recovery, progress, theming, keyboard and accessibility behavior. | Golden behavioral cases match the web contract; each shipped desktop journey is accounted for. |
| 3. Sync and integrations | Browser sign-in, account scoping, Supabase pull/merge/push, storage switch, import adapters, profile/progress, and honest status UI. | Real-account sync, two-device conflict, long-offline, logout, and RLS tests pass; no server secrets ship in binaries. |
| 4. Desktop services | Native reminders, tray/startup policy, links, secure storage, signed updates, installer packaging. | Reminders work with the window closed; update/rollback and clean install pass on both OSes. |
| 5. Migration release | Old-to-new backup or acknowledged-sync transfer, documentation, staged distribution, support window. | A representative existing Windows user can move without data loss; macOS first-install flow is checked. |

Build on actual macOS and Windows runners. Test at least macOS Apple Silicon and Intel where supported, and Windows x64; choose Windows ARM support explicitly after a compatibility check. Include code signing and notarization for macOS, Windows signing/reputation strategy, accessibility checks, and installer upgrade/uninstall behavior. A release must test an offline first launch, timezone/DST boundaries, duplicate reminder prevention, sleep/wake, and denied notification permission. Keep updates signed and fail safely when an update check is offline.

### Identity and data migration

- Local-only use must be available without sign-in. For cloud sync, use the system browser and a short-lived, state-checked return link; investigate a native Clerk-supported token exchange that yields the JWT expected by Supabase RLS. Keep tokens in Keychain on macOS and Windows Credential Manager, never in SQLite, logs, or the repository. Do not embed a service-role key or Neon credentials. Validate this flow with a real account before committing to the auth architecture.
- Account-scoped SQLite data, snapshots, and pending operations must be isolated. Opening another account must stop old network work before loading its rows. Explicitly handle anonymous-to-account adoption and sign-out, with a user-visible choice to avoid unintended cross-account uploads.
- The web backup format is at version 4 (`lib/backup.ts`) and covers classes, tasks, grades, notes, plans, study sessions, profile, and progress. Make Rust import/export read this format, preview additions/collisions, preserve IDs and timestamps, refuse unsupported future versions, and avoid awarding XP again on restore. Existing backups omit sync snapshots and device subscriptions, so a restore needs a conservative first pull before any push.
- Installed Tauri users may have unsynced data in the remote site's WebView storage. Offer two migration paths: sign in and confirm the server has acknowledged all changes, or export a backup from the old app and import it into the native app. For a one-click transfer, add a narrowly scoped export flow to the *old* shell/web app first, with a preview and explicit user action. Do not assume the new native process can read WebView localStorage directly. Keep the old installer and site usable through the transition.
- Test old backup files, offline edits, conflicting edits on another device, deleted records, account switching, failed disk writes, and an interrupted import. An interrupted import must leave either the old database or the fully migrated database, never half a planner.

### Tauri wrap cleanup plan

**While the native client is incomplete:** keep `src-tauri`, `shell`, and the current `desktop-v*` Windows release path working. Fix only a proven security or data-loss bug there. Avoid changing the meaning of its existing updater manifest or reusing its signed channel for an incompatible binary until upgrade behavior is tested.

**After the migration release passes:**

1. Publish an old-shell notice linking to the native installer and the data-transfer instructions. Keep `https://classping.space/desktop/latest.json`, the stable Windows installer, and the download route available for existing installations until the support window ends; plan an explicit last shell update if the old app must direct users to migrate.
2. Remove old-shell entry points from the web app only after confirming no supported shell needs them: `lib/shell.ts`, `lib/desktop-auth.ts`, `lib/desktop-update.ts`, their tests and UI references, `app/(app)/desktop-auth`, `app/api/desktop/ticket`, and shell-specific download/update copy. Keep ordinary web sign-in and web download information as needed.
3. Remove `src-tauri/` (Rust shell, JS injection bridges, permissions, capabilities, icons, config, lockfile) and `shell/` (placeholder/splash). Remove `@tauri-apps/*` dependencies and unused scripts from `package.json`, then update the lockfile. Search for `__CLASSPING_SHELL__`, `window.__TAURI__`, `classping://`, `desktop-v`, and `src-tauri` references before deleting each path.
4. Replace `.github/workflows/desktop-release.yml`, `scripts/publish-desktop-release.mjs`, and `lib/desktop-release.ts` with the native build/sign/publish pipeline. Update `next.config.ts` rewrite, `/download`, `README.md`, `SPEC.md`, `docs/DEVELOPMENT.md`, and release docs to distinguish old-shell compatibility URLs from new-client distribution. Retire the old rewrite only after its supported installed versions no longer need it.
5. Run web lint/typecheck/tests/build, Rust format/lint/tests, both OS builds, installer smoke tests, backup migration, and a final reference search. Archive old-shell release instructions and signing-key custody notes; remove obsolete CI secrets only when no supported old-shell release remains.

Do not delete `src-tauri` at the beginning: it is the only current desktop implementation and contains the running updater and sign-in path. Keep any shared brand assets or server endpoints the new client still needs.
