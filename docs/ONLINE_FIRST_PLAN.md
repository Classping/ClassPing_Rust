# Online first, offline capable

Status: proposal, 2026-11-20. This changes the current local first decision in `docs/PHASES.md`; implement only after the product decision is accepted.

## Target behavior

- For a signed-in account, the server is the shared source of truth. On launch, show cached SQLite data immediately, refresh from the server, then show the latest acknowledged state.
- A user edit is saved locally with a durable pending operation, shown immediately, and sent in the background. The UI says **Saved on this device** until the server acknowledges it; only then may it say **Synced**.
- If the network is unavailable, the signed-in planner remains usable from its cache. Edits queue and replay when connectivity returns. Anonymous planners remain device only until the user chooses to bring them into an account.
- Do not make reminders depend on network availability; the local schedule remains the input to OS notifications.

## Build order

1. **Contract and inventory.** List every synced entity and field in the web Supabase schema and Rust `sync::columns`/`sync::map`: classes, tasks, grades, notes, plans, study sessions, profile, progress, deletions and feeds. Record which fields are user owned and which are feed owned. Decide whether the server or the client assigns IDs and revisions. Add a schema migration before changing clients.
2. **Durable outbox.** Add an account-scoped SQLite outbox in `crates/storage` with operation ID, entity ID, kind, base server revision, payload, creation time and retry state. Commit an edit and its operation in one transaction. Keep the existing account-specific database boundary. Coalesce safe repeated updates, but preserve ordering for create/delete and dependent records. Never store auth secrets there.
3. **Server acknowledgment.** Give each write an idempotency key and a server revision or ETag. The server returns the accepted row and revision. The desktop replaces its cache row and removes the outbox item in one transaction after acknowledgment. Retry with backoff and jitter; a timeout may mean the write succeeded, so retries must be idempotent.
4. **Refresh path.** On sign-in and launch, pull before replaying pending writes, then subscribe to changes or poll with a cursor. Apply remote rows and their cursor in one transaction. Handle missed events with a full reconciliation. Continue using the current three-way merge and initial-pull gate until the revision based path passes parity checks.
5. **Conflicts and deletion.** Define field-level merge only where ownership is clear. For concurrent note text edits, keep a visible conflict copy. Use tombstones for deletion and retain the current Recently Deleted recovery window. Never silently resurrect a purge or overwrite an offline edit with a stale server row.
6. **Status and settings.** Replace the storage switch with a clear account mode: **Syncing across devices** for signed-in accounts, **This device only** for anonymous use. Display last successful sync, pending count, offline state and actionable errors. Keep backup/export and restore as an independent recovery path. A restore must preview changes and pull before its first push.
7. **Rollout.** Ship behind an account-level flag, first to a scratch account, then a small cohort. Migrate existing account databases without discarding snapshots or pending work. Keep the old sync path available for rollback until real two-device tests pass. Measure pending age, retry rate, conflicts and unacknowledged edits without logging planner content.

## Release gates

- Two devices plus web converge after edits made online, offline and concurrently, including notes and deletes.
- Kill the app after local commit, during upload and after server acceptance; no edit is lost or applied twice.
- Account switch and sign-out cannot upload one account's operations to another; RLS denies cross-account reads and writes.
- A long offline period, expired auth, server outage and an interrupted restore leave the planner usable and its status accurate.
- macOS and Windows builds pass the existing format, Clippy, test and release gates; a real signed-in account passes end-to-end validation.

The first implementation slice should be the outbox and acknowledgment contract for one entity, such as tasks. Expand to other entities only after the crash and two-device gates pass.
