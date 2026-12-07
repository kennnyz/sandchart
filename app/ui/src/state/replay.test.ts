import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createMockBackend } from "../backend/mock";
import type { CandleColumns, LiveEvent, ReplayCommand, ReplayState, ReplayTrade, TimeframeCode } from "../backend/types";
import { TIMEFRAME_CODES } from "../backend/types";
import {
  AGENT_SESSIONS_EVERY_MS,
  baseChoices,
  watchKeyAction,
  clampLevel,
  defaultLevels,
  defaultQty,
  ReplayController,
  replayFileProblem,
  replayKeyAction,
  type FollowSpeed,
  type ReplayKey,
} from "./replay";
import { type Prefs, SettingsStore, memorySettings } from "./settings";

const H = 3_600_000;
/** The open trade of a legacy `open`: it always has a take. */
/** Moves the open trade's stop and take through `protect`; a level that did not change is not sent. */
function edit(c: ReplayController, stop: number, take: number): Promise<void> {
  const t = c.view?.open;
  if (!t) return Promise.resolve();
  const change: { stop?: number; take?: number } = {};
  if (stop !== t.stop) change.stop = stop;
  if (take !== t.take) change.take = take;
  return Object.keys(change).length > 0 ? c.protect(change) : Promise.resolve();
}
const withTake = (t: ReplayTrade) => ({ ...t, take: t.take! });

const id = { source: "mock", symbol: "BTCUSDT" };

/** A market order of the ticket's default size and levels, only while flat (through `placeOrder`). */
function enter(c: ReplayController, side: "long" | "short"): Promise<void> {
  const v = c.view;
  if (!v || v.position) return Promise.resolve();
  const { stop, take } = defaultLevels(side, v.close);
  const qty = defaultQty(v.stats.balance, v.close, stop, v.instrument.qtyScale);
  return c.placeOrder({ side: side === "long" ? "buy" : "sell", type: "market", qty, stop, take });
}
const buy = (c: ReplayController) => enter(c, "long");
const sell = (c: ReplayController) => enter(c, "short");

/** A controller on the mock (no latency) with a feed that keeps what the chart would show. */
async function setup(candles = 2000, prefs?: Prefs) {
  const backend = createMockBackend({ candles });
  const page = await backend.getCandles(id, "1h");
  const shown: number[] = [];
  /** The bars as the chart has them: a bar with the last one's time replaces it, as `updateLast` does. */
  const bars: { time: number; high: number; low: number; close: number }[] = [];
  const put = (b: CandleColumns, i: number) => {
    const bar = { time: b.time[i]!, high: b.high[i]!, low: b.low[i]!, close: b.close[i]! };
    if (bars.at(-1)?.time === bar.time) {
      bars[bars.length - 1] = bar;
    } else {
      bars.push(bar);
      shown.push(bar.time);
    }
  };
  const feed = {
    shows: 0,
    reloads: 0,
    follows: 0,
    last: null as ReplayState | null,
    show(st: ReplayState) {
      this.shows++;
      this.last = st;
      shown.length = 0;
      bars.length = 0;
      for (let i = 0; i < st.bars.time.length; i++) put(st.bars, i);
    },
    append(b: CandleColumns) {
      for (let i = 0; i < b.time.length; i++) put(b, i);
    },
    follow() {
      this.follows++;
    },
    reload() {
      this.reloads++;
    },
  };
  const c = new ReplayController(backend, () => undefined, prefs);
  c.attach(feed);
  return { backend, page, c, feed, shown, bars };
}

/** A start at the bar `back` bars before the newest one. */
async function started(candles = 2000, back = 100) {
  const s = await setup(candles);
  const startTime = s.page.time[s.page.time.length - back]!;
  s.c.pick();
  await s.c.start(id, "1h", startTime);
  return { ...s, startTime };
}

const key = (code: string, extra: Partial<ReplayKey> = {}): ReplayKey => ({
  code,
  altKey: false,
  metaKey: false,
  ctrlKey: false,
  shiftKey: false,
  target: null,
  ...extra,
});

