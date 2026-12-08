// What an alert watches and its level at a time, as `sandchart_core::alert::{Watch, Level}` have
// it (ADR 0007). The engine decides when an alert fires; the UI uses this to know which drawings
// can carry an alert and to show a line alert's level now, and the browser mock to fire alerts. `backend/mockAlerts.test.ts` runs it against
// `crates/core/tests/fixtures/alerts.json`, the cases the Rust tests run, so the two cannot drift.

import type { Anchor, DrawingBody } from "./backend/types";

/** The level an alert compares the price with (`Level` in Rust). */
export type Level =
  | { kind: "flat"; p: number }
  | { kind: "line"; a: Anchor; b: Anchor; extendLeft: boolean; extendRight: boolean };

const MAX = BigInt(Number.MAX_SAFE_INTEGER);

/** `n / d` rounded half away from zero; `d > 0`. */
function divRound(n: bigint, d: bigint): bigint {
  const q = n / d;
  const r = n % d;
  const abs = r < 0n ? -r : r;
  return abs * 2n >= d ? q + (n < 0n ? -1n : 1n) : q;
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
      return { one: { kind: "line", a: body.a, b: body.b, extendLeft: body.extendLeft, extendRight: body.extendRight } };
    case "hray":
      // A level that starts at the anchor.
      return { one: { kind: "line", a: body.a, b: { t: body.a.t + 1, p: body.a.p }, extendLeft: false, extendRight: true } };
    case "channel": {
      const d = channelOffset(body.a, body.b, body.c);
      if (d === null) return null;
      const line = (a: Anchor, b: Anchor): Level => ({ kind: "line", a, b, extendLeft: body.extendLeft, extendRight: body.extendRight });
      const base = line(body.a, body.b);
      const par = line({ t: body.a.t, p: body.a.p + d }, { t: body.b.t, p: body.b.p + d });
      return { edges: d > 0 ? { lower: base, upper: par } : { lower: par, upper: base } };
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

/** The level at time `t`; null off the line (as `Level::at`). */
export function levelAt(level: Level, t: number): number | null {
  if (level.kind === "flat") return level.p;
  const [first, last] = level.a.t <= level.b.t ? [level.a, level.b] : [level.b, level.a];
  if (first.t === last.t || (t < first.t && !level.extendLeft) || (t > last.t && !level.extendRight)) return null;
  const p = BigInt(first.p) + divRound(BigInt(last.p - first.p) * (BigInt(t) - BigInt(first.t)), BigInt(last.t) - BigInt(first.t));
  return p > MAX || p < -MAX ? null : Number(p);
}

