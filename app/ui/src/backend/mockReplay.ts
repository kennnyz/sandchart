// TEST-ONLY CODE. The real replay is `sandchart_core::replay` and `sandchart_core::aggregate` in
// Rust (simulate, stats, aggregation and the `.replay` file); this copy lets the browser mock
// answer, and mockReplay.test.ts checks it against the same fixture as Rust
// (crates/core/tests/fixtures/replay.json). See ADR 0008.
import type {
  Account,
  ExitReason,
  Instrument,
  MarkShape,
  MarksView,
  OrderSide,
  OrderType,
  ReplayCancelled,
  ReplayCommand,
  ReplayFill,
  ReplayPendingOrder,
  ReplayPosition,
  ReplayStats,
  ReplayTrade,
  Side,
  TimeframeCode,
} from "./types";
import { TIMEFRAME_CODES } from "./types";
import { bucketStart as mockBucketStart, buildsFrom as mockBuildsFrom, closeTime as mockCloseTime, FIXED_MS } from "../timeframes";

/** The newest file version: 4 with an account or order commands, else 3 with marks, else 2 (as Rust writes it). */
export const MOCK_REPLAY_VERSION = 4;
export const MOCK_MAX_REPLAY_CANDLES = 200_000;
export const MOCK_MAX_REPLAY_COMMANDS = 10_000;
export const MOCK_MAX_REPLAY_BYTES = 32 * 1024 * 1024;
const MOCK_MAX_SCALE = 18;
const SAFE = Number.MAX_SAFE_INTEGER;

export interface MockCandle {
  time: number;
  open: number;
  high: number;
  low: number;
  close: number;
  volume: number;
}

/** The bucket rules live in `src/timeframes.ts`; the mock reads them under its own names. */
export { bucketStart as mockBucketStart, buildsFrom as mockBuildsFrom, closeTime as mockCloseTime } from "../timeframes";

/** `aggregate` from Rust: `tf` candles from ascending `base` candles, the last bucket maybe partial, a first bucket the candles start inside left out. */
export function mockAggregate(candles: MockCandle[], base: TimeframeCode, tf: TimeframeCode): MockCandle[] {
  if (!mockBuildsFrom(tf, base)) throw new Error(`${tf} candles cannot be built from ${base} candles`);
  if (tf === base) return candles.map((c) => ({ ...c }));
  const out: MockCandle[] = [];
  for (const c of candles) {
    const start = mockBucketStart(tf, c.time);
    const b = out.at(-1);
    if (b && b.time === start) {
      b.high = Math.max(b.high, c.high);
      b.low = Math.min(b.low, c.low);
      b.close = c.close;
      b.volume += c.volume;
      if (b.volume > SAFE) throw new Error(`the ${tf} candle at ${start} sums a volume above 2^53 - 1; show a lower timeframe`);
    } else {
      out.push({ ...c, time: start });
    }
  }
  if (candles[0] && out[0] && candles[0].time > out[0].time) out.shift();
  return out;
}

/** `check_view` from the engine: why a replay stepping `base` cannot show `tf`, or null. */
export function mockViewError(base: TimeframeCode, tf: TimeframeCode): string | null {
  if (mockBuildsFrom(tf, base)) return null;
  if (mockBuildsFrom(base, tf)) return `the replay steps ${base} candles, so ${tf} candles cannot be built from them; re-base it to ${tf} first`;
  return `${tf} candles cannot be built from ${base} candles`;
}

/**
 * The mock's stand-in for the lower candles the engine loads on a re-base: `c` split into its
 * `lower` candles, which aggregate back to exactly `c` (the high in the first, the low in the second,
 * the close in the last). `lower` builds `base` and is shorter; neither is 1M.
 */
export function mockSplit(c: MockCandle, base: TimeframeCode, lower: TimeframeCode): MockCandle[] {
  const step = FIXED_MS[lower]!;
  const n = Math.round((mockCloseTime(base, c.time) - c.time) / step);
  if (n <= 1) return [{ ...c }];
  const share = Math.floor(c.volume / n);
  return Array.from({ length: n }, (_, k) => ({
    time: c.time + k * step,
    open: k === 0 ? c.open : c.close,
    high: k === 0 ? c.high : c.close,
    low: k === 0 ? Math.min(c.open, c.close) : k === 1 ? c.low : c.close,
    close: c.close,
    volume: k === n - 1 ? c.volume - share * (n - 1) : share,
  }));
}

/** `higher_candles` from the engine: `tf` candles built from `candles`, without a bucket they cover only in part at either end (`mockAggregate` drops the first). */
export function mockHigher(candles: MockCandle[], base: TimeframeCode, tf: TimeframeCode): MockCandle[] {
  const out = mockAggregate(candles, base, tf);
  const last = candles.at(-1);
  const end = out.at(-1);
  if (last && end && mockCloseTime(tf, end.time) > mockCloseTime(base, last.time)) out.pop();
  return out;
}

/** `revealed` from Rust: the base candles that close at or before `cut`. */
export function mockRevealed(base: TimeframeCode, candles: MockCandle[], cut: number): MockCandle[] {
  const n = candles.findIndex((c) => mockCloseTime(base, c.time) > cut);
  return n < 0 ? candles : candles.slice(0, n);
}

/** Index of the candle that closes exactly at `t`, or -1. */
function closingAt(base: TimeframeCode, candles: MockCandle[], t: number): number {
  return candles.findIndex((c) => mockCloseTime(base, c.time) === t);
}

// ---- Orders: TEST-ONLY copy of `sandchart_core::orders` (the book) and `replay::simulate`. ----
// Money is exact in bigint "micro-value" units (quantity tick × price tick × 10^6), as Rust's i128,
// and leaves the book in quote price ticks rounded half away from zero.

/** Fees are in parts per million; money keeps this factor so a fee is exact. */
const PPM = 1_000_000n;
/** Largest fee: 10 % of a fill's value. */
export const MOCK_MAX_FEE_PPM = 100_000;
/** The starting balance of a new session, in whole quote units, and its fee (0.1 %). */
export const MOCK_DEFAULT_BALANCE_QUOTE = 10_000;
export const MOCK_DEFAULT_FEE_PPM = 1_000;
const SAFE_N = BigInt(SAFE);
const I64_MIN = -(2n ** 63n);
const I64_MAX = 2n ** 63n - 1n;

const babs = (v: bigint) => (v < 0n ? -v : v);
const bmax = (a: bigint, b: bigint) => (a > b ? a : b);
const clampI64 = (v: bigint) => (v < I64_MIN ? I64_MIN : v > I64_MAX ? I64_MAX : v);
/** `n / d` rounded half away from zero; `d > 0`. */
function roundDiv(n: bigint, d: bigint): bigint {
  const q = n / d;
  const r = n % d;
  if (babs(r) * 2n >= babs(d)) return q + (n > 0n ? 1n : n < 0n ? -1n : 0n);
  return q;
}
/** Rust's `div_euclid` for `d > 0`: rounded toward minus infinity. */
function floorDiv(n: bigint, d: bigint): bigint {
  const q = n / d;
  return n % d !== 0n && n < 0n ? q - 1n : q;
}
/** `a × b / c` rounded, as `mul_div` in Rust. */
function mulDiv(a: bigint, b: bigint, c: bigint): bigint {
  const whole = floorDiv(a, c);
  return whole * b + roundDiv((a - whole * c) * b, c);
}
function gcd(a: bigint, b: bigint): bigint {
  while (b !== 0n) [a, b] = [b, a % b];
  return a;
}
/** `a / b` as a float of the reduced fraction, as `ratio` in Rust. */
function ratio(a: bigint, b: bigint): number {
  if (b === 0n) return 0;
  const g = gcd(babs(a), babs(b));
  return Number(a / g) / Number(b / g);
}

