[README.md](https://github.com/user-attachments/files/35271432/README.md)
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

![The Today screen with the sample week: status card, week strip, Tonight's tasks, Up first, Exams ahead and Coming up](images/today-sample.png)

## Features

- **Today and Week:** the day's status, the week strip, Up first, Tonight,
  Exams ahead, Coming up, a full week grid and Join for online classes.
- **Classes and tasks:** any number of meetings, task details with checklists,
  reminders, exam prep and study blocks, repeats, and Quick add from one
  sentence (⌘/Ctrl+K).
- **Notes:** a visual editor that saves as you type, with print and Word
  `.docx` export.
- **Grades:** credit-weighted GPA, goals, past terms and custom scales.
- **Bring work in and out:** calendar files and feeds, CSV, a pasted timetable,
  handouts (PDF or text), calendar and grade exports, and backups in the
  web's format.
- **Desktop services:** OS reminders, tray icon, Open at login, deep links
  and signed update checks.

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

## Configuration

There is no `.env.example`. These public values are read at compile time,
and all are optional:

| Name | Needed for |
|---|---|
| `CLASSPING_CLERK_PUBLISHABLE_KEY` | Sign-in |
| `CLASSPING_SUPABASE_URL` | Sync |
| `CLASSPING_SUPABASE_ANON_KEY` | Sync |
| `CLASSPING_UPDATE_PUBLIC_KEY` | Update checks |

`CLASSPING_DB` points the app at another database file. The other developer
switches (`CLASSPING_THEME`, `CLASSPING_SCREEN`, `CLASSPING_SNAPSHOT` and
more) are listed in the full documentation and in the
[root README](../README.md).

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p classping-app
```

CI ([`ci.yml`](../.github/workflows/ci.yml)) is set up to run these on macOS and Windows.
Tagged releases are built by [`release.yml`](../.github/workflows/release.yml);
[`scripts/release-local.sh`](../scripts/release-local.sh) builds unsigned
installers on a Mac.

## Documentation

- [Full project documentation (Word)](ClassPing-Desktop-Documentation.docx):
  features, architecture, data, sign-in and sync, security, configuration,
  release, design, decisions and known issues.
- Diagrams: [architecture](diagrams/architecture.png),
  [sign-in and sync](diagrams/sign-in-and-sync.png),
  [data model](diagrams/data-model.png) (SVG sources beside them).
- [Phase plan and log](PHASES.md) · [Architecture notes](ARCHITECTURE.md) ·
  [Sign-in contract](DESKTOP_AUTH.md) · [Online-first plan](ONLINE_FIRST_PLAN.md)

## Licences

No open-source licence is granted (`license = "UNLICENSED"` in `Cargo.toml`). Slint is
used under its Royalty-free License 2.0, with the required badge on
classping.space/download. Archivo is under the SIL Open Font Licence
([`ui/fonts/OFL.txt`](../ui/fonts/OFL.txt)).

Built by Kelvin Wilch.
