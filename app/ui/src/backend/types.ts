// Wire types shared with the Rust side (src-tauri/src/dto.rs). Tick values are
// integers that fit in a JS number (Rust rejects anything beyond 2^53 - 1).

import type { SettingValue } from "../settings";

export interface InstrumentId {
  source: string;
  symbol: string;
}

export interface Instrument {
  id: InstrumentId;
  base: string;
  quote: string;
  /** Decimal places of one price tick. */
  priceScale: number;
  /** Decimal places of one quantity tick. */
  qtyScale: number;
}

export const TIMEFRAME_CODES = [
  "1m", "3m", "5m", "15m", "30m",
  "1h", "2h", "4h", "6h", "8h", "12h",
  "1d", "3d", "1w", "1M",
] as const;
export type TimeframeCode = (typeof TIMEFRAME_CODES)[number];

/** Candles as parallel arrays, oldest first. `time` is ms since the Unix epoch (UTC). */
export interface CandleColumns {
  time: number[];
  open: number[];
  high: number[];
  low: number[];
  close: number[];
  volume: number[];
}

/** What kind of trouble a command hit (`ProblemCode` in dto.rs). */
export type ProblemCode = "network" | "rate_limited" | "blocked" | "unsafe_ticks" | "module_off" | "other";

/** The error of every command and the warning of a candle page (`ProblemDto`). */
export interface Problem {
  code: ProblemCode;
  /** The raw error text. */
  message: string;
  /** Seconds the exchange asked us to wait (`Retry-After`). */
  retryAfterS?: number;
}

const PROBLEM_CODES: readonly string[] = ["network", "rate_limited", "blocked", "unsafe_ticks", "module_off", "other"];

/** A rejected command as a `Problem`; anything else (a JS error) is `other`. */
export function toProblem(e: unknown): Problem {
  if (typeof e === "object" && e !== null && "code" in e && "message" in e) {
    const p = e as Problem;
    if (PROBLEM_CODES.includes(p.code)) return p;
  }
  return { code: "other", message: e instanceof Error ? e.message : String(e) };
}

export interface Candles extends CandleColumns {
  instrument: Instrument;
  atHistoryStart: boolean;
  /**
   * Set when the provider failed and cached candles were served instead; `module_off` when the
   * pair's module is off and the cache is all there is.
   */
  warning: Problem | null;
}

export interface LiveCandle {
  time: number;
  open: number;
  high: number;
  low: number;
  close: number;
  volume: number;
  /** True once the bar is final. */
  closed: boolean;
}

export type LiveEvent =
  | ({ kind: "candle" } & LiveCandle)
  /** `reset`: the cached series was replaced, so these candles replace the chart. */
  | { kind: "backfilled"; candles: CandleColumns; reset: boolean }
  | { kind: "disconnected" };

export interface DayChange {
  id: InstrumentId;
  /** Last price in price ticks. */
  last: number;
  /** 24 h change in basis points (1.84 % is 184). */
  changeBp: number;
}

/** `connecting`: nothing has answered yet since the app started. */
export type ConnectionState = "connecting" | "connected" | "reconnecting" | "offline";

