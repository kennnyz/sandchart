//! Replay: paper trades over historical candles, their results and the `.replay` file.
//!
//! A session is base candles (context before the start, then the candles revealed one by
//! one up to the cut, maybe more after it), an account and the order commands the user
//! gave ([`crate::orders`]). The cut is a time: the close time of the last revealed base
//! candle. Commands carry the cut they were given at, so results depend on the base candles
//! only, never on the timeframe the chart shows. [`simulate`] turns them into trades and
//! [`Stats`]; nothing else computes results, so a file gives the same numbers everywhere.
//! See ADR 0005 and ADR 0008. A session may also carry marks ([`crate::marks`]), which never
//! change a result.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::decimal::JS_SAFE_MAX;
use crate::drawing::rescale_ticks;
use crate::marks::{MAX_MARKS, Mark, MarkBody, check_all};
use crate::model::{Candle, Instrument, InstrumentId};
use crate::orders::{
    Account, Book, Cancelled, NewOrder, OrderSide, OrderType, PendingOrder, PositionView, TakeEdit,
};
pub use crate::orders::{ExitReason, Trade};
use crate::position::Side;
use crate::timeframe::Timeframe;

/// The newest file version this code reads and writes: version 4 adds the account and the
/// order commands to version 3, which adds marks to version 2. A session is written in the
/// oldest version that holds it, so older apps still open what they can; version 1 files are
/// read too.
pub const VERSION: u32 = 4;
/// The starting balance of a new session, in whole quote units (× 10^price_scale ticks).
pub const DEFAULT_ACCOUNT_BALANCE_QUOTE: i64 = 10_000;
/// The fee of a new session: 0.1 %, Binance spot.
pub const DEFAULT_FEE_PPM: u32 = 1_000;
pub const MAX_CANDLES: usize = 200_000;
pub const MAX_COMMANDS: usize = 10_000;
pub const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
/// Largest price or quantity scale a file may carry: 10^18 is the largest power of ten
/// in an `i64`, so ticks can still be rescaled.
pub const MAX_SCALE: u8 = 18;
/// Longest source, symbol, base or quote of a file's instrument.
pub const MAX_NAME_BYTES: usize = 64;

/// What the user did at a cut. `time` is that cut: the close time of the last revealed
/// base candle when the command was given. JSON is `{ "kind": "open", ... }` with camelCase
/// fields. `open` and `edit` are the commands of versions 1 to 3, kept for their files:
/// `open` is a market order of the whole legacy balance, `edit` is `protect` that never
/// raises 1R (R stays against the stop at entry).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Command {
    /// A market order filled at the close of the base candle that closes at `time`, of
    /// `max(1, floor(balance × 10^qty_scale / close))` quantity ticks.
    Open {
        time: i64,
        side: Side,
        stop: i64,
        take: i64,
    },
    /// New stop and/or take, in force from the base candle after `time`.
    Edit {
        time: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        take: Option<i64>,
    },
    /// Closes the whole position at the close of the base candle that closes at `time`.
    Close { time: i64 },
    /// A new order ([`Book::place`]); `id` must be the id the session gives it.
    Order {
        time: i64,
        id: u32,
        side: OrderSide,
        #[serde(rename = "type")]
        kind: OrderType,
        qty: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        price: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        take: Option<i64>,
    },
    /// Cancels a pending order ([`Book::cancel`]).
    Cancel { time: i64, id: u32 },
    /// New price and/or quantity of a pending limit ([`Book::modify`]).
    Modify {
        time: i64,
        id: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        price: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        qty: Option<i64>,
    },
    /// New stop and/or take of the position ([`Book::protect`]); `noTake` removes the take.
    Protect {
        time: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        take: Option<i64>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_take: bool,
    },
}

impl Command {
    pub fn time(&self) -> i64 {
        match *self {
            Command::Open { time, .. }
            | Command::Edit { time, .. }
            | Command::Close { time }
            | Command::Order { time, .. }
            | Command::Cancel { time, .. }
            | Command::Modify { time, .. }
            | Command::Protect { time, .. } => time,
        }
    }

    /// `open`, `edit` and `close`: the commands a file of version 1 to 3 may hold.
    pub fn is_legacy(&self) -> bool {
        matches!(
            self,
            Command::Open { .. } | Command::Edit { .. } | Command::Close { .. }
        )
    }

    fn kind(&self) -> &'static str {
        match self {
            Command::Open { .. } => "open",
            Command::Edit { .. } => "edit",
            Command::Close { .. } => "close",
            Command::Order { .. } => "order",
            Command::Cancel { .. } => "cancel",
            Command::Modify { .. } => "modify",
            Command::Protect { .. } => "protect",
        }
    }
}

