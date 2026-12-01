//! Order execution (`orders::Book`) on hand-built 1-minute candles, price and quantity
//! scale 0 unless a test says otherwise. Every expected value is worked out by hand in the
//! comment next to it.

use sandchart_core::orders::{
    Account, Book, CancelReason, NewOrder, OrderSide, OrderType, Outcome, TakeEdit,
};
use sandchart_core::replay::ExitReason;
use sandchart_core::{Candle, JS_SAFE_MAX, Side, Timeframe};

const MIN: i64 = 60_000;

/// Candle `i` opens at `i` minutes.
fn c(i: i64, open: i64, high: i64, low: i64, close: i64) -> Candle {
    Candle {
        open_time: i * MIN,
        open,
        high,
        low,
        close,
        volume: 1,
    }
}

/// Close time of candle `i`: the cut a command at that candle carries.
fn t(i: i64) -> i64 {
    (i + 1) * MIN
}

fn book(balance: i64, fee_ppm: u32) -> Book {
    Book::new(Timeframe::M1, Account { balance, fee_ppm }, 0, 0)
}

fn market(side: OrderSide, qty: i64, stop: Option<i64>, take: Option<i64>) -> NewOrder {
    NewOrder {
        side,
        kind: OrderType::Market,
        qty,
        price: None,
        stop,
        take,
    }
}

fn limit(side: OrderSide, qty: i64, price: i64, stop: Option<i64>, take: Option<i64>) -> NewOrder {
    NewOrder {
        side,
        kind: OrderType::Limit,
        qty,
        price: Some(price),
        stop,
        take,
    }
}

use OrderSide::{Buy, Sell};

/// Buy 1 at 77 200 stop 76 000, then a limit 1 at 76 300 fills on the next candle.
fn owner_book() -> Book {
    let mut b = book(1_000_000, 0);
    assert_eq!(
        b.place(t(0), 77_200, market(Buy, 1, Some(76_000), None)),
        Ok(1)
    );
    assert_eq!(
        b.place(t(0), 77_200, limit(Buy, 1, 76_300, None, None)),
        Ok(2)
    );
    // Low 76 200 reaches the limit (fills at min(76 300, open 77 000) = 76 300), not the stop.
    b.on_candle(&c(1, 77_000, 77_100, 76_200, 76_900));
    b
}

#[test]
fn owner_example_one_r() {
    let out = owner_book().finish(76_900);
    let pos = out.position.expect("position open");
    // Average (77 200 + 76 300) / 2 = 76 750; risk 153 500 − 2 × 76 000 = 1 500.
    assert_eq!(pos.qty, 2);
    assert_eq!(pos.avg_entry, 76_750);
    assert_eq!(pos.risk, 1_500);
    // Marked at 76 900: 2 × 76 900 − 153 500 = 300.
    assert_eq!(pos.unrealized, 300);
    assert_eq!(out.trades.len(), 1);
    let tr = &out.trades[0];
    assert_eq!(tr.reason, ExitReason::Open);
    assert_eq!(tr.entry_price, 76_750);
    assert_eq!(tr.initial_stop, 76_000);
    assert_eq!(tr.risk, 1_500);
    assert_eq!(tr.qty, 2);
    assert_eq!(tr.fills.len(), 2);
    assert_eq!((tr.fills[0].time, tr.fills[0].fill_time), (0, MIN));
    assert_eq!((tr.fills[1].time, tr.fills[1].fill_time), (MIN, 2 * MIN));
    assert_eq!(tr.fills[1].price, 76_300);
    assert_eq!(tr.pnl, 300);
    assert_eq!(tr.r, 0.2);
    assert_eq!(tr.exit_price, None);
    assert!(out.orders.is_empty());
}

