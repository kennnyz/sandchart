//! Order execution for replay: market and limit orders netted into one position with an
//! average entry, one stop and an optional take, results in R and in quote money.
//!
//! [`Book`] is the running state. The caller feeds it base candles in time order with
//! [`Book::on_candle`] and gives commands at the close of a candle ([`Book::place`],
//! [`Book::cancel`], [`Book::modify`], [`Book::protect`], [`Book::close_all`]); a command
//! at a time comes after the check of the candle that closes at that time.
//!
//! Prices and quantities are integer ticks. Money is kept exact in `i128` "micro-value"
//! units: one quantity tick × one price tick × 10^6 (the 10^6 holds fees in ppm without
//! rounding). Money leaving the book is `i64` in quote price ticks, rounded half away from
//! zero. Spot only: no leverage, so [`Book::free`] is cash minus what the position and the
//! pending orders lock; the book never refuses on funds (the engine does).

use serde::{Deserialize, Serialize};

use crate::decimal::JS_SAFE_MAX;
use crate::model::Candle;
use crate::position::Side;
use crate::timeframe::Timeframe;

/// Fees are in parts per million; money keeps this factor so a fee is exact.
const PPM: i128 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderSide {
    Buy,
    Sell,
}

impl OrderSide {
    fn of(side: Side) -> OrderSide {
        match side {
            Side::Long => OrderSide::Buy,
            Side::Short => OrderSide::Sell,
        }
    }

    /// The position an order of this side opens.
    pub fn opens(self) -> Side {
        match self {
            OrderSide::Buy => Side::Long,
            OrderSide::Sell => Side::Short,
        }
    }

