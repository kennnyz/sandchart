//! Replay sessions of an AI agent: the MCP server writes them, the app reads them.

use rusqlite::{OptionalExtension, params};
use sandchart_core::marks::Mark;
use sandchart_core::replay::Command;
use sandchart_core::{InstrumentId, Timeframe};

use crate::{Store, StoreError, write};

/// Most agent sessions kept; older ones are deleted on every write.
const MAX_AGENT_SESSIONS: i64 = 50;

/// One agent replay session. The id is opaque and made by the caller.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentSessionRow {
    pub id: String,
    pub instrument: InstrumentId,
    pub price_scale: u32,
    pub base: Timeframe,
    /// The cut when the replay began.
    pub start: i64,
    pub cut: i64,
    pub caught_up_at: Option<i64>,
    pub anonymize: bool,
    pub allow_short: bool,
    /// Stored as JSON text.
    pub commands: Vec<Command>,
    /// The session's marks ([`sandchart_core::marks`]), stored as JSON text; a row written
    /// before marks existed has none.
    pub marks: Vec<Mark>,
    /// `core::replay::candle_hash` of the revealed base candles from the one that closes at
    /// `start` through `cut` (the context before the start is left out).
    pub candle_hash: String,
    /// False after `replay_end`.
    pub active: bool,
    /// Milliseconds since the epoch, set by the writer.
    pub updated_at: i64,
}

const COLUMNS: &str = "id, source, symbol, price_scale, base, start, cut, caught_up_at, \
                       anonymize, allow_short, commands, candle_hash, active, updated_at, marks";

type RawRow = (
    String,
    String,
    String,
    u32,
    String,
    i64,
    i64,
    Option<i64>,
    bool,
    bool,
    String,
    String,
    bool,
    i64,
    String,
);

fn raw_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
        row.get(10)?,
        row.get(11)?,
        row.get(12)?,
        row.get(13)?,
        row.get(14)?,
    ))
}

/// A row this version cannot read is left out and logged, as with alerts.
fn decode(raw: RawRow) -> Option<AgentSessionRow> {
    let (
        id,
        source,
        symbol,
        price_scale,
        base,
        start,
        cut,
        caught_up_at,
        anonymize,
        allow_short,
        commands,
        candle_hash,
        active,
        updated_at,
        marks,
    ) = raw;
    let decoded = (
        Timeframe::from_code(&base),
        serde_json::from_str::<Vec<Command>>(&commands),
        serde_json::from_str::<Vec<Mark>>(&marks),
    );
    let (Some(base), Ok(commands), Ok(marks)) = decoded else {
        eprintln!("agent session {id} cannot be read");
        return None;
    };
    Some(AgentSessionRow {
        id,
        instrument: InstrumentId { source, symbol },
        price_scale,
        base,
        start,
        cut,
        caught_up_at,
        anonymize,
        allow_short,
        commands,
        marks,
        candle_hash,
        active,
        updated_at,
    })
}

impl Store {
    /// Inserts or replaces a session by id, and deletes all but the 50 newest, in one
    /// transaction.
    pub fn put_agent_session(&mut self, row: &AgentSessionRow) -> Result<(), StoreError> {
        let commands = serde_json::to_string(&row.commands)?;
        let marks = serde_json::to_string(&row.marks)?;
        let tx = write(&mut self.conn)?;
        tx.execute(
            &format!(
                "INSERT OR REPLACE INTO agent_sessions ({COLUMNS})
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)"
            ),
            params![
                row.id,
                row.instrument.source,
                row.instrument.symbol,
                row.price_scale,
                row.base.code(),
                row.start,
                row.cut,
                row.caught_up_at,
                row.anonymize,
                row.allow_short,
                commands,
                row.candle_hash,
                row.active,
                row.updated_at,
                marks,
            ],
        )?;
        tx.execute(
            "DELETE FROM agent_sessions WHERE id NOT IN
                 (SELECT id FROM agent_sessions ORDER BY updated_at DESC, id LIMIT ?1)",
            [MAX_AGENT_SESSIONS],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// One session by id; `None` when there is none or it cannot be read.
    pub fn agent_session(&self, id: &str) -> Result<Option<AgentSessionRow>, StoreError> {
        let raw = self
            .conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM agent_sessions WHERE id = ?1"),
                [id],
                raw_row,
            )
            .optional()?;
        Ok(raw.and_then(decode))
    }