#[test]
fn stop_to_breakeven_keeps_one_r() {
    let mut b = owner_book();
    // Stop to the average 76 750 (< close 76 900): risk now 0, 1R stays 1 500.
    b.protect(t(1), 76_900, Some(76_750), TakeEdit::Keep)
        .unwrap();
    // Low 76 700 reaches 76 750; exit at min(76 750, open 76 900) = 76 750.
    b.on_candle(&c(2, 76_900, 77_000, 76_700, 76_800));
    let out = b.finish(76_800);
    assert!(out.position.is_none());
    let tr = &out.trades[0];
    assert_eq!(tr.reason, ExitReason::Stop);
    assert_eq!(tr.stop, 76_750);
    assert_eq!(tr.initial_stop, 76_000);
    assert_eq!(tr.risk, 1_500);
    assert_eq!(tr.exit_price, Some(76_750));
    assert_eq!(tr.pnl, 0);
    assert_eq!(tr.r, 0.0);
}

#[test]
fn limit_waits_for_next_candle() {
    let mut b = book(1_000_000, 0);
    let placed_at = c(0, 100, 105, 90, 100);
    assert_eq!(b.place(t(0), 100, limit(Buy, 1, 95, Some(80), None)), Ok(1));
    // The candle the order was given at reaches 95, but it was already seen.
    b.on_candle(&placed_at);
    // The next one does not reach it (low 96).
    b.on_candle(&c(1, 100, 102, 96, 99));
    // The one after does: fills at min(95, open 98) = 95.
    b.on_candle(&c(2, 98, 99, 94, 97));
    let out = b.finish(97);
    let tr = &out.trades[0];
    assert_eq!(tr.fills.len(), 1);
    assert_eq!(tr.fills[0].time, 2 * MIN);
    assert_eq!(tr.entry_price, 95);
    assert!(out.orders.is_empty());
}

#[test]
fn limit_not_filled_stays_pending() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, limit(Buy, 1, 95, Some(80), Some(130)))
        .unwrap();
    b.on_candle(&c(1, 100, 102, 96, 99));
    let out = b.finish(99);
    assert!(out.trades.is_empty());
    assert_eq!(out.orders.len(), 1);
    let o = &out.orders[0];
    assert_eq!(
        (o.id, o.side, o.qty, o.price, o.stop, o.take, o.placed),
        (1, Buy, 1, 95, Some(80), Some(130), t(0))
    );
}

#[test]
fn gap_through_limit_and_stop() {
    let mut b = book(1_000_000, 1_000);
    b.place(t(0), 77_400, limit(Buy, 2, 77_000, Some(76_000), None))
        .unwrap();
    // Opens at 75 500: below the limit and the stop. Entry min(77 000, 75 500) = 75 500,
    // then the stop on the same candle at min(76 000, 75 500) = 75 500.
    b.on_candle(&c(1, 75_500, 75_800, 75_000, 75_600));
    let out = b.finish(75_600);
    let tr = &out.trades[0];
    assert_eq!(tr.reason, ExitReason::Stop);
    assert_eq!(tr.entry_price, 75_500);
    assert_eq!(tr.exit_price, Some(75_500));
    // Risk at the fill is 2 × (75 500 − 76 000) < 0, so 1R comes from the limit price:
    // 2 × (77 000 − 76 000) = 2 000.
    assert_eq!(tr.risk, 2_000);
    // Fees 2 × 75 500 × 0.001 = 151 per fill, 302 in all; P&L −302.
    assert_eq!(tr.fees, 302);
    assert_eq!(tr.pnl, -302);
    assert_eq!(tr.r, -302.0 / 2_000.0);
    assert!(tr.r.is_finite());
    assert_eq!(out.cash, 1_000_000 - 302);
}

