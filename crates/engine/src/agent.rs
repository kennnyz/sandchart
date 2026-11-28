//! Agent sessions: the open replay session written as a row of the `agent_sessions` table,
//! so another process (the desktop app) can show what an AI agent replays.

use std::sync::PoisonError;

use sandchart_store::AgentSessionRow;

use crate::{Engine, EngineError, blocking};

impl Engine {
    /// The next `updated_at` of session `id`: the clock, but strictly after the one written
    /// before, so two changes in the same millisecond still look like a change.
    fn next_agent_stamp(&self, id: &str) -> i64 {
        let mut last = self
            .agent_updates
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let now = self.now_ms();
        let at = last.get(id).map_or(now, |&p| now.max(p + 1));
        last.insert(id.to_owned(), at);
        at
    }

    /// Writes the open session as row `id` (hash of its revealed base candles, its cut,
    /// commands and flags). Called by the server after every change.
    pub async fn agent_publish(
        &self,
        id: &str,
        anonymize: bool,
        allow_short: bool,
    ) -> Result<(), EngineError> {
        // Taken in one step under the lock; the write runs without it.
        let mut row = self.with_session(|s| Ok(s.agent_row(id, anonymize, allow_short)))?;
        row.updated_at = self.next_agent_stamp(id);
        blocking(&self.shared.store, move |s| s.put_agent_session(&row)).await
    }

    /// Marks session `id` as ended. The engine's own session stays open.
    pub async fn agent_end(&self, id: &str) -> Result<(), EngineError> {
        let id = id.to_owned();
        let at = self.next_agent_stamp(&id);
        blocking(&self.shared.store, move |s| s.end_agent_session(&id, at)).await
    }

    /// The kept agent sessions, newest first.
    pub async fn agent_sessions(&self) -> Result<Vec<AgentSessionRow>, EngineError> {
        blocking(&self.shared.store, |s| s.agent_sessions()).await
    }
}
