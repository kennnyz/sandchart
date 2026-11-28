//! Agent sessions: the open replay session written as a row of the `agent_sessions` table,
//! so another process (the desktop app) can show what an AI agent replays.

use std::collections::HashMap;

use sandchart_store::AgentSessionRow;

use crate::{Engine, EngineError, blocking};

impl Engine {
    /// The next `updated_at` of session `id`: the clock, but strictly after the one written
    /// before, so two changes in the same millisecond still look like a change.
    fn next_agent_stamp(&self, last: &mut HashMap<String, i64>, id: &str) -> i64 {
        let now = self.now_ms();
        let at = last.get(id).map_or(now, |&p| now.max(p + 1));
        last.insert(id.to_owned(), at);
        at
    }

    /// Writes the open session as row `id` (hash of its revealed base candles, its cut,
    /// commands and flags). Called by the server after every change.
    ///
    /// Publishes and ends are serialized in this engine: snapshot, stamp and write happen
    /// under one lock, so the snapshot order is the stamp order is the write order, and the
    /// stored row is never an older state with a newer `updated_at`. A publish after
    /// [`Engine::agent_end`] makes the row active again.
    pub async fn agent_publish(
        &self,
        id: &str,
        anonymize: bool,
        allow_short: bool,
    ) -> Result<(), EngineError> {
        let mut last = self.agent_updates.lock().await;
        // The session lock is held only inside this synchronous closure.
        let mut row = self.with_session(|s| Ok(s.agent_row(id, anonymize, allow_short)))?;
        row.updated_at = self.next_agent_stamp(&mut last, id);
        blocking(&self.shared.store, move |s| s.put_agent_session(&row)).await
    }

    /// Marks session `id` as ended. The engine's own session stays open.
    pub async fn agent_end(&self, id: &str) -> Result<(), EngineError> {
        let id = id.to_owned();
        let mut last = self.agent_updates.lock().await;
        let at = self.next_agent_stamp(&mut last, &id);
        blocking(&self.shared.store, move |s| s.end_agent_session(&id, at)).await
    }

    /// The kept agent sessions, newest first.
    pub async fn agent_sessions(&self) -> Result<Vec<AgentSessionRow>, EngineError> {
        blocking(&self.shared.store, |s| s.agent_sessions()).await
    }
}