const fail = (message: string): never => {
  throw new Error(message);
};
const dir = (side: Side) => (side === "long" ? 1n : -1n);
/** `a` is on the winning side of `b` for `side`. */
const beyond = (side: Side, a: number, b: number) => (side === "long" ? a > b : a < b);
/** `q × p` in micro-value units. */
const value = (q: number, p: number) => BigInt(q) * BigInt(p) * PPM;
const sideOf = (side: Side): OrderSide => (side === "long" ? "buy" : "sell");
const opens = (side: OrderSide): Side => (side === "buy" ? "long" : "short");
const other = (side: OrderSide): OrderSide => (side === "buy" ? "sell" : "buy");
/** The price moves against `side` to `p` (entry limits, the stop): `p`, or the open beyond it; null when not reached. */
const against = (side: Side, c: MockCandle, p: number) =>
  side === "long" ? (c.low <= p ? Math.min(p, c.open) : null) : c.high >= p ? Math.max(p, c.open) : null;
/** The price moves in favour of `side` to `p` (the take, reducing limits). */
const favour = (side: Side, c: MockCandle, p: number) =>
  side === "long" ? (c.high >= p ? Math.max(p, c.open) : null) : c.low <= p ? Math.min(p, c.open) : null;

function checkRange(name: string, v: number): void {
  if (Math.abs(v) > SAFE) fail(`${name} ${v} is outside ±(2^53 - 1)`);
}
/** A price, stop or take: inside ±(2^53 − 1) and above 0. */
function checkPrice(name: string, v: number): void {
  checkRange(name, v);
  if (v <= 0) fail(`the ${name} must be above 0, not ${v}`);
}
function checkOrderLevels(side: Side, price: number, stop: number, take: number | null): void {
  if (beyond(side, price, stop) && (take === null || beyond(side, take, price))) return;
  const k = take ?? "none";
  fail(
    side === "long"
      ? `a long position needs stop < price < take (stop ${stop}, price ${price}, take ${k})`
      : `a short position needs take < price < stop (take ${k}, price ${price}, stop ${stop})`,
  );
}
function checkAddPrice(side: Side, price: number, stop: number): void {
  if (beyond(side, price, stop)) return;
  fail(side === "long" ? `a buy limit at ${price} is at or below the stop ${stop}` : `a sell limit at ${price} is at or above the stop ${stop}`);
}

/** `Account::check` from Rust. */
export function mockCheckAccount(a: Account): void {
  if (a.balance <= 0) fail(`the account balance must be above 0, not ${a.balance}`);
  if (a.balance > SAFE) fail(`the account balance ${a.balance} is above 2^53 - 1`);
  if (a.feePpm > MOCK_MAX_FEE_PPM) fail(`the account fee ${a.feePpm} ppm is above ${MOCK_MAX_FEE_PPM} ppm (10 %)`);
}

/** `legacy_account` from Rust: 10 000 in quote (at most 2^53 - 1 ticks) and no fee. */
export function mockLegacyAccount(priceScale: number): Account {
  const b = BigInt(MOCK_DEFAULT_BALANCE_QUOTE) * 10n ** BigInt(priceScale);
  return { balance: Number(b < SAFE_N ? b : SAFE_N), feePpm: 0 };
}

/** The engine's `default_account`: what a new session starts with. */
export function mockDefaultAccount(priceScale: number): Account {
  return { ...mockLegacyAccount(priceScale), feePpm: MOCK_DEFAULT_FEE_PPM };
}

/** A fill or a trade as the book keeps it: money still bigint until the range check. */
type BFill = Omit<ReplayFill, "fee"> & { fee: bigint };
type BTrade = Omit<ReplayTrade, "fills" | "risk" | "pnl" | "fees"> & { fills: BFill[]; risk: bigint; pnl: bigint; fees: bigint };
type BPosition = Omit<ReplayPosition, "risk" | "unrealized"> & { risk: bigint; unrealized: bigint };

/** The open position with the trade it builds; money in micro-value units. */
interface Pos {
  side: Side;
  qty: number;
  cost: bigint;
  /** `cost`, except that a limit fill whose risk was ≤ 0 counts at the limit's price. */
  riskCost: bigint;
  stop: number;
  take: number | null;
  /** Largest risk so far: 1R. */
  oneR: bigint;
  initialStop: number;
  entryTime: number;
  entryFillTime: number;
  entryQty: bigint;
  entryValue: bigint;
  exitQty: bigint;
  exitValue: bigint;
  exitTime: number;
  exitFillTime: number;
  maxQty: number;
  fills: BFill[];
  realized: bigint;
  fees: bigint;
  ambiguous: boolean;
}

const riskTo = (p: Pos, stop: number) => dir(p.side) * (p.riskCost - value(p.qty, stop));
const riskOf = (p: Pos) => riskTo(p, p.stop);
const unrealizedOf = (p: Pos, price: number) => dir(p.side) * (value(p.qty, price) - p.cost);

interface NewOrder {
  side: OrderSide;
  type: OrderType;
  qty: number;
  price: number | null;
  stop: number | null;
  take: number | null;
}

/** `Book` from Rust: account, cash, position, pending orders, the next id, trades and cancellations. */
class MockBook {
  private readonly fee: bigint;
  /** Micro-value units in one quote price tick. */
  private readonly unit: bigint;
  private cash: bigint;
  pos: Pos | null = null;
  pending: ReplayPendingOrder[] = [];
  nextId = 1;
  private trades: BTrade[] = [];
  private cancelled: ReplayCancelled[] = [];
  private last: [number, number] | null = null;

  constructor(
    private readonly base: TimeframeCode,
    account: Account,
    qtyScale: number,
  ) {
    this.fee = BigInt(account.feePpm);
    this.unit = 10n ** BigInt(qtyScale) * PPM;
    this.cash = BigInt(account.balance) * this.unit;
  }

  private candleAt(time: number): [number, number] {
    return this.last && this.last[1] === time ? this.last : [mockBucketStart(this.base, time - 1), time];
  }

  private ticks(m: bigint): bigint {
    return clampI64(roundDiv(m, this.unit));
  }

  private checkMoney(name: string, m: bigint): void {
    const t = roundDiv(m, this.unit);
    if (babs(t) > SAFE_N) fail(`the ${name} (${t} quote price ticks) is outside ±(2^53 - 1)`);
  }

  private feeOf(q: number, p: number): bigint {
    return BigInt(q) * BigInt(p) * this.fee;
  }

  private entrySide(): Side | null {
    if (this.pos) return this.pos.side;
    const o = this.pending[0];
    return o ? opens(o.side) : null;
  }