describe("replay controller", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("starts from picking at a bar and shows the context and the start bar only", async () => {
    const { c, feed, shown, startTime } = await started();
    expect(c.phase).toBe("on");
    expect(feed.shows).toBe(1);
    expect(shown).toHaveLength(501);
    expect(shown.at(-1)).toBe(startTime);
    expect(c.view).toMatchObject({ start: 500, current: 500, time: startTime, atEnd: false, open: null });
    expect(c.view).toMatchObject({ tf: "1h", base: "1h", caughtUp: false, partial: false });
    expect(c.replays(id)).toBe(true);
    expect(c.replays({ source: "mock", symbol: "ETHUSDT" })).toBe(false);
  });

  it("only starts while picking, and a refused start goes back to off with the message", async () => {
    const { c, page } = await setup();
    await c.start(id, "1h", page.time.at(-1)!);
    expect(c.phase).toBe("off");
    c.pick();
    expect(c.phase).toBe("picking");
    c.cancelPick();
    expect(c.phase).toBe("off");
    c.pick();
    await c.start(id, "1h", page.time.at(-1)! + 1);
    expect(c.phase).toBe("off");
    expect(c.error).toBe(`no cached 1h bar opens at ${page.time.at(-1)! + 1}`);
  });

  /** `replayStart` held until `release()`: the call is in flight meanwhile. */
  function holdStart(backend: Awaited<ReturnType<typeof setup>>["backend"]) {
    const real = backend.replayStart.bind(backend);
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    const start = vi.spyOn(backend, "replayStart").mockImplementation(async (...args) => {
      await gate;
      return real(...args);
    });
    const exit = vi.spyOn(backend, "replayExit");
    return { start, exit, release: () => release() };
  }

  it("a start cancelled while in flight ends the engine's replay and stays off", async () => {
    const { c, backend, page, feed } = await setup();
    const held = holdStart(backend);
    c.pick();
    const started = c.start(id, "1h", page.time.at(-50)!);
    c.cancelPick();
    held.release();
    await started;
    expect(c.phase).toBe("off");
    expect(c.view).toBeNull();
    expect(c.error).toBeNull();
    expect(feed.shows).toBe(0);
    expect(held.exit).toHaveBeenCalledTimes(1);
    await expect(backend.replayState("1h", 0, 0)).rejects.toMatchObject({ message: "no replay is open" });
  });

  it("a start overtaken by another chart (exit while picking) stays off", async () => {
    const { c, backend, page, feed } = await setup();
    const held = holdStart(backend);
    c.pick();
    const started = c.start(id, "1h", page.time.at(-50)!);
    await c.exit(false);
    held.release();
    await started;
    expect(c.phase).toBe("off");
    expect(feed.shows).toBe(0);
    await expect(backend.replayState("1h", 0, 0)).rejects.toMatchObject({ message: "no replay is open" });
    // Picking again later works.
    held.start.mockRestore();
    c.pick();
    await c.start(id, "1h", page.time.at(-50)!);
    expect(c.phase).toBe("on");
  });

  it("a second click while a start is in flight starts nothing more", async () => {
    const { c, backend, page, feed } = await setup();
    const held = holdStart(backend);
    c.pick();
    const first = c.start(id, "1h", page.time.at(-50)!);
    const second = c.start(id, "1h", page.time.at(-40)!);
    held.release();
    await Promise.all([first, second]);
    expect(held.start).toHaveBeenCalledTimes(1);
    expect(c.phase).toBe("on");
    expect(c.view!.time).toBe(page.time.at(-50));
    expect(feed.shows).toBe(1);
  });

  it("steps one bar at a time and appends only the new bars", async () => {
    const { c, shown, page, feed } = await started();
    await c.step();
    await c.step();
    expect(c.view!.current).toBe(502);
    expect(shown).toHaveLength(503);
    expect(shown.slice(-3)).toEqual(page.time.slice(-100, -97));
    expect(feed.shows).toBe(1);
    expect(c.view!.close).toBe(page.close[page.time.length - 98]);
  });

  it("keeps a failed load of newer bars as a notice, not an error, and keeps playing", async () => {
    const { c, backend } = await started();
    const real = backend.replayState.bind(backend);
    const state = vi.spyOn(backend, "replayState").mockImplementation(async (...args) => ({
      ...(await real(...args)),
      newerError: "the newest 1h candles could not be loaded: network error",
    }));
    c.play();
    await c.step();
    expect(c.view!.newerError).toBe("the newest 1h candles could not be loaded: network error");
    expect(c.error).toBeNull();
    expect(c.playing).toBe(true);
    c.pause();
    state.mockRestore();
    await c.step();
    expect(c.view!.newerError).toBeNull();
  });

  it("plays at the chosen speed with one timer and stops at the end", async () => {
    vi.useFakeTimers();
    const { c } = await started(560); // 99 bars after the start bar
    const start = c.view!.current;
    c.play();
    expect(c.playing).toBe(true);
    await vi.advanceTimersByTimeAsync(999);
    expect(c.view!.current).toBe(start);
    await vi.advanceTimersByTimeAsync(1);
    expect(c.view!.current).toBe(start + 1);
    c.setSpeed(10);
    await vi.advanceTimersByTimeAsync(500);
    expect(c.view!.current).toBe(start + 6);
    expect(vi.getTimerCount()).toBe(1);
    await vi.advanceTimersByTimeAsync(20_000);
    expect(c.view!.atEnd).toBe(true);
    expect(c.view!.current).toBe(start + 99);
    expect(c.playing).toBe(false);
    expect(vi.getTimerCount()).toBe(0);
    c.play();
    expect(c.playing).toBe(false);
  });

  it("pauses when the window is hidden, leaving no timer", async () => {
    vi.useFakeTimers();
    const { c } = await started();
    c.togglePlay();
    await vi.advanceTimersByTimeAsync(2_000);
    expect(c.view!.current).toBe(502);
    c.visibility(true);
    expect(c.playing).toBe(false);
    expect(vi.getTimerCount()).toBe(0);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(c.view!.current).toBe(502);
    c.visibility(false);
    expect(c.playing).toBe(false);
  });

  it("buys at the close with the default stop and take while flat", async () => {
    const { c } = await started();
    const close = c.view!.close;
    await buy(c);
    const t = withTake(c.view!.open!);
    expect(t).toMatchObject({ side: "long", entryPrice: close, reason: "open", ...defaultLevels("long", close) });
    expect(t.take - close).toBe(2 * (close - t.stop));
    await sell(c);
    expect(c.view!.trades).toHaveLength(1);
    expect(c.error).toBeNull();
    // A close queued twice behind the order: one trade, no error.
    await c.closeTrade();
    await Promise.all([buy(c), c.closeTrade(), c.closeTrade()]);
    expect(c.view!.trades).toHaveLength(2);
    expect(c.error).toBeNull();
  });

  it("protects only the given levels and closes manually", async () => {
    const { c, backend, startTime } = await started();
    const H = 3_600_000;
    const sent: ReplayCommand[] = [];
    const send = backend.replayCommand.bind(backend);
    vi.spyOn(backend, "replayCommand").mockImplementation((cmd) => {
      sent.push(cmd);
      return send(cmd);
    });
    await sell(c);
    const t = withTake(c.view!.open!);
    await edit(c, t.stop, t.take); // nothing changed: nothing sent
    // Far levels, so the next (noisy) mock bar reaches neither.
    await c.protect({ stop: t.stop + 2_000 });
    await c.protect({ take: t.take - 2_000 });
    expect(sent.slice(1)).toEqual([
      // Commands carry the cut: the close time of the current bar.
      { kind: "protect", time: startTime + H, stop: t.stop + 2_000 },
      { kind: "protect", time: startTime + H, take: t.take - 2_000 },
    ]);
    await c.step();
    await c.closeTrade();
    expect(sent.at(-1)).toEqual({ kind: "close", time: startTime + 2 * H });
    expect(c.view!.open).toBeNull();
    expect(c.view!.trades[0]).toMatchObject({ reason: "manual", exitTime: startTime + H, initialStop: t.stop });
    expect(c.view!.stats.count).toBe(1);
  });

  it("keeps the engine's message when a command is refused and stops Play", async () => {
    const { c, backend } = await started();
    vi.spyOn(backend, "replayCommand").mockRejectedValueOnce({ code: "other", message: "command 1: refused" });
    c.play();
    await buy(c);
    expect(c.error).toBe("command 1: refused");
    expect(c.playing).toBe(false);
    expect(c.view!.open).toBeNull();
  });

  it("saves, exits with a reload, and opens the saved text to the same results", async () => {
    const { c, backend, feed } = await started();
    const switched: string[] = [];
    c.onSwitch((i, tf) => switched.push(`${i.symbol}/${tf}`));
    await buy(c);
    await c.step();
    await c.step();
    await c.save();
    const before = c.view!;
    const text = backend.replayFile()!;
    // A new session's account (0.1 % fee) is not the legacy one, so it is saved as version 4.
    expect(text).toContain('"version": 4');

    await c.exit();
    expect(c.phase).toBe("off");
    expect(c.view).toBeNull();
    expect(feed.reloads).toBe(1);
    await expect(backend.replayState("1h", 0, 0)).rejects.toMatchObject({ message: "no replay is open" });

    await c.open(new TextEncoder().encode(text));
    expect(c.phase).toBe("on");
    expect(switched).toEqual(["BTCUSDT/1h"]);
    expect(c.view!.stats).toEqual(before.stats);
    expect(c.view!.trades).toEqual(before.trades);
    expect(c.view!.current).toBe(before.current);
    expect(c.view!.atEnd).toBe(true);
  });

  it("says why a broken file was refused and keeps the session", async () => {
    const { c, backend } = await started();
    await c.step();
    await c.open(new TextEncoder().encode("{}"));
    expect(c.fileError?.detail).toMatch(/./);
    expect(c.phase).toBe("on");
    expect((await backend.replayState("1h", 0, 0)).current).toBe(501);
    await c.step();
    expect(c.error).toBeNull();
  });

  /** `method` of the backend held until `release()`: the call is in flight meanwhile. */
  function hold<K extends "replayState" | "replaySetBase" | "replayStep">(backend: Awaited<ReturnType<typeof setup>>["backend"], method: K) {
    const real = (backend[method] as (...a: unknown[]) => Promise<unknown>).bind(backend);
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    const spy = vi.spyOn(backend, method).mockImplementation((async (...args: unknown[]) => {
      await gate;
      return real(...args);
    }) as never);
    return { spy, release: () => release() };
  }

  it("another pair picked while a step is on its way: off at once, and the old bars never reach the new chart", async () => {
    const { c, backend, feed } = await started();
    const appends = vi.spyOn(feed, "append");
    const held = hold(backend, "replayState");
    const step = c.step();
    // The chart is told to open another pair now; the replay must be gone before it loads.
    const exit = c.exit(false);
    expect(c.phase).toBe("off");
    expect(c.view).toBeNull();
    expect(c.replays(id)).toBe(false);
    held.release();
    await Promise.all([step, exit]);
    expect(appends).not.toHaveBeenCalled();
    expect(feed.shows).toBe(1);
    expect(c.view).toBeNull();
    expect(c.error).toBeNull();
    await expect(backend.replayState("1h", 0, 0)).rejects.toMatchObject({ message: "no replay is open" });
  });

  it("another pair picked during a timeframe switch or a re-base shows nothing of the old one", async () => {
    for (const method of ["replayState", "replaySetBase"] as const) {
      const { c, backend, feed } = await started();
      const held = hold(backend, method);
      const switched = method === "replayState" ? c.setTimeframe("4h") : c.setBase("15m");
      const exit = c.exit(false);
      held.release();
      await Promise.all([switched, exit]);
      expect(feed.shows).toBe(1);
      expect(c.phase).toBe("off");
      expect(c.view).toBeNull();
      expect(c.error).toBeNull();
    }
  });

  it("steps and trades queued behind the step that catches up end quietly", async () => {
    const { c, backend } = await started(2000, 2);
    const sent = vi.spyOn(backend, "replayStep");
    const cmd = vi.spyOn(backend, "replayCommand");
    await Promise.all([c.step(), c.step(), c.step(), c.closeTrade(), buy(c), c.step()]);
    expect(c.view).toMatchObject({ caughtUp: true, atEnd: true });
    expect(c.error).toBeNull();
    expect(sent).toHaveBeenCalledTimes(1);
    expect(cmd).not.toHaveBeenCalled();
  });

  it("exits without a reload when the user opened another chart, and picking just cancels", async () => {
    const { c, feed } = await started();
    await c.exit(false);
    expect(feed.reloads).toBe(0);
    c.pick();
    await c.exit();
    expect(c.phase).toBe("off");
    expect(feed.reloads).toBe(0);
  });


  it("asks only for the trades after the closed ones it has, and keeps them all", async () => {
    const { c, backend } = await started();
    const asked: number[] = [];
    const state = backend.replayState.bind(backend);
    vi.spyOn(backend, "replayState").mockImplementation((tf, cursor, from) => {
      asked.push(from);
      return state(tf, cursor, from);
    });
    await buy(c);
    await c.closeTrade();
    await buy(c);
    // Far levels: the next bar reaches neither, so the second trade stays open.
    await edit(c, Math.round(c.view!.close / 2), c.view!.close * 2);
    await c.step();
    expect(asked).toEqual([0, 0, 1, 1, 1]);
    expect(c.view!.trades).toHaveLength(2);
    expect(c.view!.trades[0]).toMatchObject({ reason: "manual", exitTime: c.view!.trades[0]!.entryTime });
    expect(c.view!.open).toBe(c.view!.trades[1]);
    expect(c.view!.trades).toEqual((await state("1h", 0, 0)).trades);
  });

  it("keeps each closed trade's object across steps, so its row is not drawn again", async () => {
    const { c } = await started();
    await buy(c);
    await c.closeTrade();
    const closed = c.view!.trades[0]!;
    await buy(c);
    await c.step();
    await c.step();
    expect(c.view!.trades).toHaveLength(2);
    expect(c.view!.trades[0]).toBe(closed);
  });

  it("a held → queues no step while one is on its way", async () => {
    const { c, backend } = await started();
    const sent = vi.spyOn(backend, "replayStep");
    // A press, then key repeats faster than the engine answers.
    const presses = [c.step(), ...Array.from({ length: 20 }, () => c.step(true))];
    await Promise.all(presses);
    expect(sent).toHaveBeenCalledTimes(1);
    expect(c.view!.current).toBe(501);
    // Once it is done, the next repeat steps again.
    await c.step(true);
    expect(c.view!.current).toBe(502);
  });

  it("runs calls one after another, in the order given", async () => {
    const { c, shown } = await started();
    await Promise.all([c.step(), buy(c), c.step(), c.step()]);
    expect(c.view!.current).toBe(503);
    expect(c.view!.trades[0]!.entryTime).toBe(shown[501]);
    expect(shown).toHaveLength(504);
  });
});

/** A start on the first 1h bar of a 4h bucket, about 100 bars before the newest one. */
async function startedOn4h(candles = 2000) {
  const s = await setup(candles);
  const times = [...s.page.time];
  const startTime = times.slice(0, -100).filter((t) => t % (4 * H) === 0).at(-1)!;
  s.c.pick();
  await s.c.start(id, "1h", startTime);
  return { ...s, startTime };
}

