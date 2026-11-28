//! Session marks against the hand-written cases in `fixtures/marks.json`: the view at a
//! cut, the rules `check` applies before a mark is appended, and the ids the engine gives.

use sandchart_core::marks::{
    MAX_ACTIVE_DRAWINGS, MAX_ACTIVE_INDICATORS, MAX_MARKS, Mark, MarkBody, MarksView, ParamValue,
    Shape, check, check_all, next_id, view,
};
use sandchart_core::{Candle, Timeframe};
use serde::Deserialize;

#[derive(Deserialize)]
struct ViewCase {
    cut: i64,
    expect: serde_json::Value,
}

#[derive(Deserialize)]
struct Invalid {
    name: String,
    after: usize,
    next: Mark,
    error: String,
}

#[derive(Deserialize)]
struct Fixture {
    base: String,
    candles: Vec<[i64; 6]>,
    start: i64,
    cut: i64,
    session: Vec<Mark>,
    views: Vec<ViewCase>,
    invalid: Vec<Invalid>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/marks.json")).unwrap()
}

fn candles(f: &Fixture) -> Vec<Candle> {
    f.candles
        .iter()
        .map(|&[open_time, open, high, low, close, volume]| Candle {
            open_time,
            open,
            high,
            low,
            close,
            volume,
        })
        .collect()
}

fn base(f: &Fixture) -> Timeframe {
    Timeframe::from_code(&f.base).unwrap()
}

/// The error `check` gives for the fixture case `name`.
fn refused(name: &str) -> (String, String) {
    let f = fixture();
    let c = f.invalid.iter().find(|c| c.name == name).unwrap();
    let got = check(&f.session[..c.after], &c.next, base(&f), &candles(&f)).unwrap_err();
    (got, c.error.clone())
}

fn assert_refused(names: &[&str]) {
    for name in names {
        let (got, want) = refused(name);
        assert_eq!(got, want, "{name}");
    }
}

const H: i64 = 3_600_000;

fn draw(time: i64, n: usize) -> Mark {
    Mark {
        time,
        body: MarkBody::Draw {
            id: format!("d{n}"),
            shape: Shape::Level { p: 100 },
            label: None,
        },
    }
}

fn indicator(time: i64, n: usize, params: Vec<(String, ParamValue)>) -> Mark {
    Mark {
        time,
        body: MarkBody::IndicatorOn {
            id: format!("i{n}"),
            module: "builtin.sma".into(),
            params,
        },
    }
}

fn note(time: i64, text: String) -> Mark {
    Mark {
        time,
        body: MarkBody::Note { text },
    }
}

/// `check` of `next` after `marks` over the fixture's candles.
fn check_after(marks: &[Mark], next: &Mark) -> Result<(), String> {
    let f = fixture();
    check(marks, next, base(&f), &candles(&f))
}

#[test]
fn view_applies_marks_up_to_the_cut() {
    let f = fixture();
    assert!(f.views.len() >= 6);
    for v in &f.views {
        let got = serde_json::to_value(view(&f.session, v.cut)).unwrap();
        assert_eq!(got, v.expect, "view at {}", v.cut);
    }
    // The session itself is valid, mark by mark and as a file's list.
    for i in 0..f.session.len() {
        check(&f.session[..i], &f.session[i], base(&f), &candles(&f)).unwrap();
    }
    check_all(&f.session, base(&f), &candles(&f), f.start, f.cut).unwrap();
}

#[test]
fn erased_drawing_is_shown_before_its_erase() {
    let f = fixture();
    let ids = |cut: i64| -> Vec<String> {
        view(&f.session, cut)
            .drawings
            .into_iter()
            .map(|d| d.id)
            .collect()
    };
    // d1 is erased at 5h: it shows at 4h and up to the cut just before, not at 5h.
    assert_eq!(ids(4 * H), ["d1", "d2"]);
    assert_eq!(ids(5 * H - 1), ["d1", "d2"]);
    assert_eq!(ids(5 * H), ["d2", "d3"]);
}

#[test]
fn next_id_counts_made_not_active() {
    let f = fixture();
    assert_eq!(next_id(&[], false), "d1");
    assert_eq!(next_id(&[], true), "i1");
    // Three drawings were made and one erased; one indicator was switched on and off.
    assert_eq!(next_id(&f.session, false), "d4");
    assert_eq!(next_id(&f.session, true), "i2");
    assert_eq!(next_id(&f.session[..3], false), "d2");
    assert_eq!(next_id(&f.session[..3], true), "i2");
}