    fn other(self) -> OrderSide {
        match self {
            OrderSide::Buy => OrderSide::Sell,
            OrderSide::Sell => OrderSide::Buy,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderType {
    Market,
    Limit,
}

/// Largest fee: 10 % of a fill's value.
pub const MAX_FEE_PPM: u32 = 100_000;

/// Session money settings. `balance` in quote price ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Account {
    pub balance: i64,
    /// Fee of every fill, in parts per million of its value (0.1 % = 1 000).
    pub fee_ppm: u32,
}

impl Account {
    /// A balance above 0 and at most 2^53 - 1, a fee of at most [`MAX_FEE_PPM`].
    pub fn check(&self) -> Result<(), String> {
        if self.balance <= 0 {
            return Err(format!(
                "the account balance must be above 0, not {}",
                self.balance
            ));
        }
        if self.balance > JS_SAFE_MAX {
            return Err(format!(
                "the account balance {} is above 2^53 - 1",
                self.balance
            ));
        }
        if self.fee_ppm > MAX_FEE_PPM {
            return Err(format!(
                "the account fee {} ppm is above {MAX_FEE_PPM} ppm (10 %)",
                self.fee_ppm
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitReason {
    Take,
    Stop,
    Manual,
    /// Still open at the cut.
    Open,
    /// Still open when the replay caught up with real time, where the backtest ends
    /// (ADR 0008, decision 9). Like an open trade it has no exit and does not count in the
    /// statistics.
    Unfinished,
}

impl ExitReason {
    /// Take, stop or manual: the trade has an exit and counts in the statistics.
    pub fn is_closed(self) -> bool {
        !matches!(self, ExitReason::Open | ExitReason::Unfinished)
    }
}

/// One execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fill {
    /// Open time of the base candle it filled on.
    pub time: i64,
    /// Close time of that candle: when the fill is known.
    pub fill_time: i64,
    pub side: OrderSide,
    pub qty: i64,
    pub price: i64,
    /// In quote price ticks.
    pub fee: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CancelReason {
    /// The position went flat.
    PositionClosed,
    /// The stop reached the price of a limit that adds to the position.
    BelowStop,
}

/// A pending order the book cancelled by itself (not one the user cancelled).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cancelled {
    pub id: u32,
    /// The command time, or the close time of the candle that caused it.
    pub time: i64,
    pub reason: CancelReason,
}

/// A limit order waiting to fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingOrder {
    pub id: u32,
    pub side: OrderSide,
    pub qty: i64,
    pub price: i64,
    /// Stop and take of an order given while flat: they become the position's when it opens
    /// it, and are dropped when it fills as an add.
    pub stop: Option<i64>,
    pub take: Option<i64>,
    /// The time it was given; it is checked from the candle that opens then.
    pub placed: i64,
}

/// The open position at the end. Money in quote price ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PositionView {
    pub side: Side,
    pub qty: i64,
    pub avg_entry: i64,
    pub stop: i64,
    pub take: Option<i64>,
    /// 1R so far: the largest risk the position held.
    pub risk: i64,
    /// Remaining quantity marked to the close given to [`Book::finish`], before fees.
    pub unrealized: i64,
}

/// One trade: from flat to flat. Money in quote price ticks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trade {
    pub side: Side,
    /// Open and close time of the candle of the first fill.
    pub entry_time: i64,
    pub entry_fill_time: i64,
    /// Average price of all opening and adding fills.
    pub entry_price: i64,
    /// The stop when the position opened.
    pub initial_stop: i64,
    /// The levels in force at the exit (or now, while open).
    pub stop: i64,
    pub take: Option<i64>,
    /// Candle of the last reducing fill; `None` while open.
    pub exit_time: Option<i64>,
    pub exit_fill_time: Option<i64>,
    /// Average price of the reducing fills; `None` while open.
    pub exit_price: Option<i64>,
    pub reason: ExitReason,
    /// The stop candle also touched the take or a reducing limit.
    pub ambiguous: bool,
    /// Largest quantity held.
    pub qty: i64,
    pub fills: Vec<Fill>,
    /// 1R: the largest risk the position held.
    pub risk: i64,
    /// Net of fees; while open, the rest is marked to the close at the cut.
    pub pnl: i64,
    /// All fees of the trade, rounded once: the sum of the rounded fees of its fills may
    /// differ from it by a tick or so.
    pub fees: i64,
    /// `pnl / risk` on the exact values.
    pub r: f64,
}

/// What the book ends with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    /// Closed trades, then the open one (reason `Open`, marked to the cut's close).
    pub trades: Vec<Trade>,
    pub orders: Vec<PendingOrder>,
    pub position: Option<PositionView>,
    pub cancelled: Vec<Cancelled>,
    /// Balance plus realized P&L minus every fee paid.
    pub cash: i64,
    /// [`Book::free`].
    pub free: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewOrder {
    pub side: OrderSide,
    pub kind: OrderType,
    pub qty: i64,
    /// Limit only.
    pub price: Option<i64>,
    /// Only for an order given while flat: the stop is required then, the take optional.
    pub stop: Option<i64>,
    pub take: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakeEdit {
    Keep,
    Set(i64),
    Clear,
}

/// +1 for long, −1 for short: `d × (a − b) > 0` means `a` is above `b` for a long.
fn dir(side: Side) -> i128 {
    match side {
        Side::Long => 1,
        Side::Short => -1,
    }
}

/// `d × (a − b) > 0`: `a` is on the winning side of `b` for `side`.
fn beyond(side: Side, a: i64, b: i64) -> bool {
    dir(side) * (i128::from(a) - i128::from(b)) > 0
}

/// `q × p` in micro-value units.
fn value(q: i64, p: i64) -> i128 {
    i128::from(q)
        .saturating_mul(i128::from(p))
        .saturating_mul(PPM)
}

/// `n / d` rounded half away from zero; `d > 0`.
fn round_div(n: i128, d: i128) -> i128 {
    let (q, r) = (n / d, n % d);
    if r.unsigned_abs().saturating_mul(2) >= d.unsigned_abs() {
        q + n.signum()
    } else {
        q
    }
}

/// `a × b / c` rounded, without the product `a × b` overflowing; `0 ≤ b ≤ c`, `c > 0`.
fn mul_div(a: i128, b: i128, c: i128) -> i128 {
    let (whole, rest) = (a.div_euclid(c), a.rem_euclid(c));
    whole * b + round_div(rest * b, c)
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// `a / b` as a float of the reduced fraction, so it equals the ratio of the small numbers
/// it comes from (one fill without fees: (exit − entry) / (entry − stop), as before).
fn ratio(a: i128, b: i128) -> f64 {
    if b == 0 {
        return 0.0;
    }
    let g = gcd(a.unsigned_abs(), b.unsigned_abs()) as i128;
    (a / g) as f64 / (b / g) as f64
}

fn clamp_i64(v: i128) -> i64 {
    v.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

fn check_range(name: &str, v: i64) -> Result<(), String> {
    if v.unsigned_abs() > JS_SAFE_MAX.unsigned_abs() {
        return Err(format!("{name} {v} is outside ±(2^53 - 1)"));
    }
    Ok(())
}

/// A price, stop or take: inside ±(2^53 − 1) and above 0.
fn check_price(name: &str, v: i64) -> Result<(), String> {
    check_range(name, v)?;
    if v <= 0 {
        return Err(format!("the {name} must be above 0, not {v}"));
    }
    Ok(())
}

/// Long: `stop < price` and `take > price`; short mirrored.
fn check_levels(side: Side, price: i64, stop: i64, take: Option<i64>) -> Result<(), String> {
    if beyond(side, price, stop) && take.is_none_or(|k| beyond(side, k, price)) {
        return Ok(());
    }
    let take = take.map_or("none".to_string(), |k| k.to_string());
    Err(match side {
        Side::Long => format!(
            "a long position needs stop < price < take (stop {stop}, price {price}, take {take})"
        ),
        Side::Short => format!(
            "a short position needs take < price < stop (take {take}, price {price}, stop {stop})"
        ),
    })
}

/// An adding limit must be above the stop (long; below for short).
fn check_add_price(side: Side, price: i64, stop: i64) -> Result<(), String> {
    if beyond(side, price, stop) {
        return Ok(());
    }
    Err(match side {
        Side::Long => format!("a buy limit at {price} is at or below the stop {stop}"),
        Side::Short => format!("a sell limit at {price} is at or above the stop {stop}"),
    })
}

/// The price moves against `side` to `p` on this candle (entry limits, the stop): the fill
/// is `p`, or the open when the candle opened beyond it.
fn against(side: Side, c: &Candle, p: i64) -> Option<i64> {
    match side {
        Side::Long => (c.low <= p).then(|| p.min(c.open)),
        Side::Short => (c.high >= p).then(|| p.max(c.open)),
    }
}

/// The price moves in favour of `side` to `p` (the take, reducing limits).
fn favour(side: Side, c: &Candle, p: i64) -> Option<i64> {
    match side {
        Side::Long => (c.high >= p).then(|| p.max(c.open)),
        Side::Short => (c.low <= p).then(|| p.min(c.open)),
    }
}

/// The open position together with the trade it is building. Money in micro-value units.
struct Pos {
    side: Side,
    qty: i64,
    /// Entry value of the remaining quantity.
    cost: i128,
    /// `cost`, except that a limit fill whose risk was ≤ 0 counts at the limit's price.
    risk_cost: i128,
    stop: i64,
    take: Option<i64>,
    /// Largest risk so far: 1R.
    one_r: i128,
    initial_stop: i64,
    entry_time: i64,
    entry_fill_time: i64,
    entry_qty: i128,
    /// Σ qty × price of the entry fills (ticks, no PPM).
    entry_value: i128,
    exit_qty: i128,
    exit_value: i128,
    exit_time: i64,
    exit_fill_time: i64,
    max_qty: i64,
    fills: Vec<Fill>,
    /// Gross realized P&L of the reductions.
    realized: i128,
    fees: i128,
    ambiguous: bool,
}

impl Pos {
    fn open(side: Side, stop: i64, take: Option<i64>, time: i64, fill_time: i64) -> Pos {
        Pos {
            side,
            qty: 0,
            cost: 0,
            risk_cost: 0,
            stop,
            take,
            one_r: 0,
            initial_stop: stop,
            entry_time: time,
            entry_fill_time: fill_time,
            entry_qty: 0,
            entry_value: 0,
            exit_qty: 0,
            exit_value: 0,
            exit_time: 0,
            exit_fill_time: 0,
            max_qty: 0,
            fills: Vec::new(),
            realized: 0,
            fees: 0,
            ambiguous: false,
        }
    }

    /// `cost − qty × stop` (long; mirrored for short).
    fn risk_to(&self, stop: i64) -> i128 {
        dir(self.side) * self.risk_cost.saturating_sub(value(self.qty, stop))
    }

    fn risk(&self) -> i128 {
        self.risk_to(self.stop)
    }

    /// Remaining quantity at `price` minus its cost.
    fn unrealized(&self, price: i64) -> i128 {
        dir(self.side) * (value(self.qty, price) - self.cost)
    }
}

/// The running state of a replay session's orders: account, cash, position, pending
/// orders, the next id, finished trades and automatic cancellations.
pub struct Book {
    base: Timeframe,
    fee_ppm: u32,
    /// Micro-value units in one quote price tick: 10^qty_scale × 10^6.
    unit: i128,
    /// Balance plus realized P&L minus fees.
    cash: i128,
    pos: Option<Pos>,
    pending: Vec<PendingOrder>,
    next_id: u32,
    trades: Vec<Trade>,
    cancelled: Vec<Cancelled>,
    /// Open and close time of the last candle given to [`Book::on_candle`].
    last: Option<(i64, i64)>,
}

impl Book {
    /// `base` dates market fills (the candle that closes at the command's time). Money is in
    /// price ticks already, so `price_scale` is not needed.
    pub fn new(base: Timeframe, account: Account, _price_scale: u8, qty_scale: u8) -> Book {
        let unit = 10_i128
            .saturating_pow(u32::from(qty_scale))
            .saturating_mul(PPM);
        Book {
            base,
            fee_ppm: account.fee_ppm,
            unit,
            cash: i128::from(account.balance).saturating_mul(unit),
            pos: None,
            pending: Vec::new(),
            next_id: 1,
            trades: Vec::new(),
            cancelled: Vec::new(),
            last: None,
        }
    }

    /// Open and close time of the candle that closes at `time`, which a market fill at
    /// `time` fills on: the last candle checked when it closes then, else the `base`
    /// bucket that ends at `time`.
    fn candle_at(&self, time: i64) -> (i64, i64) {
        match self.last {
            Some((open, close)) if close == time => (open, time),
            _ => (self.base.bucket_start(time - 1), time),
        }
    }

    fn ticks(&self, m: i128) -> i64 {
        clamp_i64(round_div(m, self.unit))
    }

    fn check_money(&self, name: &str, m: i128) -> Result<(), String> {
        let t = round_div(m, self.unit);
        if t.unsigned_abs() > u128::from(JS_SAFE_MAX.unsigned_abs()) {
            return Err(format!(
                "the {name} ({t} quote price ticks) is outside ±(2^53 - 1)"
            ));
        }
        Ok(())
    }

    fn fee(&self, q: i64, p: i64) -> i128 {
        i128::from(q)
            .saturating_mul(i128::from(p))
            .saturating_mul(i128::from(self.fee_ppm))
    }

    /// The side that opens or adds: the position's, or while flat that of the pending orders
    /// (they are all on one side then).
    fn entry_side(&self) -> Option<Side> {
        match &self.pos {
            Some(p) => Some(p.side),
            None => self.pending.first().map(|o| o.side.opens()),
        }
    }

    /// Checks candle `c` (after the one a command was given at); long side, short mirrored:
    /// 1) buy limits the low reached fill at `min(price, open)`, highest first; the first may
    ///    open the position with its stop and take, the rest add; 2) the stop the low reached
    ///    closes everything at `min(stop, open)`; 3) only without a stop or a fill in 1), the
    ///    take and sell limits the high reached fill at `max(price, open)`, lowest first.
    ///    A stop candle that also touched the take or a sell limit (and had no fill in 1) is
    ///    `ambiguous`. Orders given at or after the candle's open are not checked on it.
    ///
    /// A market order given at the candle's close fills on it (its open time dates the fill),
    /// so give the book every candle, even while nothing is pending.
    pub fn on_candle(&mut self, c: &Candle) {
        let at = (c.open_time, self.base.close_time(c.open_time));
        self.last = Some(at);
        let Some(side) = self.entry_side() else {
            return;
        };
        let d = dir(side);
        let entry = OrderSide::of(side);
        let live = |o: &PendingOrder| o.placed <= c.open_time;

        // 1. Entries and adds, in the order the price reaches them.
        let mut hits: Vec<(i128, u32)> = self
            .pending
            .iter()
            .filter(|o| live(o) && o.side == entry && against(side, c, o.price).is_some())
            .map(|o| (-d * i128::from(o.price), o.id))
            .collect();
        hits.sort_unstable();
        let mut filled = false;
        for (_, id) in hits {
            // An earlier fill on this candle may have cancelled it (below the new stop).
            let Some(i) = self.pending.iter().position(|o| o.id == id) else {
                continue;
            };
            let o = self.pending.remove(i);
            let price = against(side, c, o.price).unwrap_or(o.price);
            self.fill_entry(at, side, o.qty, price, Some(o.price), o.stop, o.take);
            filled = true;
        }

        let Some(pos) = &self.pos else {
            return;
        };
        // 2. The stop, also of a position opened on this candle.
        if let Some(price) = against(side, c, pos.stop) {
            let take_hit = pos.take.is_some_and(|k| favour(side, c, k).is_some());
            let limit_hit = self
                .pending
                .iter()
                .any(|o| live(o) && o.side != entry && favour(side, c, o.price).is_some());
            let qty = pos.qty;
            if let Some(p) = self.pos.as_mut() {
                p.ambiguous = !filled && (take_hit || limit_hit);
            }
            self.fill_exit(at, qty, price, ExitReason::Stop);
            return;
        }
        // 3. After a fill on this candle the take and sell limits wait: which came first, the
        //    high or the low, is unknown.
        if filled {
            return;
        }
        // (price key, take after limits at the same price, id); the take has id 0.
        let mut exits: Vec<(i128, bool, u32)> = self
            .pending
            .iter()
            .filter(|o| live(o) && o.side != entry && favour(side, c, o.price).is_some())
            .map(|o| (d * i128::from(o.price), false, o.id))
            .collect();
        if let Some(k) = pos.take.filter(|&k| favour(side, c, k).is_some()) {
            exits.push((d * i128::from(k), true, 0));
        }
        exits.sort_unstable();
        for (_, is_take, id) in exits {
            let Some(pos) = &self.pos else {
                break;
            };
            let qty = pos.qty;
            if is_take {
                let Some(k) = pos.take else { break };
                let price = favour(side, c, k).unwrap_or(k);
                self.fill_exit(at, qty, price, ExitReason::Take);
                break;
            }
            let Some(i) = self.pending.iter().position(|o| o.id == id) else {
                continue;
            };
            let o = self.pending.remove(i);
            let price = favour(side, c, o.price).unwrap_or(o.price);
            self.fill_exit(at, o.qty, price, ExitReason::Manual);
        }
    }

    /// An opening or adding fill at `price`. `limit` is the order's price: when the fill lands
    /// at or through the stop (a gap through the entry and the stop) and the risk is then
    /// ≤ 0, 1R counts the fill at the limit price.
    #[allow(clippy::too_many_arguments)]
    fn fill_entry(
        &mut self,
        (time, fill_time): (i64, i64),
        side: Side,
        qty: i64,
        price: i64,
        limit: Option<i64>,
        stop: Option<i64>,
        take: Option<i64>,
    ) {
        let opened = self.pos.is_none();
        if opened {
            // Every order given while flat carries a stop (`place` checks it).
            let Some(stop) = stop else {
                return;
            };
            self.pos = Some(Pos::open(side, stop, take, time, fill_time));
        }
        let fee = self.fee(qty, price);
        let fee_ticks = self.ticks(fee);
        let Some(pos) = self.pos.as_mut() else {
            return;
        };
        let v = value(qty, price);
        pos.qty += qty;
        pos.max_qty = pos.max_qty.max(pos.qty);
        pos.cost += v;
        pos.risk_cost += v;
        if let Some(lp) = limit
            && !beyond(pos.side, price, pos.stop)
            && pos.risk() <= 0
        {
            pos.risk_cost += value(qty, lp) - v;
        }
        pos.one_r = pos.one_r.max(pos.risk());
        pos.entry_qty += i128::from(qty);
        pos.entry_value += i128::from(qty) * i128::from(price);
        pos.fees += fee;
        pos.fills.push(Fill {
            time,
            fill_time,
            side: OrderSide::of(side),
            qty,
            price,
            fee: fee_ticks,
        });
        self.cash -= fee;
        if opened {
            self.cancel_below_stop(fill_time);
        }
    }

    /// A reducing fill of `qty` (at most what the position holds) at `price`; when the
    /// position goes flat the trade closes with `reason` and every pending order is
    /// cancelled.
    fn fill_exit(
        &mut self,
        (time, fill_time): (i64, i64),
        qty: i64,
        price: i64,
        reason: ExitReason,
    ) {
        let Some(held) = self.pos.as_ref().map(|p| p.qty) else {
            return;
        };
        let qty = qty.min(held);
        let fee = self.fee(qty, price);
        let fee_ticks = self.ticks(fee);
        let Some(pos) = self.pos.as_mut() else {
            return;
        };
        let (removed, removed_r) = if qty == pos.qty {
            (pos.cost, pos.risk_cost)
        } else {
            let (q, n) = (i128::from(qty), i128::from(pos.qty));
            (mul_div(pos.cost, q, n), mul_div(pos.risk_cost, q, n))
        };
        let gain = dir(pos.side) * (value(qty, price) - removed);
        pos.realized += gain;
        pos.fees += fee;
        pos.cost -= removed;
        pos.risk_cost -= removed_r;
        pos.qty -= qty;
        pos.exit_qty += i128::from(qty);
        pos.exit_value += i128::from(qty) * i128::from(price);
        pos.exit_time = time;
        pos.exit_fill_time = fill_time;
        pos.fills.push(Fill {
            time,
            fill_time,
            side: OrderSide::of(pos.side).other(),
            qty,
            price,
            fee: fee_ticks,
        });
        self.cash += gain - fee;
        if pos.qty > 0 {
            pos.one_r = pos.one_r.max(pos.risk());
            return;
        }
        if let Some(pos) = self.pos.take() {
            let trade = self.trade(pos, reason, None);
            self.trades.push(trade);
        }
        for o in std::mem::take(&mut self.pending) {
            self.cancelled.push(Cancelled {
                id: o.id,
                time: fill_time,
                reason: CancelReason::PositionClosed,
            });
        }
    }

    /// Cancels adding limits at or beyond the stop: they could fill only together with it.
    fn cancel_below_stop(&mut self, time: i64) {
        let Some(pos) = &self.pos else {
            return;
        };
        let (side, stop) = (pos.side, pos.stop);
        let entry = OrderSide::of(side);
        let mut gone = Vec::new();
        self.pending.retain(|o| {
            let keep = o.side != entry || beyond(side, o.price, stop);
            if !keep {
                gone.push(Cancelled {
                    id: o.id,
                    time,
                    reason: CancelReason::BelowStop,
                });
            }
            keep
        });
        self.cancelled.extend(gone);
    }

    /// The trade of `pos`; `mark` is the close an open trade is marked to.
    fn trade(&self, pos: Pos, reason: ExitReason, mark: Option<i64>) -> Trade {
        let closed = mark.is_none();
        let pnl = pos.realized - pos.fees + mark.map_or(0, |p| pos.unrealized(p));
        Trade {
            side: pos.side,
            entry_time: pos.entry_time,
            entry_fill_time: pos.entry_fill_time,
            entry_price: clamp_i64(round_div(pos.entry_value, pos.entry_qty.max(1))),
            initial_stop: pos.initial_stop,
            stop: pos.stop,
            take: pos.take,
            exit_time: closed.then_some(pos.exit_time),
            exit_fill_time: closed.then_some(pos.exit_fill_time),
            exit_price: (closed && pos.exit_qty > 0)
                .then(|| clamp_i64(round_div(pos.exit_value, pos.exit_qty))),
            reason,
            ambiguous: pos.ambiguous,
            qty: pos.max_qty,
            risk: self.ticks(pos.one_r),
            pnl: self.ticks(pnl),
            fees: self.ticks(pos.fees),
            r: ratio(pnl, pos.one_r),
            fills: pos.fills,
        }
    }

    /// The position (when on `side`) plus every pending entry on `side` but `skip`, plus
    /// `qty` at `price`, must fit ±(2^53 − 1): quantity, value and risk to `stop`.
    fn check_exposure(
        &self,
        side: Side,
        qty: i64,
        price: i64,
        stop: i64,
        skip: Option<u32>,
    ) -> Result<(), String> {
        let entry = OrderSide::of(side);
        let (mut q, mut v) = (i128::from(qty), value(qty, price));
        for o in self
            .pending
            .iter()
            .filter(|o| o.side == entry && Some(o.id) != skip)
        {
            q += i128::from(o.qty);
            v += value(o.qty, o.price);
        }
        let mut rv = v;
        if let Some(p) = self.pos.as_ref().filter(|p| p.side == side) {
            q += i128::from(p.qty);
            v += p.cost;
            rv += p.risk_cost;
        }
        if q > i128::from(JS_SAFE_MAX) {
            return Err(format!(
                "the position with its pending orders would hold {q} quantity ticks, outside ±(2^53 - 1)"
            ));
        }
        self.check_money("value of the position with its pending orders", v)?;
        let risk = dir(side) * rv.saturating_sub(value(q as i64, stop));
        self.check_money("risk of the position with its pending orders", risk)
    }

    /// At the close of the candle ending at `time` (`close` its close price). Returns the new
    /// order's id: 1, 2, 3… in placement order. While flat an order opens and needs a stop on
    /// the losing side of its price (market: `close`); into a position it takes no stop or
    /// take, adds on the same side (a limit only above the stop, long) and reduces on the
    /// other (a market reduce at most the position). A market order fills now at `close`; a
    /// limit is checked from the next candle.
    pub fn place(&mut self, time: i64, close: i64, o: NewOrder) -> Result<u32, String> {
        if o.qty <= 0 {
            return Err(format!("the quantity must be above 0, not {}", o.qty));
        }
        check_range("quantity", o.qty)?;
        for (name, v) in [("price", o.price), ("stop", o.stop), ("take", o.take)] {
            if let Some(v) = v {
                check_price(name, v)?;
            }
        }
        check_range("close", close)?;
        let price = match (o.kind, o.price) {
            (OrderType::Market, None) => close,
            (OrderType::Limit, Some(p)) => p,
            (OrderType::Market, Some(_)) => return Err("a market order has no price".into()),
            (OrderType::Limit, None) => return Err("a limit order needs a price".into()),
        };
        check_price("price", price)?;
        let side = o.side.opens();
        let adds = match &self.pos {
            None => {
                let Some(stop) = o.stop else {
                    return Err("an order that opens a position needs a stop".into());
                };
                check_levels(side, price, stop, o.take)?;
                if self.pending.iter().any(|p| p.side != o.side) {
                    return Err("orders to open on the other side are pending".into());
                }
                self.check_exposure(side, o.qty, price, stop, None)?;
                true
            }
            Some(pos) => {
                if o.stop.is_some() || o.take.is_some() {
                    return Err(
                        "an order into an open position takes no stop or take; protect moves them"
                            .into(),
                    );
                }
                if pos.side == side {
                    if o.kind == OrderType::Limit {
                        check_add_price(side, price, pos.stop)?;
                    }
                    self.check_exposure(side, o.qty, price, pos.stop, None)?;
                    true
                } else {
                    if o.kind == OrderType::Market && o.qty > pos.qty {
                        return Err(format!(
                            "the order reduces {} but the position holds {}",
                            o.qty, pos.qty
                        ));
                    }
                    false
                }
            }
        };
        let id = self.next_id;
        self.next_id = id.checked_add(1).ok_or("too many orders")?;
        if o.kind == OrderType::Limit {
            self.pending.push(PendingOrder {
                id,
                side: o.side,
                qty: o.qty,
                price,
                stop: o.stop,
                take: o.take,
                placed: time,
            });
            return Ok(id);
        }
        let at = self.candle_at(time);
        if adds {
            self.fill_entry(at, side, o.qty, close, None, o.stop, o.take);
        } else {
            self.fill_exit(at, o.qty, close, ExitReason::Manual);
        }
        Ok(id)
    }

    /// Cancels a pending order.
    pub fn cancel(&mut self, _time: i64, id: u32) -> Result<(), String> {
        let i = self.find(id)?;
        self.pending.remove(i);
        Ok(())
    }

    fn find(&self, id: u32) -> Result<usize, String> {
        self.pending
            .iter()
            .position(|o| o.id == id)
            .ok_or_else(|| format!("no pending order {id}"))
    }

    /// New price and/or quantity of a pending limit, checked like a new order; it keeps its
    /// id and is checked from the next candle.
    pub fn modify(
        &mut self,
        _time: i64,
        _close: i64,
        id: u32,
        price: Option<i64>,
        qty: Option<i64>,
    ) -> Result<(), String> {
        let i = self.find(id)?;
        if price.is_none() && qty.is_none() {
            return Err("a modify must set the price or the quantity".into());
        }
        let mut o = self.pending[i];
        if let Some(q) = qty {
            if q <= 0 {
                return Err(format!("the quantity must be above 0, not {q}"));
            }
            check_range("quantity", q)?;
            o.qty = q;
        }
        if let Some(p) = price {
            check_price("price", p)?;
            o.price = p;
        }
        let side = o.side.opens();
        match &self.pos {
            None => {
                let stop = o
                    .stop
                    .ok_or("an order that opens a position needs a stop")?;
                check_levels(side, o.price, stop, o.take)?;
                self.check_exposure(side, o.qty, o.price, stop, Some(id))?;
            }
            Some(pos) if pos.side == side => {
                check_add_price(side, o.price, pos.stop)?;
                self.check_exposure(side, o.qty, o.price, pos.stop, Some(id))?;
            }
            Some(_) => {}
        }
        self.pending[i] = o;
        Ok(())
    }

    /// New stop and/or take of the position, in force from the next candle. Long: the stop
    /// must be below `close` and the take above it; short mirrored. 1R never shrinks; adding
    /// limits at or beyond the new stop are cancelled; a stop moved away raises 1R to the new
    /// risk.
    pub fn protect(
        &mut self,
        time: i64,
        close: i64,
        stop: Option<i64>,
        take: TakeEdit,
    ) -> Result<(), String> {
        self.set_levels(time, close, stop, take, true)
    }

    /// The `edit` of version 1 to 3 files: [`Book::protect`], except that 1R stays as it
    /// is, so R is measured against the risk at entry as it was before orders.
    pub fn edit_legacy(
        &mut self,
        time: i64,
        close: i64,
        stop: Option<i64>,
        take: TakeEdit,
    ) -> Result<(), String> {
        self.set_levels(time, close, stop, take, false)
    }

    fn set_levels(
        &mut self,
        time: i64,
        close: i64,
        stop: Option<i64>,
        take: TakeEdit,
        raise_r: bool,
    ) -> Result<(), String> {
        let Some(pos) = &self.pos else {
            return Err("no open position to protect".into());
        };
        if stop.is_none() && take == TakeEdit::Keep {
            return Err("protect must set the stop or the take".into());
        }
        let s = stop.unwrap_or(pos.stop);
        let k = match take {
            TakeEdit::Keep => pos.take,
            TakeEdit::Set(k) => Some(k),
            TakeEdit::Clear => None,
        };
        check_price("stop", s)?;
        if let Some(k) = k {
            check_price("take", k)?;
        }
        check_levels(pos.side, close, s, k)?;
        let risk = pos.risk_to(s);
        self.check_money("risk", risk)?;
        if let Some(pos) = self.pos.as_mut() {
            pos.stop = s;
            pos.take = k;
            if raise_r {
                pos.one_r = pos.one_r.max(risk);
            }
        }
        self.cancel_below_stop(time);
        Ok(())
    }

    /// Closes the whole position at `close`; pending orders are cancelled.
    pub fn close_all(&mut self, time: i64, close: i64) -> Result<(), String> {
        let Some(pos) = &self.pos else {
            return Err("no open position to close".into());
        };
        check_range("close", close)?;
        let qty = pos.qty;
        let at = self.candle_at(time);
        self.fill_exit(at, qty, close, ExitReason::Manual);
        Ok(())
    }

    /// Free funds for a new order that opens or adds, in quote price ticks (rounded down):
    /// cash minus the open position's cost (long or short alike) minus the value and fee of
    /// pending entries. Reducing orders reserve nothing.
    pub fn free(&self) -> i64 {
        let mut locked = self.pos.as_ref().map_or(0, |p| p.cost);
        if let Some(side) = self.entry_side() {
            let entry = OrderSide::of(side);
            for o in self.pending.iter().filter(|o| o.side == entry) {
                locked += value(o.qty, o.price) + self.fee(o.qty, o.price);
            }
        }
        clamp_i64((self.cash - locked).div_euclid(self.unit))
    }

    /// The id the next order gets.
    pub fn next_id(&self) -> u32 {
        self.next_id
    }

    /// The open position, its remaining quantity marked to `mark`.
    pub fn position(&self, mark: i64) -> Option<PositionView> {
        self.pos.as_ref().map(|pos| PositionView {
            side: pos.side,
            qty: pos.qty,
            avg_entry: clamp_i64(round_div(pos.cost, i128::from(pos.qty) * PPM)),
            stop: pos.stop,
            take: pos.take,
            risk: self.ticks(pos.one_r),
            unrealized: self.ticks(pos.unrealized(mark)),
        })
    }

    /// The trades (the open one marked to `cut_close`), pending orders, position,
    /// automatic cancellations and money at the end.
    pub fn finish(mut self, cut_close: i64) -> Outcome {
        let free = self.free();
        let cash = self.ticks(self.cash);
        let mut trades = std::mem::take(&mut self.trades);
        let position = self.position(cut_close);
        if let Some(pos) = self.pos.take() {
            trades.push(self.trade(pos, ExitReason::Open, Some(cut_close)));
        }
        Outcome {
            trades,
            orders: self.pending,
            position,
            cancelled: self.cancelled,
            cash,
            free,
        }
    }
}
