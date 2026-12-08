-- The app's settings (ADR 0012). `value` is JSON; only values the user chose are stored.
CREATE TABLE settings (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_at INTEGER NOT NULL       -- ms since the Unix epoch
) WITHOUT ROWID;