// Indicators (dto.rs). Param values are externally tagged, as `{ int: 20 }`.
export type ParamValue = { int: number } | { float: number } | { boolean: boolean } | { choice: string };
export type ParamKind = { int: [number, number] } | { float: [number, number] } | "boolean" | { choice: string[] };
export interface ParamSpec {
  id: string;
  label: string;
  kind: ParamKind;
  default: ParamValue;
}
export type SeriesKind = "line" | "histogram" | "markers" | { band: [string, string] };
export interface SeriesSpec {
  id: string;
  label: string;
  kind: SeriesKind;
  pane: "price" | "own";
  /** Palette slot, 0..=7. */
  color: number;
}
export interface IndicatorMeta {
  id: string;
  name: string;
  version: string;
  description: string;
  params: ParamSpec[];
  series: SeriesSpec[];
}
export interface IndicatorInfo {
  meta: IndicatorMeta;
  builtin: boolean;
  /** The module changed earlier values when later bars arrived. */
  repaints: boolean;
}
/** A built-in or installed module that could not be loaded; its chart instances stay stored. */
export interface FailedIndicator {
  id: string;
  builtin: boolean;
  error: string;
}
export interface IndicatorList {
  indicators: IndicatorInfo[];
  failed: FailedIndicator[];
  /** Why the indicator service could not do its work (runtime did not start, list unreadable). */
  error: string | null;
}
/** A checked module file that is not installed yet. */
export interface Inspection {
  meta: IndicatorMeta;
  /** The installed version of the same id, which an install would replace. */
  replaces: string | null;
}
/** One indicator on the chart. `instance` ids are made by the UI. */
export interface IndicatorInstance {
  instance: string;
  moduleId: string;
  params: [string, ParamValue][];
  /** Palette slot per series id. */
  colors: Record<string, number>;
  hidden: boolean;
}
export interface Marker {
  /** Index into the computed bars (`firstTime` is bar 0). */
  index: number;
  shape: "up" | "down" | "dot";
  text: string | null;
}
/** `values` has one entry per bar; NaN is a gap. A band series carries empty values. */
export type SeriesData = { values: Float64Array } | { markers: Marker[] };
export interface ComputedIndicator {
  /** Open time of the first and last bar kept. */
  firstTime: number;
  lastTime: number;
  series: { id: string; data: SeriesData }[];
  log: string;
}
export interface IndicatorResult {
  instance: string;
  result: { ok: ComputedIndicator } | { err: string };
}

// Drawings (dto.rs, sandchart_core::drawing). Prices are ticks at `priceScale`; times are ms.
/** A point anchored by time and price, never by bar index. */
export interface Anchor {
  t: number;
  p: number;
}
export interface DrawingStyle {
  /** Palette slot, 0..=7. */
  color: number;
  /** Line width in px, 1..=4. */
  width: number;
  dash: boolean;
}
export type Side = "long" | "short";
/** Long: stop < entry.p < take. Short: take < entry.p < stop. `endT` is after `entry.t`. */
export interface PositionBody {
  side: Side;
  entry: Anchor;
  stop: number;
  take: number;
  endT: number;
}
export type DrawingBody =
  /** `log`: straight on the log scale (its level goes by log price); absent means linear. */
  | { kind: "trend"; a: Anchor; b: Anchor; extendLeft: boolean; extendRight: boolean; log?: boolean }
  | { kind: "hline"; p: number }
  /** A level from `a` on to the right. */
  | { kind: "hray"; a: Anchor }
  /** A line across the plot at time `t`. */
  | { kind: "vline"; t: number }
  /** A parallel channel: the base line a-b and a parallel through `c`; `mid` draws the middle line; `log` as a trend line's, its width a price ratio. */
  | { kind: "channel"; a: Anchor; b: Anchor; c: Anchor; extendLeft: boolean; extendRight: boolean; mid: boolean; log?: boolean }
  | { kind: "rect"; a: Anchor; b: Anchor; extendRight: boolean }
  /** `levels`: 1..=16 ratios of the a-b range, each in -5..=5. */
  | { kind: "fib"; a: Anchor; b: Anchor; levels: number[] }
  | ({ kind: "position" } & PositionBody)
  /** 2..=500 points. */
  | { kind: "brush"; points: Anchor[] }
  /** 1..=2000 bytes of UTF-8 text. */
  | { kind: "note"; t: number; text: string }
  /** An arrow from `a` to its head at `b`. */
  | { kind: "arrow"; a: Anchor; b: Anchor }
  /** A label at `a`: 1..=500 bytes, at most 8 lines, no control characters but line breaks; `size` 0..=2. */
  | { kind: "text"; a: Anchor; text: string; size: number };