/// Statistics over the closed trades, in R and in quote price ticks. Open trades do not
/// count.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub count: u32,
    /// Trades with R > 0; R < 0 are losses, R = 0 is neither.
    pub wins: u32,
    pub losses: u32,
    /// wins / count, 0 without trades.
    pub win_rate: f64,
    pub total_r: f64,
    /// total R / count, 0 without trades.
    pub average_r: f64,
    /// Sum of wins over the absolute sum of losses; `None` without losses.
    pub profit_factor: Option<f64>,
    /// Deepest fall of the running R total below its peak (which starts at 0), as a
    /// positive number.
    pub max_drawdown_r: f64,
    pub longest_losing_streak: u32,
    /// Sum of the trades' net P&L.
    pub net_pnl: i64,
    /// Sum of the trades' fees.
    pub fees: i64,
    /// `net_pnl` in percent of the starting balance.
    pub return_pct: f64,
    /// Starting balance plus `net_pnl`.
    pub balance: i64,
    /// Deepest fall of the balance after each closed trade below its peak (which starts at
    /// the starting balance), as a positive number.
    pub max_drawdown: i64,
    /// Deepest such fall in percent of its peak; it may come from another trade than
    /// `max_drawdown`.
    pub max_drawdown_pct: f64,
}

/// What a session comes to at its cut.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Simulation {
    /// Closed trades, then the open one.
    pub trades: Vec<Trade>,
    pub stats: Stats,
    pub position: Option<PositionView>,
    /// Pending orders.
    pub orders: Vec<PendingOrder>,
    /// Orders the session cancelled by itself.
    pub cancelled: Vec<Cancelled>,
    /// Free funds for a new order that opens or adds ([`Book::free`]).
    pub free: i64,
}

impl Simulation {
    /// The backtest ended at real time: the trade still open there is unfinished; pending
    /// orders stay unfilled. The statistics do not change, since an open trade never counted
    /// in them.
    pub fn at_real_time(mut self) -> Simulation {
        if let Some(t) = self.trades.last_mut()
            && t.reason == ExitReason::Open
        {
            t.reason = ExitReason::Unfinished;
        }
        self
    }
}

/// The account of a file of version 1 to 3: 10 000 in quote (at most 2^53 - 1 price ticks)
/// and no fee, so R comes out as before orders.
pub fn legacy_account(price_scale: u8) -> Account {
    let balance = i128::from(DEFAULT_ACCOUNT_BALANCE_QUOTE)
        .saturating_mul(10_i128.saturating_pow(u32::from(price_scale)))
        .min(i128::from(JS_SAFE_MAX));
    Account {
        balance: balance as i64,
        fee_ppm: 0,
    }
}

/// The base candles revealed at `cut`: those that close at or before it.
pub fn revealed(base: Timeframe, candles: &[Candle], cut: i64) -> &[Candle] {
    &candles[..candles.partition_point(|c| base.close_time(c.open_time) <= cut)]
}

/// Index of the base candle that closes exactly at `t`.
pub(crate) fn closing_at(base: Timeframe, candles: &[Candle], t: i64) -> Option<usize> {
    let i = candles.partition_point(|c| base.close_time(c.open_time) < t);
    candles
        .get(i)
        .filter(|c| base.close_time(c.open_time) == t)
        .map(|_| i)
}

/// The legacy levels check, with its messages: long stop < price < take, short mirrored.
fn check_levels(side: Side, price: i64, stop: i64, take: Option<i64>) -> Result<(), String> {
    for (name, v) in [("stop", Some(stop)), ("take", take)] {
        if let Some(v) = v
            && v.unsigned_abs() > JS_SAFE_MAX.unsigned_abs()
        {
            return Err(format!("{name} {v} is outside ±(2^53 - 1)"));
        }
    }
    let take_ok = |above: bool| take.is_none_or(|k| if above { price < k } else { k < price });
    let shown = take.map_or("none".to_string(), |k| k.to_string());
    match side {
        Side::Long if !(stop < price && take_ok(true)) => Err(format!(
            "a long trade needs stop < price < take (stop {stop}, price {price}, take {shown})"
        )),
        Side::Short if !(price < stop && take_ok(false)) => Err(format!(
            "a short trade needs take < price < stop (take {shown}, price {price}, stop {stop})"
        )),
        _ => Ok(()),
    }
}

/// Quantity ticks of a legacy `open`: the whole starting balance at `close`, at least one.
fn legacy_qty(account: Account, qty_scale: u8, close: i64) -> i64 {
    if close <= 0 {
        // `Book::place` refuses the price.
        return 1;
    }
    let q = i128::from(account.balance)
        .saturating_mul(10_i128.saturating_pow(u32::from(qty_scale)))
        / i128::from(close);
    q.clamp(1, i128::from(JS_SAFE_MAX)) as i64
}

