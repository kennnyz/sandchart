// What an alert watches and its level at a time, as `sandchart_core::alert::{Watch, Level}` have
// it (ADR 0007). The engine decides when an alert fires; the UI uses this to know which drawings
// can carry an alert and to show a line alert's level now, and the browser mock to fire alerts. `backend/mockAlerts.test.ts` runs it against
// `crates/core/tests/fixtures/alerts.json`, the cases the Rust tests run, so the two cannot drift.
// A log line's level uses Math.log and Math.exp, the engine `libm`: the two may differ by one
// tick (ADR 0015), so the tests allow that much there and nowhere else.

import type { Anchor, DrawingBody } from "./backend/types";

/** The level an alert compares the price with (`Level` in Rust). */
export type Level =
  | { kind: "flat"; p: number }
  | { kind: "line"; a: Anchor; b: Anchor; extendLeft: boolean; extendRight: boolean; log?: boolean };

const MAX = BigInt(Number.MAX_SAFE_INTEGER);

/** `n / d` rounded half away from zero; `d > 0`. */
function divRound(n: bigint, d: bigint): bigint {
  const q = n / d;
  const r = n % d;
  const abs = r < 0n ? -r : r;
  return abs * 2n >= d ? q + (n < 0n ? -1n : 1n) : q;
}

/** ln(2^53): a power past it leaves the safe integer range for any anchor. */
const LN_SAFE_MAX = 36.7368005696771;

/** `v` rounded half away from zero to a tick; null when not finite, below one tick or past 2^53 - 1. */
function toTick(v: number): number | null {
  if (!(Number.isFinite(v) && v >= 1 && v <= Number.MAX_SAFE_INTEGER)) return null;
  const r = Math.floor(v);
  return v - r >= 0.5 ? r + 1 : r;
}

/** `p0 * (p1 / p0)^(num / den)` before rounding; null for an anchor price of zero or less or an exponent past ln(2^53). */
function logValue(p0: number, p1: number, num: number, den: number): number | null {
  if (p0 <= 0 || p1 <= 0) return null;
  const e = (num / den) * Math.log(p1 / p0);
  if (Number.isNaN(e) || Math.abs(e) > LN_SAFE_MAX) return null;
  return p0 * Math.exp(e);
}

/** A line level, with `log` only when it is set, as Rust writes it. */
function line(a: Anchor, b: Anchor, extendLeft: boolean, extendRight: boolean, log?: boolean): Level {
  return log ? { kind: "line", a, b, extendLeft, extendRight, log } : { kind: "line", a, b, extendLeft, extendRight };
}

/** What a drawing alert watches (`Watch` in Rust): one level, or the two edges of a channel. */
export type Watch = { one: Level } | { edges: { lower: Level; upper: Level } };

/**
 * What an alert on `body` watches; null for a kind an alert cannot follow. The one place the UI
 * decides which drawings carry an alert (as `Watch::of_drawing`).
 */
export function watchOf(body: DrawingBody): Watch | null {
  switch (body.kind) {
    case "hline":
      return { one: { kind: "flat", p: body.p } };
    case "trend":
      return { one: line(body.a, body.b, body.extendLeft, body.extendRight, body.log) };
    case "hray":
      // A level that starts at the anchor.
      return { one: { kind: "line", a: body.a, b: { t: body.a.t + 1, p: body.a.p }, extendLeft: false, extendRight: true } };
    case "channel": {
      const pair = channelParallel(body.a, body.b, body.c, body.log);
      if (pair === null) return null;
      const [pa, pb] = pair;
      const edge = (a: Anchor, b: Anchor) => line(a, b, body.extendLeft, body.extendRight, body.log);
      const base = edge(body.a, body.b);
      const par = edge(pa, pb);
      return { edges: pa.p + pb.p > body.a.p + body.b.p ? { lower: base, upper: par } : { lower: par, upper: base } };
    }
    default:
      return null;
  }
}

/**
 * How far the parallel of a channel lies from its base line, in ticks (`channel_offset`): `c`'s
 * price less the base line through `a` and `b`, extended both ways, at `c`'s time. Null when the
 * base line has one time or the offset is past ±(2^53 - 1).
 */
export function channelOffset(a: Anchor, b: Anchor, c: Anchor): number | null {
  const base = levelAt({ kind: "line", a, b, extendLeft: true, extendRight: true }, c.t);
  if (base === null) return null;
  const d = BigInt(c.p) - BigInt(base);
  return d > MAX || d < -MAX ? null : Number(d);
}

/**
 * The anchors of a channel's parallel, at the times of `a` and `b` (`channel_parallel`): shifted by
 * {@link channelOffset}, or on a log channel multiplied by `c`'s ratio to the base line, so its
 * width stays a price ratio. Null when the base line has one time or an anchor is off the range.
 */
export function channelParallel(a: Anchor, b: Anchor, c: Anchor, log?: boolean): [Anchor, Anchor] | null {
  if (!log) {
    const d = channelOffset(a, b, c);
    if (d === null) return null;
    const [pa, pb] = [a.p + d, b.p + d];
    return Math.abs(pa) <= Number.MAX_SAFE_INTEGER && Math.abs(pb) <= Number.MAX_SAFE_INTEGER ? [{ t: a.t, p: pa }, { t: b.t, p: pb }] : null;
  }
  if (a.t === b.t || c.p <= 0) return null;
  const base = logValue(a.p, b.p, c.t - a.t, b.t - a.t);
  if (base === null) return null;
  const r = c.p / base;
  const pa = toTick(a.p * r);
  const pb = toTick(b.p * r);
  return pa === null || pb === null ? null : [{ t: a.t, p: pa }, { t: b.t, p: pb }];
}

/** The level at time `t`; null off the line (as `Level::at`). */
export function levelAt(level: Level, t: number): number | null {
  if (level.kind === "flat") return level.p;
  const [first, last] = level.a.t <= level.b.t ? [level.a, level.b] : [level.b, level.a];
  if (first.t === last.t || (t < first.t && !level.extendLeft) || (t > last.t && !level.extendRight)) return null;
  if (level.log) {
    const num = t - first.t;
    const den = last.t - first.t;
    const v = logValue(first.p, last.p, num, den);
    if (v === null) return null;
    return num === 0 ? first.p : num === den ? last.p : toTick(v);
  }
  const p = BigInt(first.p) + divRound(BigInt(last.p - first.p) * (BigInt(t) - BigInt(first.t)), BigInt(last.t) - BigInt(first.t));
  return p > MAX || p < -MAX ? null : Number(p);
}

/**
 * The level at `t` before it is rounded to a tick, for drawing (anchors may be fractions, as a
 * channel's middle line has them): null where {@link levelAt} has none.
 */
export function levelValue(level: Level, t: number): number | null {
  if (level.kind === "flat") return level.p;
  const [first, last] = level.a.t <= level.b.t ? [level.a, level.b] : [level.b, level.a];
  if (first.t === last.t || (t < first.t && !level.extendLeft) || (t > last.t && !level.extendRight)) return null;
  if (level.log) {
    const v = logValue(first.p, last.p, t - first.t, last.t - first.t);
    return v !== null && v >= 1 && v <= Number.MAX_SAFE_INTEGER ? v : null;
  }
  const v = first.p + ((last.p - first.p) * (t - first.t)) / (last.t - first.t);
  return Math.abs(v) <= Number.MAX_SAFE_INTEGER ? v : null;
}
