//! REST calls: exchange info, klines and 24 h tickers.

use std::{collections::HashMap, time::Duration};

use reqwest::{Response, StatusCode, header::RETRY_AFTER};
use sandchart_core::{Candle, Instrument, Timeframe};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{
    Binance,
    wire::{ExchangeInfo, Ticker24h, parse_kline},
};
use crate::{DayChange, ProviderError};

const DEFAULT_RETRY_AFTER_S: u64 = 60;
/// The pair list is megabytes even when filtered; slow links need far more
/// than the client-wide timeout.
const EXCHANGE_INFO_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_KLINES: u16 = 1000;
const MAX_ERROR_BODY: usize = 512;

impl Binance {
    pub(super) async fn fetch_instruments(&self) -> Result<Vec<Instrument>, ProviderError> {
        // Unfiltered, Binance returns every symbol with every permission set
        // (~18 MB); asking only for trading spot pairs cuts it to ~2.6 MB.
        let query = [
            ("permissions", "SPOT".to_owned()),
            ("symbolStatus", "TRADING".to_owned()),
            ("showPermissionSets", "false".to_owned()),
        ];
        let info: ExchangeInfo = self
            .get_json("api/v3/exchangeInfo", &query, Some(EXCHANGE_INFO_TIMEOUT))
            .await?;
        Ok(info
            .symbols
            .into_iter()
            .filter_map(|s| s.into_instrument())
            .collect())
    }

    /// `limit` is clamped to Binance's maximum of 1000 candles per request.
    pub(super) async fn fetch_history(
        &self,
        inst: &Instrument,
        tf: Timeframe,
        end_before: Option<i64>,
        limit: u16,
    ) -> Result<Vec<Candle>, ProviderError> {
        let mut query = vec![
            ("symbol", inst.id.symbol.clone()),
            ("interval", tf.code().to_string()),
            ("limit", limit.clamp(1, MAX_KLINES).to_string()),
        ];
        if let Some(end) = end_before {
            query.push(("endTime", (end - 1).to_string()));
        }
        let rows: Vec<Vec<Value>> = self.get_json("api/v3/klines", &query, None).await?;
        let mut candles = rows
            .iter()
            .map(|row| parse_kline(row, inst))
            .collect::<Result<Vec<_>, _>>()?;
        candles.sort_by_key(|c| c.open_time);
        Ok(candles)
    }

    pub(super) async fn fetch_day_changes(
        &self,
        insts: &[Instrument],
    ) -> Result<Vec<DayChange>, ProviderError> {
        if insts.is_empty() {
            return Ok(vec![]);
        }
        let by_symbol: HashMap<&str, &Instrument> =
            insts.iter().map(|i| (i.id.symbol.as_str(), i)).collect();
        let symbols: Vec<&str> = insts.iter().map(|i| i.id.symbol.as_str()).collect();
        let symbols =
            serde_json::to_string(&symbols).map_err(|e| ProviderError::Parse(e.to_string()))?;
        let rows: Vec<Value> = self
            .get_json("api/v3/ticker/24hr", &[("symbols", symbols)], None)
            .await?;
        // One bad row must not cost the whole watchlist its quotes: skip it and say so.
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let parsed = serde_json::from_value::<Ticker24h>(row)
                .map_err(|e| ProviderError::Parse(e.to_string()))
                .and_then(|t| match by_symbol.get(t.symbol()) {
                    Some(inst) => t.into_day_change(inst).map(Some),
                    None => Ok(None),
                });
            match parsed {
                Ok(Some(change)) => out.push(change),
                Ok(None) => {}
                Err(e) => eprintln!("warning: skipping a 24h ticker row: {e}"),
            }
        }
        Ok(out)
    }

    /// GETs `path` from the current host, and from the next ones in turn when a host
    /// cannot serve it (see [`try_next_host`]). The host that answers becomes the current
    /// one. When every host fails, the current host's error is returned.
    async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
        timeout: Option<Duration>,
    ) -> Result<T, ProviderError> {
        let mut first_err = None;
        for i in self.rest.order() {
            let url = self
                .rest
                .url(i)
                .join(path)
                .map_err(|e| ProviderError::Network(format!("bad base URL: {e}")))?;
            let mut request = self.net.get(url)?.query(query);
            if let Some(t) = timeout {
                request = request.timeout(t);
            }
            match fetch_json(request).await {
                Ok(value) => {
                    self.rest.worked(i);
                    return Ok(value);
                }
                Err(e) if try_next_host(&e) => {
                    if self.rest.len() > 1 {
                        eprintln!(
                            "binance: {} failed ({e}), trying the next host",
                            self.rest.url(i)
                        );
                    }
                    first_err.get_or_insert(e);
                }
                Err(e) => return Err(e),
            }
        }
        Err(first_err.expect("at least one host was tried"))
    }
}

/// Whether another host may succeed where this one failed: the link was cut or frozen,
/// the body was not the expected JSON (a cut body or a page put in its place), the host
/// refused the region, or it failed on its own side. A rate limit or a bad request would
/// be the same on every host.
fn try_next_host(err: &ProviderError) -> bool {
    match err {
        ProviderError::Network(_) | ProviderError::Parse(_) | ProviderError::Blocked { .. } => true,
        ProviderError::Http { status, .. } => *status >= 500,
        _ => false,
    }
}

async fn fetch_json<T: DeserializeOwned>(
    request: reqwest::RequestBuilder,
) -> Result<T, ProviderError> {
    let response = request
        .send()
        .await
        .map_err(|e| ProviderError::Network(e.to_string()))?;
    let response = check_status(response).await?;
    response
        .json::<T>()
        .await
        .map_err(|e| ProviderError::Parse(e.to_string()))
}

async fn check_status(response: Response) -> Result<Response, ProviderError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    match status {
        StatusCode::TOO_MANY_REQUESTS | StatusCode::IM_A_TEAPOT => {
            let retry_after_s = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(DEFAULT_RETRY_AFTER_S);
            Err(ProviderError::RateLimited { retry_after_s })
        }
        StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS | StatusCode::FORBIDDEN => {
            Err(ProviderError::Blocked {
                status: status.as_u16(),
            })
        }
        _ => {
            let mut body = response.text().await.unwrap_or_default();
            body.truncate(body.floor_char_boundary(MAX_ERROR_BODY));
            Err(ProviderError::Http {
                status: status.as_u16(),
                body,
            })
        }
    }
}
