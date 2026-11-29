//! Agent sessions: the open replay session written as a row of the `agent_sessions` table,
//! so another process (the desktop app) can show what an AI agent replays, and the app's
//! side that follows such a row (ADR 0009, decisions 1 and 6).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use sandchart_store::AgentSessionRow;
use tokio::sync::{Notify, broadcast};
use tokio::time::Instant;

use crate::{Engine, EngineError, blocking};

/// How often a followed session's row is checked: one `data_version` read.
pub const FOLLOW_CHECK: Duration = Duration::from_millis(250);
/// An active row unchanged this long is reported as stale.
pub const FOLLOW_STALE: Duration = Duration::from_secs(60);
/// How long a paced follow holds on a cut that has a note before it shows the next bar, so
/// the note can be read. Live never holds.
pub const FOLLOW_NOTE_DWELL: Duration = Duration::from_secs(2);
/// Follow events kept for a slow receiver.
const FOLLOW_BUFFER: usize = 64;

/// What [`Engine::run_follow`] tells the UI about the followed session.
#[derive(Debug, Clone, PartialEq)]
pub enum FollowEvent {
    /// The shown session changed: read its state again.
    Changed,
    /// The agent ended its session; the session stays shown.
    Ended,
    /// The agent's active session has not changed for [`FOLLOW_STALE`].
    Stale,
    /// The agent's newest row cannot be shown; the last good state stays.
    Failed(String),
}

/// Bars per second a new follow plays the agent's moves at: smooth enough to watch a step
/// of tens of bars, which "Live" shows as one jump.
pub const FOLLOW_DEFAULT_SPEED: u32 = 5;

/// The follow loop's wake-up, its events and the speed of the shown cut.
pub(crate) struct FollowHub {
    /// Wakes [`Engine::run_follow`]: a follow started or stopped, or the speed changed.
    wake: Notify,
    events: broadcast::Sender<FollowEvent>,
    /// Bars per second; 0 is "Live".
    speed: AtomicU32,
    /// [`Engine::run_follow`] is running: a second one would follow the same session twice.
    running: AtomicBool,
    /// `data_version` reads of the follow loop.
    #[cfg(test)]
    pub(crate) reads: std::sync::atomic::AtomicU64,
    /// [`sandchart_core::marks::check_all`] runs over a followed row's marks.
    #[cfg(test)]
    pub(crate) marks_checks: std::sync::atomic::AtomicU64,
    /// Turns of the follow loop for one session.
    #[cfg(test)]
    pub(crate) turns: std::sync::atomic::AtomicU64,
}

impl Default for FollowHub {
    fn default() -> Self {
        FollowHub {
            wake: Notify::new(),
            events: broadcast::channel(FOLLOW_BUFFER).0,
            speed: AtomicU32::new(0),
            running: AtomicBool::new(false),
            #[cfg(test)]
            reads: Default::default(),
            #[cfg(test)]
            marks_checks: Default::default(),
            #[cfg(test)]
            turns: Default::default(),
        }
    }
}

impl FollowHub {
    fn send(&self, e: FollowEvent) {
        // No receiver is not an error: nobody is looking.
        let _ = self.events.send(e);
    }

    fn speed(&self) -> Option<u32> {
        Some(self.speed.load(Ordering::Relaxed)).filter(|&n| n > 0)
    }
}

/// Clears the running flag of [`Engine::run_follow`] when it stops.
struct Running<'a>(&'a AtomicBool);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// What one check of the followed row found.
enum Checked {
    /// No new row (or none could be read; the next check tries again).
    Same,
    /// A new row was taken; whether the shown state changed with it.
    Taken(bool),
    Failed(String),
    /// The session no longer follows a row.
    Gone,
}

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

impl Engine {
    pub fn follow_events(&self) -> broadcast::Receiver<FollowEvent> {
        self.follow.events.subscribe()
    }

