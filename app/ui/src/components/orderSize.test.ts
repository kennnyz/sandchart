import { describe, expect, it } from "vitest";
import { affordableQty, orderCost, pctOf, qtyAt, qtyFor, sizeProblem } from "./orderSize";

// BTCUSDT as the mock has it: prices in cents (scale 2), quantities in 10^-5 BTC (scale 5).
const PS_QS = 5;
const FEE = 1_000; // 0.1 %

describe("orderCost", () => {
  it("adds the fee and rounds up", () => {
    // 1.5 BTC at 23 999.00: 35 998.50 + 0.1 % = 36 034.4985 -> 36 034.50 (ticks of 0.01).
    expect(orderCost(150_000, 2_399_900, FEE, PS_QS)).toBe(3_603_450n);
  });
  it("is exact when nothing is left over", () => {
    // 1 BTC at 10 000.00 + 0.1 % = 10 010.00.
    expect(orderCost(100_000, 1_000_000, FEE, PS_QS)).toBe(1_001_000n);
  });
  it("rounds any rest up, without a fee too", () => {
    // 0.00001 BTC at 0.01 is 0.0000001: one tick.
    expect(orderCost(1, 1, 0, PS_QS)).toBe(1n);
  });
});

describe("affordableQty", () => {
  it("is the largest size whose cost fits the free funds", () => {
    // 10 000.00 at 20 000.00 with 0.1 %: 10 000 / 20 020 = 0.4995004... BTC.
    const max = affordableQty(1_000_000, 2_000_000, FEE, PS_QS);
    expect(max).toBe(49_950);
    expect(orderCost(max, 2_000_000, FEE, PS_QS)).toBe(999_999n);
    expect(orderCost(max + 1, 2_000_000, FEE, PS_QS)).toBe(1_000_020n);
  });
  it("is zero with no funds or no price", () => {
    expect(affordableQty(0, 2_000_000, FEE, PS_QS)).toBe(0);
    expect(affordableQty(1_000_000, 0, FEE, PS_QS)).toBe(0);
  });
});

describe("sizeProblem", () => {
  it("refuses an entry above the free funds, with what it needs", () => {
    // 0.5 BTC at the market 20 000.00: 10 000 + 10 fee = 10 010.00 > 10 000.00.
    expect(sizeProblem(50_000, 2_000_000, FEE, PS_QS, 1_000_000, null)).toEqual({ kind: "funds", need: 1_001_000n, free: 1_000_000 });
  });
  it("checks a limit at its own price", () => {
    // The same 0.5 BTC at a limit of 19 000.00: 9 500 + 9.50 = 9 509.50 fits.
    expect(sizeProblem(50_000, 1_900_000, FEE, PS_QS, 1_000_000, null)).toBeNull();
  });
  it("takes a size typed in quote through its quantity", () => {
    // The owner's case: 23 999 USDT at 20 000.00 is 1.19995 BTC, costing 24 023.00 with the fee.
    const qty = qtyFor(2_399_900, 2_000_000, PS_QS);
    expect(qty).toBe(119_995);
    expect(sizeProblem(qty, 2_000_000, FEE, PS_QS, 1_000_000, null)).toEqual({ kind: "funds", need: 2_402_300n, free: 1_000_000 });
  });
  it("lets the whole free funds go", () => {
    expect(sizeProblem(49_950, 2_000_000, FEE, PS_QS, 1_000_000, null)).toBeNull();
    expect(sizeProblem(49_951, 2_000_000, FEE, PS_QS, 1_000_000, null)?.kind).toBe("funds");
  });
  it("holds a reduce to the position, not to the funds", () => {
    expect(sizeProblem(30_000, 2_000_000, FEE, PS_QS, 0, 30_000)).toBeNull();
    expect(sizeProblem(30_001, 2_000_000, FEE, PS_QS, 0, 30_000)).toEqual({ kind: "position", holds: 30_000 });
  });
});

describe("slider", () => {
  it("maps a percent to a quantity, rounding down; 100 % is the max", () => {
    expect(qtyAt(50, 49_950)).toBe(24_975);
    expect(qtyAt(25, 49_950)).toBe(12_487);
    expect(qtyAt(100, 49_950)).toBe(49_950);
    expect(qtyAt(0, 49_950)).toBe(0);
    expect(qtyAt(150, 49_950)).toBe(49_950);
    expect(qtyAt(50, 0)).toBe(0);
  });
  it("shows a quantity as its whole percent, pinned at 100 above the max", () => {
    expect(pctOf(24_975, 49_950)).toBe(50);
    expect(pctOf(49_949, 49_950)).toBe(99);
    expect(pctOf(49_950, 49_950)).toBe(100);
    expect(pctOf(1_000_000, 49_950)).toBe(100);
    expect(pctOf(null, 49_950)).toBe(0);
    expect(pctOf(10, 0)).toBe(0);
  });
});
