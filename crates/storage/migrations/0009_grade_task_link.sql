-- The finished task a grade answers (iOS `Grade.assignmentID`, backup key
-- `taskId`). The server has no such column, so it stays on this device and in
-- backups; a pull puts it back (domain::device_fields). The other details
-- that never sync (completedAt, planning minutes, ...) already live in
-- tasks.extra, and study plans in kept, so they need no columns of their own.
ALTER TABLE grades ADD COLUMN task_id TEXT;
CREATE INDEX grades_task ON grades (task_id) WHERE task_id IS NOT NULL;
