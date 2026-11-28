//! Anonymized view of a replay session for an AI agent: real prices become an index where
//! the session's reference price is 100.0000, and times become bar labels, so the agent
//! cannot recognize the real market from memory.

use crate::decimal::{JS_SAFE_MAX, format_scaled};
use crate::model::Candle;
use crate::timeframe::{Timeframe, civil_date};
use serde::Serialize;

/// Decimal places of an index value: index units are `10^-4`, so 100.0000 is `1_000_000`.
pub const INDEX_SCALE: u32 = 4;

/// Index units of the reference price: 100.0000.
const INDEX_REF: i128 = 100 * 10_000;

const DAY_MS: i64 = 86_400_000;
/// Most months [`Anon::bar_open`] walks from the start on a calendar-month base.
pub const MAX_MONTH_BARS: u64 = 100_000;
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// How [`Anon::ticks`] rounds an index that falls between two ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Round {
    Down,
    Up,
    /// Half away from zero.
    Nearest,
}

/// Index prices of one session: the reference price (the close at the session's start) is
/// 100.0000. Made by [`Anon::new`] only, which refuses a reference or a mean volume that is
/// not positive (either is a divisor).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anon {
    /// The reference price in ticks.
    ref_ticks: i64,
    /// Close time of the base candle (bar 0), which is the open time of bar 1.
    start: i64,
    /// Timeframe the bars are counted in.
    base: Timeframe,
    /// Mean volume of the bars before the start, the unit of [`Anon::volume`].
    mean_volume: i64,
}

impl Anon {
    /// Fails when the reference price or the mean volume is not positive.
    pub fn new(
        ref_ticks: i64,
        start: i64,
        base: Timeframe,
        mean_volume: i64,
    ) -> Result<Anon, String> {
        if ref_ticks <= 0 {
            return Err("the reference price of an anonymized session must be above zero".into());
        }
        if mean_volume <= 0 {
            return Err("the mean volume of an anonymized session must be above zero".into());
        }
        Ok(Anon {
            ref_ticks,
            start,
            base,
            mean_volume,
        })
    }

    /// Ticks as index units at [`INDEX_SCALE`], rounded half away from zero. A tick inside
    /// ±(2^53 - 1) against a one-tick reference would overflow `i64`; such a value
    /// saturates, and no real session has a reference that small next to its prices.
    pub fn index(&self, ticks: i64) -> i64 {
        let n = i128::from(ticks) * INDEX_REF;
        let v = div_round(n, i128::from(self.ref_ticks), Round::Nearest);
        i64::try_from(v).unwrap_or(if v < 0 { i64::MIN } else { i64::MAX })
    }

    /// Index units back to a tick. Fails when the tick is outside ±(2^53 - 1), the range
    /// the UI can hold.
    pub fn ticks(&self, index: i64, round: Round) -> Result<i64, String> {
        let n = i128::from(index) * i128::from(self.ref_ticks);
        let v = div_round(n, INDEX_REF, round);
        let max = i128::from(JS_SAFE_MAX);
        if v.abs() > max {
            return Err("the level is outside the price range of this session".into());
        }
        Ok(i64::try_from(v).expect("checked against the safe range"))
    }

    /// Where a bar opening at `open_time` sits, e.g. `"bar 37, Tue 08:00 UTC"`. Bar 0 is the
    /// base candle that closed at `start`, bar 1 the one opening then; earlier bars count
    /// down (`bar -1`). The weekday and time are the bar's open in UTC.
    pub fn label(&self, open_time: i64) -> String {
        let bar = self.bar_number(open_time);
        let day = open_time.div_euclid(DAY_MS);
        // 1970-01-01 was a Thursday, the fourth day of a week that starts on Monday.
        let weekday = WEEKDAYS[(day + 3).rem_euclid(7) as usize];
        let minutes = open_time.rem_euclid(DAY_MS) / 60_000;
        format!(
            "bar {bar}, {weekday} {:02}:{:02} UTC",
            minutes / 60,
            minutes % 60
        )
    }

    /// The number of the bar opening at `open_time`, as [`Anon::label`] shows it: bar 0 is
    /// the base candle that closed at `start`, bar 1 the one opening then.
    pub fn bar_number(&self, open_time: i64) -> i64 {
        if let Some(ms) = self.base.fixed_ms() {
            return (open_time - self.start).div_euclid(ms) + 1;
        }
        // Calendar months differ in length: walk the month buckets.
        let (mut n, mut cur) = (1, self.start);
        if open_time >= self.start {
            while self.base.bucket_end(cur) <= open_time {
                cur = self.base.bucket_end(cur);
                n += 1;
            }
        } else {
            while cur > open_time {
                cur = self.base.bucket_start(cur - 1);
                n -= 1;
            }
        }
        n
    }

