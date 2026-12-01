import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import fixture from "../../../../crates/core/tests/fixtures/replay.json";
import type { ReplayState } from "../backend/types";
import type { ReplayController } from "../state/replay";
import { ReplayStats } from "./ReplayStats";

const ladder = fixture.cases.find((c) => c.name.startsWith("orders: the owner's ladder"))!;
const expectLadder = ladder.expect as unknown as { trades: ReplayState["trades"]; stats: ReplayState["stats"] };

/** The ladder's closed trade and statistics, as the engine fixture has them, in a controller the panel reads. */
function controller(open: ReplayState["trades"][number] | null = null): ReplayController {
  const view = {
    instrument: { id: { source: "mock", symbol: "BTCUSDT" }, base: "BTC", quote: "USDT", priceScale: 0, qtyScale: 3 },
    trades: expectLadder.trades,
    stats: expectLadder.stats,
    account: { balance: 100_000, feePpm: 0 },
    open,
  };
  return {
    view,
    marks: null,
    shownTab: "trades",
    resultsCollapsed: false,
    accountLocked: true,
    focusedNote: null,
  } as unknown as ReplayController;
}

const render = (open: ReplayState["trades"][number] | null = null) =>
  renderToStaticMarkup(createElement(ReplayStats, { replay: controller(open), onNote: () => {} }));
const html = () => render();
const text = (testid: string, page = html()) => {
  const m = new RegExp(`data-testid="${testid}"[^>]*>([^<]*)<`).exec(page);
  return m?.[1]?.replace(/ /g, " ");
};

describe("replay results in money", () => {
  it("shows the money block of the ladder fixture", () => {
    expect(text("replay-stat-net-pnl")).toBe("+1 300 USDT");
    expect(text("replay-stat-return")).toBe("+1.30%");
    expect(text("replay-stat-fees")).toBe("0 USDT");
    expect(text("replay-stat-balance")).toBe("101 300 USDT");
    expect(text("replay-stat-money-drawdown")).toBe("0 USDT (0.00%)");
  });

  it("has the session's balance and fee as fields in the money strip, locked once an order was given", () => {
    const page = html();
    expect(page).toMatch(/data-testid="replay-money".*data-testid="account-fields" data-locked="true"/s);
    const input = /<input[^>]*data-testid="account-balance"[^>]*>/.exec(page)![0];
    expect(input).toContain('disabled=""');
    expect(input.replace(/\u2009/g, " ")).toContain('value="100 000"');
  });

  it("lists the ladder trade with its fills, average prices, size, P&L and fees", () => {
    expect(text("replay-trade-fills")).toBe("3");
    expect(text("replay-trade-entry-price")).toBe("76 750");
    expect(text("replay-trade-qty")).toBe("2.000");
    expect(text("replay-trade-exit-price")).toBe("77 400");
    expect(text("replay-trade-pnl")).toBe("+1 300");
    expect(text("replay-trade-fees")).toBe("0");
    expect(html()).toContain("+0.9R");
  });

  it("labels the closed figure and shows the open trade's P&L only while one is open", () => {
    expect(html()).toContain("Closed P&amp;L");
    expect(text("replay-stat-open-pnl")).toBeUndefined();
    const open = { ...expectLadder.trades[0]!, reason: "open" as const, pnl: -1300 };
    const page = render(open);
    expect(text("replay-stat-open-pnl", page)).toBe("-1 300 USDT");
    expect(page).toMatch(/class="value mono down" data-testid="replay-stat-open-pnl"/);
  });

  it("colours the money by sign", () => {
    expect(html()).toMatch(/class="value mono up" data-testid="replay-stat-net-pnl"/);
  });
});