  onCandle(c: MockCandle): void {
    const at: [number, number] = [c.time, mockCloseTime(this.base, c.time)];
    this.last = at;
    const side = this.entrySide();
    if (!side) return;
    const d = side === "long" ? 1 : -1;
    const entry = sideOf(side);
    const live = (o: ReplayPendingOrder) => o.placed <= c.time;

    // 1. Entries and adds, in the order the price reaches them.
    const hits = this.pending
      .filter((o) => live(o) && o.side === entry && against(side, c, o.price) !== null)
      .map((o) => [-d * o.price, o.id] as const)
      .sort((a, b) => a[0] - b[0] || a[1] - b[1]);
    let filled = false;
    for (const [, id] of hits) {
      const i = this.pending.findIndex((o) => o.id === id);
      if (i < 0) continue;
      const [o] = this.pending.splice(i, 1);
      this.fillEntry(at, side, o!.qty, against(side, c, o!.price) ?? o!.price, o!.price, o!.stop, o!.take);
      filled = true;
    }

    const pos = this.pos as Pos | null;
    if (!pos) return;
    // 2. The stop, also of a position opened on this candle.
    const stopAt = against(side, c, pos.stop);
    if (stopAt !== null) {
      const takeHit = pos.take !== null && favour(side, c, pos.take) !== null;
      const limitHit = this.pending.some((o) => live(o) && o.side !== entry && favour(side, c, o.price) !== null);
      pos.ambiguous = !filled && (takeHit || limitHit);
      this.fillExit(at, pos.qty, stopAt, "stop");
      return;
    }
    // 3. After a fill on this candle the take and the reducing limits wait.
    if (filled) return;
    const exits: [number, boolean, number][] = this.pending
      .filter((o) => live(o) && o.side !== entry && favour(side, c, o.price) !== null)
      .map((o) => [d * o.price, false, o.id]);
    if (pos.take !== null && favour(side, c, pos.take) !== null) exits.push([d * pos.take, true, 0]);
    exits.sort((a, b) => a[0] - b[0] || Number(a[1]) - Number(b[1]) || a[2] - b[2]);
    for (const [, isTake, id] of exits) {
      const p = this.pos as Pos | null;
      if (!p) break;
      if (isTake) {
        if (p.take === null) break;
        this.fillExit(at, p.qty, favour(side, c, p.take) ?? p.take, "take");
        break;
      }
      const i = this.pending.findIndex((o) => o.id === id);
      if (i < 0) continue;
      const [o] = this.pending.splice(i, 1);
      this.fillExit(at, o!.qty, favour(side, c, o!.price) ?? o!.price, "manual");
    }
  }

  private fillEntry(
    [time, fillTime]: [number, number],
    side: Side,
    qty: number,
    price: number,
    limit: number | null,
    stop: number | null,
    take: number | null,
  ): void {
    const opened = this.pos === null;
    if (opened) {
      if (stop === null) return;
      this.pos = {
        side,
        qty: 0,
        cost: 0n,
        riskCost: 0n,
        stop,
        take,
        oneR: 0n,
        initialStop: stop,
        entryTime: time,
        entryFillTime: fillTime,
        entryQty: 0n,
        entryValue: 0n,
        exitQty: 0n,
        exitValue: 0n,
        exitTime: 0,
        exitFillTime: 0,
        maxQty: 0,
        fills: [],
        realized: 0n,
        fees: 0n,
        ambiguous: false,
      };
    }
    const pos = this.pos!;
    const fee = this.feeOf(qty, price);
    const v = value(qty, price);
    pos.qty += qty;
    pos.maxQty = Math.max(pos.maxQty, pos.qty);
    pos.cost += v;
    pos.riskCost += v;
    if (limit !== null && !beyond(pos.side, price, pos.stop) && riskOf(pos) <= 0n) pos.riskCost += value(qty, limit) - v;
    pos.oneR = bmax(pos.oneR, riskOf(pos));
    pos.entryQty += BigInt(qty);
    pos.entryValue += BigInt(qty) * BigInt(price);
    pos.fees += fee;
    pos.fills.push({ time, fillTime, side: sideOf(side), qty, price, fee: this.ticks(fee) });
    this.cash -= fee;
    if (opened) this.cancelBelowStop(fillTime);
  }

  private fillExit([time, fillTime]: [number, number], want: number, price: number, reason: ExitReason): void {
    const pos = this.pos;
    if (!pos) return;
    const qty = Math.min(want, pos.qty);
    const fee = this.feeOf(qty, price);
    let removed = pos.cost;
    let removedR = pos.riskCost;
    if (qty !== pos.qty) {
      const [q, n] = [BigInt(qty), BigInt(pos.qty)];
      removed = mulDiv(pos.cost, q, n);
      removedR = mulDiv(pos.riskCost, q, n);
    }
    const gain = dir(pos.side) * (value(qty, price) - removed);
    pos.realized += gain;
    pos.fees += fee;
    pos.cost -= removed;
    pos.riskCost -= removedR;
    pos.qty -= qty;
    pos.exitQty += BigInt(qty);
    pos.exitValue += BigInt(qty) * BigInt(price);
    pos.exitTime = time;
    pos.exitFillTime = fillTime;
    pos.fills.push({ time, fillTime, side: other(sideOf(pos.side)), qty, price, fee: this.ticks(fee) });
    this.cash += gain - fee;
    if (pos.qty > 0) {
      pos.oneR = bmax(pos.oneR, riskOf(pos));
      return;
    }
    this.pos = null;
    this.trades.push(this.trade(pos, reason, null));
    for (const o of this.pending) this.cancelled.push({ id: o.id, time: fillTime, reason: "position_closed" });
    this.pending = [];
  }

  /** Cancels adding limits at or beyond the stop. */
  private cancelBelowStop(time: number): void {
    const pos = this.pos;
    if (!pos) return;
    const entry = sideOf(pos.side);
    this.pending = this.pending.filter((o) => {
      const keep = o.side !== entry || beyond(pos.side, o.price, pos.stop);
      if (!keep) this.cancelled.push({ id: o.id, time, reason: "below_stop" });
      return keep;
    });
  }

  /** The trade of `pos`; `mark` is the close an open trade is marked to. */
  private trade(pos: Pos, reason: ExitReason, mark: number | null): BTrade {
    const closed = mark === null;
    const pnl = pos.realized - pos.fees + (mark === null ? 0n : unrealizedOf(pos, mark));
    return {
      side: pos.side,
      entryTime: pos.entryTime,
      entryFillTime: pos.entryFillTime,
      entryPrice: Number(clampI64(roundDiv(pos.entryValue, pos.entryQty > 1n ? pos.entryQty : 1n))),
      initialStop: pos.initialStop,
      stop: pos.stop,
      take: pos.take,
      exitTime: closed ? pos.exitTime : null,
      exitFillTime: closed ? pos.exitFillTime : null,
      exitPrice: closed && pos.exitQty > 0n ? Number(clampI64(roundDiv(pos.exitValue, pos.exitQty))) : null,
      reason,
      ambiguous: pos.ambiguous,
      qty: pos.maxQty,
      fills: pos.fills,
      risk: this.ticks(pos.oneR),
      pnl: this.ticks(pnl),
      fees: this.ticks(pos.fees),
      r: ratio(pnl, pos.oneR),
    };
  }

