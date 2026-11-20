-- Device-only choices never enter the synced profile or a backup. The base
-- database owns them even while an account-specific planner database is open.
CREATE TABLE device_settings (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
) WITHOUT ROWID;
