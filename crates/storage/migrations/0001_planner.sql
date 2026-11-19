-- ClassPing desktop, local schema v1: classes, tasks and the profile.
--
-- Column names follow the Supabase tables (web lib/supabase/columns.ts) so the
-- future sync adapter maps rows one to one. Differences on purpose:
--   * no user_id yet: phase 1 is local-only; account scoping lands with sync
--   * list fields (days, additional_meetings) are JSON text, the same shape
--     Postgres returns them in
--   * updated_at is local epoch ms, so we can tell which rows changed since
--     the last acknowledged pull once sync exists

CREATE TABLE classes (
    id                  TEXT PRIMARY KEY NOT NULL,
    name                TEXT NOT NULL,
    short               TEXT NOT NULL DEFAULT '',
    color               TEXT NOT NULL DEFAULT 'indigo',
    days                TEXT NOT NULL DEFAULT '[]',           -- JSON, Monday = 0
    additional_meetings TEXT NOT NULL DEFAULT '[]',           -- JSON
    start_min           INTEGER NOT NULL CHECK (start_min BETWEEN 0 AND 1439),
    end_min             INTEGER NOT NULL CHECK (end_min BETWEEN 0 AND 1439),
    remind_before       INTEGER NOT NULL DEFAULT 10,
    room                TEXT,
    archived            INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1)),
    meeting_url         TEXT,
    async_online        INTEGER NOT NULL DEFAULT 0 CHECK (async_online IN (0, 1)),
    deleted_at          INTEGER,                              -- epoch ms, soft delete
    updated_at          INTEGER NOT NULL
);

CREATE TABLE tasks (
    id               TEXT PRIMARY KEY NOT NULL,
    class_id         TEXT NOT NULL DEFAULT '',                -- '' = Inbox
    title            TEXT NOT NULL,
    due              TEXT CHECK (due IS NULL OR due GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    due_time         TEXT CHECK (due_time IS NULL OR due_time GLOB '[0-2][0-9]:[0-5][0-9]'),
    done             INTEGER NOT NULL DEFAULT 0 CHECK (done IN (0, 1)),
    kind             TEXT NOT NULL DEFAULT 'assignment'
                     CHECK (kind IN ('assignment', 'quiz', 'exam', 'reminder')),
    estimate_minutes INTEGER CHECK (estimate_minutes IS NULL OR estimate_minutes BETWEEN 1 AND 1440),
    deleted_at       INTEGER,
    updated_at       INTEGER NOT NULL
);

CREATE INDEX tasks_due ON tasks (due) WHERE deleted_at IS NULL AND done = 0;

-- One row: the profile as JSON, like the web's synced profile document.
CREATE TABLE profile (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    data       TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
