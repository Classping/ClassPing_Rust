---
title: " Phases: the work plan"
date: 2026-11-19
generated_by: skills-for-architects
---

# Phases: the work plan

The detailed, step-by-step plan for RustPrep's phases 1–5
([RustPrep.md](RustPrep.md)). Each step is one branch → one PR → CI green →
merged into `main`. Tick steps here as they land, with the PR number.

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

Status: ☐ to do · ◐ in progress · ☑ done · ⛔ blocked on Dashboard.md

## Pick up here

Updated 2026-11-19. Where the next session starts:

1. **2a Notes PR** (`feat/2a-notes` → `main`) is open. Before merging,
   check: Kelvin tests the Mac build (`packaging/macos/package.sh <version>`
   writes `dist/*.dmg`) and the `windows-preview` artifact from the PR's CI
   run on a PC. Also retest that a ticked checkbox survives reopening a note.
   Then merge, tick 2a, add the PR number to the Log below.
2. **2c Recurrence** has started on `feat/2c-recurrence` (from `main`, not
   pushed): `domain::recurrence::next_due` with one test. Still to do: the
   rest of `setTaskDone` in the web's `lib/store.tsx` (spawn the next task on
   completion, no duplicate spawn), its web tests, and the task editor's
   repeat fields. Rebase it on `main` once 2a is merged.
3. **2b Grades** is in progress on `feat/2b-grades` (not pushed). Done:
   `domain::gpa` (port of `lib/gpa.ts` with its tests), schema v4 grade
   rows with recovery and backups, `domain::grade_view`, and the Grades
   screen (GPA card, By class, past terms, class panel, goal chips, delete
   with Undo). Still to do: the grade editor sheet (add/edit, quick edit of
   score/max/weight/kind, `GradeFields.tsx`), "Grade" in the New menu and
   an Add grade button, the scale setting (`GradeScaleEditor.tsx`), then
   update the About text, which still says grades come later.
4. Then on through phase 2 in order.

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

- ◐ **2a. Notes.** Web: `lib/notes.ts`, `components/NoteEditor.tsx`,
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
  - ☑ Editor pass (`notes/editor.rs`): toolbar for every web command except
    emoji, Ctrl/Cmd+B/I/U/S, Tab between table cells, budget footer.
  - ☐ Windows check: build, the `explorer` link opener, Ctrl shortcuts.
    CI uploads `windows-preview` (`classping.exe`) on every branch run.
  - ☑ Click-through on macOS (2026-11-19, scratch database): reader,
    links, toolbar, shortcuts and tables reported working. Retest that a
    ticked checkbox is still ticked after reopening; the scratch database
    showed no saved tick afterwards.
  - Known gaps, not planned for 2a: a highlight is drawn in highlighter ink,
    not on a yellow field (Slint `StyledText` has no background); inline code
    has no chip background; no autosave (Save button and Ctrl/Cmd+S); no
    phone-style highlight bar in the reader, "New page" button, emoji menu,
    table row/column delete, or print/export.
- ◐ **2b. Grades and GPA.** Grades per class, weights, scales (standard,
  simple, custom), goals, what-if. Web: `lib/gpa.ts` + tests, `app/(app)/grades`.
- ☐ **2c. Recurrence.** Weekly/monthly repeat, spawn next on completion,
  `repeatUntil`, no duplicate spawn. Web: `lib/store.tsx` (`setTaskDone`), tests.
- ☐ **2d. Study timer.** Focus/break timer and study sessions. Web:
  `components/StudyTimer.tsx`, `lib/` study helpers.
- ☐ **2e. Week grid.** The full week planner. Web: `app/(app)/week`.
- ☐ **2f. Recent pings and online classes.** `recentPings`, `pingsReadAt`,
  Join button window (`lib/today.ts`, `lib/online-class.ts`).
- ☐ **2g. Accessibility pass.** Every control reachable by keyboard with a
  visible focus ring, accessible names on all controls, reduced-motion
  respected, contrast tokens checked against `lib/contrast-tokens.test.ts`.

## Phase 3: sync and integrations

- ☐ **3a. Sync engine, offline.** Port `lib/merge.ts`, `lib/sync.ts`
  (three-way merge, conflict copies for notes, retry delays, `matchesBase`
  additive columns, initial-pull gate) as pure code, tested against fixtures.
  Store the acknowledged snapshot separately from local rows (migration).
- ☐ **3b. Supabase client.** `reqwest` + PostgREST using the column lists in
  the web's `lib/supabase/columns.ts`; bounded responses; tested against a
  local mock server. No service-role key ever.
- ⛔ **3c. Sign-in.** System browser → `classping.space/desktop-auth` →
  `classping-native://auth?ticket=…&state=…` (W-2 design: 256-bit state,
  10-minute TTL, single use, constant-time compare). Tokens in the OS keychain
  (`keyring` crate). Blocked on Dashboard.md §5 for the live test; build and
  unit-test the flow first. **The web's `/desktop-auth` must accept the
  `classping-native` scheme**: open a PR on the web repo for that.
- ☐ **3d. Planner storage switch (C-8)** and account scoping (sign-out stops
  sync, separate data per account, anonymous → account adoption asks first).
- ☐ **3e. Imports.** ICS file import and feeds (`lib/ics-import.ts`,
  `lib/ics-reconcile.ts`), CSV import. Server-backed imports call the existing
  API with the user's session.

## Phase 4: desktop services

- ☐ **4a. Reminders.** Port `lib/reminders.ts` (leads, exam ladder, quiet
  hours, snooze, survivesQuietHours) as pure scheduling; a background scheduler
  that fires OS notifications with the window closed. Notifier adapters for
  macOS and Windows behind `integrations::Notifier`.
- ☐ **4b. Tray / menu-bar icon and launch at login** (opt-in), single instance.
- ☐ **4c. Deep links**: register `classping-native://` in Info.plist and the
  Inno Setup installer.
- ☐ **4d. Self-update.** Signed manifest (minisign/ed25519) on
  classping.space, check on launch, never auto-install without consent, fail
  safe offline.
- ⛔ **4e. Signing and notarisation** in `release.yml`, used only when the
  Dashboard.md §3/§4 secrets exist (skip cleanly otherwise).

## Phase 5: migration release

- ☐ **5a.** Import a backup exported from the old Tauri app (it is the web
  app, so format v4) with a guided first-run "Bring your planner over".
- ☐ **5b.** Release notes, README, docs; tag the next `v*`; update the web
  repo's `public/downloads` files and `lib/desktop-downloads.ts`
  `DESKTOP_VERSION` via a web PR.
- ⛔ **5c.** Tauri retirement steps from RustPrep ("Tauri wrap cleanup plan"):
  only after Dashboard.md §2 works, so old installs can be told to move.

---

## Blocked on Dashboard

| Step | Needs |
|---|---|
| 3c live sign-in test | Dashboard.md §5 (Clerk redirect) |
| 4e signing | Dashboard.md §3 (Apple) and §4 (Windows) |
| 5c Tauri retirement | Dashboard.md §2 (update channel) |

## Log

Newest first. One line per merged PR: date, step, PR, what was checked.

- 2026-11-19: 2a Notes PR opened (not merged): notes port, reader, editor;
  216 tests; macOS click-through passed, Windows not yet checked.
- 2026-11-19: Phase 1 start, Today screen, packaging, v0.1.0 released.
