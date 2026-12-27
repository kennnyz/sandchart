use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use reqwest::StatusCode;
use sandchart_core::aggregate::aggregate_buckets;
use sandchart_core::{Candle, Instrument, Timeframe};
use serde::de::DeserializeOwned;
use tokio::time::Instant;

use super::wire::{CandlePage, Market, MarketList};
use super::{Lighter, base_timeframe, now_ms};
use crate::ProviderError;

// Один слот оставляем на случай, когда API включает свечу на правой границе.
const PAGE: u16 = 499;
const QUOTE_TTL: Duration = Duration::from_secs(10);

type Markets = BTreeMap<String, Market>;
pub(super) type MarketCache = Option<(Instant, Arc<Markets>)>;

impl Lighter {
    pub(super) async fn markets(&self) -> Result<Arc<Markets>, ProviderError> {
        let mut cache = self.markets.lock().await;
        if let Some((at, markets)) = &*cache
            && at.elapsed() < QUOTE_TTL
        {
            return Ok(Arc::clone(markets));
        }

        let markets: MarketList = self.get_json("api/v1/orderBookDetails", &[]).await?;
        check_code(markets.code)?;
        let markets = Arc::new(
            markets
                .order_book_details
                .into_iter()
                .chain(markets.spot_order_book_details)
                .filter_map(|row| row.into_market())
                .map(|market| (market.instrument.id.symbol.clone(), market))
                .collect(),
        );
        *cache = Some((Instant::now(), Arc::clone(&markets)));
        Ok(markets)
    }

    pub(super) async fn market_id(&self, inst: &Instrument) -> Result<u32, ProviderError> {
        // При открытии сохранённого инструмента после перезапуска список
        // рынков может ещё загружаться в фоновом режиме.
        self.markets()
            .await?
            .get(&inst.id.symbol)
            .map(|market| market.id)
            .ok_or_else(|| {
                ProviderError::Parse(format!("unknown Lighter market {}", inst.id.symbol))
            })
    }

    pub(super) async fn fetch_history(
        &self,
        inst: &Instrument,
        tf: Timeframe,
        end_before: Option<i64>,
        limit: u16,
    ) -> Result<Vec<Candle>, ProviderError> {
        let now = now_ms();
        let before = end_before.unwrap_or(now).min(now);
        if limit == 0 || before <= 0 {
            return Ok(vec![]);
        }
        let base = base_timeframe(tf);
        let mut start = before;
        for _ in 0..limit {
            start = tf.bucket_start(start - 1);
        }
        let end = tf.bucket_end(before - 1).min(base.bucket_end(now));
        let market = self.market_id(inst).await?;
        let bars = self
            .native_history(inst, market, base, start.max(0), end)
            .await?;
        let mut bars = if base == tf {
            bars
        } else {
            aggregate_buckets(&bars, tf).map_err(ProviderError::Parse)?
        };
        bars.retain(|c| c.open_time < before);
        Ok(bars)
    }

    /// Возвращает базовые свечи из полуоткрытого диапазона [start, end).
    pub(super) async fn native_history(
        &self,
        inst: &Instrument,
        market: u32,
        tf: Timeframe,
        start: i64,
        mut end: i64,
    ) -> Result<Vec<Candle>, ProviderError> {
        let step = tf.fixed_ms().expect("Lighter intervals have fixed length");
        let mut pages = Vec::new();
        while end > start {
            let page_start = start.max(end - i64::from(PAGE) * step);
            let qty = (end - page_start) / step;
            let response: CandlePage = self
                .get_json(
                    "api/v1/candles",
                    &[
                        ("market_id", market.to_string()),
                        ("resolution", tf.code().into()),
                        ("start_timestamp", (page_start / 1000).to_string()),
                        ("end_timestamp", (end / 1000).to_string()),
                        ("count_back", qty.to_string()),
                        ("set_timestamp_to_end", "false".into()),
                    ],
                )
                .await?;
            check_code(response.code)?;
            let mut page = response
                .candles
                .into_iter()
                .map(|c| c.into_candle(inst))
                .collect::<Result<Vec<_>, _>>()?;
            page.retain(|c| (page_start..end).contains(&c.open_time));
            page.sort_by_key(|c| c.open_time);
            page.dedup_by_key(|c| c.open_time);
            if page.is_empty() {
                break;
            }
            pages.push(page);
            end = page_start;
        }
        Ok(pages.into_iter().rev().flatten().collect())
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T, ProviderError> {
        let url = self.rest.join(path).expect("static path");
        let response = self
            .net
            .get(url)?
            .query(query)
            .send()
            .await
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        let status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS {
            let retry_after_s = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok()?.parse().ok())
                .unwrap_or(60);
            return Err(ProviderError::RateLimited { retry_after_s });
        }
        if matches!(
            status,
            StatusCode::FORBIDDEN | StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS
        ) {
            return Err(ProviderError::Blocked {
                status: status.as_u16(),
            });
        }
        if !status.is_success() {
            let body = response
                .text()
                .await
                .unwrap_or_default()
                .chars()
                .take(512)
                .collect();
            return Err(ProviderError::Http {
                status: status.as_u16(),
                body,
            });
        }
        response
            .json()
            .await
            .map_err(|e| ProviderError::Parse(format!("Lighter {path}: {e}")))
    }
}

fn check_code(code: u16) -> Result<(), ProviderError> {
    if code == 200 {
        Ok(())
    } else {
        Err(ProviderError::Parse(format!(
            "Lighter response code {code}"
        )))
    }
}