export type DrawingKind = DrawingBody["kind"];
/** A drawing to save. `id` is made by the UI: 1 to 64 characters from A-Z, a-z, 0-9, _ and -. */
export interface DrawingInput {
  id: string;
  instrument: InstrumentId;
  /**
   * The scale the prices are ticks at: the one the drawing was loaded or made at. The
   * engine rescales to the instrument's current scale, and rejects a drawing that no longer fits.
   */
  priceScale: number;
  body: DrawingBody;
  style: DrawingStyle;
  locked: boolean;
  /** Not painted or hit-tested until the user shows it again. */
  hidden: boolean;
  /** Paint order, lowest first. */
  z: number;
}
/** A stored drawing, at the instrument's price scale; the engine sets `updatedAt` on save. */
export interface Drawing extends DrawingInput {
  updatedAt: number;
}
/** A bar that touched both stop and take counts as a stop and is `ambiguous`. */
export interface PositionOutcome {
  status: "open" | "take" | "stop";
  /** Open time of the bar that closed the position. */
  exitTime: number | null;
  ambiguous: boolean;
  /** Reward over risk on a take, -1 on a stop, 0 while open. */
  r: number;
}

// Replay (dto.rs, sandchart_core::replay; ADR 0008). A replay steps its base timeframe; the cut is
// the close time of the last revealed base candle. A chart of any timeframe that builds from the
// base shows bars aggregated from the revealed base candles; bar indices count that chart's bars.
// Commands carry a time: the cut when they were given.
export type OrderSide = "buy" | "sell";
export type OrderType = "market" | "limit";
/** A session's money settings: `balance` in quote price ticks, the fee of every fill in parts per million (0.1 % = 1000). */
export interface Account {
  balance: number;
  feePpm: number;
}
/**
 * Open fills at the close of the bar ending at `time`; an edit is in force from the next bar; close
 * fills at the close of that bar. `open` and `edit` are the commands of version 1 to 3 files: `open`
 * is a market order of the whole legacy balance, `edit` a protect that never raises 1R.
 * `order`: market orders fill at the close of that bar, limits are checked from the next one; while
 * flat it needs a stop (the take is optional), into a position it takes neither. The engine sets
 * `id` to the next one. `modify` changes a pending limit; `protect` moves the position's stop and/or
 * take (`noTake` removes the take), in force from the next bar.
 */
export type ReplayCommand =
  | { kind: "open"; time: number; side: Side; stop: number; take: number }
  | { kind: "edit"; time: number; stop?: number; take?: number }
  | { kind: "close"; time: number }
  | { kind: "order"; time: number; id: number; side: OrderSide; type: OrderType; qty: number; price?: number; stop?: number; take?: number }
  | { kind: "cancel"; time: number; id: number }
  | { kind: "modify"; time: number; id: number; price?: number; qty?: number }
  | { kind: "protect"; time: number; stop?: number; take?: number; noTake?: boolean };
/** `unfinished`: still open when the replay caught up with real time, where its backtest ended. */
export type ExitReason = "take" | "stop" | "manual" | "open" | "unfinished";
/** One execution; money in quote price ticks. `time` / `fillTime`: open and close time of the base candle it filled on. */
export interface ReplayFill {
  time: number;
  fillTime: number;
  side: OrderSide;
  qty: number;
  price: number;
  fee: number;
}
/**
 * One replay trade, from a flat position to flat again. `entryTime` / `exitTime` are the open
 * times of the base candles it filled on (they place it on a chart of any timeframe);
 * `entryFillTime` / `exitFillTime` are their close times. An open trade has no exit; its `r` and
 * `pnl` are marked to the close of the current bar.
 */
