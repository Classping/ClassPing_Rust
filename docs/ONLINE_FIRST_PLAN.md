# Online first, offline capable

Status: approved direction, implementation in progress, 2026-11-20. This supersedes the signed-in local-first and per-device planner storage decisions in `docs/PHASES.md`. Web, iOS and Android must migrate to the same account contract before the change is considered complete.

## Target behavior

- For a signed-in account, the server is the shared source of truth. On launch, show only that account's cached SQLite data immediately, refresh from the server, then show the latest acknowledged state. A fresh install with no cache shows a loading or offline state, never another device's or the anonymous planner's rows.
- A user edit is saved locally with a durable pending operation, shown immediately, and sent in the background. The UI says **Saved on this device** until the server acknowledges it; only then may it say **Synced**.
- If the network is unavailable, the signed-in planner remains usable from its cache. Edits queue and replay when connectivity returns. Anonymous planners remain device only until the user chooses to bring them into an account.
- Do not make reminders depend on network availability; the local schedule remains the input to OS notifications.

## Identity and first sign-in

- Account identity determines the database before any planner rows load. A signed-out database is never an account cache. Keep separate files per Clerk user and cancel outstanding work on account change.
- On first sign-in, fetch the account's server planner into its own cache. An anonymous planner remains separate until the student explicitly previews and confirms an import. The import lists additions and ID collisions, preserves the account's existing cache and pending work, and never replaces the account database wholesale.
- An offline sign-in with no prior account cache cannot claim to have loaded the account planner. Existing account caches and queued edits remain available offline after the identity is verified from a saved credential.
- A restore or guest import is a batch of account-owned edits. It uses the same outbox, revision checks and conflict review as normal editing; it cannot bypass the initial server pull.

## Safety prerequisite

- The desktop pull previously used a planner captured before a network request and then replaced the SQLite planner. A local edit made during that request could be lost. Guard the apply with a database change version and retry against fresh local rows when it differs.
- Apply the pulled planner and its server snapshot in one SQLite transaction. A crash or write error must leave either both old values or both new values.
- Done on the desktop branch: SQLite schema v8 tracks planner writes, a stale pull retries, the planner and snapshot commit together, and anonymous adoption cannot replace an existing account cache. The signed-in client also polls while idle until a cursor or subscription replaces full pulls.
- Fresh installations now default to account planner sync. A previously saved device-only choice remains in effect until its account data can be reviewed and migrated safely; the first sign-in presents opening the account planner as the primary action.
- The current merge can preserve concurrent note text as a copy, but has no review flow for other simultaneous row edits. Block such a pull and retain both device and server copies until conflict review is implemented. Reject an unreadable server row rather than treating it as a deletion.

## Build order

1. **Contract and inventory.** List every synced entity and field in the web Supabase schema and Rust `sync::columns`/`sync::map`: classes, tasks, grades, notes, plans, study sessions, profile, progress, deletions and feeds. Record which fields are user owned and which are feed owned. Keep client-generated stable UUIDs, but make the server assign revisions. The existing `rev` trigger covers some tables; identify missing revisions on plans and study sessions. Add a schema migration and an authenticated conditional-write endpoint before changing clients. Verify RLS on reads, writes and deletes.
2. **Durable outbox.** Add an account-scoped SQLite outbox in `crates/storage` with operation ID, entity ID, kind, base server revision, payload, creation time and retry state. Commit an edit and its operation in one transaction. Keep the existing account-specific database boundary. Coalesce safe repeated updates, but preserve ordering for create/delete and dependent records. Never store auth secrets there.
3. **Server acknowledgment.** Give each write an idempotency key and an expected server revision. The server atomically accepts the write only when that revision matches, records the idempotency result, and returns the accepted row and new revision; a mismatch returns a conflict with the current row. A plain PostgREST upsert does not provide this guarantee. The desktop replaces its cache row and removes the outbox item in one transaction after acknowledgment. Retry with backoff and jitter; a timeout may mean the write succeeded, so retries must be idempotent.
4. **Refresh path.** On sign-in and launch, pull before replaying pending writes, then subscribe to changes or poll regularly with a cursor while the app stays open. Apply remote rows and their cursor in one transaction. Handle missed events with a full reconciliation. Continue using the current three-way merge and initial-pull gate until the revision based path passes parity checks. Never apply a pull computed from a stale local planner version. The desktop currently uses a 60-second full pull as a temporary fallback; replace it with a cursor or subscription before a broad rollout.
5. **Conflicts and deletion.** Define field-level merge only where ownership is clear. For concurrent note text edits, keep a visible conflict copy. Use tombstones for deletion and retain the current Recently Deleted recovery window. Never silently resurrect a purge or overwrite an offline edit with a stale server row.
6. **Status and settings.** Replace the storage switch with a clear account mode: **Syncing across devices** for signed-in accounts, **This device only** for anonymous use. Distinguish a cached view from a fresh server view; display last successful sync, pending count, offline state and actionable errors. Keep backup/export and restore as an independent recovery path. A restore must preview changes and pull before its first push.
7. **Rollout.** Ship behind an account-level flag, first to a scratch account, then a small cohort. Migrate existing account databases without discarding snapshots or pending work. Keep the old sync path available for rollback until real two-device tests pass. Measure pending age, retry rate, conflicts and unacknowledged edits without logging planner content.

## Release gates

- Two devices plus web converge after edits made online, offline and concurrently, including notes and deletes.
- Kill the app after local commit, during upload and after server acceptance; no edit is lost or applied twice.
- Account switch and sign-out cannot upload one account's operations to another; RLS denies cross-account reads and writes.
- A long offline period, expired auth, server outage and an interrupted restore leave the planner usable and its status accurate.
- macOS and Windows builds pass the existing format, Clippy, test and release gates; a real signed-in account passes end-to-end validation.

The first implementation slice should be the outbox and acknowledgment contract for one entity, such as tasks. Expand to other entities only after the crash and two-device gates pass.