    /// Bars per second the shown cut moves toward the agent's cut; `None` jumps to it ("Live").
    pub fn replay_follow_speed(&self, bars_per_second: Option<u32>) -> Result<(), EngineError> {
        let n = match bars_per_second {
            None => 0,
            Some(n @ (1 | 2 | 5 | 10)) => n,
            Some(n) => {
                return Err(EngineError::Replay(format!(
                    "the follow speed is 1, 2, 5 or 10 bars per second, not {n}"
                )));
            }
        };
        self.follow.speed.store(n, Ordering::Relaxed);
        self.follow.wake.notify_one();
        Ok(())
    }

    /// A follow started: it shows the agent's cut at once, and the agent's later moves at
    /// [`FOLLOW_DEFAULT_SPEED`] bars per second.
    pub(crate) fn follow_started(&self) {
        self.follow
            .speed
            .store(FOLLOW_DEFAULT_SPEED, Ordering::Relaxed);
        self.follow.wake.notify_one();
    }

    /// The viewer paused, resumed, sought or stepped: the shown state or its status changed.
    pub(crate) fn follow_controlled(&self) {
        self.follow.send(FollowEvent::Changed);
        self.follow.wake.notify_one();
    }

    /// The follow stopped; `moved` says the shown state changed with it.
    pub(crate) fn follow_stopped(&self, moved: bool) {
        if moved {
            self.follow.send(FollowEvent::Changed);
        }
        self.follow.wake.notify_one();
    }

    /// Runs while a session is followed: every FOLLOW_CHECK reads data_version; on a change
    /// re-reads the row, and if `updated_at` moved, takes its cut, commands and marks as the
    /// target and checks the hash and the marks. The session's own cut (what the app shows)
    /// moves toward the target at the follow speed, with the commands and marks up to that cut
    /// only, and each move sends `Changed`. A paced move onto the cut of a note holds the next
    /// one for [`FOLLOW_NOTE_DWELL`]; a new speed or Live ends the hold.
    ///
    /// With nothing followed it waits for [`Engine::replay_follow`] and reads nothing. Runs
    /// until the engine's runtime stops; spawn it once.
    ///
    /// A second call while one runs logs and returns at once; once the running one is
    /// dropped (its task aborted), it can be spawned again.
    pub async fn run_follow(&self) {
        if self.follow.running.swap(true, Ordering::SeqCst) {
            eprintln!("the follow loop is already running; not starting a second one");
            return;
        }
        let _running = Running(&self.follow.running);
        loop {
            let wake = self.follow.wake.notified();
            match self.followed() {
                Some(sid) => self.follow_session(sid).await,
                None => wake.await,
            }
        }
    }

