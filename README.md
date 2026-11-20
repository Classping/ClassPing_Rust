# ClassPing for desktop

Your classes and deadlines, right on time, as a native app for macOS and
Windows. Written in Rust with a [Slint](https://slint.dev) interface: no web
view, no browser engine and no server needed to open, view or edit your planner.

It's the desktop sibling of the ClassPing web app, iOS app and Android app, and
follows the same design (Baby Pink or Ocean accent, warm light mode, true-black
dark mode, Archivo font). The plan it follows is [docs/PHASES.md](docs/PHASES.md).

## Where it stands

**Phase 1 done: the local core works, on this device only.**

- Today, ported from the web: greeting, the week strip, the day's classes,
  Needs attention, Tonight, Next class with a live countdown, Coming up and
  Days to finals.
- Navigation with the + New menu and shortcuts: ⌘/Ctrl+N new task,
  ⇧⌘/Ctrl+N new class, ⌘/Ctrl+1–4 screens, ⌘/Ctrl+, settings, Esc closes.
- Add and edit classes (any number of meetings, colour, meeting link,
  reminder, archive) and tasks (due shortcuts, time, estimate, notes,
  checklist). Notes now has a searchable Markdown editor and class filters.
- Tasks: Overdue, Today, Next 7 days, Later and No deadline, with tabs and
  filters. Ticking off offers Undo.
- Deleting goes to Recently Deleted for 30 days, with Undo and Restore.
- Grades: GPA for the current term (credit-weighted), a goal per class with
  "what do I still need?", past terms with their own GPA, and adding,
  editing and deleting grades with a weight budget.
- Settings: name, term dates, finals, attention window, grading scale
  (A / A−, A / B / C, or your own bands), look, and backups in the web's
  format (export, and restore with a preview).
- Everything saves to an on-device SQLite database. Sign-in, sync and
  reminders come in later phases (see [docs/PHASES.md](docs/PHASES.md)).

## Run it

You need Rust (stable, 1.88 or newer).

```sh
cargo run -p classping-app             # your planner
cargo run -p classping-app -- --sample # fill an empty planner with a sample week
```

Your data lives in `~/Library/Application Support/space.classping.ClassPing/`
on macOS and `%APPDATA%\classping\ClassPing\data\` on Windows.

Developer switches:

| Variable | Does |
|---|---|
| `CLASSPING_DB=/path/file.sqlite` | Use another database, so tests never touch your planner |
| `CLASSPING_THEME=dark`, `ocean`, `dark-ocean` | Open in that look, without saving it |
| `CLASSPING_SCREEN=tasks` | Open on another screen: `today`, `notes`, `tasks`, `grades`, `about`, `settings`, `trash` (or the old 0–5) |
| `CLASSPING_SHEET=class` | Open with a sheet up: `class`, `edit-class`, `task`, `grade` |
| `CLASSPING_NOTE=read` | Open the newest note in the reader (`read`) or its source (`edit`) |
| `CLASSPING_SNAPSHOT=/path/shot.bmp` | Render the window to an image and quit |

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p classping-app
```

CI runs all four on macOS and Windows for every branch push.

## Building the installers on a Mac

`scripts/release-local.sh` builds both installers without GitHub Actions:
the Mac `.dmg` (Apple Silicon + Intel) and the Windows installer,
cross-compiled with `cargo-xwin` and packed with NSIS
(`packaging/windows/ClassPing.nsi`, the twin of the CI's `ClassPing.iss`).
Both are unsigned, so the first launch shows a warning. The one-time setup
is at the top of the script. Sign-in and sync keys are read from `.env.local`
(public values only; the script refuses secret ones).

```sh
scripts/release-local.sh                       # → dist/
scripts/release-local.sh --web ../classpingweb/ClassPing   # also copy into the site
```

## Layout

| Path | What's in it |
|---|---|
| `crates/domain` | The planner rules, ported from the web's `lib/`. Pure: no disk, network or clock |
| `crates/storage` | The SQLite database: schema in `migrations/`, typed reads and writes |
| `crates/sync` | The honest "Saved on this device" / "Synced" status; Supabase sync comes later |
| `crates/integrations` | Traits for OS services (notifications, secret storage) |
| `crates/app` | The window: `today.rs` builds the screen's data, `main.rs` wires it to Slint |
| `ui/` | The Slint interface: `theme.slint` holds every colour token |
| `docs/` | PHASES (the plan and log), architecture and sign-in notes |

Made with Slint, under its Royalty-free License 2.0. The required Slint badge
is on classping.space/download (see decision R-1 in `docs/ARCHITECTURE.md`). Archivo is under the SIL Open Font
Licence (`ui/fonts/OFL.txt`).

Built by Kelvin Wilch.