#[test]
fn marketable_add_with_stop_in_profit_keeps_one_r() {
    let mut b = book(1_000_000, 0);
    // Long 1 at 100, stop 90: 1R = 10.
    b.place(t(0), 100, market(Buy, 1, Some(90), None)).unwrap();
    b.on_candle(&c(1, 104, 106, 104, 105));
    // Stop into profit at 103 (< close 105), then a buy limit far above the market.
    b.protect(t(1), 105, Some(103), TakeEdit::Keep).unwrap();
    b.place(t(1), 105, limit(Buy, 3, 200, None, None)).unwrap();
    // Fills at the open 104, above the stop: risk (100 + 312) − 4 × 103 = 0 is real, not a
    // gap through the stop, so the limit price does not count and 1R stays 10.
    b.on_candle(&c(2, 104, 105, 104, 105));
    let out = b.finish(105);
    let pos = out.position.expect("still open");
    assert_eq!(pos.qty, 4);
    assert_eq!(pos.avg_entry, 103);
    assert_eq!(pos.risk, 10);
    assert_eq!(out.trades[0].risk, 10);
}

#[test]
fn add_and_take_same_candle_take_waits() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, market(Buy, 1, Some(90), Some(110)))
        .unwrap();
    b.place(t(0), 100, limit(Buy, 1, 98, None, None)).unwrap();
    // Add at 98 and the take 110 both touched: the add fills, the take waits.
    b.on_candle(&c(1, 100, 111, 97, 105));
    // Take at max(110, open 105) = 110.
    b.on_candle(&c(2, 105, 112, 104, 108));
    let out = b.finish(108);
    let tr = &out.trades[0];
    assert_eq!(tr.reason, ExitReason::Take);
    assert_eq!(tr.exit_time, Some(2 * MIN));
    assert_eq!(tr.exit_fill_time, Some(3 * MIN));
    assert_eq!(tr.exit_price, Some(110));
    assert_eq!(tr.entry_price, 99);
    assert_eq!(tr.qty, 2);
    // 1R: 198 − 2 × 90 = 18. P&L 2 × 110 − 198 = 22.
    assert_eq!(tr.risk, 18);
    assert_eq!(tr.pnl, 22);
    assert_eq!(tr.r, 22.0 / 18.0);
    assert!(!tr.ambiguous);
}

#[test]
fn stop_and_take_same_candle_is_ambiguous_stop() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, market(Buy, 1, Some(90), Some(110)))
        .unwrap();
    b.on_candle(&c(1, 100, 115, 85, 100));
    let tr = &b.finish(100).trades[0];
    assert_eq!(tr.reason, ExitReason::Stop);
    assert!(tr.ambiguous);
    assert_eq!(tr.exit_price, Some(90));
    assert_eq!(tr.r, -1.0);
}

#[test]
fn stop_and_sell_limit_same_candle_is_ambiguous_stop() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, market(Buy, 2, Some(90), None)).unwrap();
    b.place(t(0), 100, limit(Sell, 1, 108, None, None)).unwrap();
    b.on_candle(&c(1, 100, 109, 89, 100));
    let out = b.finish(100);
    let tr = &out.trades[0];
    assert_eq!(tr.reason, ExitReason::Stop);
    assert!(tr.ambiguous);
    assert_eq!(tr.fills.len(), 2);
    assert_eq!(out.cancelled.len(), 1);
}

#[test]
fn gap_fills_at_open() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, limit(Buy, 1, 95, Some(80), None))
        .unwrap();
    // Opens at 93, below the limit: fills at 93. Risk 93 − 80 = 13 > 0, taken as is.
    b.on_candle(&c(1, 93, 96, 92, 94));
    // Opens at 75, below the stop: exits at 75.
    b.on_candle(&c(2, 75, 78, 70, 77));
    let tr = &b.finish(77).trades[0];
    assert_eq!(tr.entry_price, 93);
    assert_eq!(tr.exit_price, Some(75));
    assert_eq!(tr.risk, 13);
    assert_eq!(tr.pnl, -18);
    assert_eq!(tr.r, -18.0 / 13.0);
}

