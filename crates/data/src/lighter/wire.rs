use sandchart_core::decimal::JS_SAFE_MAX;
use sandchart_core::{Candle, Instrument, InstrumentId, parse_scaled_rounded};
use serde::Deserialize;
use serde_json::value::RawValue;

use super::SOURCE;
use crate::{DayChange, ProviderError};

#[derive(Deserialize)]
pub(super) struct MarketList {
    pub code: u16,
    #[serde(default)]
    pub order_book_details: Vec<MarketRow>,
    #[serde(default)]
    pub spot_order_book_details: Vec<MarketRow>,
}

#[derive(Deserialize)]
pub(super) struct MarketRow {
    market_id: u32,
    market_type: String,
    symbol: String,
    status: String,
    supported_price_decimals: u8,
    supported_size_decimals: u8,
    last_trade_price: Option<Box<RawValue>>,
    daily_price_change: Option<Box<RawValue>>,
}

pub(super) struct Market {
    pub id: u32,
    pub instrument: Instrument,
    last_trade_price: Option<Box<RawValue>>,
    daily_price_change: Option<Box<RawValue>>,
}

impl MarketRow {
    pub fn into_market(self) -> Option<Market> {
        if self.status != "active"
            || self.supported_price_decimals > 15
            || self.supported_size_decimals > 15
        {
            return None;
        }
        let (symbol, base, quote) = match self.market_type.as_str() {
            "perp" if !self.symbol.is_empty() => {
                (format!("{}-PERP", self.symbol), self.symbol, "USD".into())
            }
            "spot" => {
                let (base, quote) = self.symbol.split_once('/')?;
                (format!("{base}-{quote}"), base.into(), quote.into())
            }
            _ => return None,
        };
        Some(Market {
            id: self.market_id,
            instrument: Instrument {
                id: InstrumentId {
                    source: SOURCE.into(),
                    symbol,
                },
                base,
                quote,
                price_scale: self.supported_price_decimals,
                qty_scale: self.supported_size_decimals,
            },
            last_trade_price: self.last_trade_price,
            daily_price_change: self.daily_price_change,
        })
    }
}

impl Market {
    pub fn day_change(&self, inst: &Instrument) -> Option<DayChange> {
        let last = ticks(self.last_trade_price.as_deref()?, inst.price_scale).ok()?;
        let change = ticks(self.daily_price_change.as_deref()?, 2).ok()?;
        Some(DayChange {
            id: inst.id.clone(),
            last,
            change_bp: i32::try_from(change).ok()?,
        })
    }
}

#[derive(Deserialize)]
pub(super) struct CandlePage {
    pub code: u16,
    #[serde(default, rename = "c")]
    pub candles: Vec<CandleRow>,
}

#[derive(Deserialize)]
pub(super) struct CandleRow {
    t: i64,
    o: Option<Box<RawValue>>,
    h: Option<Box<RawValue>>,
    l: Option<Box<RawValue>>,
    c: Option<Box<RawValue>>,
    v: Option<Box<RawValue>>,
}

impl CandleRow {
    pub fn into_candle(self, inst: &Instrument) -> Result<Candle, ProviderError> {
        let price = |value: Option<Box<RawValue>>| {
            value
                .as_deref()
                .map_or(Ok(0), |value| ticks(value, inst.price_scale))
        };
        if !(0..=JS_SAFE_MAX).contains(&self.t) {
            return Err(ProviderError::Parse(
                "invalid Lighter candle timestamp".into(),
            ));
        }
        Ok(Candle {
            open_time: self.t,
            open: price(self.o)?,
            high: price(self.h)?,
            low: price(self.l)?,
            close: price(self.c)?,
            volume: self
                .v
                .as_deref()
                .map_or(Ok(0), |v| ticks(v, inst.qty_scale))?,
        })
    }
}

fn ticks(raw: &RawValue, scale: u8) -> Result<i64, ProviderError> {
    let bad = || ProviderError::Parse(format!("invalid Lighter decimal: {raw}"));
    let value = raw.get().trim_matches('"');
    // RawValue сохраняет все цифры числа из JSON. Экспоненту разворачиваем
    // десятичным сдвигом, чтобы не терять точность при переводе в тики.
    let expanded;
    let value = if let Some((mantissa, exponent)) = value.split_once(['e', 'E']) {
        let exponent: i16 = exponent.parse().map_err(|_| bad())?;
        if !(-324..=308).contains(&exponent) {
            return Err(bad());
        }
        let (sign, mantissa) = mantissa
            .strip_prefix('-')
            .map_or(("", mantissa), |m| ("-", m));
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits = format!("{whole}{fraction}");
        let point = whole.len() as i64 + i64::from(exponent);
        expanded = if point <= 0 {
            format!("{sign}0.{}{digits}", "0".repeat((-point) as usize))
        } else if point as usize >= digits.len() {
            format!(
                "{sign}{digits}{}",
                "0".repeat(point as usize - digits.len())
            )
        } else {
            let (left, right) = digits.split_at_checked(point as usize).ok_or_else(bad)?;
            format!("{sign}{left}.{right}")
        };
        &expanded
    } else {
        value
    };
    let ticks = parse_scaled_rounded(value, scale).map_err(|_| bad())?;
    if !(-JS_SAFE_MAX..=JS_SAFE_MAX).contains(&ticks) {
        return Err(bad());
    }
    Ok(ticks)
}
