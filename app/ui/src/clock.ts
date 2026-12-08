// The time "now" for the countdown to a candle's close. The browser mock fixes it with
// `?now=` so tests see a known countdown; inside Tauri it is always the computer's clock.

let fixed: number | null = null;

export function now(): number {
  return fixed ?? Date.now();
}

/** Stops the clock at `ms` (UTC milliseconds) for this page load. */
export function fixClock(ms: number): void {
  fixed = ms;
}