export interface ReplayTrade {
  side: Side;
  entryTime: number;
  entryFillTime: number;
  /** Average price of all opening and adding fills. */
  entryPrice: number;
  /** The stop when the position opened. */
  initialStop: number;
  /** The levels in force at the exit (or now, while open). */
  stop: number;
  take: number | null;
  exitTime: number | null;
  exitFillTime: number | null;
  /** Average price of the reducing fills; null while open. */
  exitPrice: number | null;
  reason: ExitReason;
  /** The stop bar also touched the take or a reducing limit; it counts as a stop. */
  ambiguous: boolean;
  /** Largest quantity held, in quantity ticks. */
  qty: number;
  fills: ReplayFill[];
  /** 1R: the largest risk the position held, in quote price ticks. */
  risk: number;
  /** Net of fees, in quote price ticks; while open the rest is marked to the close at the cut. */
  pnl: number;
  /** All fees of the trade, rounded once. */
  fees: number;
  /** pnl / risk. */
  r: number;
}
/** Over closed trades only: the R figures (wins have R > 0, losses R < 0) and the money in quote price ticks. */
export interface ReplayStats {
  count: number;
  wins: number;
  losses: number;
  winRate: number;
  totalR: number;
  averageR: number;
  /** Null without losses. */
  profitFactor: number | null;
  /** Deepest fall of the running R total below its peak, as a positive number. */
  maxDrawdownR: number;
  longestLosingStreak: number;
  /** Sum of the trades' net P&L, in quote price ticks. */
  netPnl: number;
  fees: number;
  /** `netPnl` in percent of the starting balance. */
  returnPct: number;
  /** Starting balance plus `netPnl`. */
  balance: number;
  /** Deepest fall of the balance after each closed trade below its peak, as a positive number. */
  maxDrawdown: number;
  /** Deepest such fall in percent of its peak. */
  maxDrawdownPct: number;
}
/** The open position; money in quote price ticks. */
export interface ReplayPosition {
  side: Side;
  qty: number;
  avgEntry: number;
  stop: number;
  take: number | null;
  /** 1R so far: the largest risk the position held. */
  risk: number;
  /** The remaining quantity marked to the close at the cut, before fees. */
  unrealized: number;
}
/** A limit order waiting to fill. `stop` / `take` only on an order given while flat; `placed`: the time it was given. */
export interface ReplayPendingOrder {
  id: number;
  side: OrderSide;
  qty: number;
  price: number;
  stop: number | null;
  take: number | null;
  placed: number;
}
/** `position_closed`: the position went flat; `below_stop`: the stop reached the price of an adding limit. */
export type CancelReason = "position_closed" | "below_stop";
/** A pending order the session cancelled by itself; `time` is the command time or the close time of the candle that caused it. */
export interface ReplayCancelled {
  id: number;
  time: number;
  reason: CancelReason;
}
/** The session as a chart of `tf` shows it: bars of `tf` from index `from` to `current`, never data after the cut. */
export interface ReplayState {
  instrument: Instrument;
  /** The step resolution. */
  base: TimeframeCode;
  /** The timeframe of `bars`: the base or one that builds from it. */
  tf: TimeframeCode;
  /** Index of the bar that holds the first replayed base candle. */
  start: number;
  /** Index of the last revealed bar. */
  current: number;
  /** The close time of the last revealed base candle: the time a command given now carries. */
  cut: number;
  /** No base candle is left to reveal and none can come (a file's end, no data source, the limit, or caught up). */
  atEnd: boolean;
  /** The replay reached the newest data in this session: the pair's live data flows again, for display only. */
  caughtUp: boolean;
  /** The cut at which the backtest ended at real time (also for a file saved then): no steps or commands, the open trade is unfinished. */
  caughtUpAt: number | null;
  /** The last bar is still forming (a timeframe above the base): ask again from its index. */
  partial: boolean;
  /** Why newer candles could not be loaded at the last step (a notice: the step happened, the next one tries again); null once a load worked. */
  newerError: string | null;
  /** Index of `bars.time[0]`. */
  from: number;
  bars: CandleColumns;
  /** Index of `trades[0]` among all the trades: closed trades never change, the open one (the last) always comes. */
  tradesFrom: number;
  trades: ReplayTrade[];
  stats: ReplayStats;
  /** The session's balance and fee; fixed once the first order is given. */
  account: Account;
  /** The balance and fee can no longer change: an order was given (the engine refuses `replaySetAccount`). */
  accountLocked: boolean;
  /** The open position at the cut, null when flat. */
  position: ReplayPosition | null;
  /** Pending orders. */
  orders: ReplayPendingOrder[];
  /** Orders the session cancelled by itself. */
  cancelled: ReplayCancelled[];
  /** Free funds for an order that opens or adds, in quote price ticks. */
  free: number;
  /** A hash of the session's marks at the cut (a decimal string: a u64): read `replayMarks` only when it changed. */
  marksVersion: string;
}

