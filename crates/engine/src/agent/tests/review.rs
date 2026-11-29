//! Review controls on a watched session: pause, seek and step the shown cut of a followed
//! agent's session, and review a finished one from its start.

use sandchart_core::marks::{MarkBody, ParamValue, Shape};

use super::super::FOLLOW_NOTE_DWELL;
use super::*;
use crate::FollowStatus;

/// Waits in paused time until `done` holds, looking every 10 ms; fails after a minute.
async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting until {what}");
        sleep(Duration::from_millis(10)).await;
    }
}

/// The next follow event, failing after a minute without one.
async fn next(rx: &mut broadcast::Receiver<FollowEvent>) -> FollowEvent {
    tokio::time::timeout(Duration::from_secs(60), rx.recv())
        .await
        .expect("a follow event within a minute")
        .unwrap()
}

/// The agent marks `body` at its cut and publishes.
async fn mark(t: &Setup, body: MarkBody) {
    t.agent.replay_mark(body).await.unwrap();
    t.publish().await;
}

fn level(p: i64) -> MarkBody {
    MarkBody::Draw {
        id: String::new(),
        shape: Shape::Level { p },
        label: None,
    }
}

fn note(text: &str) -> MarkBody {
    MarkBody::Note { text: text.into() }
}

fn sma(period: i64) -> MarkBody {
    MarkBody::IndicatorOn {
        id: String::new(),
        module: "builtin.sma".into(),
        params: vec![("period".into(), ParamValue::Int(period))],
    }
}

fn status(t: &Setup) -> FollowStatus {
    t.app.replay_follow_status().expect("a watched session")
}

/// The follower's shown cut in bars from `start`.
fn shown(t: &Setup, start: i64) -> i64 {
    (t.app_state().cut - start) / H
}

/// The agent closes its trade at its cut and publishes.
async fn close_trade(t: &Setup) {
    let cut = t.agent_state().cut;
    t.agent
        .replay_command(Command::Close { time: cut })
        .unwrap();
    t.publish().await;
}

#[tokio::test(start_paused = true)]
async fn pause_stops_the_shown_cut_while_the_target_grows() {
    let t = setup();
    let start = t.begin().await.cut;
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(Some(5)).unwrap();
    let mut rx = t.app.follow_events();
    t.step(6).await;
    let _run = t.follow_loop();
    assert_eq!(next(&mut rx).await, FollowEvent::Changed);
    assert_eq!(shown(&t, start), 1);
    t.app.replay_follow_pause(true).unwrap();
    assert_eq!(next(&mut rx).await, FollowEvent::Changed, "a pause is news");
    assert_eq!(
        status(&t),
        FollowStatus {
            behind: 5,
            paused: true,
            reviewing: false,
            at_start: false,
            at_target: false,
        }
    );
    // The agent goes on; the follower takes its rows but shows the same cut.
    t.step(4).await;
    until("the target has the agent's new cut", || {
        status(&t).behind == 9
    })
    .await;
    // The new row's lag is news, though nothing moved.
    assert!(drain(&mut rx).iter().all(|e| *e == FollowEvent::Changed));
    assert_eq!(shown(&t, start), 1);
    let at = Instant::now();
    sleep_until(at + Duration::from_secs(5)).await;
    assert_eq!(shown(&t, start), 1);
    assert!(drain(&mut rx).is_empty(), "no move while paused");
}

#[tokio::test(start_paused = true)]
async fn a_paused_follow_still_tracks_the_agent() {
    let t = setup();
    t.begin().await;
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(None).unwrap();
    let _run = t.follow_loop();
    t.app.replay_follow_pause(true).unwrap();
    let reads = t.reads();
    for n in 1..=3 {
        t.step(1).await;
        until("the target follows the agent", || status(&t).behind == n).await;
    }
    assert!(t.reads() > reads, "rows are still read while paused");
    assert!(status(&t).paused);
    // Resumed on Live, it jumps to the agent's cut.
    t.app.replay_follow_pause(false).unwrap();
    until("the follower shows the agent's cut", || {
        status(&t).behind == 0
    })
    .await;
    t.assert_same();
    assert!(!status(&t).paused);
}