/// One command at the close `close` of its candle.
fn apply(
    book: &mut Book,
    cmd: &Command,
    close: i64,
    account: Account,
    qty_scale: u8,
) -> Result<(), String> {
    let levels = |b: &Book| b.position(close).map(|p| (p.side, p.stop, p.take));
    match *cmd {
        Command::Open {
            time,
            side: s,
            stop,
            take,
        } => {
            if book.position(close).is_some() {
                return Err("a trade is already open".into());
            }
            check_levels(s, close, stop, Some(take))?;
            let order = NewOrder {
                side: match s {
                    Side::Long => OrderSide::Buy,
                    Side::Short => OrderSide::Sell,
                },
                kind: OrderType::Market,
                qty: legacy_qty(account, qty_scale, close),
                price: None,
                stop: Some(stop),
                take: Some(take),
            };
            book.place(time, close, order).map(|_| ())
        }
        Command::Edit { time, stop, take } => {
            let Some((s, cur_stop, cur_take)) = levels(book) else {
                return Err("no open trade to edit".into());
            };
            if stop.is_none() && take.is_none() {
                return Err("an edit must set the stop or the take".into());
            }
            check_levels(s, close, stop.unwrap_or(cur_stop), take.or(cur_take))?;
            let edit = take.map_or(TakeEdit::Keep, TakeEdit::Set);
            book.edit_legacy(time, close, stop, edit)
        }
        Command::Close { time } => {
            if book.position(close).is_none() {
                return Err("no open trade to close".into());
            }
            book.close_all(time, close)
        }
        Command::Order {
            time,
            id,
            side,
            kind,
            qty,
            price,
            stop,
            take,
        } => {
            let next = book.next_id();
            if id != next {
                return Err(format!("the order id {id} is not the next id {next}"));
            }
            let order = NewOrder {
                side,
                kind,
                qty,
                price,
                stop,
                take,
            };
            book.place(time, close, order).map(|_| ())
        }
        Command::Cancel { time, id } => book.cancel(time, id),
        Command::Modify {
            time,
            id,
            price,
            qty,
        } => book.modify(time, close, id, price, qty),
        Command::Protect {
            time,
            stop,
            take,
            no_take,
        } => {
            let edit = match (take, no_take) {
                (Some(_), true) => {
                    return Err("a protect cannot both set and clear the take".into());
                }
                (Some(k), false) => TakeEdit::Set(k),
                (None, true) => TakeEdit::Clear,
                (None, false) => TakeEdit::Keep,
            };
            book.protect(time, close, stop, edit)
        }
    }
}

/// Every money value a simulation gives out must fit ±(2^53 - 1), the range JSON numbers
/// keep exact: a gap at an absurd price could move one past it, and the book clamps rather
/// than fails.
fn check_money(sim: &Simulation) -> Result<(), String> {
    // The name is built only for the value that fails.
    let fits = |v: i64, name: &dyn Fn() -> String| {
        if v.unsigned_abs() > JS_SAFE_MAX.unsigned_abs() {
            return Err(format!("{} ({v}) is outside ±(2^53 - 1)", name()));
        }
        Ok(())
    };
    for (i, t) in sim.trades.iter().enumerate() {
        let n = i + 1;
        fits(t.risk, &|| format!("the risk of trade {n}"))?;
        fits(t.pnl, &|| format!("the P&L of trade {n}"))?;
        fits(t.fees, &|| format!("the fees of trade {n}"))?;
        for (j, f) in t.fills.iter().enumerate() {
            fits(f.fee, &|| format!("the fee of fill {} of trade {n}", j + 1))?;
        }
    }
    if let Some(p) = &sim.position {
        fits(p.risk, &|| "the risk of the position".into())?;
        fits(p.unrealized, &|| {
            "the unrealized P&L of the position".into()
        })?;
    }
    let s = &sim.stats;
    fits(sim.free, &|| "the free funds".into())?;
    fits(s.net_pnl, &|| "the net P&L".into())?;
    fits(s.fees, &|| "the fees".into())?;
    fits(s.balance, &|| "the balance".into())?;
    fits(s.max_drawdown, &|| "the largest drawdown".into())
}