// Session marks (dto.rs, sandchart_core::marks; the agent marks plan). What a session's marks leave
// on the chart at its cut; prices are ticks, times ms.
/** A drawing's shape: a level, a trend line or a zone between two anchors (open times of revealed base bars). */
export type MarkShape =
  | { shape: "level"; p: number }
  | { shape: "trend"; a: Anchor; b: Anchor; extendRight: boolean }
  | { shape: "zone"; a: Anchor; b: Anchor; extendRight: boolean };
/** An active drawing; `since` is the cut it was made at. */
export interface MarkDrawing {
  id: string;
  shape: MarkShape;
  label: string | null;
  since: number;
}
/** A note, made at the cut `time` (the close of its bar). */
export interface MarkNote {
  time: number;
  text: string;
}
/** An active indicator; `params` as `[name, value]`, a value plain (an integer and a float both read as numbers). */
export interface MarkIndicator {
  id: string;
  module: string;
  params: [string, number | boolean | string][];
  since: number;
}
export interface MarksView {
  drawings: MarkDrawing[];
  notes: MarkNote[];
  indicators: MarkIndicator[];
}

// Agent sessions (dto.rs; ADR 0009). An AI agent replays through the MCP server; the app follows its
// session read-only, paced by the engine, which sends `agent-session` events.
/** An agent's replay session as the engine lists it (the active ones first). */
export interface AgentSession {
  id: string;
  source: string;
  symbol: string;
  /** The step resolution. */
  base: TimeframeCode;
  /** The agent's cut. */
  cut: number;
  /** False once the agent ended it. */
  active: boolean;
  /** When the agent last wrote it, ms since the epoch. */
  updatedAt: number;
}
/**
 * What the follow loop says about the followed session: `changed` (read the state again), `ended`
 * (the agent finished), `stale` (no update for a minute), `failed` (the newest row cannot be shown;
 * the last good state stays).
 */
export interface AgentSessionEvent {
  kind: "changed" | "ended" | "stale" | "failed";
  message?: string;
}
/** Where the shown cut of a followed or reviewed session stands (the engine's `FollowStatus`). */
export interface FollowStatus {
  /** Base bars from the shown cut to the target's (the agent's newest, or a review's end). */
  behind: number;
  paused: boolean;
  /** A review: no agent behind it; the target is the session's own full state. */
  reviewing: boolean;
  atStart: boolean;
  atTarget: boolean;
}
/** The engine's `failed` message when the app's cached candles are not the agent's (replay.rs `follow_failed`). */
export const AGENT_CANDLES_DIFFER = "cannot show the agent's session: its candles differ from this cache";

// Alerts (dto.rs, sandchart_core::alert). Prices are ticks at `priceScale`; times are ms.
/** A fixed price, or a line drawing of the same pair (`watchOf` in alertLevel.ts says which). */
export type AlertKind = { kind: "price"; price: number } | { kind: "drawing"; drawingId: string };
/** `above`: from below the level to it or above; `below` the mirror; `cross` either. */
export type AlertDirection = "above" | "below" | "cross";
/** An alert to arm. `id` is made by the UI, with the same rule as a drawing id. */
export interface AlertInput {
  id: string;
  instrument: InstrumentId;
  /** The scale `kind`'s price is ticks at; the engine rescales to the instrument's current one. */
  priceScale: number;
  kind: AlertKind;
  direction: AlertDirection;
}
/** A stored alert. It fires once, then `active` is false with when and at what price it fired. */
export interface Alert extends AlertInput {
  active: boolean;
  createdAt: number;
  triggeredAt: number | null;
  /** The close when it was past the level, else the level (only a wick reached it). */
  triggeredPrice: number | null;
}

