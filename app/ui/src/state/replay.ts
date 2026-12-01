import { typing, type KeyLike } from "../chart/drawings/keys";
export { clampLevel } from "../chart/replay";
import {
  toProblem,
  type Account,
  type AgentSession,
  type AgentSessionEvent,
  type Backend,
  type CancelReason,
  type FollowStatus,
  type MarkNote,
  type MarksView,
  type CandleColumns,
  type OrderSide,
  type OrderType,
  type ReplayCancelled,
  type ReplayPendingOrder,
  type ReplayPosition,
  type Instrument,
  type InstrumentId,
  type ReplayCommand,
  type ReplayState,
  type ReplayStats,
  type ReplayTrade,
  type Side,
  type TimeframeCode,
} from "../backend/types";
import { buildsFrom, bucketStart, closeTime } from "../timeframes";

/** The replay keys as shown in tooltips, menus and the shortcut list ("→", "Space", "⇧B"). */
export const REPLAY_KEYS = { step: "→", play: "Space", buy: "⇧B", sell: "⇧S", close: "⇧C" } as const;

/** Bars per second of Play. */
export const SPEEDS = [1, 2, 3, 5, 10] as const;
export type Speed = (typeof SPEEDS)[number];
/** Bars per second a followed agent session can move at; null (Live) jumps to the agent's cut. */
export const FOLLOW_SPEEDS = [1, 2, 5, 10] as const;
export type FollowSpeed = (typeof FOLLOW_SPEEDS)[number] | null;
/** The speed a follow starts at, the engine's: Live would show a step of many bars as one jump. */
export const FOLLOW_DEFAULT_SPEED: FollowSpeed = 5;
/** A message of the watch mode in the UI's words (it never reached the engine). */
export type FollowNotice = { kind: "lowerTf"; base: TimeframeCode; review: boolean };

export type WatchKeyAction = "play" | "back" | "forward" | "end";

/**
 * Keys of the watch bar (watching an agent or reviewing a session): Space plays or pauses, ← and →
 * step the shown bar, End goes to the newest. None fires while typing or with ⌘/Ctrl/Alt/Shift;
 * Space on a focused button is left to the button. Nothing here reaches a trade or a step of the
 * session.
 */
