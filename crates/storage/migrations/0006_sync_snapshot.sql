-- The sync snapshot (RustPrep "Sync"; web lib/merge.ts): for each row the
-- server has acknowledged, a hash of that row as it was then. It's the common
-- ancestor of the three-way merge, kept apart from the planner rows (which
-- hold this device's optimistic edits) and per account, so signing into a
-- second account can never read the first one's agreement.
--
-- tbl is the Supabase table name (classes, tasks, grades, notes, task_plans,
-- study_sessions). Hashes only: equality is the only question asked.
CREATE TABLE sync_snapshot (
    account TEXT NOT NULL,
    tbl     TEXT NOT NULL,
    id      TEXT NOT NULL,
    hash    TEXT NOT NULL,
    PRIMARY KEY (account, tbl, id)
) WITHOUT ROWID;

-- The singletons (profile, game_state) and when the server last agreed.
-- A NULL hash means the server had no row yet; last_synced_at is epoch ms.
CREATE TABLE sync_state (
    account        TEXT PRIMARY KEY NOT NULL,
    profile_hash   TEXT,
    game_hash      TEXT,
    last_synced_at INTEGER
);