#[tokio::test(start_paused = true)]
async fn resume_continues_at_the_speed_and_holds_on_notes() {
    let t = setup();
    let start = t.begin().await.cut;
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(Some(5)).unwrap();
    let mut rx = t.app.follow_events();
    t.step(2).await;
    mark(&t, note("here")).await;
    t.step(2).await;
    mark(&t, note("and here")).await;
    t.step(2).await;
    let _run = t.follow_loop();
    assert_eq!(next(&mut rx).await, FollowEvent::Changed);
    t.app.replay_follow_pause(true).unwrap();
    assert_eq!(next(&mut rx).await, FollowEvent::Changed);
    sleep(Duration::from_secs(3)).await;
    assert_eq!(shown(&t, start), 1, "paused");

    // Resumed at 5 bars a second: a move at once, onto the note, then a 2 s hold.
    t.app.replay_follow_pause(false).unwrap();
    let resumed = Instant::now();
    assert_eq!(next(&mut rx).await, FollowEvent::Changed, "the resume");
    let mut moves = Vec::new();
    for _ in 0..3 {
        assert_eq!(next(&mut rx).await, FollowEvent::Changed);
        moves.push((shown(&t, start), Instant::now() - resumed));
    }
    let ms = Duration::from_millis;
    assert_eq!(
        moves,
        [
            (2, ms(0)),
            (3, FOLLOW_NOTE_DWELL),
            (4, FOLLOW_NOTE_DWELL + ms(200))
        ]
    );

    // Bar 4 holds too; a pause ends that hold, so the move after the resume comes at once.
    sleep(ms(500)).await;
    t.app.replay_follow_pause(true).unwrap();
    assert_eq!(next(&mut rx).await, FollowEvent::Changed);
    t.app.replay_follow_pause(false).unwrap();
    let resumed = Instant::now();
    assert_eq!(next(&mut rx).await, FollowEvent::Changed, "the resume");
    assert_eq!(next(&mut rx).await, FollowEvent::Changed);
    assert_eq!((shown(&t, start), Instant::now()), (5, resumed));

    // A seek onto a note starts no hold: resumed there, the next move comes at once, then
    // a bar every 200 ms.
    t.app.replay_follow_seek(start + 2 * H).unwrap();
    assert_eq!(next(&mut rx).await, FollowEvent::Changed);
    t.app.replay_follow_pause(false).unwrap();
    let resumed = Instant::now();
    assert_eq!(next(&mut rx).await, FollowEvent::Changed, "the resume");
    assert_eq!(next(&mut rx).await, FollowEvent::Changed);
    assert_eq!((shown(&t, start), Instant::now()), (3, resumed));
    assert_eq!(next(&mut rx).await, FollowEvent::Changed);
    assert_eq!((shown(&t, start), Instant::now()), (4, resumed + ms(200)));
}