/// Plays `commands` over the `base` candles (ascending by `open_time`) from the cut
/// `start` (when the replay began) to the cut `cut`; candles after the cut are not read.
/// Both cuts and every command time must be the close time of a candle
/// ([`Timeframe::close_time`]). Commands must be in time order, inside `start..=cut`, and
/// valid at the close of their candle; the first one that is not is reported (numbered
/// from 1). `instrument_scales` is `(price_scale, qty_scale)`; money is in quote price
/// ticks of `account`.
///
/// Rules (ADR 0005, ADR 0008, [`crate::orders`]): orders net into one position; market
/// orders and closes fill at the close of the candle ending at their time; limits, stop and
/// take are checked on the candles after it, and fill at their level, or at the candle's
/// open when it opens beyond the level; a protect applies from the next candle. Commands at
/// a time come after that candle's check. A legacy `open` buys or sells the whole starting
/// balance; with the legacy account (no fee) its R is that of the version 1 to 3 rules.
pub fn simulate(
    base: Timeframe,
    candles: &[Candle],
    start: i64,
    cut: i64,
    instrument_scales: (u8, u8),
    account: Account,
    commands: &[Command],
) -> Result<Simulation, String> {
    if start > cut {
        return Err(format!("the start {start} is after the cut {cut}"));
    }
    let Some(start_i) = closing_at(base, candles, start) else {
        return Err(format!(
            "the start {start} is not the close time of a candle"
        ));
    };
    let Some(cut_i) = closing_at(base, candles, cut) else {
        return Err(format!("the cut {cut} is not the close time of a candle"));
    };
    if commands.len() > MAX_COMMANDS {
        return Err(format!(
            "at most {MAX_COMMANDS} commands, not {}",
            commands.len()
        ));
    }
    account.check()?;
    let (price_scale, qty_scale) = instrument_scales;
    let mut book = Book::new(base, account, price_scale, qty_scale);
    // The candle closing at the start is checked too: nothing is pending there yet, but the
    // book learns its open time for a market order at the start.
    let mut next = start_i;
    let mut last = start;
    for (i, cmd) in commands.iter().enumerate() {
        let n = i + 1;
        let t = cmd.time();
        if t < start || t > cut {
            return Err(format!(
                "command {n}: time {t} is outside the replay ({start}..={cut})"
            ));
        }
        if t < last {
            return Err(format!(
                "command {n}: time {t} comes before time {last} of the previous command"
            ));
        }
        last = t;
        let Some(b) = closing_at(base, candles, t) else {
            return Err(format!(
                "command {n}: time {t} is not the close time of a candle"
            ));
        };
        if next <= b {
            candles[next..=b].iter().for_each(|c| book.on_candle(c));
            next = b + 1;
        }
        apply(&mut book, cmd, candles[b].close, account, qty_scale)
            .map_err(|e| format!("command {n}: {e}"))?;
    }
    if next <= cut_i {
        candles[next..=cut_i].iter().for_each(|c| book.on_candle(c));
    }
    let out = book.finish(candles[cut_i].close);
    let stats = stats(&out.trades, account.balance);
    let sim = Simulation {
        trades: out.trades,
        stats,
        position: out.position,
        orders: out.orders,
        cancelled: out.cancelled,
        free: out.free,
    };
    check_money(&sim)?;
    Ok(sim)
}

/// Statistics over the closed trades, summed in trade order; `balance` is the starting
/// balance.
pub fn stats(trades: &[Trade], balance: i64) -> Stats {
    let (mut count, mut wins, mut losses) = (0u32, 0u32, 0u32);
    let (mut total, mut gross_win, mut gross_loss) = (0.0f64, 0.0f64, 0.0f64);
    let (mut peak, mut max_dd) = (0.0f64, 0.0f64);
    let (mut streak, mut longest) = (0u32, 0u32);
    let start = i128::from(balance);
    let (mut net, mut fees) = (0i128, 0i128);
    let (mut top, mut max_down, mut max_down_pct) = (start, 0i128, 0.0f64);
    for t in trades.iter().filter(|t| t.reason.is_closed()) {
        count += 1;
        total += t.r;
        if t.r > 0.0 {
            wins += 1;
            gross_win += t.r;
            streak = 0;
        } else if t.r < 0.0 {
            losses += 1;
            gross_loss += t.r;
            streak += 1;
            longest = longest.max(streak);
        } else {
            streak = 0;
        }
        peak = peak.max(total);
        max_dd = max_dd.max(peak - total);
        net += i128::from(t.pnl);
        fees += i128::from(t.fees);
        let equity = start + net;
        top = top.max(equity);
        let down = top - equity;
        max_down = max_down.max(down);
        if top > 0 {
            max_down_pct = max_down_pct.max(down as f64 * 100.0 / top as f64);
        }
    }
    let ratio = |a: f64, b: u32| if b == 0 { 0.0 } else { a / f64::from(b) };
    let clamp = |v: i128| v.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
    Stats {
        count,
        wins,
        losses,
        win_rate: ratio(f64::from(wins), count),
        total_r: total,
        average_r: ratio(total, count),
        profit_factor: (losses > 0).then(|| gross_win / -gross_loss),
        max_drawdown_r: max_dd,
        longest_losing_streak: longest,
        net_pnl: clamp(net),
        fees: clamp(fees),
        return_pct: if balance > 0 {
            net as f64 * 100.0 / balance as f64
        } else {
            0.0
        },
        balance: clamp(start + net),
        max_drawdown: clamp(max_down),
        max_drawdown_pct: max_down_pct,
    }
}

