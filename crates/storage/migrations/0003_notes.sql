-- Web notes are individual records. Empty class_id means an Inbox note.
CREATE TABLE notes (
    id TEXT PRIMARY KEY NOT NULL,
    class_id TEXT NOT NULL DEFAULT '',
    task_id TEXT,
    date TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    body TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER
);
CREATE INDEX notes_class_date ON notes (class_id, date DESC);
CREATE INDEX notes_deleted ON notes (deleted_at) WHERE deleted_at IS NOT NULL;