#[tokio::test(start_paused = true)]
async fn seek_back_shows_exactly_what_a_live_viewer_saw_at_that_cut() {
    let t = setup();
    let start = t.begin().await.cut;
    // Bar 2: a level; bar 4: a long; bar 5: an SMA on; bar 7: the level erased; bar 9: the
    // long closed; the agent ends at bar 11.
    t.step(2).await;
    mark(&t, level(10_000)).await;
    t.step(2).await;
    t.open_trade().await;
    t.step(1).await;
    mark(&t, sma(3)).await;
    t.step(2).await;
    mark(&t, MarkBody::Erase { id: "d1".into() }).await;
    t.step(2).await;
    close_trade(&t).await;
    t.step(2).await;

    let first = t.app.replay_follow("a").await.unwrap();
    // Another follow from the start, so the live viewer sees every bar.
    let mut seen = std::collections::BTreeMap::new();
    let four = |t: &Setup| t.app.replay_state(Timeframe::H4, 0, 0).unwrap();
    t.app.replay_follow_seek(start).unwrap();
    seen.insert(0, (t.app_state(), four(&t)));
    t.app.replay_follow_speed(Some(10)).unwrap();
    t.app.replay_follow_pause(false).unwrap();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    while seen.len() < 12 {
        assert_eq!(next(&mut rx).await, FollowEvent::Changed);
        let st = t.app_state();
        seen.insert((st.cut - start) / H, (st, four(&t)));
    }
    assert_eq!(seen[&11].0, first, "the last bar is the agent's state");
    t.assert_same();

    // Before the level, with it, inside the trade, before the SMA, after the erase, after
    // the close, at the start: each exactly as the live viewer saw it.
    // At 4h too: a forming last bar and the aggregated view, also on a seek backwards.
    for bar in [6, 1, 3, 11, 8, 4, 0, 10, 5, 2, 9, 7] {
        t.app.replay_follow_seek(start + bar * H).unwrap();
        assert_eq!(t.app_state(), seen[&bar].0, "bar {bar}");
        assert_eq!(four(&t), seen[&bar].1, "bar {bar} at 4h");
    }
    assert!(
        seen.values().any(|(_, h4)| h4.partial),
        "some 4h bar was forming"
    );
    let at = |bar: i64| &seen[&bar].0;
    assert!(at(1).marks.drawings.is_empty() && at(3).marks.drawings.len() == 1);
    assert!(at(3).trades.is_empty() && at(5).trades[0].reason == ExitReason::Open);
    assert!(at(4).marks.indicators.is_empty() && at(5).marks.indicators.len() == 1);
    assert!(at(8).marks.drawings.is_empty() && at(6).marks.drawings.len() == 1);
    assert!(at(10).trades[0].reason != ExitReason::Open);
}

#[tokio::test(start_paused = true)]
async fn seek_past_the_target_or_before_the_start_or_off_a_bar_is_refused() {
    let t = setup();
    let start = t.begin().await.cut;
    refused(
        t.agent.replay_follow_seek(start),
        "this replay is not being watched",
    );
    t.step(5).await;
    t.app.replay_follow("a").await.unwrap();
    let before = t.app_state();
    let target = start + 5 * H;
    refused(
        t.app.replay_follow_seek(target + H),
        &format!(
            "the shown cut goes up to {target}, where the session stands now; {} is after it",
            target + H
        ),
    );
    refused(
        t.app.replay_follow_seek(start - H),
        &format!(
            "the shown cut cannot go before the session's start {start}; {} is before it",
            start - H
        ),
    );
    refused(
        t.app.replay_follow_seek(start + H / 2),
        &format!(
            "{} is not the close time of a 1h bar of the session",
            start + H / 2
        ),
    );
    assert_eq!(t.app_state(), before);
    assert!(!status(&t).paused, "a refused seek changes nothing");
}

#[tokio::test(start_paused = true)]
async fn step_back_and_forward_move_one_bar_and_pause() {
    let t = setup();
    let start = t.begin().await.cut;
    t.step(3).await;
    t.app.replay_follow("a").await.unwrap();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    refused(
        t.app.replay_follow_step(true),
        "the shown cut is at the last bar there is; nothing comes after it yet",
    );
    for bar in [2, 1, 0] {
        t.app.replay_follow_step(false).unwrap();
        assert_eq!(next(&mut rx).await, FollowEvent::Changed);
        assert_eq!(shown(&t, start), bar);
    }
    assert_eq!(
        status(&t),
        FollowStatus {
            behind: 3,
            paused: true,
            reviewing: false,
            at_start: true,
            at_target: false,
        }
    );
    refused(
        t.app.replay_follow_step(false),
        "the shown cut is at the session's start; nothing comes before it",
    );
    t.app.replay_follow_step(true).unwrap();
    assert_eq!(shown(&t, start), 1);
    sleep(Duration::from_secs(5)).await;
    assert_eq!(shown(&t, start), 1, "a step pauses");
    t.app.replay_follow_seek(start + 3 * H).unwrap();
    assert_eq!(
        status(&t),
        FollowStatus {
            behind: 0,
            paused: true,
            reviewing: false,
            at_start: false,
            at_target: true,
        }
    );
    t.assert_same();
}