/// Lowercase hex SHA-256 over the candles laid out as six little-endian `i64` each:
/// open time, open, high, low, close, volume, oldest first.
pub fn candle_hash(candles: &[Candle]) -> String {
    let mut h = Sha256::new();
    for c in candles {
        for v in [c.open_time, c.open, c.high, c.low, c.close, c.volume] {
            h.update(v.to_le_bytes());
        }
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A replay session as saved in a `.replay` file.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayFile {
    pub instrument: Instrument,
    /// The step resolution: the timeframe of `candles`.
    pub base: Timeframe,
    /// Context before the start, the candles up to the cut, and maybe later ones.
    pub candles: Vec<Candle>,
    /// The cut when the replay began.
    pub start: i64,
    /// The close time of the last revealed candle.
    pub cut: i64,
    pub commands: Vec<Command>,
    /// The cut at which the replay caught up with real time, where its backtest ended;
    /// equal to `cut`, and no candle comes after it. `None` for a replay that had not.
    pub caught_up_at: Option<i64>,
    /// Drawings, notes and indicators made during the session, in the order they were made
    /// ([`crate::marks`]); written as version 3, and only when there are any.
    pub marks: Vec<Mark>,
    /// Balance and fee; a file of version 1 to 3 has the [`legacy_account`].
    pub account: Account,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FileInstrument {
    source: String,
    symbol: String,
    base: String,
    quote: String,
    price_scale: u8,
    qty_scale: u8,
}

/// The version alone; every other value is skipped without being stored.
#[derive(Deserialize)]
struct Head {
    version: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Body {
    #[allow(dead_code)]
    version: u32,
    instrument: FileInstrument,
    base: String,
    start: i64,
    cut: i64,
    #[serde(default)]
    caught_up_at: Option<i64>,
    sha256: String,
    /// Present only in version 4.
    #[serde(default)]
    account: Option<Account>,
    #[serde(deserialize_with = "capped_commands")]
    commands: Vec<Command>,
    /// Present only in version 3 and 4; `None` when the field is missing.
    #[serde(default, deserialize_with = "capped_marks")]
    marks: Option<Vec<Mark>>,
    #[serde(deserialize_with = "capped_candles")]
    candles: Vec<[i64; 6]>,
}

/// A version 1 file: indices into the candles of the chart's timeframe.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BodyV1 {
    #[allow(dead_code)]
    version: u32,
    instrument: FileInstrument,
    timeframe: String,
    start: u32,
    current: u32,
    sha256: String,
    #[serde(deserialize_with = "capped_commands_v1")]
    commands: Vec<CommandV1>,
    /// Never valid here: read only to refuse it with a reason, `null` too.
    #[serde(default, deserialize_with = "present")]
    marks: Option<serde::de::IgnoredAny>,
    #[serde(deserialize_with = "capped_candles")]
    candles: Vec<[i64; 6]>,
}

/// A version 1 command: `bar` indexes the file's candles.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum CommandV1 {
    Open {
        bar: u32,
        side: Side,
        stop: i64,
        take: i64,
    },
    Edit {
        bar: u32,
        #[serde(default)]
        stop: Option<i64>,
        #[serde(default)]
        take: Option<i64>,
    },
    Close {
        bar: u32,
    },
}

impl CommandV1 {
    fn bar(&self) -> u32 {
        match *self {
            CommandV1::Open { bar, .. }
            | CommandV1::Edit { bar, .. }
            | CommandV1::Close { bar } => bar,
        }
    }

    fn at(self, time: i64) -> Command {
        match self {
            CommandV1::Open {
                side, stop, take, ..
            } => Command::Open {
                time,
                side,
                stop,
                take,
            },
            CommandV1::Edit { stop, take, .. } => Command::Edit { time, stop, take },
            CommandV1::Close { .. } => Command::Close { time },
        }
    }
}

/// A version 1 session in times: each bar index becomes that bar's close time on the
/// file's timeframe, which is the base. Indices must satisfy the version 1 rules.
fn from_v1(
    tf: Timeframe,
    candles: &[Candle],
    start: u32,
    current: u32,
    commands: &[CommandV1],
) -> Result<(i64, i64, Vec<Command>), String> {
    if start > current || current as usize >= candles.len() {
        return Err(format!(
            "start {start} and current {current} must satisfy start <= current < {} candles",
            candles.len()
        ));
    }
    let close = |bar: u32| tf.close_time(candles[bar as usize].open_time);
    let commands = commands
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let bar = c.bar();
            if bar < start || bar > current {
                return Err(format!(
                    "command {}: bar {bar} is outside the replay ({start}..={current})",
                    i + 1
                ));
            }
            Ok(c.at(close(bar)))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok((close(start), close(current), commands))
}

/// A JSON array read into a `Vec` of at most `max` elements: the element after the cap
/// fails the file at once, so a hostile file cannot make it allocate more.
struct Capped<T> {
    max: usize,
    what: &'static str,
    item: std::marker::PhantomData<T>,
}

impl<T> Capped<T> {
    fn new(max: usize, what: &'static str) -> Self {
        Capped {
            max,
            what,
            item: std::marker::PhantomData,
        }
    }
}

impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Capped<T> {
    type Value = Vec<T>;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "an array of at most {} {}", self.max, self.what)
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
        let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(self.max));
        while let Some(v) = seq.next_element()? {
            if out.len() == self.max {
                return Err(serde::de::Error::custom(format!(
                    "at most {} {}",
                    self.max, self.what
                )));
            }
            out.push(v);
        }
        Ok(out)
    }
}

fn capped_commands<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Command>, D::Error> {
    d.deserialize_seq(Capped::new(MAX_COMMANDS, "commands"))
}

fn capped_commands_v1<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<CommandV1>, D::Error> {
    d.deserialize_seq(Capped::new(MAX_COMMANDS, "commands"))
}

/// Any value, `null` included, as present.
fn present<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<serde::de::IgnoredAny>, D::Error> {
    serde::de::IgnoredAny::deserialize(d).map(Some)
}

fn capped_marks<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Vec<Mark>>, D::Error> {
    d.deserialize_seq(Capped::new(MAX_MARKS, "marks")).map(Some)
}

fn capped_candles<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<[i64; 6]>, D::Error> {
    d.deserialize_seq(Capped::new(MAX_CANDLES, "candles"))
}

