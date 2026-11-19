-- Web StudySession rows (lib/planning.ts): one finished focus block each.
-- Column names follow Supabase's study_sessions (lib/supabase/columns.ts),
-- minus user_id until sign-in exists (decision R-3). task_id and class_id are
-- NULL when the block wasn't tied to one. Sessions are never edited or
-- soft-deleted on the web, so there is no deleted_at.
CREATE TABLE study_sessions (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT,
    class_id TEXT,
    minutes INTEGER NOT NULL,
    completed_at INTEGER NOT NULL,
    mode TEXT NOT NULL DEFAULT 'timer'
);
CREATE INDEX study_sessions_task ON study_sessions (task_id);
CREATE INDEX study_sessions_class ON study_sessions (class_id);
