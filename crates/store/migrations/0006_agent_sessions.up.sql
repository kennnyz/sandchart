CREATE TABLE agent_sessions (
    id           TEXT    PRIMARY KEY,
    source       TEXT    NOT NULL,
    symbol       TEXT    NOT NULL,
    price_scale  INTEGER NOT NULL,
    base         TEXT    NOT NULL,
    start        INTEGER NOT NULL,
    cut          INTEGER NOT NULL,
    caught_up_at INTEGER,
    anonymize    INTEGER NOT NULL,
    allow_short  INTEGER NOT NULL,
    commands     TEXT    NOT NULL,
    candle_hash  TEXT    NOT NULL,
    active       INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL
);

CREATE INDEX agent_sessions_by_updated ON agent_sessions (updated_at);