    /// The open time of bar `number`, the inverse of [`Anon::bar_number`]; `None` when that
    /// time is outside ±(2^53 - 1) (or, on a calendar-month base, more than
    /// [`MAX_MONTH_BARS`] months away from the start).
    pub fn bar_open(&self, number: i64) -> Option<i64> {
        let safe = |t: i64| t.unsigned_abs() <= JS_SAFE_MAX.unsigned_abs();
        if let Some(ms) = self.base.fixed_ms() {
            return number
                .checked_sub(1)?
                .checked_mul(ms)
                .and_then(|d| self.start.checked_add(d))
                .filter(|&t| safe(t));
        }
        if number.unsigned_abs() > MAX_MONTH_BARS {
            return None;
        }
        // Calendar months differ in length: walk the month buckets.
        let mut cur = self.start;
        for _ in number..1 {
            cur = self.base.bucket_start(cur - 1);
        }
        for _ in 1..number {
            cur = self.base.bucket_end(cur);
        }
        Some(cur).filter(|&t| safe(t))
    }

    /// A volume in hundredths of the mean volume, rounded half away from zero: what the
    /// agent reads as [`Anon::volume`] and its indicators get as the bar's volume.
    pub fn volume_hundredths(&self, v: i64) -> i64 {
        let h = div_round(
            i128::from(v) * 100,
            i128::from(self.mean_volume),
            Round::Nearest,
        );
        i64::try_from(h).unwrap_or(if h < 0 { i64::MIN } else { i64::MAX })
    }

    /// A volume as a multiple of the mean volume with two decimals, e.g. `"1.37"`.
    pub fn volume(&self, v: i64) -> String {
        let hundredths = self.volume_hundredths(v);
        let sign = if hundredths < 0 { "-" } else { "" };
        let h = hundredths.unsigned_abs();
        format!("{sign}{}.{:02}", h / 100, h % 100)
    }
}

/// Most bars one [`bar_summary`] returns.
pub const MAX_SUMMARY_BARS: usize = 200;

/// One bar as text for an agent. All fields are strings so no tick leaks as a number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryBar {
    pub label: String,
    pub open: String,
    pub high: String,
    pub low: String,
    pub close: String,
    pub volume: String,
}

/// The last `n` of `revealed`, oldest first. `n` above 200 is clamped to 200, and `n`
/// larger than the slice returns all of it. With `anon`, prices are index decimals, labels
/// are bar labels and volume is relative to the mean; without, prices are decimals at
/// `price_scale`, the label is the open time as ISO 8601 UTC (`2026-06-01T08:00Z`) and
/// volume is the decimal at `qty_scale`.
pub fn bar_summary(
    revealed: &[Candle],
    n: usize,
    price_scale: u8,
    qty_scale: u8,
    anon: Option<&Anon>,
) -> Vec<SummaryBar> {
    let n = n.min(MAX_SUMMARY_BARS).min(revealed.len());
    revealed[revealed.len() - n..]
        .iter()
        .map(|c| match anon {
            Some(a) => {
                let px = |t| format_scaled(a.index(t), INDEX_SCALE as u8);
                SummaryBar {
                    label: a.label(c.open_time),
                    open: px(c.open),
                    high: px(c.high),
                    low: px(c.low),
                    close: px(c.close),
                    volume: a.volume(c.volume),
                }
            }
            None => {
                let px = |t| format_scaled(t, price_scale);
                SummaryBar {
                    label: iso_minute(c.open_time),
                    open: px(c.open),
                    high: px(c.high),
                    low: px(c.low),
                    close: px(c.close),
                    volume: format_scaled(c.volume, qty_scale),
                }
            }
        })
        .collect()
}

/// `2026-06-01T08:00Z` for a time in milliseconds since the epoch.
fn iso_minute(ms: i64) -> String {
    let (y, m, d) = civil_date(ms.div_euclid(DAY_MS));
    let minutes = ms.rem_euclid(DAY_MS) / 60_000;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}Z",
        minutes / 60,
        minutes % 60
    )
}

/// `n / d` for `d > 0`, rounded as asked.
fn div_round(n: i128, d: i128, round: Round) -> i128 {
    let floor = n.div_euclid(d);
    let rem = n.rem_euclid(d);
    if rem == 0 {
        return floor;
    }
    match round {
        Round::Down => floor,
        Round::Up => floor + 1,
        Round::Nearest => match (rem * 2).cmp(&d) {
            std::cmp::Ordering::Less => floor,
            std::cmp::Ordering::Greater => floor + 1,
            // A half: away from zero.
            std::cmp::Ordering::Equal => {
                if n < 0 {
                    floor
                } else {
                    floor + 1
                }
            }
        },
    }
}
