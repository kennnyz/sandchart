// The size of an order in the ticket: its value, what the free funds buy, and the share of
// the size slider. Exact in bigint; the engine (`order_cost` in crates/engine/src/replay.rs)
// and the mock (`mockOrderCost`) round the same way.

const PPM = 1_000_000n;
const pow10 = (n: number) => 10n ** BigInt(n);
export const roundDiv = (a: bigint, b: bigint) => (a + b / 2n) / b;

/** The quote value of `qty` at `price`, in quote price ticks (rounded half up). */
export const valueOf = (qty: number, price: number, qtyScale: number) => roundDiv(BigInt(qty) * BigInt(price), pow10(qtyScale));

/** The whole quantity ticks `amount` (quote price ticks) buys at `price`. */
export const qtyFor = (amount: number, price: number, qtyScale: number) => (price > 0 ? Number((BigInt(amount) * pow10(qtyScale)) / BigInt(price)) : 0);

/** What an order that opens or adds costs: its value at `price` plus the fee, rounded up, in quote price ticks. */
export function orderCost(qty: number, price: number, feePpm: number, qtyScale: number): bigint {
  const unit = pow10(qtyScale) * PPM;
  const m = BigInt(qty) * BigInt(price) * (PPM + BigInt(feePpm));
  return m / unit + (m % unit !== 0n ? 1n : 0n);
}

/** The most whole quantity ticks `free` (quote price ticks) pays for at `price`, fee included. */
export function affordableQty(free: number, price: number, feePpm: number, qtyScale: number): number {
  if (free <= 0 || price <= 0) return 0;
  return Number((BigInt(free) * pow10(qtyScale) * PPM) / (BigInt(price) * (PPM + BigInt(feePpm))));
}

/** Why the ticket cannot place a size: the funds an entry needs, or the position a reduce is above. */
export type SizeProblem = { kind: "funds"; need: bigint; free: number } | { kind: "position"; holds: number };

/**
 * The size check of the ticket, as the engine refuses: an order that opens or adds (`reduces`
 * null) costs at most the free funds; a reduce is at most the position (`reduces`, its quantity).
 */
export function sizeProblem(qty: number, price: number, feePpm: number, qtyScale: number, free: number, reduces: number | null): SizeProblem | null {
  if (reduces !== null) return qty > reduces ? { kind: "position", holds: reduces } : null;
  const need = orderCost(qty, price, feePpm, qtyScale);
  return need > BigInt(free) ? { kind: "funds", need, free } : null;
}

/** The slider's whole percent of `qty` in `max`: rounded down, and pinned at 100 above it. */
export function pctOf(qty: number | null, max: number): number {
  if (qty === null || qty <= 0 || max <= 0) return 0;
  if (qty >= max) return 100;
  return Number((BigInt(qty) * 100n) / BigInt(max));
}

/** The quantity at `pct` percent of `max`, rounded down: 100 % is `max` itself. */
export function qtyAt(pct: number, max: number): number {
  const p = Math.min(100, Math.max(0, Math.round(pct)));
  return max <= 0 ? 0 : Number((BigInt(max) * BigInt(p)) / 100n);
}