  /** The position (on `side`) plus pending entries on `side` but `skip`, plus `qty` at `price`, must fit ±(2^53 − 1). */
  private checkExposure(side: Side, qty: number, price: number, stop: number, skip: number | null): void {
    const entry = sideOf(side);
    let q = BigInt(qty);
    let v = value(qty, price);
    for (const o of this.pending) {
      if (o.side !== entry || o.id === skip) continue;
      q += BigInt(o.qty);
      v += value(o.qty, o.price);
    }
    let rv = v;
    if (this.pos && this.pos.side === side) {
      q += BigInt(this.pos.qty);
      v += this.pos.cost;
      rv += this.pos.riskCost;
    }
    if (q > SAFE_N) fail(`the position with its pending orders would hold ${q} quantity ticks, outside ±(2^53 - 1)`);
    this.checkMoney("value of the position with its pending orders", v);
    this.checkMoney("risk of the position with its pending orders", dir(side) * (rv - q * BigInt(stop) * PPM));
  }

  /** `Book::place`: the new order's id. */
  place(time: number, close: number, o: NewOrder): number {
    if (o.qty <= 0) fail(`the quantity must be above 0, not ${o.qty}`);
    checkRange("quantity", o.qty);
    for (const [name, v] of [["price", o.price], ["stop", o.stop], ["take", o.take]] as const) {
      if (v !== null) checkPrice(name, v);
    }
    checkRange("close", close);
    let price: number;
    if (o.type === "market") price = o.price === null ? close : fail("a market order has no price");
    else price = o.price ?? fail("a limit order needs a price");
    checkPrice("price", price);
    const side = opens(o.side);
    let adds: boolean;
    const pos = this.pos;
    if (!pos) {
      const stop = o.stop ?? fail("an order that opens a position needs a stop");
      checkOrderLevels(side, price, stop, o.take);
      if (this.pending.some((p) => p.side !== o.side)) fail("orders to open on the other side are pending");
      this.checkExposure(side, o.qty, price, stop, null);
      adds = true;
    } else {
      if (o.stop !== null || o.take !== null) fail("an order into an open position takes no stop or take; protect moves them");
      if (pos.side === side) {
        if (o.type === "limit") checkAddPrice(side, price, pos.stop);
        this.checkExposure(side, o.qty, price, pos.stop, null);
        adds = true;
      } else {
        if (o.type === "market" && o.qty > pos.qty) fail(`the order reduces ${o.qty} but the position holds ${pos.qty}`);
        adds = false;
      }
    }
    const id = this.nextId++;
    if (o.type === "limit") {
      this.pending.push({ id, side: o.side, qty: o.qty, price, stop: o.stop, take: o.take, placed: time });
      return id;
    }
    const at = this.candleAt(time);
    if (adds) this.fillEntry(at, side, o.qty, close, null, o.stop, o.take);
    else this.fillExit(at, o.qty, close, "manual");
    return id;
  }

  private find(id: number): number {
    const i = this.pending.findIndex((o) => o.id === id);
    return i < 0 ? fail(`no pending order ${id}`) : i;
  }

  cancel(id: number): void {
    this.pending.splice(this.find(id), 1);
  }

  modify(id: number, price: number | null, qty: number | null): void {
    const i = this.find(id);
    if (price === null && qty === null) fail("a modify must set the price or the quantity");
    const o = { ...this.pending[i]! };
    if (qty !== null) {
      if (qty <= 0) fail(`the quantity must be above 0, not ${qty}`);
      checkRange("quantity", qty);
      o.qty = qty;
    }
    if (price !== null) {
      checkPrice("price", price);
      o.price = price;
    }
    const side = opens(o.side);
    if (!this.pos) {
      const stop = o.stop ?? fail("an order that opens a position needs a stop");
      checkOrderLevels(side, o.price, stop, o.take);
      this.checkExposure(side, o.qty, o.price, stop, id);
    } else if (this.pos.side === side) {
      checkAddPrice(side, o.price, this.pos.stop);
      this.checkExposure(side, o.qty, o.price, this.pos.stop, id);
    }
    this.pending[i] = o;
  }

  /** `protect` (`raiseR`) and the legacy `edit`; `take`: undefined keeps it, null clears it. */
  setLevels(time: number, close: number, stop: number | null, take: number | null | undefined, raiseR: boolean): void {
    const pos = this.pos ?? fail("no open position to protect");
    if (stop === null && take === undefined) fail("protect must set the stop or the take");
    const s = stop ?? pos.stop;
    const k = take === undefined ? pos.take : take;
    checkPrice("stop", s);
    if (k !== null) checkPrice("take", k);
    checkOrderLevels(pos.side, close, s, k);
    const risk = riskTo(pos, s);
    this.checkMoney("risk", risk);
    pos.stop = s;
    pos.take = k;
    if (raiseR) pos.oneR = bmax(pos.oneR, risk);
    this.cancelBelowStop(time);
  }

  closeAll(time: number, close: number): void {
    const pos = this.pos ?? fail("no open position to close");
    checkRange("close", close);
    this.fillExit(this.candleAt(time), pos.qty, close, "manual");
  }

  /** Free funds for an order that opens or adds, in quote price ticks (rounded down). */
  free(): bigint {
    let locked = this.pos?.cost ?? 0n;
    const side = this.entrySide();
    if (side) {
      for (const o of this.pending) if (o.side === sideOf(side)) locked += value(o.qty, o.price) + this.feeOf(o.qty, o.price);
    }
    return clampI64(floorDiv(this.cash - locked, this.unit));
  }

  position(mark: number): BPosition | null {
    const p = this.pos;
    if (!p) return null;
    return {
      side: p.side,
      qty: p.qty,
      avgEntry: Number(clampI64(roundDiv(p.cost, BigInt(p.qty) * PPM))),
      stop: p.stop,
      take: p.take,
      risk: this.ticks(p.oneR),
      unrealized: this.ticks(unrealizedOf(p, mark)),
    };
  }

  finish(cutClose: number) {
    const free = this.free();
    const trades = [...this.trades];
    const position = this.position(cutClose);
    if (this.pos) trades.push(this.trade(this.pos, "open", cutClose));
    return { trades, orders: this.pending, position, cancelled: this.cancelled, free };
  }
}

/** The legacy levels check, with its messages: long stop < price < take, short mirrored. */
function checkLegacyLevels(side: Side, price: number, stop: number, take: number | null): void {
  for (const [name, v] of [["stop", stop], ["take", take]] as const) {
    if (v !== null && Math.abs(v) > SAFE) fail(`${name} ${v} is outside ±(2^53 - 1)`);
  }
  const shown = take ?? "none";
  if (side === "long" && !(stop < price && (take === null || price < take))) {
    fail(`a long trade needs stop < price < take (stop ${stop}, price ${price}, take ${shown})`);
  }
  if (side === "short" && !(price < stop && (take === null || take < price))) {
    fail(`a short trade needs take < price < stop (take ${shown}, price ${price}, stop ${stop})`);
  }
}