    /// Follows session `sid` until it is no longer watched (unfollowed, replaced or closed).
    ///
    /// A followed row is checked every [`FOLLOW_CHECK`], paused or not, since the target
    /// moves on. The shown cut moves only while not paused. A review has no row: with the
    /// shown cut paused or at its target the loop waits for a wake-up, with no timer.
    async fn follow_session(&self, sid: u64) {
        let hub = &self.follow;
        // `None`: the first check reads the row, so a write since the follow began counts.
        let mut seen = None;
        // `data_version` could not be read at the last check (logged once per failing run).
        let mut failing = false;
        let mut changed_at = Instant::now();
        let mut check_at = changed_at;
        let (mut stale, mut ended) = (false, false);
        // The next move of the shown cut and the interval it was planned with.
        let mut tick: Option<(Instant, Duration)> = None;
        // A paced move landed on a note: no move before this time, at the speed it began at.
        let mut hold: Option<(Instant, u32)> = None;
        // The viewer's last pause, resume, seek or step that this loop has seen.
        let mut control = None;
        loop {
            #[cfg(test)]
            hub.turns.fetch_add(1, Ordering::SeqCst);
            let wake = hub.wake.notified();
            let now = Instant::now();
            let Some(st) = self.follow_status(sid) else {
                return;
            };
            let polls = st.row.is_some();
            // One `Changed` per turn, for a new row and a move together.
            let mut news = false;
            if polls && now >= check_at {
                check_at = now + FOLLOW_CHECK;
                // A new row can change the status (the lag, the end) without a move.
                let before = self.replay_follow_status();
                match self.follow_check(sid, &mut seen, &mut failing).await {
                    Checked::Same => {}
                    Checked::Gone => return,
                    Checked::Taken(moved) => {
                        (changed_at, stale) = (now, false);
                        news |= moved || self.replay_follow_status() != before;
                    }
                    Checked::Failed(e) => {
                        (changed_at, stale) = (now, false);
                        // The last good cut at once (unless paused): a paced move after the
                        // failure would read as news and clear its banner.
                        hold = None;
                        if self.follow_move(sid, true) {
                            hub.send(FollowEvent::Changed);
                        }
                        hub.send(FollowEvent::Failed(e));
                    }
                }
            }
            let Some(st) = self.follow_status(sid) else {
                return;
            };
            // A pause, resume, seek or step ends a hold and starts a new beat.
            if control != Some(st.control) {
                control = Some(st.control);
                (tick, hold) = (None, None);
            }
            if polls && st.ended && !ended {
                ended = true;
                hub.send(FollowEvent::Ended);
            }
            // Not while the shown cut still plays toward the agent's: those moves would clear
            // the banner.
            if polls
                && !st.ended
                && !stale
                && (!st.behind || st.paused)
                && now.duration_since(changed_at) >= FOLLOW_STALE
            {
                stale = true;
                hub.send(FollowEvent::Stale);
            }
            tick = match (st.behind && !st.paused, hub.speed()) {
                (false, _) => None,
                (true, None) => {
                    hold = None;
                    news |= self.follow_move(sid, true);
                    None
                }
                (true, Some(n)) => {
                    let every = Duration::from_millis(1000 / u64::from(n));
                    // A new speed ends a hold and starts its own beat; the first move of a
                    // beat is at once.
                    hold = hold.filter(|&(until, speed)| speed == n && now < until);
                    let due = tick.filter(|&(_, e)| e == every).map_or(now, |(at, _)| at);
                    let due = hold.map_or(due, |(until, _)| until);
                    if now >= due {
                        if self.follow_move(sid, false) {
                            news = true;
                            if self.follow_on_note(sid) {
                                hold = Some((now + FOLLOW_NOTE_DWELL, n));
                            }
                        }
                        // Late (a slow check) means the next move is a full interval away.
                        let next = hold.map_or((due + every).max(now), |(until, _)| until);
                        Some((next, every))
                    } else {
                        Some((due, every))
                    }
                }
            };
            if news {
                hub.send(FollowEvent::Changed);
            }
            let next = match (tick, polls) {
                (Some((at, _)), true) => Some(at.min(check_at)),
                (Some((at, _)), false) => Some(at),
                (None, true) => Some(check_at),
                (None, false) => None,
            };
            match next {
                Some(at) => {
                    let _ = tokio::time::timeout_at(at, wake).await;
                }
                None => wake.await,
            }
        }
    }

    /// Reads `data_version`; when it moved since `seen`, reads the row and takes it if its
    /// `updated_at` did too.
    async fn follow_check(&self, sid: u64, seen: &mut Option<u32>, failing: &mut bool) -> Checked {
        #[cfg(test)]
        self.follow.reads.fetch_add(1, Ordering::SeqCst);
        let version = match blocking(&self.shared.store, |s| s.data_version()).await {
            Ok(v) => {
                *failing = false;
                v
            }
            Err(e) => {
                if !std::mem::replace(failing, true) {
                    eprintln!("cannot read whether the followed agent session changed: {e}");
                }
                return Checked::Same;
            }
        };
        if *seen == Some(version) {
            return Checked::Same;
        }
        let Some(st) = self.follow_status(sid) else {
            return Checked::Gone;
        };
        let Some((id, updated_at)) = st.row else {
            return Checked::Gone;
        };
        let row = match blocking(&self.shared.store, move |s| s.agent_session(&id)).await {
            Ok(row) => row,
            Err(e) => {
                eprintln!("cannot read the followed agent session: {e}");
                return Checked::Same;
            }
        };
        *seen = Some(version);
        if row.as_ref().map(|r| r.updated_at) == Some(updated_at) {
            return Checked::Same;
        }
        match self.follow_apply(sid, row).await {
            Ok(moved) => Checked::Taken(moved),
            Err(e) => Checked::Failed(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests;
