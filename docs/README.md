# ClassPing for desktop

ClassPing is a planner for students. It keeps your classes, assignments, exams, notes and grades in one place and reminds you what's next. This repository is the native macOS and Windows app, written in Rust with a [Slint](https://slint.dev) interface. It works fully offline, reminds you from the menu bar or tray with the window closed, and syncs with ClassPing on the web, iPhone and Android when you sign in.

## What you can do

- **See today and the week**, with Up first, Tonight, Exams ahead and Join for online classes.
- **Track classes and tasks** with checklists, reminders, exam prep, study blocks and repeats, or Quick add one sentence with ⌘/Ctrl+K.
- **Get asked after class** about new homework, and about your grade five days after finished work.
- **Write notes** in a visual editor that saves as you type, then print or export them to Word.
- **Follow your grades** with credit-weighted GPA, goals, past terms and custom scales.
- **Bring work in and out**: calendar files and feeds, CSV, a pasted timetable, handouts, exports and backups.
- **Undo mistakes**: deletes stay in Recently Deleted for 30 days.

## Platforms and stack

| Part | Choice |
|---|---|
| Platforms | macOS (Apple Silicon and Intel), Windows 10/11 x64 |
| Language and UI | Rust 2024 edition (1.88+), Slint 1.19 |
| Storage | SQLite compiled in, one file per account |
| Sign-in and sync | Clerk through the system browser, Supabase |
| Updates | Signed release manifest, checked every six hours |

## Quickstart

You need Rust stable 1.88 or newer.

```bash
git clone https://github.com/Classping/ClassPing_Rust.git
cd ClassPing_Rust
CLASSPING_DB=/tmp/classping-try.sqlite cargo run -p classping-app -- --sample
```

The first build takes several minutes. **You should see** the ClassPing window on Today with a sample week. `CLASSPING_DB` keeps your real planner untouched.

## Configuration

There is no `.env.example`. Four public values are read at compile time, and all are optional: `CLASSPING_CLERK_PUBLISHABLE_KEY` (sign-in), `CLASSPING_SUPABASE_URL` and `CLASSPING_SUPABASE_ANON_KEY` (sync), and `CLASSPING_UPDATE_PUBLIC_KEY` (update checks). The developer switches (`CLASSPING_DB`, `CLASSPING_THEME`, `CLASSPING_SCREEN` and more) are listed in the [main README](../README.md#developer-switches).

## Tests and checks

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p classping-app
```

CI ([`ci.yml`](../.github/workflows/ci.yml)) runs these on macOS and Windows. Tagged releases are built by [`release.yml`](../.github/workflows/release.yml).

## Documentation

- [Full project documentation](ClassPing-Desktop-Documentation.docx) (Word): features, architecture, data, flows, security, release, design and decisions.
- Diagrams: [architecture](diagrams/architecture.png) and [sign-in flow](diagrams/sign-in-flow.png), with their Mermaid sources in [`diagrams/`](diagrams/).
- [Phase plan and release steps](PHASES.md) · [Architecture notes](ARCHITECTURE.md) · [Sign-in contract](DESKTOP_AUTH.md) · [Online-first plan](ONLINE_FIRST_PLAN.md)

## Licence

No open-source licence is granted (`license = "UNLICENSED"` in `Cargo.toml`). Slint is used under its Royalty-free License 2.0, with the required badge on classping.space/download. Archivo is under the SIL Open Font Licence.

## Credits

Built by Kelvin Wilch.