    /// The kept sessions, newest `updated_at` first. A row this version cannot read is left
    /// out and logged.
    pub fn agent_sessions(&self) -> Result<Vec<AgentSessionRow>, StoreError> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {COLUMNS} FROM agent_sessions ORDER BY updated_at DESC, id LIMIT ?1"
        ))?;
        let rows = stmt.query_map([MAX_AGENT_SESSIONS], raw_row)?;
        let mut out = Vec::new();
        for raw in rows {
            out.extend(decode(raw?));
        }
        Ok(out)
    }

    /// Marks a session as ended; an unknown id is not an error.
    pub fn end_agent_session(&mut self, id: &str, updated_at: i64) -> Result<(), StoreError> {
        let tx = write(&mut self.conn)?;
        tx.execute(
            "UPDATE agent_sessions SET active = 0, updated_at = ?2 WHERE id = ?1",
            params![id, updated_at],
        )?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use sandchart_core::Side;
    use sandchart_core::drawing::Anchor;
    use sandchart_core::marks::{MarkBody, ParamValue, Shape};

    use super::*;

    fn marks() -> Vec<Mark> {
        let t = 1_700_003_600_000;
        vec![
            Mark {
                time: t,
                body: MarkBody::Draw {
                    id: "d1".into(),
                    shape: Shape::Zone {
                        a: Anchor {
                            t: 1_699_996_400_000,
                            p: 9_000_000,
                        },
                        b: Anchor {
                            t: 1_700_000_000_000,
                            p: 9_500_000,
                        },
                        extend_right: true,
                    },
                    label: Some("demand \"zone\"".into()),
                },
            },
            Mark {
                time: t,
                body: MarkBody::IndicatorOn {
                    id: "i1".into(),
                    module: "builtin.ema".into(),
                    params: vec![
                        ("period".into(), ParamValue::Int(20)),
                        ("k".into(), ParamValue::Float(2.0)),
                    ],
                },
            },
            Mark {
                time: 1_700_007_200_000,
                body: MarkBody::Note {
                    text: "line one\nline two \u{1F600}".into(),
                },
            },
        ]
    }

    fn row(id: &str, updated_at: i64) -> AgentSessionRow {
        AgentSessionRow {
            id: id.into(),
            instrument: InstrumentId {
                source: "binance".into(),
                symbol: "BTCUSDT".into(),
            },
            price_scale: 2,
            base: Timeframe::from_code("1h").unwrap(),
            start: 1_700_000_000_000,
            cut: 1_700_003_600_000,
            caught_up_at: Some(1_700_007_200_000),
            anonymize: true,
            allow_short: false,
            commands: vec![
                Command::Open {
                    time: 1_700_003_600_000,
                    side: Side::Long,
                    stop: 9_000_000,
                    take: 11_000_000,
                },
                Command::Edit {
                    time: 1_700_007_200_000,
                    stop: Some(9_500_000),
                    take: None,
                },
                Command::Close {
                    time: 1_700_010_800_000,
                },
            ],
            marks: marks(),
            candle_hash: "ab".repeat(32),
            active: true,
            updated_at,
        }
    }

    #[test]
    fn put_then_read_round_trips() {
        let mut store = Store::open_in_memory().unwrap();
        let mut a = row("a", 10);
        store.put_agent_session(&a).unwrap();
        assert_eq!(store.agent_session("a").unwrap(), Some(a.clone()));
        assert_eq!(store.agent_sessions().unwrap(), vec![a.clone()]);
        assert_eq!(store.agent_session("missing").unwrap(), None);

        a.id = "b".into();
        a.caught_up_at = None;
        a.anonymize = false;
        a.allow_short = true;
        a.commands.clear();
        a.marks.clear();
        a.active = false;
        store.put_agent_session(&a).unwrap();
        assert_eq!(store.agent_session("b").unwrap(), Some(a));
    }

    #[test]
    fn order_commands_round_trip_next_to_legacy_ones() {
        use sandchart_core::orders::{OrderSide, OrderType};

        let mut store = Store::open_in_memory().unwrap();
        let mut a = row("a", 10);
        a.commands.extend([
            Command::Order {
                time: 1_700_014_400_000,
                id: 2,
                side: OrderSide::Buy,
                kind: OrderType::Limit,
                qty: 150_000,
                price: Some(9_800_000),
                stop: Some(9_000_000),
                take: None,
            },
            Command::Protect {
                time: 1_700_018_000_000,
                stop: None,
                take: None,
                no_take: true,
            },
        ]);
        store.put_agent_session(&a).unwrap();
        assert_eq!(store.agent_session("a").unwrap(), Some(a));
    }

    #[test]
    fn put_twice_updates_in_place() {
        let mut store = Store::open_in_memory().unwrap();
        store.put_agent_session(&row("a", 10)).unwrap();
        let mut next = row("a", 20);
        next.cut += 3_600_000;
        next.commands.pop();
        store.put_agent_session(&next).unwrap();
        assert_eq!(store.agent_sessions().unwrap(), vec![next]);
    }

    #[test]
    fn end_marks_inactive() {
        let mut store = Store::open_in_memory().unwrap();
        store.put_agent_session(&row("a", 10)).unwrap();
        store.end_agent_session("a", 99).unwrap();
        let ended = store.agent_session("a").unwrap().unwrap();
        assert!(!ended.active);
        assert_eq!(ended.updated_at, 99);
        assert_eq!(ended.commands, row("a", 10).commands, "the rest is kept");
        store.end_agent_session("missing", 100).unwrap();
        assert_eq!(store.agent_sessions().unwrap().len(), 1);
    }

    #[test]
    fn keeps_only_50_newest() {
        let mut store = Store::open_in_memory().unwrap();
        for i in 0..55 {
            store
                .put_agent_session(&row(&format!("s{i:02}"), i))
                .unwrap();
        }
        let kept = store.agent_sessions().unwrap();
        assert_eq!(kept.len(), 50);
        assert_eq!(kept[0].id, "s54", "newest first");
        assert_eq!(kept[49].id, "s05");
        assert_eq!(store.agent_session("s04").unwrap(), None);
    }

    #[test]
    fn migration_down_drops_table() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sandchart.db");
        let has_table = || -> bool {
            rusqlite::Connection::open(&path)
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = 'agent_sessions'",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap()
                == 1
        };
        {
            let mut store = Store::open(&path).unwrap();
            store.put_agent_session(&row("a", 10)).unwrap();
            assert!(has_table());
            store.migrate_down_to(5).unwrap();
            assert!(!has_table());
        }
        let store = Store::open(&path).unwrap();
        assert!(has_table());
        assert!(store.agent_sessions().unwrap().is_empty());
    }

    fn raw_marks(path: &std::path::Path, id: &str, marks: &str) {
        rusqlite::Connection::open(path)
            .unwrap()
            .execute(
                "UPDATE agent_sessions SET marks = ?2 WHERE id = ?1",
                params![id, marks],
            )
            .unwrap();
    }

    #[test]
    fn a_row_whose_marks_do_not_parse_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sandchart.db");
        let mut store = Store::open(&path).unwrap();
        store.put_agent_session(&row("a", 10)).unwrap();
        store.put_agent_session(&row("b", 20)).unwrap();
        raw_marks(&path, "a", r#"[{"kind":"scribble","time":1}]"#);
        assert_eq!(store.agent_session("a").unwrap(), None);
        assert_eq!(store.agent_sessions().unwrap(), vec![row("b", 20)]);
    }

    #[test]
    fn a_row_written_before_marks_reads_as_no_marks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sandchart.db");
        let mut old = row("a", 10);
        old.marks.clear();
        {
            let mut store = Store::open(&path).unwrap();
            store.put_agent_session(&row("a", 10)).unwrap();
            store.migrate_down_to(6).unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.agent_session("a").unwrap(), Some(old));
    }

    #[test]
    fn migration_0007_down_drops_the_marks_and_up_adds_them_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sandchart.db");
        let has_marks = || -> bool {
            rusqlite::Connection::open(&path)
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM pragma_table_info('agent_sessions') WHERE name = 'marks'",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap()
                == 1
        };
        {
            let mut store = Store::open(&path).unwrap();
            store.put_agent_session(&row("a", 10)).unwrap();
            assert!(has_marks());
            store.migrate_down_to(6).unwrap();
            assert!(!has_marks());
        }
        let mut store = Store::open(&path).unwrap();
        assert!(has_marks());
        assert!(store.agent_session("a").unwrap().unwrap().marks.is_empty());
        store.put_agent_session(&row("a", 11)).unwrap();
        assert_eq!(store.agent_session("a").unwrap(), Some(row("a", 11)));
    }
}