describe("replay across timeframes", () => {
  it("switches to a higher timeframe without a reset, and the forming bar grows with each step", async () => {
    const { c, backend, bars, startTime } = await startedOn4h();
    await buy(c);
    const trades = c.view!.trades;
    const base = vi.spyOn(backend, "replaySetBase");
    await c.setTimeframe("4h");
    expect(base).not.toHaveBeenCalled();
    expect(c.phase).toBe("on");
    expect(c.view).toMatchObject({ tf: "4h", base: "1h", partial: true, cut: startTime + H, trades });
    expect(bars.at(-1)!.time).toBe(startTime);
    const close1 = (await backend.replayState("1h", 0, 0)).bars;
    const highs = [bars.at(-1)!.high];
    for (let k = 1; k <= 3; k++) {
      await c.step();
      expect(bars.at(-1)!.time).toBe(startTime);
      highs.push(bars.at(-1)!.high);
    }
    // Complete now; its close is the close of its last 1h candle.
    expect(c.view!.partial).toBe(false);
    const hourly = (await backend.replayState("1h", 0, 0)).bars;
    expect(bars.at(-1)!.close).toBe(hourly.close.at(-1));
    expect(highs).toEqual([...highs].sort((a, b) => a - b));
    expect(close1.time.length + 3).toBe(hourly.time.length);
    await c.step();
    expect(bars.at(-1)!.time).toBe(startTime + 4 * H);
    expect(c.view!.trades).toHaveLength(1);
    expect(c.view!.trades[0]).toMatchObject({ entryTime: trades[0]!.entryTime, entryPrice: trades[0]!.entryPrice });
  });

  it("re-bases on a lower timeframe and keeps the trades", async () => {
    const { c, backend, bars, startTime } = await startedOn4h();
    await c.step();
    await buy(c);
    const before = c.view!.open!;
    const base = vi.spyOn(backend, "replaySetBase");
    await c.setTimeframe("15m");
    expect(base).toHaveBeenCalledWith("15m");
    expect(c.view).toMatchObject({ tf: "15m", base: "15m", cut: startTime + 2 * H });
    expect(bars.at(-1)!.time).toBe(startTime + 2 * H - H / 4);
    expect(c.view!.trades).toHaveLength(1);
    expect(c.view!.open).toMatchObject({ side: "long", entryPrice: before.entryPrice, stop: before.stop, take: before.take });
    // Back up to 1h: built from the 15m candles, no re-base.
    await c.setTimeframe("1h");
    expect(base).toHaveBeenCalledTimes(1);
    expect(c.view).toMatchObject({ tf: "1h", base: "15m" });
    await c.step();
    expect(c.view).toMatchObject({ partial: true, cut: startTime + 2 * H + H / 4 });
  });

  it("puts the chart back on its timeframe when the replay cannot show the new one", async () => {
    const { c } = await started();
    const switched: string[] = [];
    c.onSwitch((i, tf) => switched.push(`${i.symbol}/${tf}`));
    await c.setTimeframe("3d");
    expect(switched).toEqual(["BTCUSDT/1h"]);
    expect(c.error).toBe("3d candles cannot be built from 1h candles");
    expect(c.view).toMatchObject({ tf: "1h", base: "1h" });
    expect(c.phase).toBe("on");
  });

  it("follows quick switches in order and ends on the last one", async () => {
    const { c, bars } = await started();
    await Promise.all([c.setTimeframe("4h"), c.setTimeframe("1h")]);
    expect(c.view!.tf).toBe("1h");
    expect(bars.at(-1)!.time).toBe(c.view!.time);
  });

  it("changes the update interval, keeps the chart's timeframe, and shows a refusal", async () => {
    const { c, startTime } = await startedOn4h();
    await c.setTimeframe("4h");
    await c.setBase("15m");
    expect(c.view).toMatchObject({ tf: "4h", base: "15m", cut: startTime + H });
    await c.step();
    expect(c.view!.cut).toBe(startTime + H + H / 4);
    // Back to 1h only on a 1h boundary: the engine says where to step to.
    await c.setBase("1h");
    expect(c.error).toMatch(/step to .* first/);
    expect(c.view!.base).toBe("15m");
    for (let k = 0; k < 3; k++) await c.step();
    await c.setBase("1h");
    expect(c.error).toBeNull();
    expect(c.view).toMatchObject({ tf: "4h", base: "1h", cut: startTime + 2 * H });
  });

  it("offers the intervals the chart builds from, and a higher one only on its boundary", () => {
    const tfs = (choices: ReturnType<typeof baseChoices>) => choices.map((ch) => (ch.stepTo === null ? ch.tf : `${ch.tf}@${ch.stepTo}`));
    const at = Date.UTC(2026, 0, 5, 10, 15);
    expect(tfs(baseChoices("1h", "1h", at, TIMEFRAME_CODES))).toEqual(["1m", "3m", "5m", "15m", "30m", "1h"]);
    // Stepping 15m at 10:15 on a 4h chart: 30m from 10:30, 1h from 11:00, 2h and 4h from 12:00.
    expect(tfs(baseChoices("4h", "15m", at, TIMEFRAME_CODES))).toEqual([
      "1m",
      "3m",
      "5m",
      "15m",
      `30m@${at + 15 * 60_000}`,
      `1h@${at + 45 * 60_000}`,
      `2h@${at + 105 * 60_000}`,
      `4h@${at + 105 * 60_000}`,
    ]);
    // 5m and 3m do not line up: a 15m chart stepping 3m cannot step 5m.
    expect(tfs(baseChoices("15m", "3m", Date.UTC(2026, 0, 5, 10, 0), TIMEFRAME_CODES))).toEqual(["1m", "3m", "15m"]);
    // 3d builds only from itself; 1w from 1d and lower.
    expect(tfs(baseChoices("3d", "3d", 0, TIMEFRAME_CODES))).toEqual(["3d"]);
    const week: TimeframeCode[] = baseChoices("1w", "1d", Date.UTC(2026, 0, 5), TIMEFRAME_CODES).map((ch) => ch.tf);
    expect(week).toContain("1d");
    expect(week).not.toContain("3d");
  });
});

describe("replay select bar", () => {
  it("without trades picks a new start at once, on the replay's bars (no live reload)", async () => {
    const { c, backend, feed, page } = await started();
    await c.step();
    const exit = vi.spyOn(backend, "replayExit");
    await c.selectBar();
    expect(c.confirming).toBeNull();
    expect(c.phase).toBe("picking");
    expect(c.view).toBeNull();
    expect(exit).toHaveBeenCalledTimes(1);
    expect(feed.reloads).toBe(0);
    await c.start(id, "1h", page.time.at(-30)!);
    expect(c.phase).toBe("on");
    expect(c.view!.time).toBe(page.time.at(-30));
    // A later exit of that replay reloads once, as any exit does.
    await c.exit();
    expect(feed.reloads).toBe(1);
  });

  it("cancelling the pick after Select bar brings the live chart back", async () => {
    const { c, feed } = await started();
    await c.selectBar();
    expect(feed.reloads).toBe(0);
    c.cancelPick();
    expect(c.phase).toBe("off");
    expect(feed.reloads).toBe(1);
    // A pick begun from the live chart has nothing to reload.
    c.pick();
    c.cancelPick();
    expect(feed.reloads).toBe(1);
  });

  it("a failed start after Select bar brings the live chart back", async () => {
    const { c, backend, feed, page } = await started();
    await c.selectBar();
    vi.spyOn(backend, "replayStart").mockRejectedValueOnce(new Error("no such bar"));
    await c.start(id, "1h", page.time.at(-30)!).catch(() => undefined);
    expect(c.phase).toBe("off");
    expect(feed.reloads).toBe(1);
  });

  it("with trades asks first; cancel keeps the session, confirm drops it", async () => {
    const { c, backend, feed } = await started();
    await buy(c);
    const exit = vi.spyOn(backend, "replayExit");
    await c.selectBar();
    expect(c.confirming).toBe("select");
    expect(c.phase).toBe("on");
    expect(exit).not.toHaveBeenCalled();
    c.cancelConfirm();
    expect(c.confirming).toBeNull();
    expect(c.view!.trades).toHaveLength(1);
    await c.selectBar();
    await c.confirm();
    expect(c.confirming).toBeNull();
    expect(c.phase).toBe("picking");
    expect(exit).toHaveBeenCalledTimes(1);
    expect(feed.reloads).toBe(0);
  });

  it("forgets a pending question when the replay ends", async () => {
    const { c } = await started();
    await buy(c);
    await c.selectBar();
    await c.exit(false);
    expect(c.confirming).toBeNull();
    expect(c.phase).toBe("off");
  });
});

describe("replay exit and pair switch with trades", () => {
  it("exits at once without trades", async () => {
    const { c, feed } = await started();
    await c.requestExit();
    expect(c.confirming).toBeNull();
    expect(c.phase).toBe("off");
    expect(feed.reloads).toBe(1);
  });

  it("asks before an exit drops trades; cancel keeps them, discard exits", async () => {
    const { c, backend, feed } = await started();
    await buy(c);
    const exit = vi.spyOn(backend, "replayExit");
    await c.requestExit();
    expect(c.confirming).toBe("exit");
    expect(c.phase).toBe("on");
    c.cancelConfirm();
    expect(c.confirming).toBeNull();
    expect(c.view!.trades).toHaveLength(1);
    expect(exit).not.toHaveBeenCalled();
    await c.requestExit();
    await c.confirm();
    expect(c.phase).toBe("off");
    expect(exit).toHaveBeenCalledTimes(1);
    expect(feed.reloads).toBe(1);
  });

  it("holds a pair switch until the answer: cancel never switches, discard does", async () => {
    const { c } = await started();
    await buy(c);
    const go = vi.fn();
    c.requestSwitch(go);
    expect(c.confirming).toBe("switch");
    expect(go).not.toHaveBeenCalled();
    c.cancelConfirm();
    expect(go).not.toHaveBeenCalled();
    expect(c.phase).toBe("on");
    c.requestSwitch(go);
    await c.confirm();
    expect(go).toHaveBeenCalledTimes(1);
    expect(c.confirming).toBeNull();
  });

  it("switches at once without trades or without a replay", async () => {
    const { c } = await started();
    const go = vi.fn();
    c.requestSwitch(go);
    expect(go).toHaveBeenCalledTimes(1);
    await c.exit(false);
    c.requestSwitch(go);
    expect(go).toHaveBeenCalledTimes(2);
  });

  it("save first saves, then goes on; a cancelled save panel keeps asking", async () => {
    const { c, backend } = await started();
    await buy(c);
    const save = vi.spyOn(backend, "replaySave");
    save.mockResolvedValueOnce(null);
    await c.requestExit();
    await c.saveFirst();
    expect(save).toHaveBeenCalledTimes(1);
    expect(c.confirming).toBe("exit");
    expect(c.phase).toBe("on");
    await c.saveFirst();
    expect(save).toHaveBeenCalledTimes(2);
    await vi.waitFor(() => expect(c.phase).toBe("off"));
    expect(c.confirming).toBeNull();
  });

  it("does not ask while the trades are saved as they are, and asks again after a change", async () => {
    const { c } = await started();
    await buy(c);
    await c.save();
    await c.requestExit();
    expect(c.confirming).toBeNull();
    expect(c.phase).toBe("off");

    const again = await started();
    await buy(again.c);
    await again.c.save();
    await again.c.step();
    await again.c.requestExit();
    expect(again.c.confirming).toBe("exit");
  });

  it("a failed save keeps the replay and says why", async () => {
    const { c, backend } = await started();
    await buy(c);
    vi.spyOn(backend, "replaySave").mockRejectedValueOnce(new Error("disk full"));
    const go = vi.fn();
    c.requestSwitch(go);
    await c.saveFirst();
    expect(go).not.toHaveBeenCalled();
    expect(c.phase).toBe("on");
    expect(c.error).toContain("disk full");
  });
});