#[test]
fn check_refuses_an_unknown_id() {
    assert_refused(&[
        "unknown drawing",
        "erased drawing",
        "unknown indicator",
        "switched-off indicator",
    ]);
}

#[test]
fn check_refuses_id_reuse() {
    assert_refused(&["drawing id reuse", "indicator id reuse"]);
}

#[test]
fn check_refuses_a_31st_drawing() {
    let marks: Vec<Mark> = (1..=MAX_ACTIVE_DRAWINGS).map(|n| draw(3 * H, n)).collect();
    assert_eq!(
        check_after(&marks, &draw(3 * H, 31)).unwrap_err(),
        "at most 30 drawings at a time; erase one first"
    );
    // Erasing one makes room; the id still counts every drawing ever made.
    let mut erased = marks.clone();
    erased.push(Mark {
        time: 3 * H,
        body: MarkBody::Erase { id: "d7".into() },
    });
    check_after(&erased, &draw(3 * H, 31)).unwrap();
}

#[test]
fn check_refuses_a_6th_indicator() {
    let marks: Vec<Mark> = (1..=MAX_ACTIVE_INDICATORS)
        .map(|n| indicator(3 * H, n, vec![]))
        .collect();
    assert_eq!(
        check_after(&marks, &indicator(3 * H, 6, vec![])).unwrap_err(),
        "at most 5 indicators at a time; switch one off first"
    );
}

#[test]
fn check_refuses_an_empty_or_oversized_note() {
    assert_refused(&["empty note"]);
    assert_eq!(
        check_after(&[], &note(3 * H, "x".repeat(501))).unwrap_err(),
        "a note needs 1 to 500 bytes of text, not 501"
    );
    // Bytes, not characters: 250 two-byte letters are 500 bytes.
    check_after(&[], &note(3 * H, "é".repeat(250))).unwrap();
}

#[test]
fn check_refuses_an_oversized_label() {
    let labelled = |label: String| Mark {
        time: 3 * H,
        body: MarkBody::Draw {
            id: "d1".into(),
            shape: Shape::Level { p: 100 },
            label: Some(label),
        },
    };
    assert_eq!(
        check_after(&[], &labelled("x".repeat(41))).unwrap_err(),
        "a label needs 1 to 40 bytes, not 41"
    );
    check_after(&[], &labelled("x".repeat(40))).unwrap();
    check_after(&[], &labelled("x".into())).unwrap();
}

#[test]
fn check_refuses_an_empty_label() {
    let empty = Mark {
        time: 3 * H,
        body: MarkBody::Draw {
            id: "d1".into(),
            shape: Shape::Level { p: 100 },
            label: Some(String::new()),
        },
    };
    assert_eq!(
        check_after(&[], &empty).unwrap_err(),
        "a label needs 1 to 40 bytes, not 0"
    );
}

#[test]
fn check_refuses_a_parameter_given_twice() {
    let twice = indicator(
        3 * H,
        1,
        vec![
            ("period".into(), ParamValue::Int(20)),
            ("k".into(), ParamValue::Float(2.0)),
            ("period".into(), ParamValue::Int(30)),
        ],
    );
    assert_eq!(
        check_after(&[], &twice).unwrap_err(),
        "parameter \"period\" is given twice; give it once"
    );
}

#[test]
fn check_refuses_an_erase_that_names_an_indicator() {
    let on = indicator(3 * H, 1, vec![]);
    let erase = Mark {
        time: 3 * H,
        body: MarkBody::Erase { id: "i1".into() },
    };
    assert_eq!(
        check_after(&[on], &erase).unwrap_err(),
        "no drawing i1 to erase"
    );
}

#[test]
fn view_of_no_marks_is_empty() {
    assert_eq!(view(&[], 0), MarksView::default());
    assert_eq!(view(&[], i64::MAX), MarksView::default());
}

#[test]
fn check_refuses_an_anchor_after_the_marks_time() {
    assert_refused(&["anchor a after the mark", "anchor b after the mark"]);
}

#[test]
fn check_refuses_an_anchor_that_is_not_a_bars_open_time() {
    assert_refused(&[
        "anchor between open times",
        "anchor before the first candle",
    ]);
}

