# ClassPing for desktop

Your classes and deadlines, right on time: the native macOS and Windows
version of ClassPing, written in Rust with a [Slint](https://slint.dev)
interface.

ClassPing is a free student planner. It reminds students before class, asks
about new homework when a class ends, tracks grades and keeps nagging until
work is done. This app brings it to a laptop: it works fully offline, fires
reminders from the menu bar or tray with the window closed, and syncs a
signed-in student's planner with the same account as the web, iOS and Android
apps.

## Features

- **Today and Week:** the day's status, the week strip, Up first, Tonight,
  Exams ahead, Coming up, a full week grid and Join for online classes.
- **Classes and tasks:** any number of meetings, task details with checklists,
  reminders, exam prep and study blocks, repeats, and Quick add from one
  sentence (⌘/Ctrl+K). Tasks show as widgets or a list, by due date or by class.
- **After class:** a prompt for new homework, and a grade check-in five days
  after finished work. Rain, noise or waves under the study timer.
- **Notes:** a visual editor that saves as you type, a notebook page per class,
  Tidy, a review outline, quick reminders and assignments, and print and Word
  `.docx` export.
- **Grades:** credit-weighted GPA, goals, past terms and custom scales.
- **Bring work in and out:** calendar files and feeds, CSV, a pasted timetable,
  handouts (PDF or text), calendar and grade exports, and backups in the
  web's format.
- **UMS Brightspace:** sign in to the University of Maine System, pick a
  semester and review its classes (meeting times recognised from the course
  calendar, description or a pasted schedule), assignments, quizzes, exams and
  grades before adding them. Read-only; see `docs/BRIGHTSPACE.md`.
- **Recently Deleted:** deletes are kept for 30 days, with Undo and Restore.
- **Desktop services:** OS reminders, tray icon, Open at login, deep links
  and signed update checks.
- **The iOS app's look, made for a window.** What was matched and what stays
  different is in [the design audit](docs/design/ios-design-audit.md).

Changes save to an on-device SQLite database. Signed-in accounts sync their
planner and profile through the existing cloud account; anonymous planners
stay on this device. The durable outbox and revision-based server
acknowledgments are still in progress.

## Stack

Rust 2024 edition · Slint 1.19 · SQLite (compiled in) · Clerk sign-in through
the system browser · Supabase sync · macOS (Apple Silicon and Intel) and
Windows 10/11 x64.

## Run it

You need Rust stable, 1.88 or newer. From the repository root:

```sh
# A scratch planner with a sample week, safe for trying things
CLASSPING_DB=/tmp/classping-try.sqlite cargo run -p classping-app -- --sample

# Your own planner
cargo run -p classping-app
```

The first build takes several minutes. You should then see the ClassPing
window on Today. Without sign-in keys built in, account features say they are
not set up and the planner works offline.

To test browser sign-in on macOS, use `scripts/dev-app.sh --sample` instead. It
opens the debug build as `ClassPing Dev.app` on a scratch planner, so the
`classping-native://` link comes back to it; `cargo run` is a bare binary and
can't receive links.

## Configuration

There is no `.env.example`. These public values are read at compile time,
and all are optional:

| Name | Needed for |
|---|---|
| `CLASSPING_CLERK_PUBLISHABLE_KEY` | Sign-in |
| `CLASSPING_SUPABASE_URL` | Sync |
| `CLASSPING_SUPABASE_ANON_KEY` | Sync |
| `CLASSPING_UPDATE_PUBLIC_KEY` | Update checks |

### Developer switches

Read when the app starts, for testing and snapshots:

| Name | What it does |
|---|---|
| `CLASSPING_DB=/path/file.sqlite` | Use another database, so tests never touch your planner |
| `CLASSPING_THEME=dark`, `ocean`, `dark-ocean` | Open in that look, without saving it |
| `CLASSPING_SCREEN=tasks` | Open on another screen: `today`, `notes`, `tasks`, `grades`, `about`, `settings`, `trash` (or the old 0–5) |
| `CLASSPING_SHEET=class` | Open with a sheet up: `class`, `edit-class`, `task`, `grade`, `task-detail`, `class-detail`, `capture`, `post-class`, `term`, `paste` (`paste-first` before anything is read), `handout` (`handout-first`), `brightspace` (the class review with a made-up semester; `brightspace-items` for work and grades, `brightspace-first` before sign-in, `brightspace-signin` to open the real UMS sign-in), `study` (`study-run`, `study-zen`), `pings`; with an open note `tidy`, `study-note`, `quick-reminder`, `quick-assignment`; `account-demo` shows Profile's signed-in cards (snapshots only) |
| `CLASSPING_STATE=widgets,options` | With `CLASSPING_SNAPSHOT` only: states a click would reach, in memory, saving nothing. `open` (disclosures, answers, a class card), `bottom` (long screens and sheets at their end), `options`, `widgets`, `by-class`, `done`, `filtered` (Tasks; `widgets` is Notes' too), `notebook`, `inbox` (Notes, with `CLASSPING_NOTE=none`), `quiet` (quiet hours on), `menu`, `undo` |
| `CLASSPING_TEXT="essay Friday"` | The sentence `CLASSPING_SHEET=capture` starts with |
| `CLASSPING_SECTION=data` | The Profile section to show: `account`, `grades`, `semester`, `appearance`, `reminders`, `data`, `import`, `about` |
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

CI ([`ci.yml`](.github/workflows/ci.yml)) runs these on macOS and Windows and
offers a preview `.dmg` and `.exe` from each run. Tagged releases are built by
[`release.yml`](.github/workflows/release.yml);
[`scripts/release-local.sh`](scripts/release-local.sh) builds unsigned
installers on a Mac.

## Documentation

- [Phase plan, release steps and log](docs/PHASES.md) ·
  [Architecture notes](docs/ARCHITECTURE.md) ·
  [Sign-in contract](docs/DESKTOP_AUTH.md) ·
  [Online-first plan](docs/ONLINE_FIRST_PLAN.md)

## Licences

No open-source licence is granted (`license = "UNLICENSED"` in `Cargo.toml`). Slint is
used under its Royalty-free License 2.0, with the required badge on
classping.space/download. Archivo is under the SIL Open Font Licence
([`ui/fonts/OFL.txt`](ui/fonts/OFL.txt)).

Built by Kelvin Wilch.