#[test]
fn gap_fills_take_at_open() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, market(Buy, 1, Some(90), Some(110)))
        .unwrap();
    // Opens at 120, above the take: exits at 120.
    b.on_candle(&c(1, 120, 125, 118, 121));
    let tr = &b.finish(121).trades[0];
    assert_eq!(tr.reason, ExitReason::Take);
    assert_eq!(tr.exit_price, Some(120));
    assert_eq!(tr.r, 2.0);
}

#[test]
fn partial_close_by_sell_limit() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, market(Buy, 3, Some(90), None)).unwrap();
    b.place(t(0), 100, limit(Sell, 1, 105, None, None)).unwrap();
    // Sell 1 at max(105, open 101) = 105: realized 105 − 100 = 5.
    b.on_candle(&c(1, 101, 106, 100, 104));
    let out = b.finish(104);
    assert_eq!(out.cash, 1_000_000 + 5);
    let pos = out.position.expect("still open");
    assert_eq!(pos.qty, 2);
    assert_eq!(pos.avg_entry, 100);
    // 2 × (104 − 100) = 8.
    assert_eq!(pos.unrealized, 8);
    assert_eq!(pos.risk, 30);
    let tr = &out.trades[0];
    assert_eq!(tr.reason, ExitReason::Open);
    assert_eq!(tr.qty, 3);
    assert_eq!(tr.pnl, 13);
    assert_eq!(tr.r, 13.0 / 30.0);
    // Free: 1 000 005 − 200 still in the position.
    assert_eq!(out.free, 1_000_005 - 200);
}

#[test]
fn sell_limit_larger_than_position_closes_the_rest() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, market(Buy, 2, Some(90), None)).unwrap();
    b.place(t(0), 100, limit(Sell, 5, 105, None, None)).unwrap();
    b.on_candle(&c(1, 101, 106, 100, 104));
    let out = b.finish(104);
    assert!(out.position.is_none());
    let tr = &out.trades[0];
    assert_eq!(tr.reason, ExitReason::Manual);
    assert_eq!(tr.fills[1].qty, 2);
    assert_eq!(tr.pnl, 10);
    assert!(out.orders.is_empty());
}

#[test]
fn flat_cancels_pending() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, market(Buy, 1, Some(90), None)).unwrap();
    b.place(t(0), 100, limit(Sell, 1, 120, None, None)).unwrap();
    // Stop on candle 1: the sell limit is cancelled at that candle's close.
    b.on_candle(&c(1, 100, 101, 89, 95));
    let out = b.finish(95);
    assert!(out.orders.is_empty());
    assert_eq!(out.cancelled.len(), 1);
    let x = &out.cancelled[0];
    assert_eq!(
        (x.id, x.time, x.reason),
        (2, t(1), CancelReason::PositionClosed)
    );

    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, market(Buy, 1, Some(90), None)).unwrap();
    b.place(t(0), 100, limit(Buy, 1, 95, None, None)).unwrap();
    b.on_candle(&c(1, 100, 104, 99, 103));
    b.close_all(t(1), 103).unwrap();
    let out = b.finish(103);
    assert_eq!(out.trades[0].reason, ExitReason::Manual);
    assert_eq!(out.trades[0].exit_price, Some(103));
    assert_eq!(out.cancelled.len(), 1);
    let x = &out.cancelled[0];
    assert_eq!(
        (x.id, x.time, x.reason),
        (2, t(1), CancelReason::PositionClosed)
    );
}

