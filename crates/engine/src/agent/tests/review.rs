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
    t.app.replay_follow_seek(start).unwrap();
    seen.insert(0, t.app_state());
    t.app.replay_follow_speed(Some(10)).unwrap();
    t.app.replay_follow_pause(false).unwrap();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    while seen.len() < 12 {
        assert_eq!(next(&mut rx).await, FollowEvent::Changed);
        let st = t.app_state();
        seen.insert((st.cut - start) / H, st);
    }
    assert_eq!(seen[&11], first, "the last bar is the agent's state");
    t.assert_same();

    // Before the level, with it, inside the trade, before the SMA, after the erase, after
    // the close, at the start: each exactly as the live viewer saw it.
    for bar in [6, 1, 3, 11, 8, 4, 0, 10, 5, 2, 9, 7] {
        t.app.replay_follow_seek(start + bar * H).unwrap();
        assert_eq!(t.app_state(), seen[&bar], "bar {bar}");
    }
    let at = |bar: i64| &seen[&bar];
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
