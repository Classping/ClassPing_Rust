# Desktop auto-update plan

Updated 2026-12-01.

## Goal

When a new desktop release is published, an installed ClassPing copy should
discover it, download it in the background, verify it, and let the student
choose when to restart or run the installer. “Automatic” means check and
download without a button press; installation stays explicit.

## What already exists

- `crates/sync/src/update.rs` fetches the signed
  `https://classping.space/desktop/native-latest.json` manifest, verifies its
  minisign signature before parsing, validates platform/version/HTTPS host,
  and verifies the downloaded installer against the signed size and SHA-256.
- `crates/app/src/main.rs` checks five seconds after launch and every six
  hours, off the UI thread. It remembers one notification per available
  version. Profile/About can also check on demand and download/open the
  installer on demand.
- `.github/workflows/release.yml` builds platform installers, uploads them to
  the public GitHub Release, and publishes the signed manifest last at the
  existing classping.space URL. The Blob store holds only the manifest and
  signature; installer bytes come directly from GitHub. The release key,
  public key, and Blob token are still required for that manifest channel.

Built so far (steps 2 and 3 below): the lifecycle is a pure state machine in
`crates/app/src/update.rs` (tested; `main.rs` only runs the workers). A
verified check starts a background download with a percentage, stages it in
the user's cache (`…/ClassPing/updates`), and shows a ready state in About.
Cleanup keeps only the ready installer, removes `.part` files at each check,
and empties the folder once the app is up to date. Windows says “Restart to
install”; a cleared cache downloads again. The time limit grows with the
installer size (at least 15 minutes, enough for about 32 KB/s).

The production key and Blob-backed manifest are live as of 0.2.5. The Rust
repository is now public, so future manifests point directly to its GitHub
Release installers. Still to do: step 4's local manifest integration test and
a real end-to-end upgrade on both platforms.

## Proposed architecture

Keep the current signed manifest as the single release contract. Do not add a
second version API or let the app execute a URL from an unsigned source.

```text
tagged release workflow
  └─ macOS + Windows installers (code-signed where release credentials exist)
      └─ signed manifest + signature published last
          └─ updater worker checks and validates manifest
              └─ downloads to per-user staging, hashes while writing
                  └─ verified update state reaches Profile/About
                      └─ student chooses Install / Restart
                          ├─ macOS: open staged DMG; user replaces app
                          └─ Windows: exit app, launch signed installer
```

### Update state and worker

Represent the updater as a small state machine owned by the app layer:

- `Idle` → `Checking` → `Current` or `Available(release)`
- `Available` → `Downloading(progress)` → `Ready(staged_path)`
- Any active step → `Failed(retryable_message)`
- `Ready` → `LaunchingInstaller` only after an explicit user action

The worker stays off Slint's event loop. It reports progress and terminal
results through the existing event-loop inbox pattern. Prevent duplicate jobs;
cancel a download when the app exits; remove stale `.part` files on the next
launch. Keep the current six-hour check cadence and quiet offline behavior.
If the user opens Profile/About, expose the current state and a retry action.

### Staging and integrity

Download automatically after a newer manifest is verified. Stage in the
per-user cache/update directory (not the planner database, application bundle,
or shared temp directory). Write to a versioned `.part` file, stream the
SHA-256 and byte count, enforce the signed size cap, flush, then atomically
rename to the final installer name only after both match. Keep the current
HTTPS host allowlist and signed manifest checks. Never launch a `.part` file.
Retain only the current ready installer and remove older staged versions.

### Install handoff by platform

- **macOS:** keep the DMG flow. Once ready, notify the student and offer
  “Install update”; opening the DMG is the handoff. The app must explain that
  ClassPing should be quit and the app copied to Applications. Automatic
  replacement of a running `.app` is a separate packaging project and is not
  part of this increment.
- **Windows:** show “Restart to install” only once ready. On confirmation,
  start the verified, signed Inno Setup installer, then exit ClassPing so the
  installer can replace the running executable. Preserve the existing
  per-user install/data locations. If process launch fails, keep the staged
  installer and show its path with a retry action.

Never elevate silently, modify install files from the running process, or
install at launch without the student's action. Installer signing and upgrade
behavior remain release gates.

### About/Profile behavior

Reuse the existing update status area and callbacks rather than adding another
screen. Suggested states: “Checking…”, “Downloading update …”, “Update ready”
with version and release notes, “Install update”, and a retryable error.
Keep “Check for updates” available. Keep the single notification per new
version, but notify when the update is ready to install; do not nag on every
launch. The app may download quietly in the background, but should not use
network metering or startup delays to block opening the planner.

## Delivery plan

1. **Release-channel gate:** complete the update key and Blob configuration
   in the ClassPing Desktop Dashboard. Configure platform signing/notarization
   for production distribution. Publish one tagged release and confirm the
   manifest/signature pair is reachable at the production URL and each
   installer matches the signed manifest. Until then, an installed app can
   check but cannot receive production updates.
2. **Automatic staging:** extract update lifecycle state from the large
   `main.rs` callbacks into an app updater module; add worker progress,
   automatic download after a successful check, safe staging/cleanup, and
   state presentation on Profile/About. Reuse `sync::update` validation.
3. **Install action:** make the ready action explicit and platform-specific.
   On Windows, launch installer then exit; on macOS, open the DMG and show
   replacement instructions. Preserve current manual check and retry flows.
4. **Release validation:** use throwaway signing keys and a local manifest
   server for integration coverage; exercise offline, bad signature, wrong
   hash, interrupted download, duplicate check, and each install handoff.
   Then verify the real signed release on macOS and Windows before enabling
   automatic downloads for general users.

## Acceptance criteria

- A newly published, correctly signed release is found by the next scheduled
  check without opening Profile/About.
- The installer downloads without blocking the UI, and Profile/About shows
  downloading and ready states.
- Tampered, truncated, oversized, wrong-platform, or unsigned updates never
  become ready or launch; partial files are cleaned up.
- Offline checks remain quiet and recover on the next scheduled or manual
  check. Failed downloads can be retried without restarting the app.
- No install starts without an explicit user action; the planner and its
  database are untouched throughout update and install failure paths.
- A real signed release upgrades an existing install on each supported OS,
  preserving planner data and allowing normal launch afterward.

## Install policy

ClassPing uses **automatic check + download, explicit install**. Fully silent
install/restart would need a different macOS app
replacement mechanism, a Windows helper/elevation policy, and a consent model;
that would be a separate feature.