/** Quantity ticks of a legacy `open`: the whole starting balance at `close`, at least one. */
function legacyQty(account: Account, qtyScale: number, close: number): number {
  if (close <= 0) return 1;
  const q = (BigInt(account.balance) * 10n ** BigInt(qtyScale)) / BigInt(close);
  return Number(q < 1n ? 1n : q > SAFE_N ? SAFE_N : q);
}

const opt = (v: number | null | undefined) => v ?? null;

function apply(book: MockBook, cmd: ReplayCommand, close: number, account: Account, qtyScale: number): void {
  switch (cmd.kind) {
    case "open": {
      if (book.pos) fail("a trade is already open");
      checkLegacyLevels(cmd.side, close, cmd.stop, cmd.take);
      const order: NewOrder = { side: sideOf(cmd.side), type: "market", qty: legacyQty(account, qtyScale, close), price: null, stop: cmd.stop, take: cmd.take };
      book.place(cmd.time, close, order);
      return;
    }
    case "edit": {
      const pos = book.pos ?? fail("no open trade to edit");
      const stop = opt(cmd.stop);
      const take = opt(cmd.take);
      if (stop === null && take === null) fail("an edit must set the stop or the take");
      checkLegacyLevels(pos.side, close, stop ?? pos.stop, take ?? pos.take);
      book.setLevels(cmd.time, close, stop, take ?? undefined, false);
      return;
    }
    case "close":
      if (!book.pos) fail("no open trade to close");
      book.closeAll(cmd.time, close);
      return;
    case "order": {
      const next = book.nextId;
      if (cmd.id !== next) fail(`the order id ${cmd.id} is not the next id ${next}`);
      book.place(cmd.time, close, { side: cmd.side, type: cmd.type, qty: cmd.qty, price: opt(cmd.price), stop: opt(cmd.stop), take: opt(cmd.take) });
      return;
    }
    case "cancel":
      book.cancel(cmd.id);
      return;
    case "modify":
      book.modify(cmd.id, opt(cmd.price), opt(cmd.qty));
      return;
    case "protect": {
      const take = opt(cmd.take);
      if (take !== null && cmd.noTake) fail("a protect cannot both set and clear the take");
      book.setLevels(cmd.time, close, opt(cmd.stop), take !== null ? take : cmd.noTake ? null : undefined, true);
      return;
    }
  }
}

/** What a session comes to at its cut (`Simulation` in Rust). */
export interface MockSimulation {
  trades: ReplayTrade[];
  stats: ReplayStats;
  position: ReplayPosition | null;
  orders: ReplayPendingOrder[];
  cancelled: ReplayCancelled[];
  free: number;
}

/** Every money value must fit ±(2^53 - 1), as `check_money` in Rust, in its order. */
function checkMoney(trades: BTrade[], position: BPosition | null, free: bigint, s: { net: bigint; fees: bigint; balance: bigint; maxDown: bigint }): void {
  const fits = (v: bigint, name: () => string) => {
    if (babs(v) > SAFE_N) fail(`${name()} (${v}) is outside ±(2^53 - 1)`);
  };
  trades.forEach((t, i) => {
    const n = i + 1;
    fits(t.risk, () => `the risk of trade ${n}`);
    fits(t.pnl, () => `the P&L of trade ${n}`);
    fits(t.fees, () => `the fees of trade ${n}`);
    t.fills.forEach((f, j) => fits(f.fee, () => `the fee of fill ${j + 1} of trade ${n}`));
  });
  if (position) {
    fits(position.risk, () => "the risk of the position");
    fits(position.unrealized, () => "the unrealized P&L of the position");
  }
  fits(free, () => "the free funds");
  fits(s.net, () => "the net P&L");
  fits(s.fees, () => "the fees");
  fits(s.balance, () => "the balance");
  fits(s.maxDown, () => "the largest drawdown");
}

/**
 * `simulate` from Rust over `base` candles from the cut `start` to the cut `cut`, with the
 * instrument's `[priceScale, qtyScale]` and the session's account: throws the same message on the
 * first rule broken.
 */
export function mockSimulate(
  base: TimeframeCode,
  candles: MockCandle[],
  start: number,
  cut: number,
  scales: readonly [number, number],
  account: Account,
  commands: ReplayCommand[],
): MockSimulation {
  if (start > cut) throw new Error(`the start ${start} is after the cut ${cut}`);
  const startI = closingAt(base, candles, start);
  if (startI < 0) throw new Error(`the start ${start} is not the close time of a candle`);
  const cutI = closingAt(base, candles, cut);
  if (cutI < 0) throw new Error(`the cut ${cut} is not the close time of a candle`);
  if (commands.length > MOCK_MAX_REPLAY_COMMANDS) {
    throw new Error(`at most ${MOCK_MAX_REPLAY_COMMANDS} commands, not ${commands.length}`);
  }
  mockCheckAccount(account);
  const qtyScale = scales[1];
  const book = new MockBook(base, account, qtyScale);
  let next = startI;
  let last = start;
  for (const [i, cmd] of commands.entries()) {
    const n = i + 1;
    const t = cmd.time;
    if (t < start || t > cut) throw new Error(`command ${n}: time ${t} is outside the replay (${start}..=${cut})`);
    if (t < last) throw new Error(`command ${n}: time ${t} comes before time ${last} of the previous command`);
    last = t;
    const b = closingAt(base, candles, t);
    if (b < 0) throw new Error(`command ${n}: time ${t} is not the close time of a candle`);
    for (; next <= b; next++) book.onCandle(candles[next]!);
    try {
      apply(book, cmd, candles[b]!.close, account, qtyScale);
    } catch (e) {
      throw new Error(`command ${n}: ${e instanceof Error ? e.message : String(e)}`);
    }
  }
  for (; next <= cutI; next++) book.onCandle(candles[next]!);
  const out = book.finish(candles[cutI]!.close);
  const { stats, money } = statsOf(out.trades, account.balance);
  checkMoney(out.trades, out.position, out.free, money);
  return {
    trades: out.trades.map((t) => ({ ...t, fills: t.fills.map((f) => ({ ...f, fee: Number(f.fee) })), risk: Number(t.risk), pnl: Number(t.pnl), fees: Number(t.fees) })),
    stats,
    position: out.position && { ...out.position, risk: Number(out.position.risk), unrealized: Number(out.position.unrealized) },
    orders: out.orders,
    cancelled: out.cancelled,
    free: Number(out.free),
  };
}

/** `Simulation::at_real_time` from Rust: the trade still open is unfinished; the stats stay. */
export function mockAtRealTime<T extends { trades: ReplayTrade[] }>(sim: T): T {
  const last = sim.trades.at(-1);
  if (last?.reason === "open") last.reason = "unfinished";
  return sim;
}