describe("replay caught up", () => {
  it("jumps to the newest data, then refuses steps and commands without asking the engine", async () => {
    const { c, backend, feed } = await started(2000, 40);
    await buy(c);
    await c.jumpToEnd();
    expect(c.view).toMatchObject({ caughtUp: true, atEnd: true });
    expect(feed.last!.caughtUp).toBe(true);
    const step = vi.spyOn(backend, "replayStep");
    const cmd = vi.spyOn(backend, "replayCommand");
    await c.step();
    await c.jumpToEnd();
    await buy(c);
    await c.closeTrade();
    c.play();
    expect(c.playing).toBe(false);
    expect(step).not.toHaveBeenCalled();
    expect(cmd).not.toHaveBeenCalled();
    expect(c.error).toBeNull();
  });

  it("jumps reading only the flags, at the base, and the whole chart once at the end", async () => {
    const { c, backend } = await started(2000, 40);
    await c.setTimeframe("4h");
    const asked = vi.spyOn(backend, "replayState");
    await c.jumpToEnd();
    const calls = asked.mock.calls;
    expect(calls.at(-1)).toEqual(["4h", 0, 0]);
    for (const [tf, cursor] of calls.slice(0, -1)) expect([tf, cursor]).toEqual(["1h", 0xffff_ffff]);
    expect(c.view).toMatchObject({ tf: "4h", caughtUp: true });
  });

  it("asks the live chart to follow when a step catches up", async () => {
    const { c, feed } = await started(2000, 2);
    expect(c.view!.caughtUp).toBe(false);
    await c.step();
    expect(c.view!.caughtUp).toBe(true);
    expect(feed.follows).toBe(1);
  });

  it("ends the backtest at the catch-up cut: the open trade is unfinished and live candles change nothing", async () => {
    const { c, backend } = await started(2000, 40);
    await buy(c);
    // Far levels: no bar until the newest one reaches either.
    await edit(c, Math.round(c.view!.close / 2), c.view!.close * 2);
    await c.jumpToEnd();
    const v = c.view!;
    expect(v.caughtUpAt).toBe(v.cut);
    expect(c.finished).toBe(true);
    expect(v.open).toBeNull();
    expect(v.trades).toHaveLength(1);
    expect(v.trades[0]).toMatchObject({ reason: "unfinished", exitTime: null });
    expect(v.stats.count).toBe(0);
    // The chart's live stream of the pair flows again, but the replay stays at its cut.
    const got: LiveEvent[] = [];
    await backend.subscribeLive(id, "1h", (e) => got.push(e));
    const last = v.time;
    backend.emitLive({ kind: "candle", time: last + H, open: 1, high: 2, low: 1, close: 2, volume: 1, closed: true });
    expect(got).toHaveLength(1);
    const st = await backend.replayState("1h", 0, 0);
    expect(st).toMatchObject({ cut: v.cut, caughtUpAt: v.cut });
    expect(st.trades[0]!.reason).toBe("unfinished");
  });

  it("stays finished on another timeframe and another update interval", async () => {
    const { c } = await started(2000, 40);
    await c.jumpToEnd();
    const at = c.view!.cut;
    await c.setTimeframe("15m");
    expect(c.view).toMatchObject({ tf: "15m", base: "15m", cut: at, caughtUpAt: at, atEnd: true });
    await c.step();
    expect(c.error).toBeNull();
    expect(c.view!.cut).toBe(at);
  });
});

describe("replay results panel", () => {
  it("remembers whether it is collapsed", async () => {
    const prefs = memorySettings();
    const { c } = await setup(2000, prefs);
    expect(c.resultsCollapsed).toBe(false);
    c.toggleResults();
    expect(c.resultsCollapsed).toBe(true);
    expect(prefs.get("replay.resultsCollapsed")).toBe(true);
    const again = await setup(2000, prefs);
    expect(again.c.resultsCollapsed).toBe(true);
  });

  it("keeps the size mode of the order ticket as a setting", async () => {
    const prefs = memorySettings();
    const { c } = await setup(2000, prefs);
    expect(c.qtyMode).toBe("qty");
    c.setQtyMode("quote");
    expect(prefs.get("replay.qtyMode")).toBe("quote");
    expect((await setup(2000, prefs)).c.qtyMode).toBe("quote");
  });

  it("works when the setting cannot be saved", async () => {
    const failing = new SettingsStore({ setSetting: () => Promise.reject(new Error("denied")) }, () => undefined);
    const { c } = await setup(2000, failing);
    expect(c.resultsCollapsed).toBe(false);
    c.toggleResults();
    expect(c.resultsCollapsed).toBe(true);
  });
});

describe("replay levels", () => {
  it("puts the stop 1.5 % away and the take at 2R", () => {
    expect(defaultLevels("long", 10_000)).toEqual({ stop: 9_850, take: 10_300 });
    expect(defaultLevels("short", 10_000)).toEqual({ stop: 10_150, take: 9_700 });
    expect(defaultLevels("long", 10)).toEqual({ stop: 9, take: 12 });
  });

  it("clamps levels against the close like the engine", () => {
    expect(clampLevel("long", "stop", 100, 150)).toBe(99);
    expect(clampLevel("long", "take", 100, 50)).toBe(101);
    expect(clampLevel("short", "stop", 100, 50)).toBe(101);
    expect(clampLevel("short", "take", 100, 150)).toBe(99);
    expect(clampLevel("long", "stop", 100, 80)).toBe(80);
  });
});

describe("default order size", () => {
  it("risks about 1 % of the balance to the stop, rounded down", () => {
    // 10 000.00 USDT, entry 77 000.00, stop 76 000.00, 5 quantity decimals: 0.1 BTC risks 100.00.
    expect(defaultQty(1_000_000, 7_700_000, 7_600_000, 5)).toBe(10_000);
    // A short mirrors it.
    expect(defaultQty(1_000_000, 7_700_000, 7_800_000, 5)).toBe(10_000);
    // 1 % of 10 000.00 over a 1 500.00 distance: 0.0666... BTC, down to whole ticks.
    expect(defaultQty(1_000_000, 10_000_000, 9_850_000, 5)).toBe(6_666);
  });

  it("is at least one tick, also with the stop at the entry", () => {
    expect(defaultQty(100, 7_700_000, 7_600_000, 0)).toBe(1);
    expect(defaultQty(1_000_000, 7_700_000, 7_700_000, 5)).toBe(1);
  });
});