#[tokio::test(start_paused = true)]
async fn a_seek_never_shows_an_unconfirmed_cut() {
    let t = setup();
    let start = t.begin().await.cut;
    t.step(3).await;
    // The agent loaded bar 55 before it changed; the app reads the changed one.
    t.store(&[Candle {
        close: bar(55).close + 1,
        ..bar(55)
    }]);
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_seek(start + H).unwrap();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    t.step(10).await;
    assert_eq!(next(&mut rx).await, FollowEvent::Failed(FAILED.into()));
    // Paused, the failure leaves the shown cut where the viewer put it.
    assert_eq!(shown(&t, start), 1);
    let good = start + 3 * H;
    t.app.replay_follow_seek(good).unwrap();
    refused(
        t.app.replay_follow_seek(good + H),
        &format!(
            "the shown cut goes up to {good}, where the session stands now; {} is after it",
            good + H
        ),
    );
    refused(
        t.app.replay_follow_step(true),
        "the shown cut is at the last bar there is; nothing comes after it yet",
    );
    for bar in [0, 3, 2, 3] {
        t.app.replay_follow_seek(start + bar * H).unwrap();
        assert_eq!(shown(&t, start), bar);
    }
    assert_eq!(t.app_state().bars.last(), Some(&bar(FIRST + 3)));
}

#[tokio::test(start_paused = true)]
async fn mark_indicators_at_a_seeked_cut_use_bars_up_to_it_only() {
    let t = setup();
    let start = t.begin().await.cut;
    // The modules load on a plain thread: waiting for them lets paused time jump, so both
    // engines are ready before anything is timed.
    t.agent.indicators().await;
    t.app.indicators().await;
    mark(&t, sma(3)).await;
    t.step(10).await;
    t.app.replay_follow("a").await.unwrap();
    let full = t.app.replay_mark_indicators(TF, 0).await.unwrap();
    let values =
        |r: &[crate::InstanceResult]| format!("{:?}", r[0].result.as_ref().unwrap().series);
    t.app.replay_follow_seek(start + 4 * H).unwrap();
    let back = t.app.replay_mark_indicators(TF, 0).await.unwrap();
    let computed = back[0].result.as_ref().unwrap();
    assert_eq!(computed.last_time, bar(FIRST + 4).open_time);
    // The same values the full run has up to that bar: nothing after it went in.
    let full_series = &full[0].result.as_ref().unwrap().series;
    let sandchart_indicators::SeriesData::Values(all) = &full_series[0].data else {
        panic!("values");
    };
    let sandchart_indicators::SeriesData::Values(upto) = &computed.series[0].data else {
        panic!("values");
    };
    assert_eq!(format!("{:?}", &all[..upto.len()]), format!("{upto:?}"));
    assert_eq!(upto.len() + 6, all.len());
    t.app.replay_follow_seek(start + 10 * H).unwrap();
    assert_eq!(
        values(&t.app.replay_mark_indicators(TF, 0).await.unwrap()),
        values(&full)
    );
}

/// The follower's state at every shown cut from `start` to the target, by bar, played at
/// 10 bars a second from the start.
async fn record(
    t: &Setup,
    rx: &mut broadcast::Receiver<FollowEvent>,
    start: i64,
    bars: usize,
) -> std::collections::BTreeMap<i64, ReplayState> {
    let mut seen = std::collections::BTreeMap::new();
    seen.insert(shown(t, start), t.app_state());
    t.app.replay_follow_speed(Some(10)).unwrap();
    t.app.replay_follow_pause(false).unwrap();
    while seen.len() < bars {
        assert_eq!(next(rx).await, FollowEvent::Changed);
        seen.insert(shown(t, start), t.app_state());
    }
    seen
}