/** `stats` from Rust, summed in the same order; `balance` is the starting balance. */
function statsOf(trades: BTrade[], balance: number) {
  let count = 0;
  let wins = 0;
  let losses = 0;
  let total = 0;
  let grossWin = 0;
  let grossLoss = 0;
  let peak = 0;
  let maxDd = 0;
  let streak = 0;
  let longest = 0;
  const start = BigInt(balance);
  let net = 0n;
  let fees = 0n;
  let top = start;
  let maxDown = 0n;
  let maxDownPct = 0;
  for (const t of trades) {
    if (t.reason === "open" || t.reason === "unfinished") continue;
    count++;
    total += t.r;
    if (t.r > 0) {
      wins++;
      grossWin += t.r;
      streak = 0;
    } else if (t.r < 0) {
      losses++;
      grossLoss += t.r;
      streak++;
      longest = Math.max(longest, streak);
    } else {
      streak = 0;
    }
    peak = Math.max(peak, total);
    maxDd = Math.max(maxDd, peak - total);
    net += t.pnl;
    fees += t.fees;
    const equity = start + net;
    top = bmax(top, equity);
    const down = top - equity;
    maxDown = bmax(maxDown, down);
    if (top > 0n) maxDownPct = Math.max(maxDownPct, (Number(down) * 100) / Number(top));
  }
  const ratioOf = (a: number, b: number) => (b === 0 ? 0 : a / b);
  const money = { net: clampI64(net), fees: clampI64(fees), balance: clampI64(start + net), maxDown: clampI64(maxDown) };
  const stats: ReplayStats = {
    count,
    wins,
    losses,
    winRate: ratioOf(wins, count),
    totalR: total,
    averageR: ratioOf(total, count),
    profitFactor: losses > 0 ? grossWin / -grossLoss : null,
    maxDrawdownR: maxDd,
    longestLosingStreak: longest,
    netPnl: Number(money.net),
    fees: Number(money.fees),
    returnPct: balance > 0 ? (Number(net) * 100) / balance : 0,
    balance: Number(money.balance),
    maxDrawdown: Number(money.maxDown),
    maxDrawdownPct: maxDownPct,
  };
  return { stats, money };
}

/** Lowercase hex SHA-256 over six little-endian int64 per candle, as `candle_hash` in Rust. */
export async function mockCandleHash(candles: MockCandle[]): Promise<string> {
  const buf = new DataView(new ArrayBuffer(candles.length * 48));
  candles.forEach((c, i) => {
    [c.time, c.open, c.high, c.low, c.close, c.volume].forEach((v, j) => buf.setBigInt64(i * 48 + j * 8, BigInt(v), true));
  });
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", buf.buffer));
  return Array.from(digest, (b) => b.toString(16).padStart(2, "0")).join("");
}

/** A session mark as the file and Rust's `Mark` JSON write it (`marks.rs`). */
export type MockMark =
  | { kind: "draw"; time: number; id: string; shape: MarkShape; label?: string | null }
  | { kind: "erase"; time: number; id: string }
  | { kind: "note"; time: number; text: string }
  | { kind: "indicator_on"; time: number; id: string; module: string; params: [string, number | boolean | string][] }
  | { kind: "indicator_off"; time: number; id: string };

/** `marks::view` from Rust: the marks with `time <= cut`, applied in order. */
export function mockMarksView(marks: readonly MockMark[], cut: number): MarksView {
  const v: MarksView = { drawings: [], notes: [], indicators: [] };
  for (const m of marks) {
    if (m.time > cut) break;
    if (m.kind === "draw") v.drawings.push({ id: m.id, shape: m.shape, label: m.label ?? null, since: m.time });
    else if (m.kind === "erase") v.drawings = v.drawings.filter((d) => d.id !== m.id);
    else if (m.kind === "note") v.notes.push({ time: m.time, text: m.text });
    else if (m.kind === "indicator_on") v.indicators.push({ id: m.id, module: m.module, params: m.params, since: m.time });
    else v.indicators = v.indicators.filter((i) => i.id !== m.id);
  }
  return v;
}

/** A version of the view that changes when it does (Rust hashes the JSON; any change of text will do here). */
export function mockMarksVersion(v: MarksView): string {
  let h = 0n;
  for (const ch of JSON.stringify(v)) h = (h * 131n + BigInt(ch.codePointAt(0)!)) % 18446744073709551557n;
  return h.toString();
}

export interface MockReplayFile {
  instrument: Instrument;
  /** The step resolution, the timeframe of `candles`. */
  base: TimeframeCode;
  candles: MockCandle[];
  /** The cut when the replay began. */
  start: number;
  /** The close time of the last revealed candle. */
  cut: number;
  commands: ReplayCommand[];
  /** The cut at which the replay caught up with real time, or null. */
  caughtUpAt: number | null;
  /** The session's marks (a version 3 or 4 file), in order. */
  marks?: MockMark[];
  /** Balance and fee; a file of version 1 to 3 has the legacy account. */
  account: Account;
}

/** `ReplayFile::simulate` from Rust: checks the catch-up time, simulates, ends the backtest there. */
export function mockSimulateFile(f: MockReplayFile): MockSimulation {
  if (f.caughtUpAt !== null) {
    if (f.caughtUpAt !== f.cut) throw new Error(`the replay caught up at ${f.caughtUpAt}, which is not its cut ${f.cut}`);
    if (mockRevealed(f.base, f.candles, f.cut).length !== f.candles.length) throw new Error("a replay that caught up has no candle after its cut");
  }
  const scales = [f.instrument.priceScale, f.instrument.qtyScale] as const;
  const sim = mockSimulate(f.base, f.candles, f.start, f.cut, scales, f.account, f.commands);
  return f.caughtUpAt === null ? sim : mockAtRealTime(sim);
}

const LEGACY_KINDS: readonly string[] = ["open", "edit", "close"];

/** A command as serde writes it: fields in declaration order, an unset option left out, `noTake` only when true. */
function commandLine(c: ReplayCommand): string {
  const o: Record<string, unknown> = { kind: c.kind, time: c.time };
  const put = (k: string, v: unknown) => {
    if (v !== undefined && v !== null) o[k] = v;
  };
  switch (c.kind) {
    case "open":
      Object.assign(o, { side: c.side, stop: c.stop, take: c.take });
      break;
    case "edit":
      put("stop", c.stop);
      put("take", c.take);
      break;
    case "close":
      break;
    case "order":
      Object.assign(o, { id: c.id, side: c.side, type: c.type, qty: c.qty });
      put("price", c.price);
      put("stop", c.stop);
      put("take", c.take);
      break;
    case "cancel":
      o.id = c.id;
      break;
    case "modify":
      o.id = c.id;
      put("price", c.price);
      put("qty", c.qty);
      break;
    case "protect":
      put("stop", c.stop);
      put("take", c.take);
      if (c.noTake) o.noTake = true;
      break;
  }
  return JSON.stringify(o);
}

/**
 * The file text in Rust's layout: one command, mark and candle per line. The version is the oldest
 * that holds the session: 4 (with `"account"` after the instrument) for an account other than the
 * legacy one or an order command, else 3 with marks and 2 without.
 */