#[test]
fn protect_cancels_limits_below_stop() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, market(Buy, 1, Some(90), None)).unwrap();
    b.place(t(0), 100, limit(Buy, 1, 95, None, None)).unwrap();
    b.place(t(0), 100, limit(Buy, 1, 97, None, None)).unwrap();
    b.protect(t(0), 100, Some(95), TakeEdit::Keep).unwrap();
    let out = b.finish(100);
    assert_eq!(out.cancelled.len(), 1);
    let x = &out.cancelled[0];
    assert_eq!((x.id, x.time, x.reason), (2, t(0), CancelReason::BelowStop));
    assert_eq!(out.orders.len(), 1);
    assert_eq!(out.orders[0].id, 3);

    // A fill that opens with a stop above another pending buy limit cancels it too.
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, limit(Buy, 1, 100, Some(96), None))
        .unwrap();
    b.place(t(0), 100, limit(Buy, 1, 95, Some(80), None))
        .unwrap();
    // Low 94 reaches both limits; the first opens with stop 96, which cancels the one at 95
    // before it can fill; then the stop at 96 exits.
    b.on_candle(&c(1, 100, 101, 94, 95));
    let out = b.finish(95);
    let tr = &out.trades[0];
    assert_eq!(tr.fills.len(), 2);
    assert_eq!(tr.qty, 1);
    assert_eq!(tr.reason, ExitReason::Stop);
    assert_eq!(tr.pnl, -4);
    assert_eq!(out.cancelled.len(), 1);
    let x = &out.cancelled[0];
    assert_eq!((x.id, x.time, x.reason), (2, t(1), CancelReason::BelowStop));
}

#[test]
fn protect_checks_levels_against_the_close() {
    let mut b = book(1_000_000, 0);
    assert!(b.protect(t(0), 100, Some(95), TakeEdit::Keep).is_err());
    b.place(t(0), 100, market(Buy, 1, Some(90), Some(110)))
        .unwrap();
    assert!(b.protect(t(0), 100, None, TakeEdit::Keep).is_err());
    assert!(b.protect(t(0), 100, Some(100), TakeEdit::Keep).is_err());
    assert!(b.protect(t(0), 100, None, TakeEdit::Set(100)).is_err());
    b.protect(t(0), 100, None, TakeEdit::Clear).unwrap();
    b.protect(t(0), 100, Some(92), TakeEdit::Keep).unwrap();
    let pos = b.finish(100).position.unwrap();
    assert_eq!((pos.stop, pos.take), (92, None));
}

#[test]
fn buy_limit_below_stop_refused() {
    let mut b = book(1_000_000, 0);
    // Flat: the order's own stop must be below its price.
    assert!(
        b.place(t(0), 100, limit(Buy, 1, 95, Some(95), None))
            .is_err()
    );
    b.place(t(0), 100, market(Buy, 1, Some(90), None)).unwrap();
    assert!(b.place(t(0), 100, limit(Buy, 1, 90, None, None)).is_err());
    assert!(b.place(t(0), 100, limit(Buy, 1, 89, None, None)).is_err());
    assert_eq!(b.place(t(0), 100, limit(Buy, 1, 91, None, None)), Ok(2));
}

#[test]
fn market_reduce_too_large_refused() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, market(Buy, 2, Some(90), None)).unwrap();
    assert!(b.place(t(0), 100, market(Sell, 3, None, None)).is_err());
    b.on_candle(&c(1, 100, 104, 99, 103));
    assert_eq!(b.place(t(1), 103, market(Sell, 2, None, None)), Ok(2));
    let out = b.finish(103);
    assert!(out.position.is_none());
    let tr = &out.trades[0];
    assert_eq!(tr.reason, ExitReason::Manual);
    assert_eq!(tr.exit_price, Some(103));
    assert_eq!(tr.pnl, 6);
}