// Updates (dto.rs).
/** Why this copy cannot update itself; the UI links to the release page instead. */
export type InstallBlocker = "not_appimage" | "translocated";
/** A version newer than the running one. */
export interface UpdateInfo {
  version: string;
  /** Release notes, plain text; empty when there are none. */
  notes: string;
  /** Publish date, RFC 3339. */
  date: string | null;
  blocker: InstallBlocker | null;
}
/** Messages of an install; `downloaded` is cumulative bytes. An error can still follow `installing`. */
export type UpdateProgress =
  | { kind: "started"; total: number | null }
  | { kind: "chunk"; downloaded: number }
  | { kind: "installing" };

/** A host a module contacts (`Host` in `sandchart_core::module`). */
export interface ModuleHost {
  scheme: "https" | "wss" | "http" | "ws";
  /** A name that starts with `*.` stands for every host under the rest of it. */
  name: string;
  port: number;
  role: "primary" | "fallback" | "on_demand";
  /** What it is contacted for; shown as the string `host.purpose.<purpose>`. */
  purpose: string;
}

/** A module of the app with its state (`ModuleDto`, ADR 0012). */
export interface ModuleInfo {
  id: string;
  rev: number;
  /** `fixed`: always on; `default_on`: on until turned off; `opt_in`: off until turned on. */
  switch: "fixed" | "default_on" | "opt_in";
  hosts: ModuleHost[];
  /** The `InstrumentId.source` values the module serves. */
  sources: string[];
  enabled: boolean;
  /** Cached candles of the module's sources. */
  candles: number;
}

/** What `getDataInfo` answers. */
export interface DataInfo {
  dataDir: string;
  /** Size of the database file with its write-ahead log. */
  dbBytes: number;
}

/** What `getSettings` answers. */
export interface Settings {
  values: Record<string, SettingValue>;
  /** The old `localStorage` preferences were imported and may be removed. */
  legacyImported: boolean;
}