/// An agent's session of 8 bars: a level at bar 2, a long at bar 3 closed at bar 6, a note
/// at bar 5.
async fn agent_session(t: &Setup) -> i64 {
    let start = t.begin().await.cut;
    t.step(2).await;
    mark(t, level(10_000)).await;
    t.step(1).await;
    t.open_trade().await;
    t.step(2).await;
    mark(t, note("holding")).await;
    t.step(1).await;
    close_trade(t).await;
    t.step(2).await;
    start
}

#[tokio::test(start_paused = true)]
async fn review_of_an_opened_file_replays_it_from_the_start() {
    let t = setup();
    let start = agent_session(&t).await;
    // A live viewer from the start.
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_seek(start).unwrap();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    let live = record(&t, &mut rx, start, 9).await;

    // The agent's file, opened and reviewed.
    t.app.replay_exit();
    let file = t.agent.replay_export().unwrap();
    let opened = t.app.replay_open(&file).unwrap();
    let st = t.app.replay_review().unwrap();
    assert_eq!(st.cut, start);
    assert_eq!(t.app_state(), st);
    assert_eq!(
        status(&t),
        FollowStatus {
            behind: 8,
            paused: true,
            reviewing: true,
            at_start: true,
            at_target: false,
        }
    );
    let reviewed = record(&t, &mut rx, start, 9).await;
    for (bar, st) in &reviewed {
        // At its last bar a review has ended; the agent's session had not.
        let st = ReplayState {
            at_end: live[bar].at_end,
            ..st.clone()
        };
        assert_eq!(st, live[bar], "bar {bar}");
    }
    assert_eq!(reviewed[&8], opened);
    assert!(reviewed[&8].at_end);
    assert!(status(&t).at_target);
}

#[tokio::test(start_paused = true)]
async fn review_of_a_manual_replay_in_progress_is_refused() {
    let t = setup();
    t.begin().await;
    t.agent.replay_step(2).await.unwrap();
    refused(
        t.agent.replay_review(),
        "a replay you can still step cannot be reviewed; step it to its end first",
    );
    assert_eq!(t.agent.replay_follow_status(), None);
    t.agent.replay_step(1).await.unwrap();
    // A followed session is reviewed only after Disconnect.
    t.publish().await;
    t.app.replay_follow("a").await.unwrap();
    refused(t.app.replay_review(), REFUSED);
}

#[tokio::test(start_paused = true)]
async fn leaving_a_review_restores_the_full_session() {
    let t = setup();
    let start = agent_session(&t).await;
    let opened = t
        .app
        .replay_open(&t.agent.replay_export().unwrap())
        .unwrap();
    t.app.replay_review().unwrap();
    let mut rx = t.app.follow_events();
    t.app.replay_follow_seek(start + 4 * H).unwrap();
    assert_eq!(next(&mut rx).await, FollowEvent::Changed);
    // Nothing the owner does to a session works on a review.
    refused(t.app.replay_step(1).await, REVIEWING);
    refused(t.app.replay_step_until(None, 1).await, REVIEWING);
    refused(
        t.app.replay_command(Command::Close {
            time: start + 4 * H,
        }),
        REVIEWING,
    );
    refused(t.app.replay_mark(note("mine")).await, REVIEWING);
    refused(t.app.replay_set_base(Timeframe::H4).await, REVIEWING);
    refused(t.app.replay_review(), REVIEWING);

    t.app.replay_unfollow();
    assert_eq!(next(&mut rx).await, FollowEvent::Changed);
    assert_eq!(t.app.replay_follow_status(), None);
    assert_eq!(t.app_state(), opened);
    // Reviewed again, it starts at the start once more.
    assert_eq!(t.app.replay_review().unwrap().cut, start);
}