#[test]
fn stop_required_when_flat() {
    let mut b = book(1_000_000, 0);
    assert!(b.place(t(0), 100, market(Buy, 1, None, None)).is_err());
    assert!(b.place(t(0), 100, market(Buy, 1, Some(100), None)).is_err());
    assert!(
        b.place(t(0), 100, market(Buy, 1, Some(90), Some(100)))
            .is_err()
    );
    assert!(b.place(t(0), 100, market(Buy, 0, Some(90), None)).is_err());
    assert!(b.place(t(0), 100, limit(Buy, 1, 95, None, None)).is_err());
    // A market order has no price, a limit needs one.
    let mut m = market(Buy, 1, Some(90), None);
    m.price = Some(100);
    assert!(b.place(t(0), 100, m).is_err());
    let mut l = limit(Buy, 1, 95, Some(90), None);
    l.price = None;
    assert!(b.place(t(0), 100, l).is_err());
    assert_eq!(b.place(t(0), 100, market(Buy, 1, Some(90), None)), Ok(1));
    // Into an open position: no stop or take.
    assert!(b.place(t(0), 100, market(Buy, 1, Some(80), None)).is_err());
    assert!(
        b.place(t(0), 100, limit(Sell, 1, 120, None, Some(130)))
            .is_err()
    );
}

/// A market fill is dated by the candle that closes at its time: the last one checked, even
/// off the base grid (as the candles of a session may be), else the grid's bucket.
#[test]
fn market_fill_dates_by_the_checked_candle() {
    let mut b = book(1_000_000, 0);
    // A 1m candle that opens 10 s after a minute boundary closes at 70 s.
    let off = Candle {
        open_time: 10_000,
        ..c(0, 100, 101, 99, 100)
    };
    b.on_candle(&off);
    b.place(70_000, 100, market(Buy, 1, Some(90), None))
        .unwrap();
    // No candle closes at 180 s here: the bucket 120 s..180 s.
    b.close_all(180_000, 100).unwrap();
    let fills = &b.finish(100).trades[0].fills;
    assert_eq!((fills[0].time, fills[0].fill_time), (10_000, 70_000));
    assert_eq!((fills[1].time, fills[1].fill_time), (120_000, 180_000));
}

/// A price, stop or take at or below 0 is refused: it would credit fees and break R.
#[test]
fn prices_at_or_below_zero_refused() {
    let mut b = book(1_000_000, 0);
    let err = |r: Result<u32, String>| r.unwrap_err();
    // A short at 10 with its take at 0.
    assert_eq!(
        err(b.place(t(0), 10, market(Sell, 1, Some(20), Some(0)))),
        "the take must be above 0, not 0"
    );
    assert_eq!(
        err(b.place(t(0), 10, limit(Buy, 1, -1, Some(-5), None))),
        "the price must be above 0, not -1"
    );
    // A market order fills at the close, which must be above 0 too.
    assert_eq!(
        err(b.place(t(0), 0, market(Buy, 1, Some(-5), None))),
        "the stop must be above 0, not -5"
    );
    assert_eq!(
        err(b.place(t(0), 0, market(Buy, 1, Some(5), None))),
        "the price must be above 0, not 0"
    );
    assert_eq!(b.place(t(0), 10, limit(Buy, 1, 9, Some(5), None)), Ok(1));
    assert_eq!(
        b.modify(t(0), 10, 1, Some(0), None).unwrap_err(),
        "the price must be above 0, not 0"
    );
    b.place(t(0), 10, market(Buy, 1, Some(5), None)).unwrap();
    assert_eq!(
        b.protect(t(0), 10, Some(0), TakeEdit::Keep).unwrap_err(),
        "the stop must be above 0, not 0"
    );
}

#[test]
fn flat_orders_stay_on_one_side() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, limit(Buy, 1, 95, Some(90), None))
        .unwrap();
    assert!(
        b.place(t(0), 100, limit(Sell, 1, 105, Some(110), None))
            .is_err()
    );
    assert!(
        b.place(t(0), 100, market(Sell, 1, Some(110), None))
            .is_err()
    );
}