/// The parts every file version has, checked: instrument, candles of `base` and their hash.
fn checked(
    base: Timeframe,
    instrument: FileInstrument,
    rows: &[[i64; 6]],
    sha256: &str,
) -> Result<(Instrument, Vec<Candle>), String> {
    check_instrument(&instrument)?;
    let candles: Vec<Candle> = rows
        .iter()
        .map(|&[open_time, open, high, low, close, volume]| Candle {
            open_time,
            open,
            high,
            low,
            close,
            volume,
        })
        .collect();
    check_candles(base, &candles)?;
    if candle_hash(&candles) != sha256 {
        return Err("the candles do not match the file's sha256".into());
    }
    let i = instrument;
    let instrument = Instrument {
        id: InstrumentId {
            source: i.source,
            symbol: i.symbol,
        },
        base: i.base,
        quote: i.quote,
        price_scale: i.price_scale,
        qty_scale: i.qty_scale,
    };
    Ok((instrument, candles))
}

fn timeframe(code: &str) -> Result<Timeframe, String> {
    Timeframe::from_code(code).ok_or_else(|| format!("unknown timeframe {code:?}"))
}

impl ReplayFile {
    /// The session with every price (levels, order prices and the balance too) at
    /// `price_scale` and every volume and order quantity at `qty_scale` decimals (rounded
    /// half away from zero); `None` when a value overflows. The result
    /// may break a rule after rounding: check its candles and marks and simulate it again.
    pub fn rescaled(&self, price_scale: u8, qty_scale: u8) -> Option<ReplayFile> {
        let (pf, qf) = (self.instrument.price_scale, self.instrument.qty_scale);
        let px = |v: i64| rescale_ticks(v, pf, price_scale);
        let candles = self
            .candles
            .iter()
            .map(|c| {
                Some(Candle {
                    open_time: c.open_time,
                    open: px(c.open)?,
                    high: px(c.high)?,
                    low: px(c.low)?,
                    close: px(c.close)?,
                    volume: rescale_ticks(c.volume, qf, qty_scale)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let qx = |v: i64| rescale_ticks(v, qf, qty_scale);
        // `Some(None)`: no level to move; `None`: it overflowed.
        let level = |v: Option<i64>| match v {
            None => Some(None),
            Some(x) => px(x).map(Some),
        };
        let commands = self
            .commands
            .iter()
            .map(|c| {
                Some(match *c {
                    Command::Open {
                        time,
                        side,
                        stop,
                        take,
                    } => Command::Open {
                        time,
                        side,
                        stop: px(stop)?,
                        take: px(take)?,
                    },
                    Command::Edit { time, stop, take } => Command::Edit {
                        time,
                        stop: level(stop)?,
                        take: level(take)?,
                    },
                    Command::Close { time } => Command::Close { time },
                    Command::Order {
                        time,
                        id,
                        side,
                        kind,
                        qty,
                        price,
                        stop,
                        take,
                    } => Command::Order {
                        time,
                        id,
                        side,
                        kind,
                        qty: qx(qty)?,
                        price: level(price)?,
                        stop: level(stop)?,
                        take: level(take)?,
                    },
                    Command::Cancel { time, id } => Command::Cancel { time, id },
                    Command::Modify {
                        time,
                        id,
                        price,
                        qty,
                    } => Command::Modify {
                        time,
                        id,
                        price: level(price)?,
                        qty: match qty {
                            None => None,
                            Some(q) => Some(qx(q)?),
                        },
                    },
                    Command::Protect {
                        time,
                        stop,
                        take,
                        no_take,
                    } => Command::Protect {
                        time,
                        stop: level(stop)?,
                        take: level(take)?,
                        no_take,
                    },
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let marks = self
            .marks
            .iter()
            .map(|m| {
                let body = match &m.body {
                    MarkBody::Draw { id, shape, label } => MarkBody::Draw {
                        id: id.clone(),
                        shape: shape.rescaled(pf, price_scale)?,
                        label: label.clone(),
                    },
                    other => other.clone(),
                };
                Some(Mark { time: m.time, body })
            })
            .collect::<Option<Vec<_>>>()?;
        let account = Account {
            balance: px(self.account.balance)?,
            ..self.account
        };
        let mut instrument = self.instrument.clone();
        instrument.price_scale = price_scale;
        instrument.qty_scale = qty_scale;
        Some(ReplayFile {
            instrument,
            candles,
            commands,
            marks,
            account,
            ..self.clone()
        })
    }

    /// [`simulate`] over this file's session; a session that caught up ended its backtest
    /// there ([`Simulation::at_real_time`]).
    pub fn simulate(&self) -> Result<Simulation, String> {
        if let Some(t) = self.caught_up_at {
            if t != self.cut {
                return Err(format!(
                    "the replay caught up at {t}, which is not its cut {}",
                    self.cut
                ));
            }
            if revealed(self.base, &self.candles, self.cut).len() != self.candles.len() {
                return Err("a replay that caught up has no candle after its cut".into());
            }
        }
        let i = &self.instrument;
        let sim = simulate(
            self.base,
            &self.candles,
            self.start,
            self.cut,
            (i.price_scale, i.qty_scale),
            self.account,
            &self.commands,
        )?;
        Ok(if self.caught_up_at.is_some() {
            sim.at_real_time()
        } else {
            sim
        })
    }

    /// The file text: JSON with one command, one mark and one candle
    /// (`[time, open, high, low, close, volume]`) per line, so two files diff well. The
    /// version is the oldest that holds the session: 4, with `"account"` after the
    /// instrument, for an account other than the [`legacy_account`] or an order command;
    /// otherwise 3 with marks (`"marks"` after the commands) and 2 without, the same bytes as
    /// before.
    pub fn to_json(&self) -> String {
        let i = &self.instrument;
        let instrument = FileInstrument {
            source: i.id.source.clone(),
            symbol: i.id.symbol.clone(),
            base: i.base.clone(),
            quote: i.quote.clone(),
            price_scale: i.price_scale,
            qty_scale: i.qty_scale,
        };
        let lines = |items: Vec<String>| -> String {
            if items.is_empty() {
                "[]".into()
            } else {
                format!("[\n    {}\n  ]", items.join(",\n    "))
            }
        };
        let commands = lines(self.commands.iter().map(line).collect());
        let v4 = self.account != legacy_account(i.price_scale)
            || !self.commands.iter().all(Command::is_legacy);
        let (version, marks) = if self.marks.is_empty() {
            (2, String::new())
        } else {
            let marks = lines(self.marks.iter().map(line).collect());
            (3, format!("  \"marks\": {marks},\n"))
        };
        let (version, account) = if v4 {
            (
                VERSION,
                format!("  \"account\": {},\n", line(&self.account)),
            )
        } else {
            (version, String::new())
        };
        let candles = lines(
            self.candles
                .iter()
                .map(|c| {
                    format!(
                        "[{}, {}, {}, {}, {}, {}]",
                        c.open_time, c.open, c.high, c.low, c.close, c.volume
                    )
                })
                .collect(),
        );
        let caught_up = self
            .caught_up_at
            .map_or(String::new(), |t| format!("  \"caughtUpAt\": {t},\n"));
        format!(
            "{{\n  \"version\": {version},\n  \"instrument\": {},\n{account}  \"base\": {},\n  \"start\": {},\n  \"cut\": {},\n{caught_up}  \"sha256\": \"{}\",\n  \"commands\": {commands},\n{marks}  \"candles\": {candles}\n}}\n",
            line(&instrument),
            line(&self.base.code()),
            self.start,
            self.cut,
            candle_hash(&self.candles),
        )
    }

    /// Reads a file of version 1 to 4 and checks everything: size, version, limits, candle
    /// order and range, the hash, the account, that the commands simulate and, for version 3
    /// and 4, the marks ([`check_all`]). Only version 3 and 4 may hold `marks`; a missing or
    /// empty list is no marks. Only version 4 holds the account (required there) and the
    /// order commands; older files get the [`legacy_account`]. A version 1 file comes back in
    /// times ([`from_v1`]), so saving it again writes version 2. Returns the file and its
    /// simulation.
    pub fn from_json(bytes: &[u8]) -> Result<(ReplayFile, Simulation), String> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(format!(
                "the replay file is {} MiB; the limit is {} MiB",
                bytes.len() / (1024 * 1024),
                MAX_FILE_BYTES / (1024 * 1024)
            ));
        }
        // A first pass reads only the version (it stores nothing else), so a newer file is
        // refused for its version rather than for a field this version does not know.
        let head: Head =
            serde_json::from_slice(bytes).map_err(|e| format!("not a replay file: {e}"))?;
        let not_a_file = |e: serde_json::Error| format!("not a replay file: {e}");
        let no_marks = |v: u32| format!("a version {v} file has no marks; marks need version 3");
        let file = match head.version {
            1 => {
                let body: BodyV1 = serde_json::from_slice(bytes).map_err(not_a_file)?;
                if body.marks.is_some() {
                    return Err(no_marks(1));
                }
                let base = timeframe(&body.timeframe)?;
                let (instrument, candles) =
                    checked(base, body.instrument, &body.candles, &body.sha256)?;
                let (start, cut, commands) =
                    from_v1(base, &candles, body.start, body.current, &body.commands)?;
                ReplayFile {
                    account: legacy_account(instrument.price_scale),
                    instrument,
                    base,
                    candles,
                    start,
                    cut,
                    commands,
                    caught_up_at: None,
                    marks: Vec::new(),
                }
            }
            v @ 2..=VERSION => {
                let body: Body = serde_json::from_slice(bytes).map_err(not_a_file)?;
                if v == 2 && body.marks.is_some() {
                    return Err(no_marks(2));
                }
                let account = match (v, body.account) {
                    (VERSION, Some(a)) => a,
                    (VERSION, None) => return Err("a version 4 file needs an account".into()),
                    (v, Some(_)) => {
                        return Err(format!(
                            "a version {v} file has no account; an account needs version 4"
                        ));
                    }
                    (_, None) => legacy_account(body.instrument.price_scale),
                };
                if v < VERSION
                    && let Some(i) = body.commands.iter().position(|c| !c.is_legacy())
                {
                    return Err(format!(
                        "command {}: a version {v} file has only open, edit and close commands; {} needs version 4",
                        i + 1,
                        body.commands[i].kind()
                    ));
                }
                account.check()?;
                let base = timeframe(&body.base)?;
                let (instrument, candles) =
                    checked(base, body.instrument, &body.candles, &body.sha256)?;
                ReplayFile {
                    instrument,
                    base,
                    candles,
                    start: body.start,
                    cut: body.cut,
                    commands: body.commands,
                    caught_up_at: body.caught_up_at,
                    marks: body.marks.unwrap_or_default(),
                    account,
                }
            }
            v => {
                return Err(format!(
                    "replay file version {v} is not supported (this app reads versions 1 to {VERSION})"
                ));
            }
        };
        let sim = file.simulate()?;
        check_all(&file.marks, file.base, &file.candles, file.start, file.cut)?;
        Ok((file, sim))
    }
}

/// Candles of the `base` timeframe as a file may hold them: every number and every close time
/// inside ±(2^53 - 1) (so a start, cut or catch-up time, each a close time, is too), each
/// opening on a `base` bucket boundary, strictly ascending open times (on the grid that also
/// rules out overlaps), low ≤ open, close ≤ high and a volume that is not negative. The 3d
/// grid is the pair's own (Binance counts it from the pair's first daily candle, not from
/// the epoch): 3d candles open at midnight UTC, a whole number of 3 days after the first.
pub fn check_candles(base: Timeframe, candles: &[Candle]) -> Result<(), String> {
    for (i, c) in candles.iter().enumerate() {
        for v in [c.open_time, c.open, c.high, c.low, c.close, c.volume] {
            if v.unsigned_abs() > JS_SAFE_MAX.unsigned_abs() {
                return Err(format!("candle {i}: {v} is outside ±(2^53 - 1)"));
            }
        }
        let closes = base.close_time(c.open_time);
        if closes > JS_SAFE_MAX {
            return Err(format!(
                "candle {i}: its close time {closes} is outside ±(2^53 - 1)"
            ));
        }
        let on_grid = match base {
            Timeframe::D3 => {
                Timeframe::D1.bucket_start(c.open_time) == c.open_time
                    && base
                        .fixed_ms()
                        .is_some_and(|ms| (c.open_time - candles[0].open_time) % ms == 0)
            }
            _ => base.bucket_start(c.open_time) == c.open_time,
        };
        if !on_grid {
            return Err(format!(
                "candle {i}: open time {} is not on the {} grid",
                c.open_time,
                base.code()
            ));
        }
        if c.low > c.open.min(c.close) {
            return Err(format!(
                "candle {i}: low must be at most the open and the close"
            ));
        }
        if c.high < c.open.max(c.close) {
            return Err(format!(
                "candle {i}: high must be at least the open and the close"
            ));
        }
        if c.volume < 0 {
            return Err(format!("candle {i}: volume must not be negative"));
        }
        if i > 0 && candles[i - 1].open_time >= c.open_time {
            return Err(format!("candle {i}: open times must go up"));
        }
    }
    Ok(())
}

/// A file's instrument is only as trusted as the file: scales the tick maths can use, and
/// names of the length and characters the providers give.
fn check_instrument(i: &FileInstrument) -> Result<(), String> {
    for (what, v) in [("price", i.price_scale), ("quantity", i.qty_scale)] {
        if v > MAX_SCALE {
            return Err(format!(
                "the instrument's {what} scale {v} is above {MAX_SCALE}"
            ));
        }
    }
    let ok = |s: &str| {
        !s.is_empty()
            && s.len() <= MAX_NAME_BYTES
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    for (what, v) in [
        ("source", &i.source),
        ("symbol", &i.symbol),
        ("base", &i.base),
        ("quote", &i.quote),
    ] {
        if !ok(v) {
            return Err(format!(
                "the instrument's {what} must be 1 to {MAX_NAME_BYTES} characters from A-Z, a-z, 0-9, ., _ and -"
            ));
        }
    }
    Ok(())
}

/// One-line JSON, for [`ReplayFile::to_json`].
fn line<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("plain data always serialises")
}

#[cfg(test)]
mod tests {
    use serde::Deserializer as _;

    use super::Capped;

    #[test]
    fn capped_stops_at_the_first_element_past_the_cap() {
        // Elements past the cap are never read: the broken tail would be a syntax error.
        let mut de = serde_json::Deserializer::from_str("[1, 2, 3, 4, ???");
        let err = de
            .deserialize_seq(Capped::<i64>::new(3, "numbers"))
            .unwrap_err();
        assert!(err.to_string().starts_with("at most 3 numbers"), "{err}");
        let mut ok = serde_json::Deserializer::from_str("[1, 2, 3]");
        assert_eq!(
            ok.deserialize_seq(Capped::<i64>::new(3, "numbers"))
                .unwrap(),
            vec![1, 2, 3]
        );
    }
}
