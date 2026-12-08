#!/usr/bin/env python3
"""Adds the expected indicator columns to reference.csv.

The first six columns (time, open, high, low, close, volume) are the bars,
written once from `sample_bars(300)`; this script keeps them and recomputes
every other column. It uses only the standard library and implements each
indicator from its textbook definition, independently of the Rust code:

* SMA: mean of the last n values.
* EMA: alpha = 2 / (n + 1), seeded with the SMA of the first n values.
* Bollinger: SMA(n) and population standard deviation (divide by n).
* RSI: Wilder; the average gain and the average loss are RMAs (alpha = 1 / n,
  seeded with the mean of the first n changes; the first change is at bar 1).
  RSI = 100 - 100 / (1 + avg_gain / avg_loss); 100 when the average loss is 0
  and the gain is not, 50 when both are 0.
* MACD: EMA(12) - EMA(26); signal = EMA(9) of the MACD line, starting where
  MACD is first defined; histogram = MACD - signal.
* Setups (long side, defaults ema=50, lookback=20), written as 0/1 columns
  because the CSV has no marker cells. With e[i] = EMA(ema) of the closes and
  L[i] = lowest low of the previous `lookback` bars (not bar i):
  setups_pb[i] = close[i] > e[i], low[i] <= e[i], and close[j] > e[j] for
  every j in i-lookback..i-1 (all e[j] defined); setups_sw[i] = i >= lookback,
  low[i] < L[i] and close[i] > L[i]. setups_both is the two together (the
  module marks that bar once, with the text PB+SW).
* ATR: true range TR[0] = high - low, TR[i] = max(high - low, |high - close[i-1]|,
  |low - close[i-1]|); ATR = RMA(TR, 14) (Wilder; TradingView's ta.atr), also
  with the SMA and the EMA of TR, and in percent of the close.
* Stochastic (slow, 14/3/3): raw = 100 * (close - LL) / (HH - LL) over the last
  14 highs and lows, 50 when HH == LL; %K = SMA(raw, 3), %D = SMA(%K, 3).
* VWAP: within an anchor period (UTC day, Monday-based week, month, year)
  VWAP = sum(v * p) / sum(v) and sigma = sqrt(sum(v * p^2) / sum(v) - VWAP^2),
  p = hlc3, summed with exact fractions; bands at VWAP +- k * sigma. NaN
  before the first period that starts inside the data. The `auto` anchor
  looks at the spacing of the first two bars: under a day -> day, under a
  week -> month, else year. The `_d` and `_w` columns use the same bars with
  times one day and one week apart, starting at the first bar's time.
* Volume MA: SMA(volume, 20) and EMA(volume, 20).

Run from this directory: python3 make_reference.py
"""

import csv
import datetime
import math
import os
from fractions import Fraction

HERE = os.path.dirname(os.path.abspath(__file__))
PATH = os.path.join(HERE, "reference.csv")
NAN = math.nan


def sma(xs, n):
    """Mean of the last n values; None-free input starting at index 0."""
    out = [NAN] * len(xs)
    for i in range(n - 1, len(xs)):
        out[i] = sum(xs[i - n + 1 : i + 1]) / n
    return out


def smoothed(xs, n, alpha):
    """Recursive average over xs, whose first finite value may be late."""
    out = [NAN] * len(xs)
    first = next((i for i, x in enumerate(xs) if not math.isnan(x)), None)
    if first is None or first + n > len(xs):
        return out
    seed_at = first + n - 1
    prev = sum(xs[first : seed_at + 1]) / n
    out[seed_at] = prev
    for i in range(seed_at + 1, len(xs)):
        prev = prev + alpha * (xs[i] - prev)
        out[i] = prev
    return out


def ema(xs, n):
    return smoothed(xs, n, 2.0 / (n + 1))


def rma(xs, n):
    return smoothed(xs, n, 1.0 / n)


def stdev(xs, n):
    out = [NAN] * len(xs)
    for i in range(n - 1, len(xs)):
        w = xs[i - n + 1 : i + 1]
        m = sum(w) / n
        out[i] = math.sqrt(sum((x - m) ** 2 for x in w) / n)
    return out


def rsi(xs, n):
    gains = [NAN] + [max(xs[i] - xs[i - 1], 0.0) for i in range(1, len(xs))]
    losses = [NAN] + [max(xs[i - 1] - xs[i], 0.0) for i in range(1, len(xs))]
    ag, al = rma(gains, n), rma(losses, n)
    out = []
    for g, l in zip(ag, al):
        if math.isnan(g) or math.isnan(l):
            out.append(NAN)
        elif l == 0.0:
            out.append(50.0 if g == 0.0 else 100.0)
        else:
            out.append(100.0 - 100.0 / (1.0 + g / l))
    return out


def nan_sma(xs, n):
    """Mean of the last n values; NaN while the window holds a NaN."""
    out = [NAN] * len(xs)
    for i in range(n - 1, len(xs)):
        w = xs[i - n + 1 : i + 1]
        if not any(math.isnan(x) for x in w):
            out[i] = sum(w) / n
    return out


def atr(high, low, close, n, smooth):
    tr = [high[0] - low[0]] + [
        max(high[i] - low[i], abs(high[i] - close[i - 1]), abs(low[i] - close[i - 1]))
        for i in range(1, len(close))
    ]
    return {"rma": rma, "sma": sma, "ema": ema}[smooth](tr, n)


def stoch(high, low, close, k, smooth, d):
    raw = [NAN] * len(close)
    for i in range(k - 1, len(close)):
        hh = max(high[i - k + 1 : i + 1])
        ll = min(low[i - k + 1 : i + 1])
        raw[i] = 50.0 if hh == ll else 100.0 * (close[i] - ll) / (hh - ll)
    pk = nan_sma(raw, smooth)
    return pk, nan_sma(pk, d)


