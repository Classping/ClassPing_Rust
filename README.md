# ClassPing for desktop

Your classes and deadlines, right on time, as a desktop app for macOS and
Windows. Written in Rust with a [Slint](https://slint.dev) interface. Notes
uses an accessible native multiline editor with a formatting toolbar. A cached planner
remains usable offline; signed-in accounts sync when online.

It's the desktop sibling of the ClassPing web app, iOS app and Android app, and
follows the same design (Baby Pink or Ocean accent, warm light mode, true-black
dark mode, Archivo font). The plan it follows is [docs/PHASES.md](docs/PHASES.md).

## Where it stands

**The desktop planner, account sync, reminders, and local release builds are
implemented.** The [online-first plan](docs/ONLINE_FIRST_PLAN.md) describes
the remaining cross-device reliability work before a broad release.

- Today, ported from the web: greeting, the week strip, the day's classes,
  Needs attention, Tonight, Next class with a live countdown, Coming up and
  Days to finals.
- Navigation with the + New menu and shortcuts: ⌘/Ctrl+K Quick add (one
  sentence, read on this device), ⌘/Ctrl+N new task, ⇧⌘/Ctrl+N new class, ⌘/Ctrl+1–4 screens, ⌘/Ctrl+, settings, Esc closes.
- Add and edit classes (any number of meetings, colour, meeting link,
  reminder, archive) and tasks (due shortcuts, time, estimate, notes,
  checklist). Notes has class filters, search, a visual formatting toolbar,
  keyboard shortcuts, printing, and Microsoft Word `.docx` export.
- The iOS app's look, made for a window: accent typing wells, class books,
  Tasks as widgets or a list, a notebook page per class. What was matched and
  what stays different is in [the design audit](docs/design/ios-design-audit.md).
- Tasks: by due date (Overdue, Today, Next 7 days, Later, No deadline) or by
  class, with tabs and filters that are remembered. Ticking off offers Undo.
  A task opens on its own sheet: checklist, reminders and snooze, exam prep,
  a work day, study blocks and linked notes.
- After class: a prompt for new homework, and a grade check-in five days after
  finished work. Rain, noise or waves under the study timer.
- Notes save as you type, and have Tidy, a review outline (Study), quick
  reminders and assignments, and a new page near the limit.
- Bringing work in: calendar, CSV, a pasted timetable, or a handout (PDF or
  text). Getting it out: a calendar file and a grade report.
- Deleting goes to Recently Deleted for 30 days, with Undo and Restore.
- Grades: GPA for the current term (credit-weighted), a goal per class with
  "what do I still need?", past terms with their own GPA, and adding,
  editing and deleting grades with a weight budget.
- Settings: name, profile photo, term dates, finals, attention window,
  grading scale (A / A−, A / B / C, or your own bands), look, and backups in
  the web's format (export, restore with a preview, and Undo). Quiet hours,
  starting a new term, clearing all data; signed in, email switches, a review
  and deleting the account.
- Changes save to an on-device SQLite database. Signed-in accounts sync their
  planner and profile, including photos, through the existing cloud account;
  anonymous planners stay on this device. The planned durable outbox and
  revision-based server acknowledgments are still in progress.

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
| `CLASSPING_SHEET=class` | Open with a sheet up: `class`, `edit-class`, `task`, `grade`, `task-detail`, `class-detail`, `capture`, `post-class`, `term`, `paste` (`paste-first` before anything is read), `handout` (`handout-first`), `study` (`study-run`, `study-zen`), `pings`; with an open note `tidy`, `study-note`, `quick-reminder`, `quick-assignment`; `account-demo` shows Profile's signed-in cards (snapshots only) |
| `CLASSPING_STATE=widgets,options` | With `CLASSPING_SNAPSHOT` only: states a click would reach, in memory, saving nothing. `open` (disclosures, answers, a class card), `bottom` (long screens and sheets at their end), `options`, `widgets`, `by-class`, `done`, `filtered` (Tasks; `widgets` is Notes' too), `notebook`, `inbox` (Notes, with `CLASSPING_NOTE=none`), `quiet` (quiet hours on), `menu`, `undo` |
| `CLASSPING_TEXT="essay Friday"` | The sentence `CLASSPING_SHEET=capture` starts with |
| `CLASSPING_SECTION=data` | The Profile section to show: `account`, `grades`, `semester`, `appearance`, `reminders`, `data`, `import` |
| `CLASSPING_SIZE=960x680` | The window's size |
| `CLASSPING_NOTE=read` | Open the newest note in the reader (`read`) or visual editor (`edit`) |
| `CLASSPING_SNAPSHOT=/path/shot.bmp` | Render the window to an image and quit |

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p classping-app
```

CI is configured to run these checks on macOS and Windows when GitHub Actions
is available. Local release checks are recorded in [docs/PHASES.md](docs/PHASES.md).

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
| `crates/sync` | Clerk and Supabase account sync, merge rules, and honest saved/synced status |
| `crates/integrations` | Traits for OS services (notifications, secret storage) |
| `crates/app` | The window and Slint callbacks |
| `ui/` | The Slint interface; `theme.slint` holds every colour token |
| `docs/` | PHASES (the plan and log), architecture and sign-in notes |

Made with Slint, under its Royalty-free License 2.0. The required Slint badge
is on classping.space/download (see decision R-1 in `docs/ARCHITECTURE.md`). Archivo is under the SIL Open Font
Licence (`ui/fonts/OFL.txt`).

Built by Kelvin Wilch.