export async function mockWriteReplay(f: MockReplayFile): Promise<string> {
  const i = f.instrument;
  const instrument = { source: i.id.source, symbol: i.id.symbol, base: i.base, quote: i.quote, priceScale: i.priceScale, qtyScale: i.qtyScale };
  const lines = (items: string[]) => (items.length === 0 ? "[]" : `[\n    ${items.join(",\n    ")}\n  ]`);
  const commands = lines(f.commands.map(commandLine));
  const candles = lines(f.candles.map((c) => `[${c.time}, ${c.open}, ${c.high}, ${c.low}, ${c.close}, ${c.volume}]`));
  const marks = f.marks ?? [];
  const legacy = mockLegacyAccount(i.priceScale);
  const v4 = f.account.balance !== legacy.balance || f.account.feePpm !== legacy.feePpm || f.commands.some((c) => !LEGACY_KINDS.includes(c.kind));
  const version = v4 ? MOCK_REPLAY_VERSION : marks.length > 0 ? 3 : 2;
  const account = v4 ? `  "account": ${JSON.stringify({ balance: f.account.balance, feePpm: f.account.feePpm })},\n` : "";
  const marksLine = marks.length > 0 ? `  "marks": ${lines(marks.map((m) => JSON.stringify(m)))},\n` : "";
  return (
    `{\n  "version": ${version},\n  "instrument": ${JSON.stringify(instrument)},\n${account}  "base": ${JSON.stringify(f.base)},\n` +
    `  "start": ${f.start},\n  "cut": ${f.cut},\n${f.caughtUpAt === null ? "" : `  "caughtUpAt": ${f.caughtUpAt},\n`}  "sha256": "${await mockCandleHash(f.candles)}",\n` +
    `  "commands": ${commands},\n${marksLine}  "candles": ${candles}\n}\n`
  );
}

/** Fields of each file version (`Body` serves versions 2 to 4), and of its commands (`at`: the field that places a command). */
const BODY = { file: ["version", "instrument", "base", "start", "cut", "sha256", "commands", "candles"], may: ["caughtUpAt", "account", "marks"], at: "time" } as const;
const SHAPES = {
  1: { file: ["version", "instrument", "timeframe", "start", "current", "sha256", "commands", "candles"], may: ["marks"], at: "bar" },
  2: BODY,
  3: BODY,
  4: BODY,
} as const;
const INSTRUMENT_FIELDS = ["source", "symbol", "base", "quote", "priceScale", "qtyScale"];

/** serde's `deny_unknown_fields` and required fields: the first unknown key, then the first missing one. */
function fields(o: unknown, need: readonly string[], may: readonly string[] = []): Record<string, unknown> {
  if (typeof o !== "object" || o === null || Array.isArray(o)) throw new Error("invalid type: expected a map");
  const r = o as Record<string, unknown>;
  for (const k of Object.keys(r)) if (!need.includes(k) && !may.includes(k) && k !== "kind") throw new Error(`unknown field \`${k}\``);
  for (const k of need) if (!(k in r)) throw new Error(`missing field \`${k}\``);
  return r;
}

/** An unsigned integer of `bits` bits, with serde's messages. */
function uint(v: unknown, bits: 8 | 32): number {
  const want = `u${bits}`;
  if (typeof v !== "number") throw new Error(`invalid type: ${JSON.stringify(v)}, expected ${want}`);
  if (!Number.isInteger(v)) throw new Error(`invalid type: floating point \`${v}\`, expected ${want}`);
  if (v < 0 || v >= 2 ** bits) throw new Error(`invalid value: integer \`${v}\`, expected ${want}`);
  return v;
}

function int(v: unknown): number {
  if (typeof v !== "number" || !Number.isInteger(v)) throw new Error(`invalid type: ${JSON.stringify(v)}, expected i64`);
  return v;
}

function str(v: unknown): string {
  if (typeof v !== "string") throw new Error(`invalid type: ${JSON.stringify(v)}, expected a string`);
  return v;
}

function variant(v: unknown, of: readonly string[]): void {
  if (typeof v === "string" && of.includes(v)) return;
  const want = of.length === 2 ? `\`${of[0]}\` or \`${of[1]}\`` : `one of ${of.map((k) => `\`${k}\``).join(", ")}`;
  throw new Error(`unknown variant \`${String(v)}\`, expected ${want}`);
}

/** The shape serde checks in Rust's `Body` (or `BodyV1`), `FileInstrument`, `Account` and `Command`. */
function checkShape(raw: Record<string, unknown>, version: 1 | 2 | 3 | 4): void {
  const shape = SHAPES[version];
  fields(raw, shape.file, shape.may);
  if (raw.caughtUpAt !== undefined && raw.caughtUpAt !== null) int(raw.caughtUpAt);
  const i = fields(raw.instrument, INSTRUMENT_FIELDS);
  for (const k of ["source", "symbol", "base", "quote"]) str(i[k]);
  uint(i.priceScale, 8);
  uint(i.qtyScale, 8);
  if (raw.account !== undefined && raw.account !== null) {
    const a = fields(raw.account, ["balance", "feePpm"]);
    int(a.balance);
    uint(a.feePpm, 32);
  }
  str(version === 1 ? raw.timeframe : raw.base);
  const place = version === 1 ? (v: unknown) => uint(v, 32) : int;
  place(raw.start);
  place(version === 1 ? raw.current : raw.cut);
  str(raw.sha256);
  if (!Array.isArray(raw.commands)) throw new Error("invalid type: expected a sequence");
  if (raw.commands.length > MOCK_MAX_REPLAY_COMMANDS) throw new Error(`at most ${MOCK_MAX_REPLAY_COMMANDS} commands`);
  const kinds: Record<string, { need: string[]; may: string[] }> = {
    open: { need: [shape.at, "side", "stop", "take"], may: [] },
    edit: { need: [shape.at], may: ["stop", "take"] },
    close: { need: [shape.at], may: [] },
    ...(version === 1
      ? {}
      : {
          order: { need: ["time", "id", "side", "type", "qty"], may: ["price", "stop", "take"] },
          cancel: { need: ["time", "id"], may: [] },
          modify: { need: ["time", "id"], may: ["price", "qty"] },
          protect: { need: ["time"], may: ["stop", "take", "noTake"] },
        }),
  };
  for (const c of raw.commands as unknown[]) {
    const kind = (c as { kind?: unknown } | null)?.kind;
    if (kind === undefined) throw new Error("missing field `kind`");
    const k = typeof kind === "string" ? kinds[kind] : undefined;
    if (!k) variant(kind, Object.keys(kinds));
    const r = fields(c, k!.need, k!.may);
    place(r[shape.at]);
    if ("side" in r) variant(r.side, kind === "order" ? ["buy", "sell"] : ["long", "short"]);
    if ("type" in r) variant(r.type, ["market", "limit"]);
    if ("id" in r) uint(r.id, 32);
    if (kind === "order") int(r.qty);
    for (const f of k!.may) {
      // An `Option` takes null as "not set".
      if (r[f] === null && f !== "noTake") delete r[f];
      else if (f === "noTake" && f in r && typeof r[f] !== "boolean") throw new Error(`invalid type: ${JSON.stringify(r[f])}, expected a boolean`);
      else if (f in r && f !== "noTake") int(r[f]);
    }
    for (const f of k!.need) if (f === "stop" || f === "take") int(r[f]);
  }
  if (!Array.isArray(raw.candles)) throw new Error("invalid type: expected a sequence");
  if (raw.candles.length > MOCK_MAX_REPLAY_CANDLES) throw new Error(`at most ${MOCK_MAX_REPLAY_CANDLES} candles`);
  for (const row of raw.candles as unknown[]) {
    if (!Array.isArray(row) || row.length !== 6) throw new Error("invalid length, expected an array of length 6");
    row.forEach(int);
  }
}

