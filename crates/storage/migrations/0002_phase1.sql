-- ClassPing desktop, local schema v2: what phase 1's editors, Recently
-- Deleted and backups need.
--
-- * tasks.notes, tasks.subtasks: the task editor's brief and checklist
--   (web TaskItem.notes / TaskItem.subtasks; subtasks is JSON, like days).
-- * extra: every web field the desktop doesn't model yet (instructor,
--   credits, repeat, remindLeads, …) as a JSON object keyed by the web's own
--   camelCase names. A backup restored here and exported again must lose
--   nothing (lib/backup.ts: "Everything, or say so").
-- * kept: whole backup collections the desktop has no screen for yet
--   (grades, notes, taskPlans, studySessions, xp, trophies, pet, boss), one
--   JSON document per key, so they travel back out unchanged.
-- * indexes so Recently Deleted and the 30-day purge don't scan every row.

ALTER TABLE classes ADD COLUMN extra TEXT NOT NULL DEFAULT '{}';

ALTER TABLE tasks ADD COLUMN notes TEXT;
ALTER TABLE tasks ADD COLUMN subtasks TEXT NOT NULL DEFAULT '[]';
ALTER TABLE tasks ADD COLUMN extra TEXT NOT NULL DEFAULT '{}';

CREATE TABLE kept (
    key        TEXT PRIMARY KEY NOT NULL,
    data       TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX classes_deleted ON classes (deleted_at) WHERE deleted_at IS NOT NULL;
CREATE INDEX tasks_deleted ON tasks (deleted_at) WHERE deleted_at IS NOT NULL;
CREATE INDEX tasks_class ON tasks (class_id);