export function watchKeyAction(e: ReplayKey): WatchKeyAction | null {
  if (typing(e.target) || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return null;
  if (e.code === "Space" && !e.repeat) {
    const tag = (e.target as { tagName?: string } | null)?.tagName ?? "";
    return BUTTON_LIKE.has(tag) ? null : "play";
  }
  if (e.code === "ArrowLeft") return "back";
  if (e.code === "ArrowRight") return "forward";
  if (e.code === "End") return "end";
  return null;
}
/** What the follow loop said last about the watched session; `changed` clears `stale` and `failed`. */
export type AgentStatus = { kind: "ended" } | { kind: "stale" } | { kind: "failed"; message: string };
/** A new trade risks this share of the close... */
export const TRADE_STOP = 0.015;
/** ...for this many times the risk (ADR 0005). */
export const TRADE_RR = 2;
/** The engine's account of a new session: 10 000 in quote and a 0.1 % fee (`default_account`). */
export const DEFAULT_BALANCE_QUOTE = 10_000;
export const DEFAULT_FEE_PPM = 1_000;
/** The default order size risks this share of the balance to the stop. */
export const ORDER_RISK = 0.01;
/** The engine refuses bigger `.replay` files; checked here too, before the file is read. */
export const MAX_REPLAY_FILE_MIB = 32;
const MAX_TICKS = Number.MAX_SAFE_INTEGER;
/** Base candles one step of "jump to real time" asks for: a whole session (the engine's cap). */
const JUMP_STEP = 200_000;
/** `replay_state` clamps its cursors: this asks for no bars and no trades, only the flags. */
const NOTHING = 0xffff_ffff;
/** Where the results panel remembers that it was collapsed. */
export const RESULTS_COLLAPSED_KEY = "sandchart.replay.resultsCollapsed";

/** The part of `Storage` the controller uses; reads and writes may throw (no storage). */
export interface KeyValue {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

const browserStorage: KeyValue = {
  getItem: (k) => (typeof localStorage === "undefined" ? null : localStorage.getItem(k)),
  setItem: (k, v) => {
    if (typeof localStorage !== "undefined") localStorage.setItem(k, v);
  },
};

type ReplayBackend = Pick<
  Backend,
  "replayStart"
  | "replayStep"
  | "replaySetBase"
  | "replayCommand"
  | "replaySetAccount"
  | "replayState"
  | "replaySave"
  | "replayOpen"
  | "replayExit"
  | "agentSessions"
  | "replayFollow"
  | "replayUnfollow"
  | "replayFollowSpeed"
  | "replayFollowStatus"
  | "replayFollowPause"
  | "replayFollowSeek"
  | "replayFollowStep"
  | "replayReview"
  | "replayMarks"
>;

/** What the controller needs from the chart view: put bars on the chart, or go back to live. */
export interface ReplayFeed {
  /** The revealed bars are the whole chart now (a start, an open file, a resync). */
  show(st: ReplayState): void;
  /** Newly revealed bars from the last one shown on (a forming bar is sent again as it grows). */
  append(bars: CandleColumns): void;
  /** The replay caught up: show the pair's live candles again (for display; the backtest ended at the cut). */
  follow(): void;
  /** The replay ended: load the live chart again (candles and live updates). */
  reload(): void;
}

/** The session as the UI shows it; the engine's numbers, never computed here. */
export interface ReplayView {
  instrument: Instrument;
  /** The chart's timeframe, the one the bars are in. */
  tf: TimeframeCode;
  /** The step resolution (the update interval). */
  base: TimeframeCode;
  start: number;
  /** Index of the last revealed bar. */
  current: number;
  /** The close time of the current bar; commands carry it. */
  cut: number;
  atEnd: boolean;
  /** Reached the newest data in this session: the chart shows live candles again (ADR 0008). */
  caughtUp: boolean;
  /** The cut at which the backtest ended at real time (a file's too): no steps or commands. */
  caughtUpAt: number | null;
  /** The last bar is still forming (a chart above the base). */
  partial: boolean;
  /** Newer candles could not be loaded at the last step: a notice, the next step tries again. */
  newerError: string | null;
  /** Open time and close of the last revealed bar. */
  time: number;
  close: number;
  trades: ReplayTrade[];
  stats: ReplayStats;
  /** The trade still open, if any (its `r` is marked to the close). */
  open: ReplayTrade | null;
  /** The session's balance and fee; fixed once the first order is given. */
  account: Account;
  /** The open position at the cut, null when flat. */
  position: ReplayPosition | null;
  /** Pending limit orders. */
  orders: ReplayPendingOrder[];
  /** Orders the session cancelled by itself. */
  cancelled: ReplayCancelled[];
  /** Free funds for an order that opens or adds, in quote price ticks. */
  free: number;
}

/** A new order as the ticket gives it; prices and money in ticks. `stop` / `take` only while flat. */
export interface NewOrder {
  side: OrderSide;
  type: OrderType;
  qty: number;
  price?: number;
  stop?: number;
  take?: number;
}

/** The order ticket is open for `side`, a limit at `price` when the chart's menu opened it; `n` counts the openings. */
export interface TicketRequest {
  side: OrderSide;
  price: number | null;
  n: number;
}

/** Why a `.replay` file was refused, for the message: the engine's own words go in its tooltip. */
export type ReplayFileProblem = "notFile" | "version" | "tooLarge" | "damaged";

/**
 * Sorts the engine's refusal of a file (`ReplayFile::from_json`): not JSON of a replay file, a
 * version this app does not read, too large, or anything else (a hash, a limit, a command), which
 * means it was damaged or edited.
 */
export function replayFileProblem(message: string): ReplayFileProblem {
  if (message.startsWith("not a replay file")) return "notFile";
  if (/^replay file version .* is not supported/.test(message)) return "version";
  if (message.startsWith("the replay file is ")) return "tooLarge";
  return "damaged";
}

/** What a question about dropping the trades is for: a new start, an exit, or another pair. */
export type ConfirmKind = "select" | "exit" | "switch" | "stopWatching";

/** How often picking reads the agent sessions again, so a session started meanwhile is offered. */
export const AGENT_SESSIONS_EVERY_MS = 5_000;

/** `off`: the live chart; `picking`: the next click on a bar starts; `on`: replaying. */
export type ReplayPhase = "off" | "picking" | "on";

export type ReplayKeyAction = "step" | "play" | "buy" | "sell" | "close" | "cancel";

/** The parts of a KeyboardEvent the replay keys read. */
export interface ReplayKey extends KeyLike {
  /** Repeated keydown while the key is held. */
  repeat?: boolean;
}

const BUTTON_LIKE = new Set(["BUTTON", "A", "SUMMARY"]);

/**
 * Replay keys: → steps, Space plays or pauses, Shift+B buys, Shift+S sells, Shift+C closes the
 * trade, Esc cancels picking a start. None fires while typing, with ⌘/Ctrl/Alt (Alt keys are
 * the drawing tools), outside the phase it belongs to, or on a `readOnly` replay (one that
 * follows an agent). Space on a focused button is left to the button.
 */
export function replayKeyAction(e: ReplayKey, phase: ReplayPhase, readOnly = false): ReplayKeyAction | null {
  if (typing(e.target) || e.metaKey || e.ctrlKey || e.altKey) return null;
  if (phase === "picking") return e.code === "Escape" ? "cancel" : null;
  if (phase !== "on" || readOnly) return null;
  if (e.code === "ArrowRight" && !e.shiftKey) return "step";
  if (e.code === "Space" && !e.shiftKey && !e.repeat) {
    const tag = (e.target as { tagName?: string } | null)?.tagName ?? "";
    return BUTTON_LIKE.has(tag) ? null : "play";
  }
  if (e.shiftKey && !e.repeat) {
    if (e.code === "KeyB") return "buy";
    if (e.code === "KeyS") return "sell";
    if (e.code === "KeyC") return "close";
  }
  return null;
}

/** The default levels of a trade opened at `close`: a stop TRADE_STOP away, a take at TRADE_RR R. */
export function defaultLevels(side: Side, close: number): { stop: number; take: number } {
  const risk = Math.max(1, Math.round(Math.abs(close) * TRADE_STOP));
  const dir = side === "long" ? 1 : -1;
  const clamp = (p: number) => Math.min(MAX_TICKS, Math.max(-MAX_TICKS, p));
  return { stop: clamp(close - dir * risk), take: clamp(close + dir * TRADE_RR * risk) };
}

/**
 * Quantity whose risk to `stop` is about ORDER_RISK of the balance, rounded down, at least one
 * tick. The balance, entry and stop are all in quote price ticks, so the price scale cancels out.
 */
export function defaultQty(balance: number, entry: number, stop: number, qtyScale: number): number {
  const distance = BigInt(Math.abs(entry - stop));
  if (distance === 0n || balance <= 0) return 1;
  const q = (BigInt(balance) * 10n ** BigInt(qtyScale)) / (BigInt(Math.round(1 / ORDER_RISK)) * distance);
  return q < 1n ? 1 : Number(q < BigInt(MAX_TICKS) ? q : BigInt(MAX_TICKS));
}

/** As the engine checks an open or an edit: long stop < close < take, short take < close < stop. */
export function validLevels(side: Side, close: number, stop: number, take: number): boolean {
  const inRange = [stop, take].every((v) => Number.isInteger(v) && Math.abs(v) <= MAX_TICKS);
  return inRange && (side === "long" ? stop < close && close < take : take < close && close < stop);
}

/** What a `.replay` file of the session holds that the UI sees: where it stands and its trades. */
function sessionKey(v: ReplayView): string {
  return JSON.stringify([v.instrument.id, v.base, v.cut, v.trades]);
}

/** One update interval the replay can step: `stepTo` is set when the cut must reach that time first. */
export interface BaseChoice {
  tf: TimeframeCode;
  stepTo: number | null;
}

/**
 * The update intervals a replay shown at `tf` can step, finest first: the base and every
 * timeframe the chart builds from that the engine can re-base to (ADR 0008, decision 8). A lower
 * one always qualifies (the engine may still refuse it, e.g. a span too long for 1m); a higher
 * one only at a cut on its boundary, else it names the time to step to.
 */
export function baseChoices(tf: TimeframeCode, base: TimeframeCode, cut: number, all: readonly TimeframeCode[]): BaseChoice[] {
  const out: BaseChoice[] = [];
  for (const b of all) {
    if (!buildsFrom(tf, b)) continue;
    if (b === base || buildsFrom(base, b)) out.push({ tf: b, stepTo: null });
    else if (buildsFrom(b, base)) {
      const at = bucketStart(b, cut);
      out.push({ tf: b, stepTo: at === cut ? null : closeTime(b, at) });
    }
  }
  return out;
}

/**
 * Runs the replay from the UI: picks a start, steps and plays, sends trade commands, saves and
 * opens files. Every engine call runs one after another; after each step or command it asks the
 * engine for the bars since `cursor` (`from + bars` of the last answer) and the results. Play
 * runs on one timeout at a time and stops at the end of the data, on an error, and when the
 * window is hidden (`visibility`).
 */
export class ReplayController {
  phase: ReplayPhase = "off";
  playing = false;
  speed: Speed = 1;
  view: ReplayView | null = null;
  /** The engine's message for the last call that failed; cleared by the next action. */
  error: string | null = null;
  /** The last `.replay` file that was refused, until dismissed or another opens. */
  fileError: { kind: ReplayFileProblem; detail: string } | null = null;
  /** Select bar, exit or a pair switch asked whether the trades so far may be dropped; waiting for the answer. */
  confirming: ConfirmKind | null = null;
  /** The pair switch held until the answer. */
  private pending: (() => void) | null = null;
  /** The session as last saved or opened (`sessionKey`): leaving it then drops nothing. */
  private savedKey: string | null = null;
  /** The results panel is folded to its header (remembered). */
  resultsCollapsed: boolean;
  /** The agents' active sessions, read when picking a start began; the bar offers to watch them. */
  agentSessions: AgentSession[] = [];
  /** The agent session the replay follows (read-only), with the pair and base of its label. */
  following: { id: string; symbol: string; base: TimeframeCode } | null = null;
  /** The speed sent with `replayFollowSpeed`; a follow starts at FOLLOW_DEFAULT_SPEED. */
  followSpeed: FollowSpeed = null;
  /** What the follow loop said last; null while all is well. */
  agentStatus: AgentStatus | null = null;
  /**
   * A review of a session that can no longer move (a file, a finished replay, or an agent's left by
   * Disconnect: `agent`), with the pair and base of its label. The engine moves it like a follow.
   */
  review: { symbol: string; base: TimeframeCode; agent: boolean; unsaved: boolean } | null = null;
  /** Where the shown cut stands, from the engine, while watching or reviewing; null otherwise. */
  status: FollowStatus | null = null;
  /** What the session's marks leave on the chart at the shown cut (drawings, notes, indicators); null before the first read. */
  marks: MarksView | null = null;
  /** Which list the results panel shows. */
  resultsTab: "trades" | "notes" | null = null;
  /**
   * The note picked in the notes list (its time): the chart highlights its marker and bar until
   * another is picked or the list closes. A later "seek to this note" can start from it.
   */
  focusedNote: number | null = null;
  /** `marksVersion` of `marks`, and of the newest state: they differ until `replayMarks` is read again. */
  private marksHeld: string | null = null;
  private marksWanted: string | null = null;
  /** A refusal of the watch mode itself, until the next agent event or Disconnect. */
  notice: FollowNotice | null = null;
  /**
   * Orders the session cancelled by itself at the last step or command (their side from the
   * state before, null when unknown), until dismissed or the next such cancel; never while watching.
   */
  cancelNotice: { orders: { id: number; side: OrderSide | null }[]; reason: CancelReason } | null = null;
  /** The open order ticket; null when closed. */
  ticket: TicketRequest | null = null;
  private tickets = 0;
  /** The account picked before the start (ticks at `startScale`); sent once the session exists. */
  startAccount: Account | null = null;
  private startScale = 0;
  /** An order was given in this session (a cancelled one leaves no trace in the state). */
  private ordered = false;
  /** Counts `agentSessions` reads: only the newest one is kept. */
  private agentRead = 0;
  /** Reads the agent sessions again while picking (`pollAgentSessions`). */
  private agentTimer: ReturnType<typeof setInterval> | null = null;
  /** A redraw for a `changed` event is queued and has not begun: another one adds nothing. */
  private redrawQueued = false;
  /** Watch steps queued or running: a held key queues no more. */
  private watchSteps = 0;
  /** The pace to send again once "Go live" / "To the end" has reached the newest bar; undefined when none. */
  private restoreSpeed: FollowSpeed | undefined = undefined;
  /** The timeframe the chart was put back on after a refusal: that switch keeps the message. */
  private revertTf: TimeframeCode | null = null;
  private cursor = 0;
  /** Closed trades so far; they never change, so only later ones are asked for. */
  private closed: ReplayTrade[] = [];
  private feed: ReplayFeed | null = null;
  private switchTo: ((id: InstrumentId, tf: TimeframeCode) => void) | null = null;
  private queue: Promise<void> = Promise.resolve();
  /** Bumped by cancelling a pick, by exit and by a new pick: a job in flight from before is stale. */
  private generation = 0;
  /** The generation the running job was queued in; it shows nothing once that is over. */
  private jobGeneration = 0;
  /** A start is in flight; another click starts nothing more. */
  private starting = false;
  /** Steps queued or running. */
  private steps = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;

  constructor(
    private readonly backend: ReplayBackend,
    private readonly onChange: () => void,
    private readonly storage: KeyValue = browserStorage,
  ) {
    let collapsed = false;
    try {
      collapsed = storage.getItem(RESULTS_COLLAPSED_KEY) === "1";
    } catch {
      // No storage: the panel starts open.
    }
    this.resultsCollapsed = collapsed;
  }

  /** The backtest ended at real time: no steps and no trade commands any more. */
  get finished(): boolean {
    return this.view?.caughtUpAt != null;
  }

  /** Watching an agent or reviewing: the watch bar, the engine moves the shown cut. */
  get watching(): boolean {
    return this.following !== null || this.review !== null;
  }

  /** The replay is watched or reviewed: no steps of the session, no Play, no trades here. */
  get readOnly(): boolean {
    return this.watching;
  }

  /** Base bars the shown point is behind the newest (the agent's, or a review's end); 0 there. */
  get behind(): number {
    return this.status?.behind ?? 0;
  }

  /** "Live" (an agent still at work) or "To the end" (a review, an ended agent): what the newest is. */
  get newestIsLive(): boolean {
    return this.following !== null && this.agentStatus?.kind !== "ended";
  }

  /**
   * The strip above the watch bar, there all the time while watching or reviewing (only its words
   * change, so nothing moves): the shown bar's time and how far the newest is (0 at the newest).
   */
  get pastStrip(): { time: number; behind: number; review: boolean } | null {
    const st = this.status;
    const v = this.view;
    if (!this.watching || !st || !v) return null;
    return { time: v.cut, behind: st.behind, review: !this.newestIsLive };
  }

  /** Connects the chart view; the returned function disconnects it. */
  attach(feed: ReplayFeed): () => void {
    this.feed = feed;
    return () => {
      if (this.feed === feed) this.feed = null;
    };
  }

  /** How an opened file (or a timeframe the replay cannot show) switches the chart to an instrument and timeframe. */
  onSwitch(fn: ((id: InstrumentId, tf: TimeframeCode) => void) | null): void {
    this.switchTo = fn;
  }

  /** The replay is on and replays `id` (at any timeframe). */
  replays(id: InstrumentId): boolean {
    const v = this.view;
    return this.phase === "on" && v !== null && v.instrument.id.source === id.source && v.instrument.id.symbol === id.symbol;
  }

  /** The next click on a bar picks the start (the Replay button). */
  pick(): void {
    if (this.phase !== "off") return;
    this.error = null;
    this.agentSessions = [];
    this.set({ phase: "picking" });
    this.readAgentSessions();
  }

  /**
   * Reads the agents' active sessions (as picking begins, every AGENT_SESSIONS_EVERY_MS while it
   * lasts, when the window is focused again and when the list opens); the newest answer replaces
   * the list.
   */
  readAgentSessions(): void {
    if (this.phase !== "picking") return;
    const read = ++this.agentRead;
    this.backend.agentSessions().then(
      (all) => {
        if (read !== this.agentRead || this.phase !== "picking") return;
        this.agentSessions = all.filter((a) => a.active);
        this.changed();
      },
      // The list stays as it was; the next read tries again.
      (e: unknown) => console.error("listing the agent sessions failed", e),
    );
  }

  /**
   * While picking, reads the agent sessions every AGENT_SESSIONS_EVERY_MS. The returned function
   * stops it; it also stops by itself as soon as picking ends. Outside picking it starts nothing.
   */
  pollAgentSessions(): () => void {
    if (this.phase !== "picking") return () => undefined;
    this.stopAgentTimer();
    this.agentTimer = setInterval(() => this.readAgentSessions(), AGENT_SESSIONS_EVERY_MS);
    return () => this.stopAgentTimer();
  }

  private stopAgentTimer(): void {
    if (this.agentTimer !== null) clearInterval(this.agentTimer);
    this.agentTimer = null;
  }

  /**
   * Watches agent session `id` from picking: the engine follows it read-only at speed Live, and the
   * chart switches to its pair and base. A follow cancelled while in flight ends the engine's replay
   * again; a refused one stays picking with the engine's message.
   */
  follow(id: string): Promise<void> {
    if (this.phase !== "picking" || this.starting) return Promise.resolve();
    this.starting = true;
    const generation = this.generation;
    const stale = () => generation !== this.generation || this.phase !== "picking";
    return this.run(async () => {
      try {
        let st: ReplayState;
        try {
          st = await this.backend.replayFollow(id);
        } catch (e) {
          if (stale()) return;
          throw e;
        }
        if (stale()) {
          await this.backend.replayExit();
          return;
        }
        this.cursor = 0;
        this.phase = "on";
        this.following = { id, symbol: st.instrument.id.symbol, base: st.base };
        this.followSpeed = FOLLOW_DEFAULT_SPEED;
        this.agentStatus = null;
        this.notice = null;
        this.status = null;
        this.show(st);
        this.switchTo?.(st.instrument.id, st.tf);
        // An event sent before `following` was set was dropped: catch up with the session now.
        await this.syncFollowed();
      } finally {
        this.starting = false;
      }
    });
  }

  /**
   * An `agent-session` event. `changed`, `ended` and `stale` read the bars and trades since the
   * ones shown, as after a step (one read queued at a time); `changed` clears `stale` and `failed`.
   * `failed` only says so, and the chart stays at the last good state.
   */
  agentEvent(e: AgentSessionEvent): void {
    if (!this.watching || this.phase !== "on") return;
    // A review has no agent: only its moves (a play, a pause, a seek, a step) matter.
    if (this.review && e.kind !== "changed") return;
    // The agent's news replaces any message shown before it: one banner at a time.
    if (this.notice !== null || this.error !== null) {
      this.notice = null;
      this.error = null;
      this.changed();
    }
    if (e.kind === "failed") {
      this.agentStatus = { kind: "failed", message: e.message ?? "" };
      this.changed();
      return;
    }
    if (e.kind !== "changed") {
      this.agentStatus = { kind: e.kind };
      this.changed();
    } else if (this.agentStatus && this.agentStatus.kind !== "ended") {
      this.agentStatus = null;
      this.changed();
    }
    // `ended` and `stale` read the state too: a `changed` missed before them is caught up.
    if (this.redrawQueued) return;
    this.redrawQueued = true;
    void this.run(
      async () => {
        this.redrawQueued = false;
        await this.syncFollowed();
      },
      undefined,
      true,
    );
  }

  /** Reads the bars and trades since the ones shown, then how far behind the agent they are. */
  private async syncFollowed(): Promise<void> {
    if (!this.watching) return;
    await this.sync();
    const status = await this.backend.replayFollowStatus();
    if (this.watching && !this.stale()) {
      this.status = status;
      this.changed();
      // After "Go live" / "To the end" reached the newest bar: the chosen pace again.
      const back = this.restoreSpeed;
      if (back !== undefined && status?.atTarget) {
        this.restoreSpeed = undefined;
        if (back !== null) await this.backend.replayFollowSpeed(back);
      }
    }
  }

  /** Sends the follow speed (bars per second, null for Live); the engine paces the session. */
  setFollowSpeed(speed: FollowSpeed): Promise<void> {
    if (!this.watching) return Promise.resolve();
    return this.run(async () => {
      if (!this.watching) return;
      // A pick replaces the pace "Go live" would have restored.
      this.restoreSpeed = undefined;
      await this.backend.replayFollowSpeed(speed);
      // Shown once in force.
      if (this.watching) this.set({ followSpeed: speed });
    });
  }

  /**
   * Stops watching the agent: the session stays on screen, in review, paused at the agent's last
   * cut (the engine's); it is the agent's, so it is never stepped or traded here.
   */
  disconnect(): Promise<void> {
    const f = this.following;
    if (!f) return Promise.resolve();
    return this.run(async () => {
      if (!this.following) return;
      await this.backend.replayUnfollow();
      this.following = null;
      this.review = { symbol: f.symbol, base: f.base, agent: true, unsaved: false };
      this.agentStatus = null;
      this.notice = null;
      await this.redrawAll();
    });
  }

  /**
   * "Review from start" on a session that can no longer move (an opened file, a finished replay):
   * the engine shows it from its start, paused, and the watch bar takes over.
   */
  reviewFromStart(): Promise<void> {
    const v = this.view;
    if (this.phase !== "on" || !v || this.watching || !this.reviewable) return Promise.resolve();
    // Whether the whole session has unsaved trades: leaving the review asks, as leaving it would.
    const unsaved = this.unsaved();
    return this.run(async () => {
      if (this.phase !== "on" || this.watching) return;
      const st = await this.backend.replayReview();
      if (this.phase !== "on" || this.stale()) return;
      this.review = { symbol: st.instrument.id.symbol, base: st.base, agent: false, unsaved };
      this.followSpeed = FOLLOW_DEFAULT_SPEED;
      this.cursor = 0;
      this.show(st);
      this.switchTo?.(st.instrument.id, st.tf);
      const status = await this.backend.replayFollowStatus();
      if (this.stale()) return;
      this.status = status;
      this.changed();
    });
  }

  /**
   * The session can no longer move, so the engine reviews it (`Session::finished`): it caught up,
   * or it holds no candle to reveal and none to load (`atEnd` is exactly that outside a review).
   */
  get reviewable(): boolean {
    const v = this.view;
    return this.phase === "on" && !this.watching && v !== null && (v.atEnd || this.finished);
  }

  /** "Close review" (a file's or an own finished session's, never an agent's): the full session comes back. */
  closeReview(): Promise<void> {
    if (!this.review || this.review.agent) return Promise.resolve();
    return this.run(async () => {
      if (!this.review || this.review.agent) return;
      const saved = !this.review.unsaved;
      await this.backend.replayUnfollow();
      this.review = null;
      this.status = null;
      this.notice = null;
      await this.redrawAll();
      // Saved before or during the review: the whole session is as saved.
      if (saved) this.markSaved();
    });
  }

  /** Reads the whole state again and shows it (a session whose bars may have gone back). */
  private async redrawAll(): Promise<void> {
    const v = this.view;
    if (this.phase !== "on" || !v) return;
    const st = await this.backend.replayState(v.tf, 0, 0);
    if (this.phase !== "on" || this.stale()) return;
    this.cursor = 0;
    this.show(st);
    this.status = this.watching ? await this.backend.replayFollowStatus() : null;
    this.changed();
  }

  /**
   * Play or pause the shown cut while watching or reviewing (the engine paces it); off when paused
   * at the newest. The status is read when the job runs, so two presses toggle twice.
   */
  watchTogglePlay(): Promise<void> {
    if (!this.watching) return Promise.resolve();
    return this.run(async () => {
      const st = await this.backend.replayFollowStatus();
      if (!this.watching || !st) return;
      if (st.atTarget && (st.paused || !this.newestIsLive)) return;
      await this.settleSpeed();
      await this.backend.replayFollowPause(!st.paused);
    });
  }

  /**
   * One base bar back or forward (pauses). A press while a step is on its way is dropped (a held
   * key runs at the engine's pace), and at the start or the newest it does nothing, never an error.
   */
  watchStep(forward: boolean): Promise<void> {
    if (!this.watching || this.watchSteps > 0) return Promise.resolve();
    this.watchSteps++;
    return this.run(async () => {
      try {
        const st = await this.backend.replayFollowStatus();
        if (!this.watching || !st || (forward ? st.atTarget : st.atStart)) return;
        await this.settleSpeed();
        try {
          await this.backend.replayFollowStep(forward);
        } catch (e) {
          // The bound was reached meanwhile (the target moved, a seek): nothing to say.
          if (!toProblem(e).message.startsWith("the shown cut is at ")) throw e;
        }
      } finally {
        this.watchSteps--;
      }
    });
  }

  /** Shows the session at `cut` (a base close time, a note's) and pauses there. */
  watchSeek(cut: number): Promise<void> {
    if (!this.watching) return Promise.resolve();
    // Resolves once the redraw its event queued has run: the chart then shows that moment.
    return this.run(async () => {
      await this.settleSpeed();
      await this.backend.replayFollowSeek(cut);
    }).then(() => this.queue);
  }

  /**
   * A pause, step or seek before "Go live" reached the newest bar: the chosen pace goes back to
   * the engine now, so play later runs at the speed the picker shows.
   */
  private async settleSpeed(): Promise<void> {
    const back = this.restoreSpeed;
    if (back === undefined) return;
    this.restoreSpeed = undefined;
    if (back !== null) await this.backend.replayFollowSpeed(back);
  }

  /**
   * "Go live" / "To the end": the newest bar at once (the engine jumps at speed Live), then on at
   * the chosen pace, which is sent again once the newest bar is shown.
   */
  watchToNewest(): Promise<void> {
    if (!this.watching) return Promise.resolve();
    return this.run(async () => {
      if (this.restoreSpeed === undefined) this.restoreSpeed = this.followSpeed;
      await this.backend.replayFollowSpeed(null);
      await this.backend.replayFollowPause(false);
    });
  }

  /** A note picked in the list or on the chart: it is marked, and while watching the session is shown at its moment. */
  seekToNote(time: number): Promise<void> {
    this.focusNote(time);
    return this.watchSeek(time);
  }

  cancelPick(): void {
    if (this.phase !== "picking") return;
    this.generation++;
    this.set({ phase: "off" });
  }

  /**
   * Starts at the bar of `(id, tf)` opening at `time` (a bar's own open time). A start that was
   * cancelled (or overtaken by exit) while in flight ends the engine's replay again and shows nothing.
   */
  start(id: InstrumentId, tf: TimeframeCode, time: number): Promise<void> {
    if (this.phase !== "picking" || this.starting) return Promise.resolve();
    this.starting = true;
    const generation = this.generation;
    const stale = () => generation !== this.generation || this.phase !== "picking";
    return this.run(async () => {
      try {
        let st: ReplayState;
        try {
          st = await this.backend.replayStart(id, tf, time);
        } catch (e) {
          if (stale()) return;
          throw e;
        }
        if (stale()) {
          await this.backend.replayExit();
          return;
        }
        const want = this.startAccount && rescale(this.startAccount, this.startScale, st.instrument.priceScale);
        // A refused account leaves the session on the engine's default, with the message.
        let refused: string | null = null;
        if (want) {
          try {
            await this.backend.replaySetAccount(want);
            st = { ...st, account: want };
          } catch (e) {
            refused = toProblem(e).message;
          }
        }
        this.cursor = 0;
        this.phase = "on";
        this.ordered = false;
        this.show(st);
        if (refused !== null) {
          this.error = refused;
          this.changed();
        }
      } finally {
        this.starting = false;
      }
    }, () => this.set({ phase: "off" }));
  }

  /**
   * Reveals the next bar. `held` (a key repeat of →) steps only when no step is on its way, so
   * holding the key runs at the engine's pace instead of queueing steps it cannot keep up with.
   */
  step(held = false): Promise<void> {
    if (this.phase !== "on" || this.view?.atEnd || this.finished || this.readOnly || (held && this.steps > 0)) return Promise.resolve();
    this.steps++;
    return this.run(async () => {
      try {
        // A step queued behind the one that reached the end has nothing left to do.
        if (this.phase !== "on" || this.view?.atEnd || this.finished) return;
        await this.backend.replayStep(1);
        await this.sync();
      } finally {
        this.steps--;
      }
    });
  }

  togglePlay(): void {
    if (this.playing) this.pause();
    else this.play();
  }

  play(): void {
    if (this.phase !== "on" || this.playing || this.view?.atEnd || this.readOnly) return;
    this.error = null;
    this.set({ playing: true });
    this.schedule();
  }

  pause(): void {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
    if (this.playing) this.set({ playing: false });
  }

  /**
   * Steps to the newest data: every loaded candle, then the newer ones the engine loads, until
   * it has caught up (or a file reaches its end). The chart then shows every revealed bar.
   */
  jumpToEnd(): Promise<void> {
    if (this.phase !== "on" || !this.view || this.view.atEnd || this.readOnly) return Promise.resolve();
    this.pause();
    return this.run(async () => {
      let v = this.view;
      if (this.phase !== "on" || !v || v.atEnd || this.finished) return;
      let cut = v.cut;
      // Each step loads one more batch of newer candles at most; the cut stops moving at the end.
      for (;;) {
        const next = await this.backend.replayStep(JUMP_STEP);
        // Only the flags: at the base no bars are aggregated for them.
        const st = await this.backend.replayState(v.base, NOTHING, NOTHING);
        if (st.atEnd || st.caughtUp || next === cut) break;
        cut = next;
      }
      v = this.view;
      if (this.phase !== "on" || !v) return;
      const st = await this.backend.replayState(v.tf, 0, 0);
      if (this.phase === "on") this.show(st);
    });
  }

  /**
   * The chart switched to `tf`: one the base builds shows its bars at once (the forming bar
   * too); a lower one re-bases the session to it first. Trades and results stay. One the
   * replay cannot show, or a re-base the engine refuses, puts the chart back on its timeframe.
   */
  setTimeframe(tf: TimeframeCode): Promise<void> {
    if (this.phase !== "on") return Promise.resolve();
    const v = this.view;
    // A lower timeframe would re-base the agent's session: not asked of the engine at all.
    if (this.watching && v && tf !== v.base && buildsFrom(v.base, tf)) {
      this.error = null;
      this.notice = { kind: "lowerTf", base: v.base, review: this.following === null };
      this.revertTf = v.tf;
      this.switchTo?.(v.instrument.id, v.tf);
      this.changed();
      return Promise.resolve();
    }
    const back = this.revertTf === tf;
    this.revertTf = null;
    return this.run(async () => {
      const v = this.view;
      if (this.phase !== "on" || !v || v.tf === tf) return;
      let st: ReplayState;
      try {
        st = tf !== v.base && buildsFrom(v.base, tf) ? await this.backend.replaySetBase(tf) : await this.backend.replayState(tf, 0, 0);
      } catch (e) {
        if (this.stale()) return;
        this.revertTf = v.tf;
        this.switchTo?.(v.instrument.id, v.tf);
        throw e;
      }
      if (this.phase === "on") this.show(st);
    }, undefined, back);
  }

  /** Steps `base` candles from now on (the update interval); the engine's message when it refuses. */
  setBase(base: TimeframeCode): Promise<void> {
    if (this.phase !== "on" || this.readOnly) return Promise.resolve();
    this.pause();
    return this.run(async () => {
      const v = this.view;
      if (this.phase !== "on" || !v || v.base === base) return;
      await this.backend.replaySetBase(base);
      const st = await this.backend.replayState(v.tf, 0, 0);
      if (this.phase === "on") this.show(st);
    });
  }

  /**
   * "Select bar": pick a new start. With trades so far it asks first (`confirming`), since a new
   * start drops them; then the live chart comes back to pick on.
   */
  selectBar(): Promise<void> {
    if (this.phase !== "on" || !this.view || this.readOnly) return Promise.resolve();
    if (this.unsaved()) {
      this.ask("select");
      return Promise.resolve();
    }
    return this.repick();
  }

  /** The X (or the top bar's Replay button): ends the replay, asking first when that drops trades or stops watching. */
  requestExit(): Promise<void> {
    if (this.following) {
      this.ask("stopWatching", () => void this.exit());
      return Promise.resolve();
    }
    if (this.unsaved()) {
      this.ask("exit");
      return Promise.resolve();
    }
    return this.exit();
  }

  /**
   * Another pair is about to open, which ends the replay: `go` opens it, at once without trades,
   * else only once the user lets them go (nothing switches on Cancel).
   */
  requestSwitch(go: () => void): void {
    if (this.following) {
      this.ask("stopWatching", go);
      return;
    }
    if (this.unsaved()) {
      this.ask("switch", go);
      return;
    }
    go();
  }

  /** The trades may go: do what was asked. */
  confirm(): Promise<void> {
    const kind = this.confirming;
    const go = this.pending;
    this.pending = null;
    if (kind === null) return Promise.resolve();
    if (kind === "select") return this.repick();
    if (kind === "exit") return this.exit();
    this.set({ confirming: null });
    go?.();
    return Promise.resolve();
  }

  /** Saves the replay first, then does what was asked; a cancelled save panel or a failed save keeps the replay. */
  saveFirst(): Promise<void> {
    const kind = this.confirming;
    if (kind === null || this.phase !== "on") return Promise.resolve();
    return this.run(async () => {
      const where = await this.backend.replaySave();
      if (where !== null) this.markSaved();
      // Cancelled, or the question went away meanwhile: nothing more to do.
      if (where === null || this.confirming !== kind) return;
      void this.confirm();
    }, () => this.cancelConfirm());
  }

  cancelConfirm(): void {
    this.pending = null;
    if (this.confirming !== null) this.set({ confirming: null });
  }

  /** The replay has trades that are not in a file saved or opened as it is now; an agent's are kept by its session. */
  private unsaved(): boolean {
    const v = this.view;
    if (this.phase !== "on" || v === null) return false;
    // A review of an own session: what the whole session had when the review began (the shown cut
    // is not the session); a file's and an agent's have nothing of the user's to lose.
    if (this.review) return this.review.unsaved;
    return !this.readOnly && v.trades.length > 0 && this.savedKey !== sessionKey(v);
  }

  private ask(kind: ConfirmKind, go: (() => void) | null = null): void {
    this.pause();
    this.pending = go;
    this.set({ confirming: kind });
  }

  /** Reads the marks once the state says they changed (never on a step that left them as they were). */
  private async readMarks(): Promise<void> {
    const v = this.view;
    const wanted = this.marksWanted;
    if (this.phase !== "on" || !v || this.stale() || wanted === null || wanted === this.marksHeld) return;
    const { version, view: marks } = await this.backend.replayMarks(v.tf);
    if (this.phase !== "on" || this.stale()) return;
    this.marks = marks;
    // The version read with the view: the bars may have moved on since the state that asked.
    this.marksHeld = version;
    // The default list is decided once, at the session's first marks: Notes when it has notes and
    // no trades yet, else Trades. After that only the user changes it.
    if (this.resultsTab === null) this.resultsTab = marks.notes.length > 0 && !v.trades.length ? "notes" : "trades";
    if (marks.notes.length === 0) this.focusedNote = null;
    this.changed();
  }

  /** The newest note at or before the shown cut, for the line under the chart; null without one. */
  get noteLine(): MarkNote | null {
    return this.marks?.notes.at(-1) ?? null;
  }

  /**
   * The watch has shown everything the agent did and the agent is still at it: "waiting for the
   * agent" stands where the lag is shown otherwise.
   */
  get waiting(): boolean {
    const st = this.agentStatus?.kind;
    return this.following !== null && this.behind === 0 && !this.status?.paused && st !== "ended" && st !== "failed";
  }

  /** The list the results panel shows: the one picked, else Notes while there are notes and no trades yet. */
  get shownTab(): "trades" | "notes" {
    if (!this.marks?.notes.length) return "trades";
    return this.resultsTab ?? "trades";
  }

  setResultsTab(tab: "trades" | "notes"): void {
    if (tab === "notes" && !this.marks?.notes.length) return;
    // Leaving the notes lets go of the picked one.
    if (tab === "trades") this.focusedNote = null;
    this.set({ resultsTab: tab });
  }

  /** Picks a note of the list (its time), or none; the chart shows where it is. */
  focusNote(time: number | null): void {
    if (this.focusedNote === time) return;
    this.focusedNote = time;
    this.changed();
  }

  toggleResults(): void {
    // Folding the panel closes the list, and lets go of the picked note.
    if (!this.resultsCollapsed) this.focusedNote = null;
    this.set({ resultsCollapsed: !this.resultsCollapsed });
    try {
      this.storage.setItem(RESULTS_COLLAPSED_KEY, this.resultsCollapsed ? "1" : "0");
    } catch {
      // No storage: the choice lasts for this session only.
    }
  }

  setSpeed(speed: Speed): void {
    this.set({ speed });
    if (this.playing) {
      // The next bar comes at the new pace.
      if (this.timer !== null) clearTimeout(this.timer);
      this.schedule();
    }
  }

  /** The window was hidden or shown: Play stops while hidden, so no timer runs in the background. */
  visibility(hidden: boolean): void {
    if (hidden) this.pause();
  }

  /** Opens the order ticket for `side` (Buy, Sell, ⇧B, ⇧S), or as a limit at `price` (the chart's menu); stops Play. */
  openTicket(side: OrderSide, price: number | null = null): void {
    if (this.phase !== "on" || !this.view || this.finished || this.readOnly) return;
    // Play stops, so the price and the default size do not move while the order is typed.
    this.pause();
    this.ticket = { side, price, n: ++this.tickets };
    this.changed();
  }

  closeTicket(): void {
    if (this.ticket === null) return;
    this.ticket = null;
    this.changed();
  }

  /**
   * Opens a position at the close with the ticket's defaults (default size and levels), only while
   * flat: the one-step path to a trade.
   */
  buy(): Promise<void> {
    return this.openTrade("long");
  }

  sell(): Promise<void> {
    return this.openTrade("short");
  }

  /** Gives an order at the current bar; the engine numbers it, checks it and says why it refuses. */
  placeOrder(o: NewOrder): Promise<void> {
    if (!this.trading()) return Promise.resolve();
    return this.command(() => {
      const cmd: ReplayCommand = { kind: "order", time: this.view!.cut, id: 0, side: o.side, type: o.type, qty: o.qty };
      if (o.price !== undefined) cmd.price = o.price;
      if (o.stop !== undefined) cmd.stop = o.stop;
      if (o.take !== undefined) cmd.take = o.take;
      return cmd;
    });
  }

  /** Cancels pending order `id`. */
  cancelOrder(id: number): Promise<void> {
    if (!this.trading()) return Promise.resolve();
    return this.command(() => ({ kind: "cancel", time: this.view!.cut, id }));
  }

  /** Moves pending limit `id` and/or changes its quantity. */
  modifyOrder(id: number, change: { price?: number; qty?: number }): Promise<void> {
    if (!this.trading()) return Promise.resolve();
    return this.command(() => {
      const cmd: ReplayCommand = { kind: "modify", time: this.view!.cut, id };
      if (change.price !== undefined) cmd.price = change.price;
      if (change.qty !== undefined) cmd.qty = change.qty;
      return cmd;
    });
  }

  /** Moves the position's stop and/or take; a take of null removes it. In force from the next bar. */
  protect(change: { stop?: number; take?: number | null }): Promise<void> {
    if (!this.trading()) return Promise.resolve();
    return this.command(() => {
      const cmd: ReplayCommand = { kind: "protect", time: this.view!.cut };
      if (change.stop !== undefined) cmd.stop = change.stop;
      if (change.take === null) cmd.noTake = true;
      else if (change.take !== undefined) cmd.take = change.take;
      return cmd;
    });
  }

  /** The balance and fee can no longer change: an order was given, or the session cannot trade here. */
  get accountLocked(): boolean {
    const v = this.view;
    if (this.phase !== "on" || !v) return false;
    if (this.readOnly || this.finished || this.ordered) return true;
    return v.trades.length > 0 || v.position !== null || v.orders.length > 0 || v.cancelled.length > 0;
  }

  /** Sets the session's balance (quote price ticks) and fee (ppm); the engine refuses it after the first order. */
  setAccount(a: Account): Promise<void> {
    if (this.phase !== "on" || this.readOnly) return Promise.resolve();
    return this.run(async () => {
      if (this.phase !== "on" || !this.view || this.readOnly) return;
      await this.backend.replaySetAccount(a);
      await this.sync();
    });
  }

  /** The account a replay started from picking gets, in ticks of `priceScale` (the chart's instrument). */
  setStartAccount(a: Account, priceScale: number): void {
    if (this.phase !== "picking") return;
    this.startAccount = a;
    this.startScale = priceScale;
    this.changed();
  }

  /** Closes the whole position at the close of the current bar. */
  closeTrade(): Promise<void> {
    if (!this.view?.position || this.finished || this.readOnly) return Promise.resolve();
    return this.command(() => (this.view!.position ? { kind: "close", time: this.view!.cut } : null));
  }

  private trading(): boolean {
    return this.phase === "on" && this.view !== null && !this.finished && !this.readOnly;
  }

  /**
   * New stop and take of the open trade, in force from the next bar; a level that did not change is
   * not sent. It is checked when its turn comes, against the trade and the close then: an edit
   * whose trade closed in the meantime, or whose levels no longer hold, is dropped without a word.
   */
  edit(stop: number, take: number): Promise<void> {
    const entryTime = this.view?.open?.entryTime;
    if (entryTime === undefined || this.finished || this.readOnly) return Promise.resolve();
    return this.command(() => {
      const v = this.view!;
      const t = v.open;
      if (!t || t.entryTime !== entryTime || !validLevels(t.side, v.close, stop, take)) return null;
      if (stop === t.stop && take === t.take) return null;
      const cmd: ReplayCommand = { kind: "edit", time: v.cut };
      if (stop !== t.stop) cmd.stop = stop;
      if (take !== t.take) cmd.take = take;
      return cmd;
    });
  }

  /** Saves the session as a `.replay` file (a save panel in the app). */
  save(): Promise<void> {
    if (this.phase !== "on") return Promise.resolve();
    return this.run(async () => {
      if ((await this.backend.replaySave()) !== null) this.markSaved();
    });
  }

  /** Opens a `.replay` file and shows it on its own instrument and timeframe. A bad file leaves everything as it was. */
  open(bytes: Uint8Array): Promise<void> {
    this.pause();
    this.fileError = null;
    return this.run(async () => {
      let st: ReplayState;
      try {
        st = await this.backend.replayOpen(bytes);
      } catch (e) {
        // The replay that was open stays as it was; the message says what is wrong with the file.
        this.refuseFile(toProblem(e).message);
        return;
      }
      this.cursor = 0;
      this.phase = "on";
      this.ordered = false;
      this.ticket = null;
      this.following = null;
      this.agentStatus = null;
      // Another session: none of the old marks may show, not even until the new ones are read.
      this.marks = null;
      this.marksHeld = null;
      this.resultsTab = null;
      this.focusedNote = null;
      this.show(st);
      this.markSaved();
      this.switchTo?.(st.instrument.id, st.tf);
    });
  }

  /** A file was refused (by the engine, or before it was read): says why until dismissed. */
  refuseFile(detail: string): void {
    this.fileError = { kind: replayFileProblem(detail), detail };
    this.changed();
  }

  dismissCancelNotice(): void {
    if (this.cancelNotice === null) return;
    this.cancelNotice = null;
    this.changed();
  }

  dismissFileError(): void {
    if (this.fileError === null) return;
    this.fileError = null;
    this.changed();
  }

  /**
   * Ends the replay. With `reload` the chart loads the live data again; without, the caller
   * opens another chart itself.
   */
  exit(reload = true): Promise<void> {
    this.pause();
    this.generation++;
    this.confirming = null;
    this.pending = null;
    if (this.phase === "picking") {
      this.set({ phase: "off" });
      return Promise.resolve();
    }
    if (this.phase === "off") return Promise.resolve();
    // Off at once: a chart opened right after this call must not get bars from a job still
    // on its way (each one checks the generation before it shows anything).
    this.drop("off");
    return this.run(async () => {
      try {
        await this.backend.replayExit();
      } finally {
        if (reload) this.feed?.reload();
      }
    });
  }

  private markSaved(): void {
    if (this.stale()) return;
    // A save during a review writes the whole session.
    if (this.review) this.review.unsaved = false;
    else if (this.view) this.savedKey = sessionKey(this.view);
  }

  /** Forgets the session at once and moves to `phase`. */
  private drop(phase: ReplayPhase): void {
    this.savedKey = null;
    this.marks = null;
    this.marksHeld = null;
    this.marksWanted = null;
    this.resultsTab = null;
    this.focusedNote = null;
    this.notice = null;
    this.cancelNotice = null;
    this.ticket = null;
    this.ordered = false;
    this.status = null;
    this.review = null;
    this.restoreSpeed = undefined;
    this.revertTf = null;
    this.following = null;
    this.agentStatus = null;
    this.phase = phase;
    this.view = null;
    this.cursor = 0;
    this.closed = [];
    this.changed();
  }

  /** The running job was queued before the session it belongs to ended. */
  private stale(): boolean {
    return this.jobGeneration !== this.generation;
  }

  /** Ends the engine's session and shows the live chart to pick a new start on. */
  private repick(): Promise<void> {
    this.pause();
    this.generation++;
    this.confirming = null;
    if (this.phase !== "on") return Promise.resolve();
    this.drop("picking");
    const done = this.run(async () => {
      try {
        await this.backend.replayExit();
      } finally {
        this.feed?.reload();
      }
    });
    this.agentSessions = [];
    this.readAgentSessions();
    return done;
  }

  private openTrade(side: Side): Promise<void> {
    const v = this.view;
    if (!this.trading() || v!.position) return Promise.resolve();
    return this.command(() => {
      // A second click while the first trade was on its way opens nothing.
      const now = this.view!;
      if (now.position) return null;
      const { stop, take } = defaultLevels(side, now.close);
      const qty = defaultQty(now.stats.balance, now.close, stop, now.instrument.qtyScale);
      return { kind: "order", time: now.cut, id: 0, side: side === "long" ? "buy" : "sell", type: "market", qty, stop, take };
    });
  }

  /** Sends a command made at run time (from the then current bar) and reads the results back. */
  private command(make: () => ReplayCommand | null): Promise<void> {
    return this.run(async () => {
      // A command queued behind the step that caught up has nothing to trade on.
      if (this.phase !== "on" || !this.view || this.finished || this.readOnly) return;
      const cmd = make();
      if (!cmd) return;
      await this.backend.replayCommand(cmd);
      if (cmd.kind === "order") this.ordered = true;
      await this.sync();
    });
  }

  private async sync(): Promise<void> {
    if (this.phase !== "on" || !this.view) return;
    const tf = this.view.tf;
    const st = await this.backend.replayState(tf, this.cursor, this.closed.length);
    if (this.phase !== "on" || this.stale()) return;
    if (st.from !== this.cursor) {
      // Not where the chart is: show everything again.
      const all = await this.backend.replayState(tf, 0, 0);
      if (this.phase !== "on") return;
      this.cursor = 0;
      this.show(all);
      return;
    }
    if (st.bars.time.length > 0) this.feed?.append(st.bars);
    const was = this.view?.caughtUp ?? false;
    this.apply(st);
    if (st.caughtUp && !was) this.feed?.follow();
  }

  private show(st: ReplayState): void {
    if (this.stale()) return;
    this.feed?.show(st);
    this.view = null;
    this.closed = [];
    this.cancelNotice = null;
    this.apply(st);
  }

  private apply(st: ReplayState): void {
    this.marksWanted = st.marksVersion;
    const n = st.bars.time.length;
    // A forming bar is asked for again, from its index, until it is complete.
    this.cursor = st.from + n - (st.partial && n > 0 ? 1 : 0);
    const prev = this.view;
    // Orders cancelled by the session since the state before (a new session's earlier ones are not news).
    if (prev && !this.readOnly) {
      const seen = new Set(prev.cancelled.map((c) => c.id));
      const fresh = st.cancelled.filter((c) => !seen.has(c.id));
      if (fresh.length > 0) {
        const orders = fresh.map((c) => ({ id: c.id, side: prev.orders.find((o) => o.id === c.id)?.side ?? null }));
        this.cancelNotice = { orders, reason: fresh.at(-1)!.reason };
      }
    }
    const trades = [...this.closed.slice(0, st.tradesFrom), ...st.trades];
    const last = trades.at(-1);
    const open = last?.reason === "open" ? last : null;
    this.closed = open ? trades.slice(0, -1) : trades;
    this.view = {
      instrument: st.instrument,
      tf: st.tf,
      base: st.base,
      start: st.start,
      current: st.current,
      cut: st.cut,
      atEnd: st.atEnd,
      caughtUp: st.caughtUp,
      caughtUpAt: st.caughtUpAt,
      partial: st.partial,
      newerError: st.newerError,
      time: n > 0 ? st.bars.time[n - 1]! : (prev?.time ?? 0),
      close: n > 0 ? st.bars.close[n - 1]! : (prev?.close ?? 0),
      trades,
      stats: st.stats,
      open,
      account: st.account,
      position: st.position,
      orders: st.orders,
      cancelled: st.cancelled,
      free: st.free,
    };
    if (st.atEnd) this.pause();
    this.changed();
  }

  private schedule(): void {
    this.timer = setTimeout(() => {
      this.timer = null;
      if (!this.playing) return;
      void this.step().then(() => {
        if (this.playing && this.timer === null) this.schedule();
      });
    }, 1000 / this.speed);
  }

  /**
   * Runs `job` after every earlier one; a failure keeps the engine's message and stops Play. A job
   * the user did not ask for (`keepError`: a redraw for the agent) leaves the last message shown.
   */
  private run(job: () => Promise<void>, onError?: () => void, keepError = false): Promise<void> {
    if (!keepError) this.error = null;
    const generation = this.generation;
    const next = this.queue.then(async () => {
      this.jobGeneration = generation;
      try {
        await job();
        await this.readMarks();
      } catch (e) {
        // The session it was for has ended: its failure is no news.
        if (this.stale()) return;
        this.pause();
        this.error = toProblem(e).message;
        onError?.();
        this.changed();
      }
    });
    this.queue = next;
    return next;
  }

  private set(
    patch: Partial<Pick<ReplayController, "phase" | "playing" | "speed" | "confirming" | "resultsCollapsed" | "followSpeed" | "resultsTab">>,
  ): void {
    Object.assign(this, patch);
    this.changed();
  }

  private changed(): void {
    if (this.agentTimer !== null && this.phase !== "picking") this.stopAgentTimer();
    this.onChange();
  }
}

/** A `ReplayController` that React components subscribe to (`useSyncExternalStore`). */
export interface ReplayStore {
  state: ReplayController;
  subscribe(cb: () => void): () => void;
  version(): number;
}

export function replayStore(backend: ReplayBackend): ReplayStore {
  const listeners = new Set<() => void>();
  let version = 0;
  const state = new ReplayController(backend, () => {
    version++;
    for (const l of listeners) l();
  });
  return {
    state,
    subscribe(cb) {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    version: () => version,
  };
}

/** `a` in ticks of price scale `to` (it was made at `from`). */
function rescale(a: Account, from: number, to: number): Account {
  if (from === to) return a;
  const b = to > from ? BigInt(a.balance) * 10n ** BigInt(to - from) : BigInt(a.balance) / 10n ** BigInt(from - to);
  return { balance: Number(b), feePpm: a.feePpm };
}