#[tokio::test(start_paused = true)]
async fn a_paused_review_runs_no_timer_and_reads_no_data_version() {
    let t = setup();
    agent_session(&t).await;
    let _run = t.follow_loop();
    t.app
        .replay_open(&t.agent.replay_export().unwrap())
        .unwrap();
    t.app.replay_review().unwrap();
    let mut rx = t.app.follow_events();
    let turns = || t.app.follow.turns.load(Ordering::SeqCst);
    // Let the loop see the review once, then it waits for a wake-up only.
    sleep(Duration::from_millis(10)).await;
    let parked = turns();
    sleep(Duration::from_secs(120)).await;
    assert_eq!(turns(), parked, "no timer while paused");
    assert_eq!(t.reads(), 0, "a review has no row to read");

    // Played to its end it parks again.
    t.app.replay_follow_speed(Some(10)).unwrap();
    t.app.replay_follow_pause(false).unwrap();
    until("the review reaches its end", || status(&t).at_target).await;
    drain(&mut rx);
    // The beat planned with the last move runs out once.
    sleep(Duration::from_secs(1)).await;
    let parked = turns();
    sleep(Duration::from_secs(120)).await;
    assert_eq!(turns(), parked, "no timer at the end");
    assert_eq!(t.reads(), 0);
}

#[tokio::test(start_paused = true)]
async fn disconnect_leaves_a_review_that_cannot_be_stepped_or_traded() {
    let t = setup();
    let start = t.begin().await.cut;
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(Some(1)).unwrap();
    let mut rx = t.app.follow_events();
    t.step(3).await;
    t.open_trade().await;
    t.step(3).await;
    let _run = t.follow_loop();
    assert_eq!(next(&mut rx).await, FollowEvent::Changed);
    assert_eq!(shown(&t, start), 1, "behind");

    t.app.replay_unfollow();
    assert_eq!(next(&mut rx).await, FollowEvent::Changed);
    assert_eq!(
        status(&t),
        FollowStatus {
            behind: 0,
            paused: true,
            reviewing: true,
            at_start: false,
            at_target: true,
        }
    );
    t.assert_reviewed();
    let cut = start + 6 * H;
    refused(t.app.replay_step(1).await, REVIEWING);
    refused(
        t.app.replay_command(Command::Close { time: cut }),
        REVIEWING,
    );
    refused(t.app.replay_mark(note("mine")).await, REVIEWING);
    // It plays back like any review.
    t.app.replay_follow_seek(start).unwrap();
    t.app.replay_follow_pause(false).unwrap();
    until("the review reaches its end", || status(&t).at_target).await;
    t.assert_reviewed();

    // Leaving the review keeps it the agent's: still no step and no trade of the owner's.
    t.app.replay_unfollow();
    assert_eq!(t.app.replay_follow_status(), None);
    refused(t.app.replay_step(1).await, AGENTS);
    refused(t.app.replay_step_until(None, 1).await, AGENTS);
    refused(t.app.replay_command(Command::Close { time: cut }), AGENTS);
    refused(t.app.replay_mark(note("mine")).await, AGENTS);
    refused(t.app.replay_set_base(Timeframe::H4).await, AGENTS);
    assert!(t.app_state().at_end);
    // It can be reviewed again, saved and closed.
    assert_eq!(t.app.replay_review().unwrap().cut, start);
    assert_eq!(
        t.app.replay_export().unwrap(),
        t.agent.replay_export().unwrap()
    );
    t.app.replay_exit();
    assert_eq!(t.app.replay_follow_status(), None);
    refused(t.app.replay_state(TF, 0, 0), "no replay is open");
}

