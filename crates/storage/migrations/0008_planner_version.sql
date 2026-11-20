-- Increment on every planner write, including writes from another connection.
-- A pull may replace the planner only if no edit landed after its input was read.
CREATE TABLE planner_version (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    value INTEGER NOT NULL DEFAULT 0
);
INSERT INTO planner_version (id, value) VALUES (1, 0);

CREATE TRIGGER classes_version_insert AFTER INSERT ON classes BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER classes_version_update AFTER UPDATE ON classes BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER classes_version_delete AFTER DELETE ON classes BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER tasks_version_insert AFTER INSERT ON tasks BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER tasks_version_update AFTER UPDATE ON tasks BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER tasks_version_delete AFTER DELETE ON tasks BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER grades_version_insert AFTER INSERT ON grades BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER grades_version_update AFTER UPDATE ON grades BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER grades_version_delete AFTER DELETE ON grades BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER notes_version_insert AFTER INSERT ON notes BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER notes_version_update AFTER UPDATE ON notes BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER notes_version_delete AFTER DELETE ON notes BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER study_sessions_version_insert AFTER INSERT ON study_sessions BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER study_sessions_version_update AFTER UPDATE ON study_sessions BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER study_sessions_version_delete AFTER DELETE ON study_sessions BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER profile_version_insert AFTER INSERT ON profile BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER profile_version_update AFTER UPDATE ON profile BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER profile_version_delete AFTER DELETE ON profile BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER kept_version_insert AFTER INSERT ON kept BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER kept_version_update AFTER UPDATE ON kept BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
CREATE TRIGGER kept_version_delete AFTER DELETE ON kept BEGIN UPDATE planner_version SET value = value + 1 WHERE id = 1; END;