describe("replay orders", () => {
  async function recording() {
    const s = await started();
    const sent: ReplayCommand[] = [];
    const send = s.backend.replayCommand.bind(s.backend);
    vi.spyOn(s.backend, "replayCommand").mockImplementation((cmd) => {
      sent.push(structuredClone(cmd));
      return send(cmd);
    });
    return { ...s, sent };
  }

  it("sends a market order with its stop and take and shows the position", async () => {
    const { c, sent, startTime } = await recording();
    const close = c.view!.close;
    await c.placeOrder({ side: "buy", type: "market", qty: 3, stop: close - 500, take: close + 1_000 });
    expect(c.error).toBeNull();
    expect(sent).toEqual([{ kind: "order", time: startTime + H, id: 0, side: "buy", type: "market", qty: 3, stop: close - 500, take: close + 1_000 }]);
    expect(c.view!.position).toMatchObject({ side: "long", qty: 3, avgEntry: close, stop: close - 500, take: close + 1_000 });
  });

  it("sends a limit with its price, then cancels and modifies pending orders by id", async () => {
    const { c, sent, startTime } = await recording();
    const close = c.view!.close;
    await c.placeOrder({ side: "buy", type: "limit", qty: 2, price: close - 3_000, stop: close - 4_000 });
    await c.placeOrder({ side: "buy", type: "limit", qty: 2, price: close - 3_500, stop: close - 4_000 });
    expect(c.error).toBeNull();
    expect(sent[0]).toEqual({ kind: "order", time: startTime + H, id: 0, side: "buy", type: "limit", qty: 2, price: close - 3_000, stop: close - 4_000 });
    const [a, b] = c.view!.orders;
    expect(a).toMatchObject({ side: "buy", qty: 2, price: close - 3_000 });
    await c.cancelOrder(a!.id);
    await c.modifyOrder(b!.id, { price: close - 3_200, qty: 1 });
    expect(sent.slice(2)).toEqual([
      { kind: "cancel", time: startTime + H, id: a!.id },
      { kind: "modify", time: startTime + H, id: b!.id, price: close - 3_200, qty: 1 },
    ]);
    expect(c.view!.orders).toEqual([expect.objectContaining({ id: b!.id, price: close - 3_200, qty: 1 })]);
  });

  it("protects the position: moves the stop, removes the take", async () => {
    const { c, sent, startTime } = await recording();
    const close = c.view!.close;
    await c.placeOrder({ side: "buy", type: "market", qty: 1, stop: close - 3_000, take: close + 3_000 });
    await c.protect({ stop: close - 2_000 });
    await c.protect({ take: null });
    expect(c.error).toBeNull();
    expect(sent.slice(1)).toEqual([
      { kind: "protect", time: startTime + H, stop: close - 2_000 },
      { kind: "protect", time: startTime + H, noTake: true },
    ]);
  });

  it("says which orders the session cancelled by itself, until dismissed", async () => {
    const { c } = await recording();
    const close = c.view!.close;
    await c.placeOrder({ side: "buy", type: "market", qty: 1, stop: close - 3_000 });
    await c.placeOrder({ side: "buy", type: "limit", qty: 1, price: close - 2_000 });
    expect(c.cancelNotice).toBeNull();
    const id = c.view!.orders[0]!.id;
    // The stop raised above the limit: the engine cancels it.
    await c.protect({ stop: close - 1_000 });
    expect(c.view!.orders).toEqual([]);
    expect(c.cancelNotice).toEqual({ orders: [{ id, side: "buy" }], reason: "below_stop" });
    // A later step that cancels nothing keeps it; × dismisses it.
    await c.step();
    expect(c.cancelNotice).not.toBeNull();
    c.dismissCancelNotice();
    expect(c.cancelNotice).toBeNull();
  });

  it("shows an engine refusal as the bar's message", async () => {
    const { c } = await recording();
    const close = c.view!.close;
    await c.placeOrder({ side: "buy", type: "market", qty: 1e12, stop: close - 500 });
    expect(c.error).toMatch(/^not enough funds: the order needs/);
    expect(c.view!.position).toBeNull();
  });

  it("sets the account until the first order, then says it is fixed", async () => {
    const { c, backend } = await started();
    const set = vi.spyOn(backend, "replaySetAccount");
    expect(c.accountLocked).toBe(false);
    await c.setAccount({ balance: 5_000_000, feePpm: 500 });
    expect(set).toHaveBeenCalledWith({ balance: 5_000_000, feePpm: 500 });
    expect(c.view!.account).toEqual({ balance: 5_000_000, feePpm: 500 });
    const close = c.view!.close;
    await c.placeOrder({ side: "buy", type: "limit", qty: 1, price: close - 3_000, stop: close - 4_000 });
    expect(c.accountLocked).toBe(true);
    await c.cancelOrder(c.view!.orders[0]!.id);
    // Cancelled by the user, so nothing of it is left in the state: still fixed.
    expect(c.accountLocked).toBe(true);
    await c.setAccount({ balance: 1_000_000, feePpm: 0 });
    expect(c.error).toBe("the balance and fee are fixed after the first order");
  });

  it("keeps the account locked after a saved session with an order is opened again", async () => {
    const { c, backend } = await started();
    const close = c.view!.close;
    await c.placeOrder({ side: "buy", type: "limit", qty: 1, price: close - 3_000, stop: close - 4_000 });
    await c.cancelOrder(c.view!.orders[0]!.id);
    await c.save();
    const text = backend.replayFile()!;
    await c.open(new TextEncoder().encode(text));
    expect(c.view!.accountLocked).toBe(true);
    expect(c.accountLocked).toBe(true);
  });

  it("applies an account set while picking once the replay starts", async () => {
    const { c, backend, page } = await setup();
    const set = vi.spyOn(backend, "replaySetAccount");
    c.pick();
    c.setStartAccount({ balance: 250_000, feePpm: 0 }, 2);
    expect(c.startAccount).toEqual({ balance: 250_000, feePpm: 0 });
    await c.start(id, "1h", page.time.at(-100)!);
    expect(set).toHaveBeenCalledWith({ balance: 250_000, feePpm: 0 });
    expect(c.view!.account).toEqual({ balance: 250_000, feePpm: 0 });
    // The money comes from the new account, not from the default one the engine started with.
    expect(c.view!.free).toBe(250_000);
    expect(c.view!.stats.balance).toBe(250_000);
  });

  it("opens the ticket for a side, prefilled with a limit price, and closes it", async () => {
    const { c } = await started();
    c.openTicket("buy");
    expect(c.ticket).toEqual({ side: "buy", price: null, n: 1 });
    c.openTicket("sell", 12_345);
    expect(c.ticket).toEqual({ side: "sell", price: 12_345, n: 2 });
    c.closeTicket();
    expect(c.ticket).toBeNull();
    c.openTicket("buy");
    await c.exit();
    expect(c.ticket).toBeNull();
  });

  it("stops Play when the ticket opens", async () => {
    vi.useFakeTimers();
    const { c } = await started();
    c.togglePlay();
    expect(c.playing).toBe(true);
    c.openTicket("buy");
    expect(c.playing).toBe(false);
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe("replay keys", () => {
  it("maps → Space and Shift+B/S/C while replaying, Esc while picking", () => {
    expect(replayKeyAction(key("ArrowRight"), "on")).toBe("step");
    expect(replayKeyAction(key("Space"), "on")).toBe("play");
    expect(replayKeyAction(key("KeyB", { shiftKey: true }), "on")).toBe("buy");
    expect(replayKeyAction(key("KeyS", { shiftKey: true }), "on")).toBe("sell");
    expect(replayKeyAction(key("KeyC", { shiftKey: true }), "on")).toBe("close");
    expect(replayKeyAction(key("Escape"), "picking")).toBe("cancel");
    expect(replayKeyAction(key("Escape"), "on")).toBeNull();
    expect(replayKeyAction(key("ArrowRight"), "off")).toBeNull();
    expect(replayKeyAction(key("Space"), "picking")).toBeNull();
  });

  it("leaves the drawing tools' Alt keys, ⌘ keys, typing and held keys alone", () => {
    expect(replayKeyAction(key("KeyB", { altKey: true }), "on")).toBeNull();
    expect(replayKeyAction(key("KeyS", { altKey: true, shiftKey: true }), "on")).toBeNull();
    expect(replayKeyAction(key("KeyB"), "on")).toBeNull();
    expect(replayKeyAction(key("ArrowRight", { metaKey: true }), "on")).toBeNull();
    expect(replayKeyAction(key("ArrowRight", { target: { tagName: "INPUT", type: "date" } }), "on")).toBeNull();
    expect(replayKeyAction(key("Space", { target: { tagName: "BUTTON" } }), "on")).toBeNull();
    expect(replayKeyAction(key("Space", { repeat: true }), "on")).toBeNull();
    expect(replayKeyAction(key("ArrowRight", { repeat: true }), "on")).toBe("step");
  });
});

describe("refused replay files", () => {
  it("sorts the engine's words into what the user is told", () => {
    expect(replayFileProblem("not a replay file: expected value at line 1 column 1")).toBe("notFile");
    expect(replayFileProblem("not a replay file: missing field `version`")).toBe("notFile");
    expect(replayFileProblem("replay file version 4 is not supported (this app reads versions 1 to 3)")).toBe("version");
    expect(replayFileProblem("the replay file is 40 MiB; the limit is 32 MiB")).toBe("tooLarge");
    expect(replayFileProblem("the candles do not match the file's sha256")).toBe("damaged");
    expect(replayFileProblem("command 2: no open trade to close")).toBe("damaged");
  });

  it("keeps the open replay, says why, and forgets it on dismiss or the next file", async () => {
    const { c } = await started();
    await buy(c);
    await c.open(new TextEncoder().encode("{}"));
    expect(c.fileError).toEqual({ kind: "notFile", detail: "not a replay file: missing field `version`" });
    expect(c.error).toBeNull();
    expect(c.phase).toBe("on");
    expect(c.view!.trades).toHaveLength(1);
    c.dismissFileError();
    expect(c.fileError).toBeNull();
    await c.open(new TextEncoder().encode('{"version": 9}'));
    expect(c.fileError?.kind).toBe("version");
  });
});

describe("watching an agent's session", () => {
  /** A controller following a mock agent session that started 300 bars before the newest one. */
  async function following(candles = 2000) {
    const s = await setup(candles);
    /** While set, events are lost on the way, as on a lagged receiver. */
    const lost = { on: false };
    const stop = s.backend.onAgentSession((e) => lost.on || s.c.agentEvent(e));
    const switched: string[] = [];
    s.c.onSwitch((to, tf) => switched.push(`${to.symbol} ${tf}`));
    const agentId = s.backend.agent.begin({ back: 300 });
    s.c.pick();
    await vi.waitFor(() => expect(s.c.agentSessions.map((a) => a.id)).toEqual([agentId]));
    await s.c.follow(agentId);
    return { ...s, agentId, stop, switched, lost };
  }

  /** Waits until the controller has drawn the agent's cut; a follow plays it at 5 bars a second. */
  async function settled(c: ReplayController, cut: () => number) {
    await vi.waitFor(() => expect(c.view!.cut).toBe(cut()), { timeout: 3000 });
  }

  it("lists only the active sessions, read when picking begins", async () => {
    const { backend, c } = await setup();
    backend.agent.begin({ id: "old" });
    backend.agent.end();
    backend.agent.begin({ id: "new", symbol: "ETHUSDT" });
    const list = vi.spyOn(backend, "agentSessions");
    expect(c.agentSessions).toEqual([]);
    c.pick();
    await vi.waitFor(() => expect(c.agentSessions.map((a) => a.id)).toEqual(["new"]));
    expect(c.agentSessions[0]).toMatchObject({ symbol: "ETHUSDT", base: "1h", active: true });
    expect(list).toHaveBeenCalledTimes(1);
  });

  it("follows the agent's pair at its cut, with the label's pair and base", async () => {
    const { c, feed, agentId, switched } = await following();
    expect(switched).toEqual(["BTCUSDT 1h"]);
    expect(c.phase).toBe("on");
    expect(c.following).toEqual({ id: agentId, symbol: "BTCUSDT", base: "1h" });
    // A follow plays the agent's moves at 5 bars a second, not as jumps.
    expect(c.followSpeed).toBe(5);
    expect(c.agentStatus).toBeNull();
    expect(feed.shows).toBe(1);
    expect(c.readOnly).toBe(true);
  });

  it("follow_is_read_only", async () => {
    const { c, backend } = await following();
    const calls = [
      vi.spyOn(backend, "replayStep"),
      vi.spyOn(backend, "replayCommand"),
      vi.spyOn(backend, "replaySetBase"),
    ];
    const cut = c.view!.cut;
    c.play();
    expect(c.playing).toBe(false);
    await Promise.all([c.step(), c.jumpToEnd(), buy(c), sell(c), c.closeTrade(), edit(c, 1, 2), c.setBase("4h"), c.selectBar()]);
    for (const call of calls) expect(call).not.toHaveBeenCalled();
    expect(c.phase).toBe("on");
    expect(c.view!.cut).toBe(cut);
    expect(c.error).toBeNull();
    // The trade and step keys do nothing while following.
    for (const k of [key("ArrowRight"), key("Space"), key("KeyB", { shiftKey: true }), key("KeyS", { shiftKey: true }), key("KeyC", { shiftKey: true })]) {
      expect(replayKeyAction(k, "on", true)).toBeNull();
      expect(replayKeyAction(k, "on")).not.toBeNull();
    }
  });

  it("changed_redraws_from_replay_state", async () => {
    const { c, backend, shown, feed } = await following();
    const state = vi.spyOn(backend, "replayState");
    const before = shown.length;
    const cursor = c.view!.current + 1;
    backend.agent.step(5);
    await vi.waitFor(() => expect(shown).toHaveLength(before + 5));
    // Only the bars after the ones shown, as after a manual step; no new show.
    expect(state).toHaveBeenCalledWith("1h", cursor, 0);
    expect(feed.shows).toBe(1);
    const cut = (await backend.agentSessions())[0]!.cut;
    expect(c.view!.cut).toBe(cut);

    // The agent's long is drawn from the engine's trades, then closed: the results count it.
    const close = c.view!.close;
    backend.agent.open("long", close - 100, close + 1_000_000);
    await vi.waitFor(() => expect(c.view!.open).not.toBeNull());
    expect(c.view!.open).toMatchObject({ side: "long", entryPrice: close, reason: "open" });
    backend.agent.step(2);
    backend.agent.close();
    await vi.waitFor(() => expect(c.view!.stats.count).toBe(1));
    expect(c.view!.open).toBeNull();
    expect(c.view!.trades).toHaveLength(1);
  });

  it("speed_picker_calls_replay_follow_speed", async () => {
    vi.useFakeTimers();
    const { c, backend, shown } = await following();
    const speed = vi.spyOn(backend, "replayFollowSpeed");
    await c.setFollowSpeed(5);
    expect(speed).toHaveBeenLastCalledWith(5);
    expect(c.followSpeed).toBe(5);
    // Five bars a second: the engine (here the mock) paces, the UI only redraws.
    const before = shown.length;
    backend.agent.step(10);
    await vi.advanceTimersByTimeAsync(1);
    expect(shown.length).toBe(before + 1);
    await vi.advanceTimersByTimeAsync(1000);
    expect(shown.length).toBe(before + 6);
    // Live jumps to the agent's cut.
    await c.setFollowSpeed(null);
    expect(speed).toHaveBeenLastCalledWith(null);
    expect(c.followSpeed).toBeNull();
    await vi.advanceTimersByTimeAsync(1);
    expect(shown.length).toBe(before + 10);
    // Nothing is sent without a watched or reviewed session.
    await c.disconnect();
    await c.requestExit();
    speed.mockClear();
    await c.setFollowSpeed(2);
    expect(speed).not.toHaveBeenCalled();
  });

  it("failed_keeps_the_last_state", async () => {
    const { c, backend } = await following();
    backend.agent.step(3);
    const cut = (await backend.agentSessions())[0]!.cut;
    await settled(c, () => cut);
    const view = c.view;
    backend.agent.corrupt();
    expect(c.agentStatus).toEqual({ kind: "failed", message: "cannot show the agent's session: its candles differ from this cache" });
    expect(c.view).toBe(view);
    expect(c.view!.cut).toBe(cut);
    // The next good row clears it.
    backend.agent.step(1);
    await vi.waitFor(() => expect(c.view!.cut).toBeGreaterThan(cut));
    expect(c.agentStatus).toBeNull();
  });

  it("says when the agent ended or went quiet; a change clears only the quiet", async () => {
    const { c, backend } = await following();
    backend.agent.stale();
    expect(c.agentStatus).toEqual({ kind: "stale" });
    backend.agent.step(1);
    await vi.waitFor(() => expect(c.agentStatus).toBeNull());
    backend.agent.end();
    expect(c.agentStatus).toEqual({ kind: "ended" });
    await vi.waitFor(() => expect(c.view!.atEnd).toBe(true));
    expect(c.agentStatus).toEqual({ kind: "ended" });
    expect(c.phase).toBe("on");
  });

  it("a timeframe below the base is refused without asking the engine, and the next agent event clears it", async () => {
    const { c, backend } = await following();
    const switched: string[] = [];
    c.onSwitch((_, tf) => switched.push(tf));
    await c.setTimeframe("4h");
    expect(c.view!.tf).toBe("4h");
    const rebase = vi.spyOn(backend, "replaySetBase");
    const state = vi.spyOn(backend, "replayState");
    await c.setTimeframe("15m");
    expect(rebase).not.toHaveBeenCalled();
    expect(state).not.toHaveBeenCalled();
    expect(c.notice).toEqual({ kind: "lowerTf", base: "1h", review: false });
    expect(c.error).toBeNull();
    expect(switched).toEqual(["4h"]);
    // The chart going back to 4h keeps the message.
    await c.setTimeframe("4h");
    expect(c.notice).not.toBeNull();
    expect(c.view!.tf).toBe("4h");
    backend.agent.step(1);
    expect(c.notice).toBeNull();
  });

  it("an agent event replaces a replay error, and disconnect clears the notice", async () => {
    const { c, backend } = await following();
    vi.spyOn(backend, "replaySave").mockRejectedValueOnce({ code: "other", message: "disk full" });
    await c.save();
    expect(c.error).toBe("disk full");
    backend.agent.stale();
    expect(c.error).toBeNull();
    expect(c.agentStatus).toEqual({ kind: "stale" });
    await c.setTimeframe("15m");
    expect(c.notice).not.toBeNull();
    await c.disconnect();
    expect(c.notice).toBeNull();
  });

  it("asks before a pair switch or the Replay button stops watching; cancel keeps watching", async () => {
    const { c } = await following();
    let switched = 0;
    c.requestSwitch(() => switched++);
    expect(c.confirming).toBe("stopWatching");
    expect(switched).toBe(0);
    c.cancelConfirm();
    expect(c.confirming).toBeNull();
    expect(c.following).not.toBeNull();
    c.requestSwitch(() => switched++);
    await c.confirm();
    expect(switched).toBe(1);

    await c.requestExit();
    expect(c.confirming).toBe("stopWatching");
    expect(c.phase).toBe("on");
    await c.confirm();
    expect(c.phase).toBe("off");
    expect(c.following).toBeNull();
  });

  it("knows from the engine how many bars it is behind the agent", async () => {
    vi.useFakeTimers();
    const { c, backend } = await following();
    expect(c.behind).toBe(0);
    await c.setFollowSpeed(1);
    backend.agent.step(5);
    await vi.advanceTimersByTimeAsync(1);
    expect(c.behind).toBe(4);
    await vi.advanceTimersByTimeAsync(2000);
    expect(c.behind).toBe(2);
    await c.setFollowSpeed(null);
    await vi.advanceTimersByTimeAsync(1);
    expect(c.behind).toBe(0);
  });

  it("reads the sessions again every 5 s only while picking, and a read keeps the list until it answers", async () => {
    vi.useFakeTimers();
    const { c, backend } = await setup();
    const list = vi.spyOn(backend, "agentSessions");
    expect(c.pollAgentSessions()).toBeTypeOf("function");
    expect(vi.getTimerCount()).toBe(0);
    c.pick();
    c.pollAgentSessions();
    expect(vi.getTimerCount()).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(list).toHaveBeenCalledTimes(1);
    expect(c.agentSessions).toEqual([]);
    // An agent starts after Replay was pressed: the next read offers it.
    backend.agent.begin({ id: "late" });
    await vi.advanceTimersByTimeAsync(AGENT_SESSIONS_EVERY_MS);
    expect(list).toHaveBeenCalledTimes(2);
    expect(c.agentSessions.map((a) => a.id)).toEqual(["late"]);
    // A refresh (the list opening) keeps the rows shown until its answer.
    c.readAgentSessions();
    expect(c.agentSessions.map((a) => a.id)).toEqual(["late"]);
    // Picking ends: the timer goes with it.
    c.cancelPick();
    expect(vi.getTimerCount()).toBe(0);
    await vi.advanceTimersByTimeAsync(3 * AGENT_SESSIONS_EVERY_MS);
    expect(list).toHaveBeenCalledTimes(3);
    // The returned stop clears it too.
    c.pick();
    const stop = c.pollAgentSessions();
    expect(vi.getTimerCount()).toBe(1);
    stop();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("an ended session shown to its end is at its end, and its status stays", async () => {
    const { c, backend } = await following();
    backend.agent.step(2);
    backend.agent.end();
    await vi.waitFor(() => expect(c.view!.atEnd).toBe(true));
    expect(c.agentStatus).toEqual({ kind: "ended" });
    expect(c.behind).toBe(0);
  });

  it("disconnect leaves the agent's session in review at its last cut: never stepped or traded, saved and exited", async () => {
    const { c, backend, feed } = await following();
    backend.agent.step(2);
    const cut = (await backend.agentSessions())[0]!.cut;
    await settled(c, () => cut);
    const unfollow = vi.spyOn(backend, "replayUnfollow");
    await c.disconnect();
    expect(unfollow).toHaveBeenCalledTimes(1);
    expect(c.following).toBeNull();
    expect(c.review).toEqual({ symbol: "BTCUSDT", base: "1h", agent: true, unsaved: false });
    expect(c.readOnly).toBe(true);
    expect(c.status).toMatchObject({ paused: true, reviewing: true, atTarget: true, behind: 0 });
    expect(c.phase).toBe("on");
    expect(c.view!.cut).toBe(cut);
    // The agent's later steps no longer reach it, and nothing here steps or trades it.
    const calls = [vi.spyOn(backend, "replayStep"), vi.spyOn(backend, "replayCommand")];
    backend.agent.step(3);
    await c.step();
    await buy(c);
    for (const call of calls) expect(call).not.toHaveBeenCalled();
    expect(c.view!.cut).toBe(cut);
    // "Close review" is not for an agent's session.
    await c.closeReview();
    expect(unfollow).toHaveBeenCalledTimes(1);
    await c.save();
    expect(backend.replayFile()).not.toBeNull();
    await c.requestExit();
    expect(c.phase).toBe("off");
    expect(feed.reloads).toBe(1);
  });

  it("an event sent before the follow was set up still ends in the newest state", async () => {
    const { backend, c } = await setup();
    backend.onAgentSession((e) => c.agentEvent(e));
    const id = backend.agent.begin({ back: 300 });
    const real = backend.replayFollow.bind(backend);
    vi.spyOn(backend, "replayFollow").mockImplementation(async (...args) => {
      const st = await real(...args);
      // The agent moves while the answer is on its way: its `changed` reaches no follower yet.
      backend.agent.step(4);
      return st;
    });
    c.pick();
    await c.follow(id);
    const cut = (await backend.agentSessions())[0]!.cut;
    await settled(c, () => cut);
  });

  it("ended and stale catch up with a change missed before them", async () => {
    const { c, backend, lost } = await following();
    // A `changed` lost on the way: the agent moved, the controller heard nothing.
    lost.on = true;
    backend.agent.step(2);
    lost.on = false;
    const cut = (await backend.agentSessions())[0]!.cut;
    expect(c.view!.cut).toBeLessThan(cut);
    backend.agent.stale();
    await settled(c, () => cut);
    // Sent once the shown cut has caught up, so no paced move clears it.
    await vi.waitFor(() => expect(c.agentStatus).toEqual({ kind: "stale" }));
    expect(c.view!.cut).toBe(cut);
  });

  it("a failed event without a message keeps an empty message for the banner's own words", async () => {
    const { c } = await following();
    c.agentEvent({ kind: "failed" });
    expect(c.agentStatus).toEqual({ kind: "failed", message: "" });
  });

  it("a refused follow stays picking with the engine's message", async () => {
    const { c, backend } = await setup();
    const id = backend.agent.begin();
    backend.agent.corrupt();
    c.pick();
    await c.follow(id);
    expect(c.phase).toBe("picking");
    expect(c.following).toBeNull();
    expect(c.error).toBe("cannot show the agent's session: its candles differ from this cache");
  });
});

describe("a replay's marks", () => {
  async function watching() {
    const backend = createMockBackend({ candles: 2000 });
    const c = new ReplayController(backend, () => undefined);
    backend.onAgentSession((e) => c.agentEvent(e));
    const id = backend.agent.begin({ back: 300 });
    c.pick();
    await c.follow(id);
    await c.setFollowSpeed(null);
    return { backend, c };
  }

  it("reads the marks only when their version changed, and derives the note line from them", async () => {
    const { backend, c } = await watching();
    const read = vi.spyOn(backend, "replayMarks");
    expect(c.marks).toEqual({ drawings: [], notes: [], indicators: [] });
    expect(c.noteLine).toBeNull();
    backend.agent.step(3);
    await vi.waitFor(() => expect(c.behind).toBe(0));
    await vi.waitFor(() => expect(c.view!.current).toBeGreaterThan(0));
    expect(read).not.toHaveBeenCalled();
    backend.agent.draw({ shape: "level", p: 10_000 }, "support");
    await vi.waitFor(() => expect(c.marks?.drawings.map((d) => d.id)).toEqual(["d1"]));
    expect(read).toHaveBeenCalledTimes(1);
    backend.agent.note("first");
    backend.agent.step(2);
    backend.agent.note("second, newer");
    await vi.waitFor(() => expect(c.noteLine?.text).toBe("second, newer"));
    expect(c.noteLine!.time).toBe(c.view!.cut);
    const reads = read.mock.calls.length;
    backend.agent.step(1);
    await vi.waitFor(() => expect(c.view!.cut).toBe(c.noteLine!.time + 3_600_000));
    expect(read.mock.calls.length).toBe(reads);
    expect(c.noteLine!.text).toBe("second, newer");
  });

  it("switches the results between trades and notes only when there are notes", async () => {
    const { backend, c } = await watching();
    c.setResultsTab("notes");
    expect(c.shownTab).toBe("trades");
    backend.agent.note("why I wait");
    await vi.waitFor(() => expect(c.marks?.notes).toHaveLength(1));
    c.setResultsTab("trades");
    expect(c.shownTab).toBe("trades");
    c.setResultsTab("notes");
    expect(c.shownTab).toBe("notes");
    await c.disconnect();
    await c.requestExit();
    expect(c.marks).toBeNull();
    expect(c.resultsTab).toBeNull();
    expect(c.shownTab).toBe("trades");
  });

  it("says it is waiting for the agent only when it shows everything and the agent goes on", async () => {
    vi.useFakeTimers();
    const { backend, c } = await watching();
    expect(c.waiting).toBe(true);
    await c.setFollowSpeed(1);
    backend.agent.step(5);
    await vi.advanceTimersByTimeAsync(1);
    expect(c.behind).toBeGreaterThan(0);
    expect(c.waiting).toBe(false);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(c.behind).toBe(0);
    expect(c.waiting).toBe(true);
    backend.agent.corrupt();
    expect(c.waiting).toBe(false);
    backend.agent.step(1);
    await vi.advanceTimersByTimeAsync(2_000);
    expect(c.waiting).toBe(true);
    backend.agent.end();
    await vi.advanceTimersByTimeAsync(1);
    expect(c.waiting).toBe(false);
    await c.disconnect();
    expect(c.waiting).toBe(false);
  });

  it("holds a paced follow 2 s on a note's bar", async () => {
    vi.useFakeTimers();
    const { backend, c } = await watching();
    await c.setFollowSpeed(1);
    const start = c.view!.cut;
    backend.agent.step(1);
    backend.agent.step(1);
    backend.agent.note("look here");
    backend.agent.step(3);
    await vi.advanceTimersByTimeAsync(1);
    expect(c.view!.cut).toBe(start + H);
    expect(c.noteLine).toBeNull();
    // The note's bar comes a second later, with its note; the next one 2 s after that.
    await vi.advanceTimersByTimeAsync(1_000);
    expect(c.view!.cut).toBe(start + 2 * H);
    expect(c.noteLine?.text).toBe("look here");
    await vi.advanceTimersByTimeAsync(1_900);
    expect(c.view!.cut).toBe(start + 2 * H);
    await vi.advanceTimersByTimeAsync(200);
    expect(c.view!.cut).toBe(start + 3 * H);
  });
});

describe("a replay's marks across sessions", () => {
  it("holds the version read with the marks, and drops them at once when a file opens over the session", async () => {
    const backend = createMockBackend({ candles: 2000 });
    const c = new ReplayController(backend, () => undefined);
    backend.onAgentSession((e) => c.agentEvent(e));
    const id = backend.agent.begin({ back: 300 });
    backend.agent.note("before the file");
    c.pick();
    await c.follow(id);
    await c.setFollowSpeed(null);
    expect(c.marks?.notes).toHaveLength(1);
    // The marks come with their own version: a state at that version reads nothing more.
    const read = vi.spyOn(backend, "replayMarks");
    const real = backend.replayState.bind(backend);
    const state = vi.spyOn(backend, "replayState");
    backend.agent.step(1);
    await vi.waitFor(() => expect(state).toHaveBeenCalled());
    await c.setTimeframe("4h");
    expect(read).not.toHaveBeenCalled();
    state.mockImplementation(real);

    // A file without marks: the old note must not show while the new state is on its way.
    const other = createMockBackend({ candles: 2000 });
    const page = await other.getCandles({ source: "mock", symbol: "BTCUSDT" }, "1h");
    await other.replayStart({ source: "mock", symbol: "BTCUSDT" }, "1h", page.time.at(-50)!);
    await other.replaySave();
    const text = other.replayFile()!;
    let shownMarks: unknown = "never";
    const feed = { show: () => (shownMarks = c.marks), append: () => undefined, follow: () => undefined, reload: () => undefined };
    c.attach(feed);
    await c.disconnect();
    await c.open(new TextEncoder().encode(text));
    expect(shownMarks).toBeNull();
    expect(c.marks).toEqual({ drawings: [], notes: [], indicators: [] });
    expect(c.noteLine).toBeNull();
  });
});

describe("the results panel with an agent's notes", () => {
  async function watched() {
    const backend = createMockBackend({ candles: 2000 });
    const c = new ReplayController(backend, () => undefined);
    backend.onAgentSession((e) => c.agentEvent(e));
    const id = backend.agent.begin({ back: 300 });
    c.pick();
    await c.follow(id);
    await c.setFollowSpeed(null);
    return { backend, c };
  }

  it("decides the default list once, when the session opens, and then only the user changes it", async () => {
    // Opened with notes and no trades: Notes, and it stays when a trade comes.
    const backend = createMockBackend({ candles: 2000 });
    const c = new ReplayController(backend, () => undefined);
    backend.onAgentSession((e) => c.agentEvent(e));
    const id = backend.agent.begin({ back: 300 });
    backend.agent.note("why I wait");
    c.pick();
    await c.follow(id);
    await c.setFollowSpeed(null);
    await vi.waitFor(() => expect(c.marks?.notes).toHaveLength(1));
    expect(c.shownTab).toBe("notes");
    const close = c.view!.close;
    backend.agent.open("long", close - 100, close + 100_000);
    backend.agent.step(1);
    backend.agent.close();
    await vi.waitFor(() => expect(c.view!.trades).toHaveLength(1));
    expect(c.shownTab).toBe("notes");
    c.setResultsTab("trades");
    expect(c.shownTab).toBe("trades");
    // Opened without notes: Trades, also once a note comes.
    const { backend: b2, c: c2 } = await watched();
    b2.agent.note("later");
    await vi.waitFor(() => expect(c2.marks?.notes).toHaveLength(1));
    expect(c2.shownTab).toBe("trades");
  });

  it("holds the picked note until another is picked, the list is left or the panel folds", async () => {
    const { backend, c } = await watched();
    backend.agent.note("first");
    backend.agent.step(1);
    backend.agent.note("second");
    await vi.waitFor(() => expect(c.marks?.notes).toHaveLength(2));
    const [a, b] = c.marks!.notes;
    c.focusNote(a!.time);
    expect(c.focusedNote).toBe(a!.time);
    c.focusNote(b!.time);
    expect(c.focusedNote).toBe(b!.time);
    c.setResultsTab("trades");
    expect(c.focusedNote).toBeNull();
    c.setResultsTab("notes");
    c.focusNote(a!.time);
    if (c.resultsCollapsed) c.toggleResults();
    c.toggleResults();
    expect(c.focusedNote).toBeNull();
  });
});

describe("reviewing a session", () => {
  // Real time here: an earlier describe can leave fake timers on.
  beforeEach(() => {
    vi.useRealTimers();
  });

  async function watchingAt(speed: FollowSpeed = null) {
    const backend = createMockBackend({ candles: 2000 });
    const c = new ReplayController(backend, () => undefined);
    backend.onAgentSession((e) => c.agentEvent(e));
    const id = backend.agent.begin({ back: 300 });
    c.pick();
    await c.follow(id);
    await c.setFollowSpeed(speed);
    return { backend, c };
  }

  it("sends each control to the engine and takes its state and status back", async () => {
    const { backend, c } = await watchingAt();
    backend.agent.step(5);
    const cut = (await backend.agentSessions())[0]!.cut;
    await vi.waitFor(() => expect(c.view!.cut).toBe(cut));
    await vi.waitFor(() => expect(c.status?.atTarget).toBe(true));
    const pause = vi.spyOn(backend, "replayFollowPause");
    const step = vi.spyOn(backend, "replayFollowStep");
    const seek = vi.spyOn(backend, "replayFollowSeek");
    await c.watchTogglePlay();
    expect(pause).toHaveBeenLastCalledWith(true);
    await vi.waitFor(() => expect(c.status?.paused).toBe(true));
    // Paused at the newest: play is off until the agent goes on.
    await c.watchTogglePlay();
    expect(pause).toHaveBeenCalledTimes(1);
    await c.watchStep(false);
    expect(step).toHaveBeenLastCalledWith(false);
    await vi.waitFor(() => expect(c.view!.cut).toBe(cut - H));
    expect(c.status).toMatchObject({ paused: true, behind: 1, atTarget: false });
    // Forward at the newest is off.
    await c.watchStep(true);
    await vi.waitFor(() => expect(c.view!.cut).toBe(cut));
    await c.watchStep(true);
    expect(step).toHaveBeenCalledTimes(2);
    await c.watchSeek(cut - 3 * H);
    expect(seek).toHaveBeenLastCalledWith(cut - 3 * H);
    await vi.waitFor(() => expect(c.view!.cut).toBe(cut - 3 * H));
    // The agent goes on while paused: the lag grows, the shown bar stays.
    backend.agent.step(4);
    await vi.waitFor(() => expect(c.behind).toBe(7));
    expect(c.view!.cut).toBe(cut - 3 * H);
    expect(c.pastStrip).toEqual({ time: cut - 3 * H, behind: 7, review: false });
    await c.watchToNewest();
    await vi.waitFor(() => expect(c.status).toMatchObject({ paused: false, atTarget: true }));
    // The strip stays (its words change), so nothing moves as bars come.
    expect(c.pastStrip).toEqual({ time: cut + 4 * H, behind: 0, review: false });
    expect(c.followSpeed).toBeNull();
  });

  it("goes live at once and then plays on at the speed picked", async () => {
    const { backend, c } = await watchingAt(5);
    backend.agent.step(3);
    await vi.waitFor(() => expect(c.status?.atTarget).toBe(true));
    await c.watchTogglePlay();
    backend.agent.step(6);
    await vi.waitFor(() => expect(c.behind).toBeGreaterThan(0));
    const speed = vi.spyOn(backend, "replayFollowSpeed");
    await c.watchToNewest();
    expect(speed).toHaveBeenNthCalledWith(1, null);
    // The picker keeps the chosen speed; the engine gets it back once the view is at the newest.
    expect(c.followSpeed).toBe(5);
    await vi.waitFor(() => expect(speed).toHaveBeenLastCalledWith(5));
    expect(c.status).toMatchObject({ paused: false, atTarget: true });
  });

  it("a speed picked, or a pause, before Go live reaches the newest bar is not overwritten", async () => {
    const { backend, c } = await watchingAt(5);
    backend.agent.step(3);
    await vi.waitFor(() => expect(c.status?.atTarget).toBe(true));
    await c.watchTogglePlay();
    backend.agent.step(6);
    await vi.waitFor(() => expect(c.behind).toBeGreaterThan(0));
    const speed = vi.spyOn(backend, "replayFollowSpeed");
    // Hold the status at "not there yet" so the restore stays pending.
    const status = vi.spyOn(backend, "replayFollowStatus");
    status.mockImplementation(async () => ({ behind: 3, paused: false, reviewing: false, atStart: false, atTarget: false }));
    await c.watchToNewest();
    const newest = async () => (await backend.agentSessions())[0]!.cut;
    await vi.waitFor(async () => expect(c.view!.cut).toBe(await newest()));
    await c.setFollowSpeed(2);
    status.mockRestore();
    // The next news reads the real status: at the newest now, where a pending restore would go out.
    backend.agent.step(1);
    await vi.waitFor(() => expect(c.status?.atTarget).toBe(true));
    await new Promise((r) => setTimeout(r, 50));
    expect(speed.mock.calls).toEqual([[null], [2]]);
    expect(c.followSpeed).toBe(2);

    // A pause in that window sends the picked pace back at once, and nothing later overwrites it.
    await c.watchTogglePlay();
    backend.agent.step(4);
    await vi.waitFor(() => expect(c.behind).toBeGreaterThan(0));
    speed.mockClear();
    const held = vi.spyOn(backend, "replayFollowStatus");
    held.mockImplementation(async () => ({ behind: 3, paused: false, reviewing: false, atStart: false, atTarget: false }));
    await c.watchToNewest();
    await vi.waitFor(async () => expect(c.view!.cut).toBe(await newest()));
    await c.watchStep(false);
    held.mockRestore();
    backend.agent.step(1);
    await vi.waitFor(() => expect(c.status?.paused).toBe(true));
    await new Promise((r) => setTimeout(r, 50));
    expect(speed.mock.calls).toEqual([[null], [2]]);
  });

  it("a held key drops steps while one is on the way, and stops quietly at the start", async () => {
    const { backend, c } = await watchingAt();
    backend.agent.step(3);
    await vi.waitFor(() => expect(c.status?.atTarget).toBe(true));
    await c.disconnect();
    await vi.waitFor(() => expect(c.review).not.toBeNull());
    const start = c.view!.cut - 3 * H;
    await c.watchSeek(start + 3 * H);
    const step = vi.spyOn(backend, "replayFollowStep");
    // A burst without waiting: only the first goes.
    await Promise.all([c.watchStep(false), c.watchStep(false), c.watchStep(false)]);
    expect(step).toHaveBeenCalledTimes(1);
    // Held: twenty repeats, three bars from the start of what was shown.
    for (let i = 0; i < 20; i++) await c.watchStep(false);
    expect(c.error).toBeNull();
    expect(c.status?.atStart).toBe(true);
    expect(c.view!.cut).toBeLessThanOrEqual(start);
  });

  it("toggles play on each press, reading the state when it runs", async () => {
    const { backend, c } = await watchingAt();
    backend.agent.step(3);
    await vi.waitFor(() => expect(c.status?.atTarget).toBe(true));
    await c.watchStep(false);
    await vi.waitFor(() => expect(c.status?.paused).toBe(true));
    const pause = vi.spyOn(backend, "replayFollowPause");
    await Promise.all([c.watchTogglePlay(), c.watchTogglePlay()]);
    expect(pause.mock.calls).toEqual([[false], [true]]);
    expect(c.status?.paused).toBe(true);
  });

  it("seeks to a note's moment: the marks and trades are those of that cut", async () => {
    const { backend, c } = await watchingAt();
    backend.agent.step(2);
    backend.agent.note("here");
    backend.agent.step(2);
    backend.agent.draw({ shape: "level", p: 10_000 }, "later");
    await vi.waitFor(() => expect(c.marks?.drawings).toHaveLength(1));
    const note = c.marks!.notes[0]!;
    await c.seekToNote(note.time);
    await vi.waitFor(() => expect(c.view!.cut).toBe(note.time));
    await vi.waitFor(() => expect(c.marks?.drawings).toHaveLength(0));
    expect(c.focusedNote).toBe(note.time);
    expect(c.noteLine?.text).toBe("here");
  });

  it("reviews an opened file from its start and closes the review back to the whole file", async () => {
    const backend = createMockBackend({ candles: 2000 });
    const page = await backend.getCandles({ source: "mock", symbol: "BTCUSDT" }, "1h");
    await backend.replayStart({ source: "mock", symbol: "BTCUSDT" }, "1h", page.time.at(-20)!);
    await backend.replayStep(4);
    await backend.replaySave();
    const text = backend.replayFile()!;
    await backend.replayExit();
    const c = new ReplayController(backend, () => undefined);
    backend.onAgentSession((e) => c.agentEvent(e));
    await c.open(new TextEncoder().encode(text));
    const end = c.view!.cut;
    expect(c.view!.atEnd).toBe(true);
    await c.reviewFromStart();
    expect(c.review).toEqual({ symbol: "BTCUSDT", base: "1h", agent: false, unsaved: false });
    expect(c.status).toMatchObject({ paused: true, reviewing: true, atStart: true, behind: 4 });
    expect(c.view!.cut).toBe(end - 4 * H);
    expect(c.pastStrip).toEqual({ time: end - 4 * H, behind: 4, review: true });
    expect(c.newestIsLive).toBe(false);
    // Back at the start: step back is off.
    const step = vi.spyOn(backend, "replayFollowStep");
    await c.watchStep(false);
    expect(step).not.toHaveBeenCalled();
    await c.closeReview();
    expect(c.review).toBeNull();
    expect(c.view!.cut).toBe(end);
    expect(c.readOnly).toBe(false);
    // A file has nothing unsaved: leaving its review asks nothing.
    await c.reviewFromStart();
    await c.requestExit();
    expect(c.confirming).toBeNull();
    expect(c.phase).toBe("off");
  });

  it("a review takes no news of an agent, and leaving it asks nothing", async () => {
    const { backend, c } = await watchingAt();
    await c.disconnect();
    backend.agent.stale();
    backend.agent.end();
    expect(c.agentStatus).toBeNull();
    await c.requestExit();
    expect(c.confirming).toBeNull();
    expect(c.phase).toBe("off");
  });

  it("leaving a review of your own session asks while its trades are not saved", async () => {
    const { c } = await started(2000, 3);
    await buy(c);
    await c.step();
    await c.step();
    expect(c.reviewable).toBe(true);
    await c.reviewFromStart();
    expect(c.review?.unsaved).toBe(true);
    await c.requestExit();
    expect(c.confirming).toBe("exit");
    c.cancelConfirm();
    await c.save();
    await c.requestExit();
    expect(c.confirming).toBeNull();
    expect(c.phase).toBe("off");
  });

  it("has keys of its own: Space, ← and →, End", () => {
    expect(watchKeyAction(key("Space"))).toBe("play");
    expect(watchKeyAction(key("ArrowLeft"))).toBe("back");
    expect(watchKeyAction(key("ArrowRight"))).toBe("forward");
    expect(watchKeyAction(key("End"))).toBe("end");
    expect(watchKeyAction(key("KeyB", { shiftKey: true }))).toBeNull();
    expect(watchKeyAction(key("ArrowRight", { metaKey: true }))).toBeNull();
    expect(watchKeyAction(key("Space", { target: { tagName: "BUTTON" } }))).toBeNull();
  });
});