def period_key(t, anchor):
    dt = datetime.datetime.fromtimestamp(t / 1000, datetime.timezone.utc)
    if anchor == "day":
        return dt.date()
    if anchor == "week":
        return dt.date() - datetime.timedelta(days=dt.weekday())
    if anchor == "month":
        return (dt.year, dt.month)
    return dt.year


def vwap(times, price, volume, anchor, mults):
    if anchor == "auto":
        step = times[1] - times[0] if len(times) > 1 else 0
        anchor = "day" if step < 86_400_000 else "month" if step < 7 * 86_400_000 else "year"
    n = len(times)
    line = [NAN] * n
    bands = [([NAN] * n, [NAN] * n) for _ in mults]
    started = False
    sv = spv = spv2 = Fraction(0)
    for i in range(n):
        if i > 0 and period_key(times[i], anchor) != period_key(times[i - 1], anchor):
            started = True
            sv = spv = spv2 = Fraction(0)
        p, v = Fraction(price[i]), Fraction(volume[i])
        sv += v
        spv += v * p
        spv2 += v * p * p
        if not started or sv == 0:
            continue
        mean = spv / sv
        sd = math.sqrt(max(spv2 / sv - mean * mean, 0))
        line[i] = float(mean)
        for (up, lo), m in zip(bands, mults):
            if m > 0:
                up[i] = float(mean) + m * sd
                lo[i] = float(mean) - m * sd
    return line, bands


def setups(high, low, close, ema_n, lookback):
    """0/1 lists for the pullback, the sweep and both on one bar."""
    e = ema(close, ema_n)
    pb, sw = [], []
    for i in range(len(close)):
        window = range(i - lookback, i)
        ok = (
            i >= lookback
            and not math.isnan(e[i])
            and close[i] > e[i]
            and low[i] <= e[i]
            and all(not math.isnan(e[j]) and close[j] > e[j] for j in window)
        )
        pb.append(1.0 if ok else 0.0)
        if i >= lookback:
            floor = min(low[j] for j in window)
            sw.append(1.0 if low[i] < floor and close[i] > floor else 0.0)
        else:
            sw.append(0.0)
    both = [1.0 if a and b else 0.0 for a, b in zip(pb, sw)]
    return pb, sw, both


def main():
    with open(PATH, newline="") as f:
        rows = list(csv.reader(f))
    bars = [r[:6] for r in rows[1:]]
    high = [float(r[2]) for r in bars]
    low = [float(r[3]) for r in bars]
    close = [float(r[4]) for r in bars]
    volume = [float(r[5]) for r in bars]
    times = [int(r[0]) for r in bars]
    hlc3 = [(h + l + c) / 3.0 for h, l, c in zip(high, low, close)]
    days = [times[0] + i * 86_400_000 for i in range(len(times))]
    weeks = [times[0] + i * 7 * 86_400_000 for i in range(len(times))]

    basis = sma(close, 20)
    dev = stdev(close, 20)
    macd = [a - b for a, b in zip(ema(close, 12), ema(close, 26))]
    signal = ema(macd, 9)

    stoch_k, stoch_d = stoch(high, low, close, 14, 3, 3)
    vw, ((u1, l1), (u2, l2)) = vwap(times, hlc3, volume, "auto", [1.0, 2.0])
    vw_week, _ = vwap(times, hlc3, volume, "week", [])
    vw_d, ((du1, dl1),) = vwap(days, hlc3, volume, "auto", [1.0])
    vw_d_year, _ = vwap(days, hlc3, volume, "year", [])
    vw_w, _ = vwap(weeks, hlc3, volume, "auto", [])
    atr14 = atr(high, low, close, 14, "rma")

    pb, sw, both = setups(high, low, close, 50, 20)
    pb5, sw5, both5 = setups(high, low, close, 20, 5)

    columns = {
        "sma20": sma(close, 20),
        "ema20": ema(close, 20),
        "bb_basis": basis,
        "bb_upper": [m + 2.0 * d for m, d in zip(basis, dev)],
        "bb_lower": [m - 2.0 * d for m, d in zip(basis, dev)],
        "rsi14": rsi(close, 14),
        "macd": macd,
        "macd_signal": signal,
        "macd_hist": [m - s for m, s in zip(macd, signal)],
        "setups_pb": pb,
        "setups_sw": sw,
        "setups_both": both,
        "setups_pb_20_5": pb5,
        "setups_sw_20_5": sw5,
        "setups_both_20_5": both5,
        "atr14": atr14,
        "atr14_sma": atr(high, low, close, 14, "sma"),
        "atr14_ema": atr(high, low, close, 14, "ema"),
        "atr14_pct": [100.0 * a / c for a, c in zip(atr14, close)],
        "stoch_k": stoch_k,
        "stoch_d": stoch_d,
        "vwap": vw,
        "vwap_u1": u1,
        "vwap_l1": l1,
        "vwap_u2": u2,
        "vwap_l2": l2,
        "vwap_week": vw_week,
        "vwap_d": vw_d,
        "vwap_d_u1": du1,
        "vwap_d_l1": dl1,
        "vwap_d_year": vw_d_year,
        "vwap_w": vw_w,
        "vol_sma20": sma(volume, 20),
        "vol_ema20": ema(volume, 20),
    }

    def cell(x):
        return "" if math.isnan(x) else repr(x)

    with open(PATH, "w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(rows[0][:6] + list(columns))
        for i, b in enumerate(bars):
            w.writerow(b + [cell(c[i]) for c in columns.values()])


if __name__ == "__main__":
    main()