type V1Command = { kind: "open"; bar: number; side: Side; stop: number; take: number } | { kind: "edit"; bar: number; stop?: number; take?: number } | { kind: "close"; bar: number };

/** `from_v1` from Rust: each bar index becomes that bar's close time on the file's timeframe. */
function fromV1(tf: TimeframeCode, candles: MockCandle[], start: number, current: number, commands: V1Command[]) {
  if (start > current || current >= candles.length) {
    throw new Error(`start ${start} and current ${current} must satisfy start <= current < ${candles.length} candles`);
  }
  const close = (bar: number) => mockCloseTime(tf, candles[bar]!.time);
  const timed = commands.map((c, i): ReplayCommand => {
    if (c.bar < start || c.bar > current) throw new Error(`command ${i + 1}: bar ${c.bar} is outside the replay (${start}..=${current})`);
    const { bar, ...rest } = c;
    return { ...rest, time: close(bar) } as ReplayCommand;
  });
  return { start: close(start), cut: close(current), commands: timed };
}

/** Reads and checks a file of version 1 to 4 as Rust does (size, version, shape, account, limits, candles, hash, commands). */
export async function mockReadReplay(bytes: Uint8Array): Promise<MockReplayFile> {
  if (bytes.length > MOCK_MAX_REPLAY_BYTES) {
    throw new Error(`the replay file is ${Math.floor(bytes.length / 2 ** 20)} MiB; the limit is 32 MiB`);
  }
  let raw: Record<string, unknown>;
  try {
    raw = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes)) as Record<string, unknown>;
    if (typeof raw !== "object" || raw === null || Array.isArray(raw)) throw new Error("not an object");
  } catch (e) {
    throw new Error(`not a replay file: ${e instanceof Error ? e.message : String(e)}`);
  }
  const version = raw.version;
  // As serde reads the version first: missing, or not a whole number, it is no replay file at all.
  if (version === undefined) throw new Error("not a replay file: missing field `version`");
  if (!Number.isInteger(version) || (version as number) < 0) throw new Error(`not a replay file: invalid type for \`version\`: ${JSON.stringify(version)}`);
  if (version !== 1 && version !== 2 && version !== 3 && version !== MOCK_REPLAY_VERSION) {
    throw new Error(`replay file version ${String(version)} is not supported (this app reads versions 1 to ${MOCK_REPLAY_VERSION})`);
  }
  if (version !== 1 && raw.marks !== undefined && raw.marks !== null && !Array.isArray(raw.marks)) throw new Error("not a replay file: invalid type: expected a sequence");
  try {
    checkShape(raw, version);
  } catch (e) {
    throw new Error(`not a replay file: ${e instanceof Error ? e.message : String(e)}`);
  }
  if ((version === 1 || version === 2) && "marks" in raw) throw new Error(`a version ${version} file has no marks; marks need version 3`);
  const inst = raw.instrument as Record<string, unknown>;
  let account = mockLegacyAccount(inst.priceScale as number);
  if (version !== 1) {
    const given = (raw.account ?? null) as Account | null;
    if (version === MOCK_REPLAY_VERSION) account = given ?? fail("a version 4 file needs an account");
    else if (given) throw new Error(`a version ${version} file has no account; an account needs version 4`);
    const commands = raw.commands as ReplayCommand[];
    const i = commands.findIndex((c) => !LEGACY_KINDS.includes(c.kind));
    if (version < MOCK_REPLAY_VERSION && i >= 0) {
      throw new Error(`command ${i + 1}: a version ${version} file has only open, edit and close commands; ${commands[i]!.kind} needs version 4`);
    }
    mockCheckAccount(account);
  }
  const rows = raw.candles as number[][];
  const tf = (version === 1 ? raw.timeframe : raw.base) as TimeframeCode;
  if (!TIMEFRAME_CODES.includes(tf)) throw new Error(`unknown timeframe ${JSON.stringify(tf)}`);
  for (const [what, k] of [["price", "priceScale"], ["quantity", "qtyScale"]] as const) {
    const v = inst[k] as number;
    if (v > MOCK_MAX_SCALE) throw new Error(`the instrument's ${what} scale ${v} is above ${MOCK_MAX_SCALE}`);
  }
  for (const k of ["source", "symbol", "base", "quote"]) {
    if (!/^[A-Za-z0-9._-]{1,64}$/.test(inst[k] as string)) {
      throw new Error(`the instrument's ${k} must be 1 to 64 characters from A-Z, a-z, 0-9, ., _ and -`);
    }
  }
  const candles = rows.map(([time, open, high, low, close, volume]) => ({
    time: time!,
    open: open!,
    high: high!,
    low: low!,
    close: close!,
    volume: volume!,
  }));
  candles.forEach((c, i) => {
    for (const v of [c.time, c.open, c.high, c.low, c.close, c.volume]) {
      if (!Number.isInteger(v) || Math.abs(v) > SAFE) throw new Error(`candle ${i}: ${v} is outside ±(2^53 - 1)`);
    }
    const closes = mockCloseTime(tf, c.time);
    if (!(closes <= SAFE)) throw new Error(`candle ${i}: its close time ${closes} is outside ±(2^53 - 1)`);
    // Binance's 3d grid is the pair's own: midnight UTC, a whole number of 3 days after the first candle.
    const onGrid =
      tf === "3d"
        ? mockBucketStart("1d", c.time) === c.time && (c.time - candles[0]!.time) % FIXED_MS["3d"]! === 0
        : mockBucketStart(tf, c.time) === c.time;
    if (!onGrid) throw new Error(`candle ${i}: open time ${c.time} is not on the ${tf} grid`);
    if (c.low > Math.min(c.open, c.close)) throw new Error(`candle ${i}: low must be at most the open and the close`);
    if (c.high < Math.max(c.open, c.close)) throw new Error(`candle ${i}: high must be at least the open and the close`);
    if (c.volume < 0) throw new Error(`candle ${i}: volume must not be negative`);
    if (i > 0 && candles[i - 1]!.time >= c.time) throw new Error(`candle ${i}: open times must go up`);
  });
  if ((await mockCandleHash(candles)) !== raw.sha256) throw new Error("the candles do not match the file's sha256");
  const session =
    version === 1
      ? fromV1(tf, candles, raw.start as number, raw.current as number, raw.commands as V1Command[])
      : { start: raw.start as number, cut: raw.cut as number, commands: raw.commands as ReplayCommand[] };
  const caughtUpAt = version === 1 ? null : ((raw.caughtUpAt as number | null | undefined) ?? null);
  const file: MockReplayFile = {
    instrument: {
      id: { source: String(inst.source), symbol: String(inst.symbol) },
      base: String(inst.base),
      quote: String(inst.quote),
      priceScale: Number(inst.priceScale),
      qtyScale: Number(inst.qtyScale),
    },
    base: tf,
    candles,
    ...session,
    caughtUpAt,
    // TEST-ONLY: the marks are taken as written (Rust checks each against the limits and the candles).
    marks: version >= 3 ? ((raw.marks as MockMark[] | null | undefined) ?? []) : [],
    account: { balance: account.balance, feePpm: account.feePpm },
  };
  mockSimulateFile(file);
  return file;
}
