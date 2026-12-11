# Architecture

How the desktop app is put together, and why. The plan and phases are in
[PHASES.md](PHASES.md).

The desktop updater's current design and next implementation steps are in
[AUTO_UPDATE_PLAN.md](AUTO_UPDATE_PLAN.md). It extends the existing signed
manifest updater to automatic background downloads with explicit install.

## Crates and the direction of dependencies

```
app ──► domain
 │  ──► storage ──► domain
 │  ──► sync
 └ (later) integrations
```

- **domain** has no dependencies besides `chrono` and `serde`. Each module names
  the web file it ports (`deadline.rs` ← `lib/deadline.ts`). The web is the
  contract (decision C-1): when the two disagree, the Rust has the bug.
- **storage** owns SQLite. A call that returns `Ok` has committed, which is the
  only basis for "Saved on this device". Migrations are numbered SQL files,
  tracked with `PRAGMA user_version`, each run inside a transaction. A database
  from a newer app is refused, not written to. Schema v8 counts planner writes
  across connections; a server pull commits its merged planner and snapshot
  together only when that count still matches the input it read.
- **sync** holds the Clerk + Supabase adapter, three-way merge, initial-pull
  gate and status wording, so the UI can never say "Synced" by accident.
- **integrations** defines traits for OS services so the app and its tests
  never call an OS API directly.
- **app** is thin. `today.rs` is a pure function from (planner, now, selected
  day) to every string Today shows, tested without a window. `main.rs` copies
  that into Slint types and wires callbacks. The `.slint` files only lay out.

## Notes editing

The Notes screen uses Slint's native multiline text input so the body participates
in normal focus, keyboard and accessibility handling on both macOS and Windows.
Formatting commands are pure functions in `domain::notes::editor`, ported from
the web app's `lib/notes.ts`; the UI applies their returned text and selection.
Notes remain Markdown for storage and sync, while Preview renders the structured
document. Save, Word export and print are native app callbacks.

## Profile photos

Desktop photo selection crops and compresses the image to a 256 px JPEG. The
small data URI is stored in the web-compatible `avatarUrl` profile key, which
the existing account sync maps to `profiles.avatar_url`. Other devices receive
it with the profile. Desktop also displays HTTPS photos uploaded by the web
app; those images are fetched in the background with a size limit.

## Time

Deadlines are local wall-clock values: a calendar day and an optional time,
never a UTC instant (web `lib/deadline.ts`). Rust uses `chrono`'s naive types,
which carry no zone, so nothing can convert them behind our back. Functions take
`now` as a parameter; only `main.rs` reads the clock.

## Design tokens

`ui/theme.slint` is the one place colours live, copied from the web's
`app/globals.css`. Two switches (`dark`, `ocean`) reskin everything, like
`html.dark` and `data-accent="ocean"` on the web. Components never name a brand
hex.

Anything typed into uses `ui/fields.slint` (`TextBox`, `TextArea`), not the std
widgets: those take their look from the platform style and can't wear the
accent. The note body keeps its own `TextInput` because the format bar needs
byte offsets.

## Refreshing lists

Rust hands Slint whole lists. `crates/app/src/rows.rs` (`keep`) updates the
list the window already has instead of replacing it, because a replaced list
rebuilds every row and drops the keyboard focus. Use it for any list that is
refreshed while it's on screen (the 30-second clock, a review's ticks).

## Decisions so far

| ID | Decision |
|---|---|
| R-1 | Slint for the UI (phase 0 of the original plan), under Slint's Royalty-free License 2.0: free for desktop apps, not for embedded devices. Attribution is required; Kelvin chose option (b), the Slint badge on a public page where the app is downloaded, so it lives on classping.space/download (web `app/(site)/download/page.tsx`), not in the app. **Removing that badge breaks the licence**; if it ever goes, add the `AboutSlint` widget to the About screen instead (option a). |
| R-2 | The repo root is the Cargo workspace (the original plan suggested `desktop/` inside the web repo; this repo is desktop-only, so the prefix is dropped). |
| R-3 | Local schema uses the Supabase column names, with list fields as JSON text, so the sync adapter maps rows one to one. No `user_id` until sign-in exists. |
| R-4 | `unsafe_code` is `deny`, not `forbid`, because Slint's generated code needs to allow it internally. Our own code can't use it. |
| R-5 | Anonymous data and each signed-in account use separate sibling SQLite files. The account id is reduced to a safe filename component. A newly signed-in student must explicitly choose whether to copy the anonymous planner into that account before any account network work starts. Sign-out cancels the current generation and reopens the anonymous file; account snapshots stay with their account file. This physical boundary backs C-8 and makes cross-account upload harder than a missed filter. |
| R-6 | The signed update manifest stays at `classping.space/desktop/native-latest.json` because installed apps already check it. Since the Rust repository is public, that manifest names GitHub Release installer assets directly. The release job checks that the assets are public and match the signed sizes and hashes before replacing the Blob-backed manifest. Blob stores only the manifest and its signature. |
| R-7 | The UMS Brightspace import (`docs/BRIGHTSPACE.md`) embeds the OS web view through wry (WKWebView on macOS, WebView2 on Windows) as a child of the Slint window, only while that sheet is open, so the phase goal (a planner that runs without a WebView) still holds. ClassPing never reads the session cookies: each API read is a same-origin `fetch` run inside the signed-in page, and only the JSON comes back over wry's IPC channel. Reading cookies through wry blocks while pumping the OS event loop, which re-enters winit and panics (an abort in release builds); the bridge keeps the UI thread non-blocking, with worker threads waiting on channels. Navigation is limited to HTTPS on the UMS, Microsoft and Duo sign-in hosts. The web view's own store keeps the sign-in until UMS ends it; "Forget my UMS sign-in" clears it. |
