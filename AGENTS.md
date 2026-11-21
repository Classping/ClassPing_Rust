# ClassPing desktop (Rust)

Native macOS/Windows client for ClassPing. Read `README.md`,
`docs/PHASES.md` (the plan, phases and log) and `docs/ARCHITECTURE.md` first.

- The web app (`~/Desktop/classpingweb/ClassPing`) is the behaviour contract
  (C-1). Port rules from its `lib/` with their tests; name the source file.
- Pure logic goes in `crates/domain`, never in `.slint` files or `main.rs`.
  Functions take `now`; only `main.rs` reads the clock.
- Colours only come from `ui/theme.slint`.
- Checks before a commit: `cargo fmt --all --check`, `cargo clippy --workspace
  --all-targets -- -D warnings`, `cargo test --workspace`, release build.
- Test runs use `CLASSPING_DB` pointing at a scratch file, never the real one.
- Slint licence (R-1): the Slint badge must stay on classping.space/download.
  It is deliberately not in the app. Never remove one without adding the other.
- Branches only; `main` is a release.