export interface Backend {
  searchInstruments(q: string): Promise<Instrument[]>;
  /** Up to 1000 candles ending before `before` (newest when omitted), ascending. */
  getCandles(id: InstrumentId, tf: TimeframeCode, before?: number): Promise<Candles>;
  /** Resolves to the function that stops the subscription. */
  subscribeLive(
    id: InstrumentId,
    tf: TimeframeCode,
    onEvent: (e: LiveEvent) => void,
  ): Promise<() => void>;
  getWatchlist(): Promise<InstrumentId[]>;
  setWatchlist(ids: InstrumentId[]): Promise<void>;
  getWatchlistQuotes(): Promise<DayChange[]>;
  /** The current state; `onConnection` only reports changes after it. */
  getConnection(): Promise<ConnectionState>;
  /** Resolves to the function that stops listening. */
  onConnection(cb: (s: ConnectionState) => void): Promise<() => void>;
  /** True once the instrument list was synced; ask after `onInstrumentsSynced` is set up. */
  instrumentsReady(): Promise<boolean>;
  /** Called when the instrument list was synced. Resolves to the function that stops listening. */
  onInstrumentsSynced(cb: () => void): Promise<() => void>;
  listIndicators(): Promise<IndicatorList>;
  /** Checks a module file without installing it. */
  inspectIndicator(bytes: Uint8Array): Promise<Inspection>;
  installIndicator(bytes: Uint8Array): Promise<IndicatorInfo>;
  /** Uninstalls a module and removes its chart instances; built-ins cannot be removed. */
  removeIndicator(id: string): Promise<void>;
  getChartIndicators(): Promise<IndicatorInstance[]>;
  setChartIndicators(items: IndicatorInstance[]): Promise<void>;
  /** Every visible chart indicator over all cached bars, cut to bars with `time >= fromTime`. */
  computeIndicators(id: InstrumentId, tf: TimeframeCode, fromTime: number): Promise<IndicatorResult[]>;
  /** The instrument's drawings in paint order (z, then id), in its current price scale. */
  getDrawings(id: InstrumentId): Promise<Drawing[]>;
  /** Validates and stores a drawing (insert or replace by id); resolves to it as stored. */
  saveDrawing(d: DrawingInput): Promise<Drawing>;
  /** Removes a drawing; an unknown id is not an error. */
  deleteDrawing(id: string): Promise<void>;
  /** `saveDrawing` for several in one write: all are stored or none is; resolves to them as stored, in order. */
  saveDrawings(list: DrawingInput[]): Promise<Drawing[]>;
  /** Removes several drawings (and their alerts) in one write; unknown ids are not an error. */
  deleteDrawings(ids: string[]): Promise<void>;
  /** Outcome of each position over the cached candles of `tf`, in the order given. */
  getPositionOutcomes(
    id: InstrumentId,
    tf: TimeframeCode,
    positions: { id: string; position: PositionBody }[],
  ): Promise<{ id: string; outcome: PositionOutcome }[]>;
  /**
   * Starts a replay stepping `base` (replacing any open one) at the cached candle opening at
   * `startTime`, with up to 500 candles of context before it. Live events of the instrument pause
   * until `replayExit` or until it has caught up. Resolves to the state of `base` with every revealed bar.
   */
  replayStart(id: InstrumentId, base: TimeframeCode, startTime: number): Promise<ReplayState>;
  /** Reveals up to `n` more base candles; resolves to the cut. Refused once caught up. */
  replayStep(n: number): Promise<number>;
  /**
   * Changes the step resolution, keeping the cut and the commands: a lower base loads its candles,
   * a higher one needs the cut on its boundary. Resolves to the state of `base` with every revealed bar.
   */
  replaySetBase(base: TimeframeCode): Promise<ReplayState>;
  /**
   * Appends a command; rejects one that breaks a rule (bar order, unrevealed bar, levels, funds). An
   * order gets the next id whatever id it carries.
   */
  replayCommand(command: ReplayCommand): Promise<void>;
  /** Sets the session's balance (quote price ticks) and fee (ppm); refused once an order was given. */
  replaySetAccount(account: Account): Promise<void>;
  /**
   * The session as a chart of `tf` shows it, with the bars from index `cursor` on and the trades from
   * index `tradesFrom` on (pass how many bars and closed trades the UI has; an index past the closed
   * trades is clamped to them). `tf` must build from the base.
   */
  replayState(tf: TimeframeCode, cursor: number, tradesFrom: number): Promise<ReplayState>;
  /** Saves the session as a `.replay` file; resolves to where, or null when the user cancelled. */
  replaySave(): Promise<string | null>;
  /** Checks a `.replay` file and opens it as the session; resolves to the state with every revealed bar. */
  replayOpen(bytes: Uint8Array): Promise<ReplayState>;
  replayExit(): Promise<void>;
  /** Saves a PNG of the chart under a name the user picks, `name` the proposal; resolves to where, or null when cancelled. */
  snapshotSave(png: Uint8Array, name: string): Promise<string | null>;
  /** Puts a PNG of the chart on the clipboard. */
  snapshotCopy(png: Uint8Array): Promise<void>;
  /** What the session's marks leave on the chart at its cut, with the `marksVersion` it is at; `tf` is the chart's timeframe. */
  replayMarks(tf: TimeframeCode): Promise<{ version: string; view: MarksView }>;
  /** The indicators the session's marks switched on, over its revealed bars of `tf` from `fromTime` on; the instance is the mark id. */
  replayMarkIndicators(tf: TimeframeCode, fromTime: number): Promise<IndicatorResult[]>;
  /** The agents' replay sessions, the active ones first. */
  agentSessions(): Promise<AgentSession[]>;
  /**
   * Follows agent session `id` read-only (replacing any open replay): it shows the agent's cut, then
   * moves at 5 bars per second toward newer ones. Resolves to the state of its base with every
   * revealed bar. Steps, commands and re-bases are refused while following.
   */
  replayFollow(id: string): Promise<ReplayState>;
  /**
   * Leaves a follow or a review: from watching an agent, the session stays in review at the agent's
   * last cut, paused; from a review, the full session comes back.
   */
  replayUnfollow(): Promise<void>;
  /** Where the shown cut of a followed or reviewed session stands; null when nothing is followed or reviewed. */
  replayFollowStatus(): Promise<FollowStatus | null>;
  /** Pauses or resumes the shown cut of a followed or reviewed session. */
  replayFollowPause(paused: boolean): Promise<void>;
  /** Shows the followed or reviewed session at `cut` (a base close time from its start to its target) and pauses it. */
  replayFollowSeek(cut: number): Promise<void>;
  /** Moves the shown cut one base bar forward or back and pauses it. */
  replayFollowStep(forward: boolean): Promise<void>;
  /**
   * Reviews a session that can no longer move (an opened file at its last bar, a caught-up session,
   * an agent's left by Disconnect) from its start, paused; resolves to the state of its base.
   */
  replayReview(): Promise<ReplayState>;
  /** Bars per second the followed session moves at (1, 2, 5 or 10); null jumps to the agent's cut (Live). */
  replayFollowSpeed(barsPerSecond: number | null): Promise<void>;
  /** Called with each follow event. Returns the function that stops listening. */
  onAgentSession(cb: (e: AgentSessionEvent) => void): () => void;
  /** Every alert, oldest first, at its pair's current price scale. */
  getAlerts(): Promise<Alert[]>;
  /**
   * Arms an alert (insert or replace by id): active from now on. Rejects past 100 active alerts,
   * 30 pairs with active alerts, or a line alert on anything but an hline, hray, trend or channel of the pair.
   */
  setAlert(a: AlertInput): Promise<Alert>;
  /** Arms a fired alert again. */
  rearmAlert(id: string): Promise<Alert>;
  /** Removes an alert; an unknown id is not an error. */
  deleteAlert(id: string): Promise<void>;
  /** Called with each alert that fired (it is already stored as fired). Resolves to the function that stops listening. */
  onAlertFired(cb: (a: Alert) => void): Promise<() => void>;
  /** Called when alerts were added, changed or removed (also by deleting a drawing). */
  onAlertsChanged(cb: () => void): Promise<() => void>;
  /** Every setting with its value, defaults filled in. */
  getSettings(): Promise<Settings>;
  /** Stores one setting; rejects an unknown key, a value that does not fit and the `module.` and `meta.` keys. */
  setSetting(key: string, value: SettingValue): Promise<void>;
  /**
   * Imports the `localStorage` preferences of 0.7 (`old` holds them by their old keys) and resolves to the
   * settings after it. Only the first call writes, and it never replaces a stored setting.
   */
  importLegacySettings(old: Record<string, string>): Promise<Settings>;
  /** Called with the settings that changed. Resolves to the function that stops listening. */
  onSettingsChanged(cb: (changed: Record<string, SettingValue>) => void): Promise<() => void>;
  /** Every module with its hosts, whether it is on and how many candles it has cached. */
  getModules(): Promise<ModuleInfo[]>;
  /** Turns a module on or off at once; rejects a module that is always on and an unknown id. */
  setModuleEnabled(id: string, enabled: boolean, consentRev?: number): Promise<void>;
  /** Deletes the cached candles of a module that is off; resolves to how many went. */
  clearModuleData(id: string): Promise<number>;
  /** Where the data is kept and how large the database is. */
  getDataInfo(): Promise<DataInfo>;
  /** Called when a module was switched or cleared. Resolves to the function that stops listening. */
  onModulesChanged(cb: () => void): Promise<() => void>;
  /** The UI's language, for the text of OS notifications. */
  setLanguage(lang: "en" | "ru"): Promise<void>;
  /** A newer version than this one, or null. Also remembers it for `installUpdate`. */
  checkUpdate(): Promise<UpdateInfo | null>;
  /**
   * Downloads, verifies and installs the update of the last check, then restarts the app. A
   * failed attempt keeps nothing: the next one needs a new `checkUpdate`. On Windows it never
   * resolves (the installer ends the process).
   */
  installUpdate(onProgress: (p: UpdateProgress) => void): Promise<void>;
}