#[test]
fn fees_in_pnl_not_in_risk() {
    let mut b = book(1_000_000, 1_000);
    b.place(t(0), 1_000, market(Buy, 10, Some(900), None))
        .unwrap();
    b.on_candle(&c(1, 1_000, 1_120, 990, 1_100));
    b.close_all(t(1), 1_100).unwrap();
    let out = b.finish(1_100);
    let tr = &out.trades[0];
    // Fees 10 × 1 000 × 0.001 = 10 and 10 × 1 100 × 0.001 = 11.
    assert_eq!(tr.fills[0].fee, 10);
    assert_eq!(tr.fills[1].fee, 11);
    assert_eq!(tr.fees, 21);
    assert_eq!(tr.risk, 1_000);
    // 10 × 100 − 21 = 979.
    assert_eq!(tr.pnl, 979);
    assert_eq!(tr.r, 0.979);
    assert_eq!(out.cash, 1_000_979);
    assert_eq!(out.free, 1_000_979);
}

#[test]
fn single_fill_no_fee_matches_legacy_r() {
    let mut b = book(1_000_000_000, 0);
    b.place(t(0), 77_213, market(Buy, 13, Some(76_111), Some(79_001)))
        .unwrap();
    b.on_candle(&c(1, 77_300, 79_500, 77_000, 79_200));
    let tr = &b.finish(79_200).trades[0];
    assert_eq!(tr.reason, ExitReason::Take);
    let legacy = (79_001 - 77_213) as f64 / (77_213 - 76_111) as f64;
    assert_eq!(tr.r, legacy);
}

#[test]
fn short_mirrors_long() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 77_200, market(Sell, 1, Some(78_400), None))
        .unwrap();
    b.place(t(0), 77_200, limit(Sell, 1, 78_100, None, None))
        .unwrap();
    // High 78 200 reaches the sell limit (max(78 100, open 77 400) = 78 100), not the stop.
    b.on_candle(&c(1, 77_400, 78_200, 77_300, 78_000));
    // Opens at 78 300, high 78 500 reaches the stop: exit at max(78 400, 78 300) = 78 400.
    b.on_candle(&c(2, 78_300, 78_500, 78_250, 78_450));
    let out = b.finish(78_450);
    let tr = &out.trades[0];
    assert_eq!(tr.side, Side::Short);
    assert_eq!(tr.reason, ExitReason::Stop);
    // Average 77 650; risk 2 × 78 400 − 155 300 = 1 500.
    assert_eq!(tr.entry_price, 77_650);
    assert_eq!(tr.risk, 1_500);
    // 155 300 − 2 × 78 400 = −1 500.
    assert_eq!(tr.pnl, -1_500);
    assert_eq!(tr.r, -1.0);
    assert_eq!(tr.fills[2].side, Buy);

    // Short take and a buy limit below the short's stop are refused like the long mirror.
    let mut b = book(1_000_000, 0);
    assert!(b.place(t(0), 100, market(Sell, 1, Some(90), None)).is_err());
    b.place(t(0), 100, market(Sell, 1, Some(110), Some(80)))
        .unwrap();
    assert!(b.place(t(0), 100, limit(Sell, 1, 110, None, None)).is_err());
    b.on_candle(&c(1, 75, 76, 70, 72));
    let tr = &b.finish(72).trades[0];
    assert_eq!(tr.reason, ExitReason::Take);
    // Opens below the take: exit at the open 75; (100 − 75) / 10 = 2.5.
    assert_eq!(tr.exit_price, Some(75));
    assert_eq!(tr.r, 2.5);
}