#[test]
fn check_refuses_a_non_finite_float_param() {
    for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let m = indicator(3 * H, 1, vec![("k".into(), ParamValue::Float(v))]);
        assert_eq!(
            check_after(&[], &m).unwrap_err(),
            format!("parameter \"k\" is {v}, not a finite number")
        );
    }
}

#[test]
fn check_refuses_the_2001st_mark() {
    let marks: Vec<Mark> = (0..MAX_MARKS).map(|_| note(3 * H, "x".into())).collect();
    assert_eq!(
        check_after(&marks, &note(3 * H, "x".into())).unwrap_err(),
        "a session holds at most 2000 marks"
    );
    check_after(&marks[1..], &note(3 * H, "x".into())).unwrap();
}

#[test]
fn check_refuses_a_level_price_outside_the_js_range() {
    assert_refused(&[
        "level above 2^53 - 1",
        "level below -(2^53 - 1)",
        "anchor price above 2^53 - 1",
    ]);
}

#[test]
fn check_refuses_a_mark_before_the_previous_one() {
    assert_refused(&["mark before the previous one"]);
}

#[test]
fn check_refuses_a_vertical_trend_and_an_empty_zone() {
    assert_refused(&["vertical trend", "empty zone"]);
}

#[test]
fn check_refuses_a_bad_module_id_or_parameters() {
    assert_refused(&[
        "empty module id",
        "empty parameter name",
        "integer parameter above 2^53 - 1",
        "integer parameter below -(2^53 - 1)",
    ]);
    let on = |module: String, params: Vec<(String, ParamValue)>| Mark {
        time: 3 * H,
        body: MarkBody::IndicatorOn {
            id: "i1".into(),
            module,
            params,
        },
    };
    assert_eq!(
        check_after(&[], &on("m".repeat(65), vec![])).unwrap_err(),
        "an indicator module id needs 1 to 64 bytes, not 65"
    );
    check_after(&[], &on("m".repeat(64), vec![])).unwrap();
    let params = |n: usize| {
        (0..n)
            .map(|i| (format!("p{i}"), ParamValue::Int(1)))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        check_after(&[], &on("builtin.sma".into(), params(17))).unwrap_err(),
        "an indicator takes at most 16 parameters, not 17"
    );
    check_after(&[], &on("builtin.sma".into(), params(16))).unwrap();
    let named = |name: String| vec![(name, ParamValue::Bool(true))];
    assert_eq!(
        check_after(&[], &on("builtin.sma".into(), named("n".repeat(33)))).unwrap_err(),
        "a parameter name needs 1 to 32 bytes, not 33"
    );
    check_after(&[], &on("builtin.sma".into(), named("n".repeat(32)))).unwrap();
}

#[test]
fn check_all_numbers_the_mark_that_breaks_a_rule() {
    let f = fixture();
    let (b, c) = (base(&f), candles(&f));
    let mut marks = f.session.clone();
    marks.push(Mark {
        time: 6 * H,
        body: MarkBody::Erase { id: "d1".into() },
    });
    assert_eq!(
        check_all(&marks, b, &c, f.start, f.cut).unwrap_err(),
        "mark 9: no drawing d1 to erase"
    );
    assert_eq!(
        check_all(&f.session, b, &c, f.start, 5 * H).unwrap_err(),
        "mark 7: time 21600000 is outside the replay (10800000..=18000000)"
    );
    assert_eq!(
        check_all(&f.session, b, &c, 4 * H, f.cut).unwrap_err(),
        "mark 1: time 10800000 is outside the replay (14400000..=25200000)"
    );
    let between = [note(3 * H + 1, "x".into())];
    assert_eq!(
        check_all(&between, b, &c, f.start, f.cut).unwrap_err(),
        "mark 1: time 10800001 is not the close time of a candle"
    );
}

#[test]
fn a_mark_reads_back_as_written() {
    let f = fixture();
    for m in &f.session {
        let text = serde_json::to_string(m).unwrap();
        assert_eq!(&serde_json::from_str::<Mark>(&text).unwrap(), m, "{text}");
    }
    // Integers and floats stay apart, so the engine converts them without loss.
    let on = serde_json::to_string(&f.session[2]).unwrap();
    assert!(
        on.contains(r#""params":[["period",20],["k",2.0],["source","close"],["fill",true]]"#),
        "{on}"
    );
}