#[tokio::test(start_paused = true)]
async fn export_while_seeked_back_equals_the_full_file() {
    let t = setup();
    let start = agent_session(&t).await;
    let full = t.agent.replay_export().unwrap();
    t.app.replay_follow("a").await.unwrap();
    assert_eq!(t.app.replay_export().unwrap(), full);
    // While following, seeked back: the whole session, not the shown cut.
    for bar in [0, 3, 6] {
        t.app.replay_follow_seek(start + bar * H).unwrap();
        assert_eq!(t.app.replay_export().unwrap(), full, "bar {bar}");
    }
    // In the review Disconnect leaves, and in a review of the opened file.
    t.app.replay_unfollow();
    t.app.replay_follow_seek(start + 2 * H).unwrap();
    assert_eq!(t.app.replay_export().unwrap(), full);
    t.app.replay_exit();
    t.app.replay_open(&full).unwrap();
    t.app.replay_review().unwrap();
    assert_eq!(t.app.replay_export().unwrap(), full);
    t.app.replay_follow_step(true).unwrap();
    assert_eq!(t.app.replay_export().unwrap(), full);
}

#[tokio::test(start_paused = true)]
async fn leaving_a_review_at_its_target_sends_one_change() {
    let t = setup();
    let start = agent_session(&t).await;
    t.app
        .replay_open(&t.agent.replay_export().unwrap())
        .unwrap();
    t.app.replay_review().unwrap();
    let mut rx = t.app.follow_events();
    t.app.replay_follow_seek(start + 8 * H).unwrap();
    assert!(status(&t).at_target);
    assert_eq!(drain(&mut rx), vec![FollowEvent::Changed]);
    // Nothing comes after the end of a review, ever.
    refused(
        t.app.replay_follow_step(true),
        "the shown cut is at the session's last bar; nothing comes after it",
    );
    t.app.replay_unfollow();
    assert_eq!(t.app.replay_follow_status(), None);
    assert_eq!(drain(&mut rx), vec![FollowEvent::Changed]);
}

#[tokio::test(start_paused = true)]
async fn a_pause_or_seek_that_changes_nothing_sends_nothing() {
    let t = setup();
    let start = agent_session(&t).await;
    t.app.replay_follow("a").await.unwrap();
    let mut rx = t.app.follow_events();
    t.app.replay_follow_pause(true).unwrap();
    assert_eq!(drain(&mut rx), vec![FollowEvent::Changed]);
    t.app.replay_follow_pause(true).unwrap();
    assert!(drain(&mut rx).is_empty(), "already paused");
    // Paused at the agent's cut, a seek there changes nothing; one elsewhere does.
    t.app.replay_follow_seek(start + 8 * H).unwrap();
    assert!(drain(&mut rx).is_empty(), "already there");
    t.app.replay_follow_seek(start + 2 * H).unwrap();
    assert_eq!(drain(&mut rx), vec![FollowEvent::Changed]);
    t.app.replay_follow_seek(start + 2 * H).unwrap();
    assert!(drain(&mut rx).is_empty());
    // A seek while playing pauses: that is a change, at the same cut too.
    t.app.replay_follow_pause(false).unwrap();
    assert_eq!(drain(&mut rx), vec![FollowEvent::Changed]);
    t.app.replay_follow_seek(start + 2 * H).unwrap();
    assert_eq!(drain(&mut rx), vec![FollowEvent::Changed]);
    assert!(status(&t).paused);
}

#[tokio::test(start_paused = true)]
async fn a_paused_follow_hears_of_every_row_that_moves_the_target() {
    let t = setup();
    t.begin().await;
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_pause(true).unwrap();
    let shown = t.app_state();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    for n in 1..=3 {
        t.step(1).await;
        assert_eq!(next(&mut rx).await, FollowEvent::Changed, "row {n}");
        assert_eq!(status(&t).behind, n);
        assert_eq!(t.app_state(), shown, "the shown state stays");
    }
    // A row that changes neither the state nor the status sends nothing.
    t.publish().await;
    let reads = t.reads();
    until("the row was read", || t.reads() > reads + 1).await;
    assert!(drain(&mut rx).is_empty());
}