#[test]
fn value_overflow_refused() {
    let mut b = book(1_000_000, 0);
    // 2^40 × 2^20 = 2^60 price ticks of notional.
    let err = b
        .place(
            t(0),
            1 << 20,
            market(Buy, 1 << 40, Some((1 << 20) - 1), None),
        )
        .unwrap_err();
    assert!(err.contains("2^53"), "{err}");
    assert!(
        b.place(t(0), 100, market(Buy, JS_SAFE_MAX + 1, Some(90), None))
            .is_err()
    );
    assert!(
        b.place(t(0), 100, limit(Buy, 1, JS_SAFE_MAX + 1, Some(90), None))
            .is_err()
    );
    assert!(
        b.place(t(0), 100, market(Buy, 1, Some(-JS_SAFE_MAX - 1), None))
            .is_err()
    );
    // Many limits that fit alone but not together.
    b.place(t(0), 1 << 20, limit(Buy, 1 << 32, 1 << 20, Some(1), None))
        .unwrap();
    let err = b
        .place(t(0), 1 << 20, limit(Buy, 1 << 32, 1 << 20, Some(1), None))
        .unwrap_err();
    assert!(err.contains("2^53"), "{err}");
    // Nothing was filled or reserved by the refused orders.
    let out = b.finish(1 << 20);
    assert!(out.trades.is_empty());
    assert_eq!(out.orders.len(), 1);
}

#[test]
fn free_counts_reserves() {
    let mut b = book(100_000, 1_000);
    assert_eq!(b.free(), 100_000);
    b.place(t(0), 1_000, market(Buy, 10, Some(900), None))
        .unwrap();
    // 100 000 − fee 10 − cost 10 000.
    assert_eq!(b.free(), 89_990);
    b.place(t(0), 1_000, limit(Buy, 5, 950, None, None))
        .unwrap();
    b.place(t(0), 1_000, limit(Sell, 2, 1_200, None, None))
        .unwrap();
    // The add reserves 5 × 950 + 4.75 fee = 4 754.75; the reduce nothing.
    // 89 990 − 4 754.75 = 85 235.25, rounded down.
    assert_eq!(b.free(), 85_235);
    b.cancel(t(0), 2).unwrap();
    assert_eq!(b.free(), 89_990);
    assert!(b.cancel(t(0), 2).is_err());

    // Quantity scale 3: 1.500 units at 1 000 cost 1 500 price ticks.
    let mut b = Book::new(
        Timeframe::M1,
        Account {
            balance: 100_000,
            fee_ppm: 0,
        },
        2,
        3,
    );
    b.place(t(0), 1_000, market(Buy, 1_500, Some(900), None))
        .unwrap();
    assert_eq!(b.free(), 98_500);
    // A short locks its notional the same way.
    let mut b = book(100_000, 0);
    b.place(t(0), 1_000, market(Sell, 10, Some(1_100), None))
        .unwrap();
    assert_eq!(b.free(), 90_000);
}

#[test]
fn modify_moves_a_pending_limit() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, market(Buy, 1, Some(90), None)).unwrap();
    b.place(t(0), 100, limit(Buy, 1, 95, None, None)).unwrap();
    assert!(b.modify(t(0), 100, 2, Some(90), None).is_err());
    assert!(b.modify(t(0), 100, 2, None, Some(0)).is_err());
    assert!(b.modify(t(0), 100, 2, None, None).is_err());
    assert!(b.modify(t(0), 100, 7, Some(96), None).is_err());
    b.modify(t(0), 100, 2, Some(96), Some(3)).unwrap();
    let out = b.finish(100);
    assert_eq!((out.orders[0].price, out.orders[0].qty), (96, 3));
}

#[test]
fn outcome_json_is_camel_case() {
    let mut b = book(1_000_000, 0);
    b.place(t(0), 100, market(Buy, 1, Some(90), None)).unwrap();
    let out: Outcome = b.finish(100);
    let v = serde_json::to_value(&out.trades[0]).unwrap();
    assert!(v.get("entryFillTime").is_some());
    assert!(v["take"].is_null());
    assert_eq!(v["fills"][0]["side"], "buy");
    assert_eq!(v["fills"][0]["fillTime"], t(0));
    let a: Account = serde_json::from_str(r#"{"balance":5,"feePpm":1000}"#).unwrap();
    assert_eq!(a.fee_ppm, 1_000);
    assert!(serde_json::from_str::<Account>(r#"{"balance":5,"feePpm":1,"x":1}"#).is_err());
}
