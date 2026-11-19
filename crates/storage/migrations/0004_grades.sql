-- Web grades are individual records (GradeItem). Empty class_id means the
-- class is unknown. Numbers are REAL: a 17.5/20 lab is ordinary. kind is NULL
-- on grades logged before the web had the field.
CREATE TABLE grades (
    id TEXT PRIMARY KEY NOT NULL,
    class_id TEXT NOT NULL DEFAULT '',
    title TEXT NOT NULL DEFAULT '',
    score REAL NOT NULL DEFAULT 0,
    max REAL NOT NULL DEFAULT 0,
    weight REAL NOT NULL DEFAULT 0,
    date TEXT NOT NULL DEFAULT '',
    kind TEXT,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER
);
CREATE INDEX grades_class_date ON grades (class_id, date DESC);
CREATE INDEX grades_deleted ON grades (deleted_at) WHERE deleted_at IS NOT NULL;
