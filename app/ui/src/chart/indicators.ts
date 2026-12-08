import type { ComputedIndicator, IndicatorMeta, SeriesSpec } from "../backend/types";

/** One indicator instance as the chart draws it. */
export interface IndicatorLayer {
  instance: string;
  meta: IndicatorMeta;
  /** Palette slot per series id; a missing id uses the spec's `color`. */
  colors: Record<string, number>;
  /** Null while the first compute is pending or after an error. */
  computed: ComputedIndicator | null;
  error: string | null;
  repaints: boolean;
}

/** Own pane height in CSS px; own panes never take more than this share of the plot. */
export const OWN_PANE_HEIGHT = 120;
const OWN_PANES_MAX_SHARE = 0.6;

/**
 * Index in the chart series of the bar with `time === firstTime` (binary search over
 * the first `count` times, ascending), null when there is none. Value `k` of an
 * indicator series sits at chart index `offset + k`.
 */
export function alignOffset(seriesTime: Float64Array, count: number, firstTime: number): number | null {
  let lo = 0;
  let hi = count - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >>> 1;
    const t = seriesTime[mid]!;
    if (t === firstTime) return mid;
    if (t < firstTime) lo = mid + 1;
    else hi = mid - 1;
  }
  return null;
}

interface PaneRect {
  top: number;
  height: number;
}

/**
 * The volume pane (when `volumeH` > 0) and the own indicator panes stacked under the price
 * plot, tops relative to the plot top. Together they take at most 60 % of the plot: past
 * that every pane shrinks in the same proportion.
 */
export function layoutPanes(
  plotH: number,
  ownCount: number,
  volumeH = 0,
): { priceH: number; volume: PaneRect | null; panes: PaneRect[] } {
  const h = Math.max(0, plotH);
  const own = Math.max(0, ownCount);
  const total = volumeH + OWN_PANE_HEIGHT * own;
  if (total <= 0) return { priceH: h, volume: null, panes: [] };
  const max = OWN_PANES_MAX_SHARE * h;
  const fit = (base: number) => (total > max ? Math.floor((max * base) / total) : base);
  const vh = volumeH > 0 ? fit(volumeH) : 0;
  const height = fit(OWN_PANE_HEIGHT);
  const priceH = h - vh - height * own;
  const panes: PaneRect[] = [];
  for (let i = 0; i < own; i++) panes.push({ top: priceH + vh + i * height, height });
  return { priceH, volume: volumeH > 0 ? { top: priceH, height: vh } : null, panes };
}

/**
 * Modules whose lines the chart draws over the volume bars, on their scale, instead of in
 * an own pane. Contract 0.1 has no volume pane, so they declare `own`.
 */
const VOLUME_MODULES: ReadonlySet<string> = new Set(["builtin.volume_ma"]);

/** True when the module's lines go over the volume bars. */
export function drawsOnVolume(moduleId: string): boolean {
  return VOLUME_MODULES.has(moduleId);
}

/** True when the layer has anything to draw in an own pane (so it gets one). */
export function hasOwnPane(layer: IndicatorLayer): boolean {
  return layer.error === null && !drawsOnVolume(layer.meta.id) && layer.meta.series.some((s) => s.pane === "own");
}

/** The `values` of series `id`, or null when it has none (markers, band, missing). */
export function seriesValues(c: ComputedIndicator, id: string): Float64Array | null {
  for (const s of c.series) {
    if (s.id === id) return "values" in s.data && s.data.values.length > 0 ? s.data.values : null;
  }
  return null;
}

/** Min and max of the finite values at chart bars `first..last`, folded into `acc`. */
function foldRange(values: Float64Array, offset: number, first: number, last: number, acc: [number, number]): void {
  const from = Math.max(0, first - offset);
  const to = Math.min(values.length - 1, last - offset);
  for (let k = from; k <= to; k++) {
    const v = values[k]!;
    // NaN fails both comparisons; ±Infinity is filtered explicitly.
    if (v - v !== 0) continue;
    if (v < acc[0]) acc[0] = v;
    if (v > acc[1]) acc[1] = v;
  }
}

function drawable(layer: IndicatorLayer, offset: number | null): layer is IndicatorLayer & { computed: ComputedIndicator } {
  return layer.error === null && layer.computed !== null && offset !== null;
}

/**
 * Min and max in price ticks (value × `priceScale10`, which is `10 ** priceScale`) of the
 * finite `line` values on `pane: price` at chart bars `first..last`; null when none.
 */
export function overlayRange(
  layers: IndicatorLayer[],
  offsets: (number | null)[],
  first: number,
  last: number,
  priceScale10: number,
): [number, number] | null {
  const acc: [number, number] = [Infinity, -Infinity];
  for (let i = 0; i < layers.length; i++) {
    const layer = layers[i]!;
    const offset = offsets[i] ?? null;
    if (!drawable(layer, offset)) continue;
    for (const spec of layer.meta.series) {
      if (spec.kind !== "line" || spec.pane !== "price") continue;
      const v = seriesValues(layer.computed, spec.id);
      if (v) foldRange(v, offset!, first, last, acc);
    }
  }
  if (acc[0] > acc[1]) return null;
  return [acc[0] * priceScale10, acc[1] * priceScale10];
}

/** Min and max of the finite values of the layer's own-pane series (histograms include 0). */
export function paneRange(layer: IndicatorLayer, offset: number, first: number, last: number): [number, number] | null {
  if (layer.error !== null || layer.computed === null) return null;
  const acc: [number, number] = [Infinity, -Infinity];
  let histogram = false;
  for (const spec of layer.meta.series) {
    if (spec.pane !== "own" || !hasValues(spec)) continue;
    const v = seriesValues(layer.computed, spec.id);
    if (!v) continue;
    foldRange(v, offset, first, last, acc);
    if (spec.kind === "histogram") histogram = true;
  }
  if (acc[0] > acc[1]) return null;
  if (histogram) return [Math.min(0, acc[0]), Math.max(0, acc[1])];
  return acc;
}

function hasValues(spec: SeriesSpec): boolean {
  return spec.kind === "line" || spec.kind === "histogram";
}
