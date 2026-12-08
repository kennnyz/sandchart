/**
 * Test and diagnostics hook. Only the browser mock (backend/index.ts) enables it;
 * inside Tauri `chartDebug()` is always null and the chart records nothing.
 */
export interface ChartDebug {
  /** Duration of each `Chart.render` body (one or both layers) in ms (cleared when it reaches 10 000). */
  drawMs: number[];
  /** Duration of each base layer draw and of each overlay draw in ms (same clearing). */
  baseMs: number[];
  overlayMs: number[];
  /** Base and overlay layer draws since the debug hook was enabled. */
  baseDraws: number;
  overlayDraws: number;
  /** Price axis width and the widest price label of the last frame, in CSS px. */
  axisWidth: number;
  widestLabel: number;
  /** The text of that widest label. */
  widestText: string;
  /** Canvas width and plot width of the last frame, in CSS px. */
  canvasWidth: number;
  plotWidth: number;
  /** Start-of-history marker text of the last frame ("line 1|line 2"), null when not drawn. */
  historyLabel: string | null;
  /** Own indicator panes of the last frame. */
  panes: number;
  /** The volume pane of the last frame in CSS px of the plot, null when the volume has none. */
  volumePane: { top: number; height: number } | null;
  /** Largest volume on screen in the volume pane of the last frame (its scale), 0 without one. */
  volumeMax: number;
  /** Drawings painted on the last base frame (after culling). */
  drawingsPainted: number;
  /** Selected and hovered drawing ids at the last overlay frame. */
  selectedDrawing: string | null;
  hoveredDrawing: string | null;
  /** Every selected drawing id at the last overlay frame. */
  selectedDrawings: string[];
  /** A ⌘-drag selection box was shown at the last overlay frame. */
  selectionBox: boolean;
  /** Handles of the selected drawing at the last overlay frame, in CSS px of the chart. */
  selectedHandles: { x: number; y: number }[];
  /** Lock glyphs painted on locked selected or hovered drawings at the last overlay frame. */
  lockGlyphs: number;
  /** The "Locked" hint after a drag of a locked drawing showed at the last overlay frame. */
  lockedHint: boolean;
  /** The crosshair at the last overlay frame, in CSS px of the chart; null when not shown. */
  crosshair: { x: number; y: number } | null;
  /** The ⌘ snap preview ring at the last overlay frame, in CSS px of the chart; null when not shown. */
  snapRing: { x: number; y: number } | null;
  /** The ruler's numbers at the last overlay frame ("+1.00 (+0.50%)|12 bars, 12h"), null when it is not shown. */
  ruler: string | null;
  /** Position outcomes the chart was last given, by drawing id: "take", "stop", "open", with "?" when ambiguous. */
  outcomes: Record<string, string>;
  /** Open time of the chart's last bar at the last base frame, null without bars. */
  lastBarTime: number | null;
  /** Autoscale was on at the last base frame. */
  autoScale: boolean;
  /** Lowest and highest price of the price plot at the last base frame. */
  priceRange: [number, number];
  /** `lastTime` of every indicator layer with a result at the last base frame, in layer order. */
  indicatorLastTimes: number[];
  /** Where the position's stop and take lines are grabbed at the last base frame (their labels), in CSS px of the chart. */
  replayHandles: { stop: { x: number; y: number }; take: { x: number; y: number } | null } | null;
  /**
   * The replay's position and order lines at the last base frame: kind, order id, y, label text
   * (segments joined by " │ "), the centre of its × and where it is grabbed for a drag (CSS px).
   */
  replayLines: {
    kind: string;
    id: number;
    y: number;
    text: string;
    close: { x: number; y: number } | null;
    grab: { x: number; y: number } | null;
  }[];
  /** Fill markers painted at the last base frame. */
  replayFills: number;
  /** Closed replay trades painted at the last base frame. */
  replayClosed: number;
  /** Ids of the lines painted with a bell tag (they have an alert) at the last base frame. */
  lineBells: string[];
  /** Price alert levels painted at the last base frame, with their y in CSS px of the chart. */
  alertLevels: { id: string; y: number }[];
  /** Centre of the "+" at the crosshair price at the last overlay frame, in CSS px of the chart; null when not shown. */
  plusButton: { x: number; y: number } | null;
  /**
   * A replay's marks painted at the last base frame: the drawing ids, how many note markers, each
   * level's y and each label pill's box (CSS px of the chart).
   */
  marks: {
    drawings: string[];
    notes: number;
    levels: { id: string; y: number }[];
    labels: { id: string; x: number; y: number; w: number; h: number }[];
  };
  /** Prices of the agent's levels tagged on the price axis at the last base frame. */
  agentAxisPrices: number[];
  /** The legend box the marks keep out of (CSS px of the chart), null when there is none. */
  marksLegend: { left: number; top: number; right: number; bottom: number } | null;
  /** Height of the price plot at the last base frame (CSS px). */
  priceHeight: number;
  /** Note rows the results panel has rendered since the debug hook was enabled. */
  noteRowRenders: number;
  /** The chart type of the last base frame. */
  chartType: string;
  /** The countdown text of the last overlay frame, null when none is shown. */
  countdown: string | null;
  /** Every text the last image of the chart drew, one per line, and its size in pixels. */
  snapshotText: string;
  snapshotSize: [number, number];
  /** Note markers at the last base frame, in CSS px of the chart. */
  noteMarkers: { x: number; y: number; focused: boolean }[];
}

let debug: ChartDebug | null = null;

export function enableChartDebug(): void {
  debug = {
    drawMs: [],
    baseMs: [],
    overlayMs: [],
    baseDraws: 0,
    overlayDraws: 0,
    axisWidth: 0,
    widestLabel: 0,
    widestText: "",
    canvasWidth: 0,
    plotWidth: 0,
    historyLabel: null,
    panes: 0,
    volumePane: null,
    volumeMax: 0,
    marks: { drawings: [], notes: 0, levels: [], labels: [] },
    noteRowRenders: 0,
    agentAxisPrices: [],
    marksLegend: null,
    priceHeight: 0,
    noteMarkers: [],
    chartType: "candles",
    countdown: null,
    snapshotText: "",
    snapshotSize: [0, 0],
    drawingsPainted: 0,
    selectedDrawing: null,
    hoveredDrawing: null,
    selectedDrawings: [],
    selectionBox: false,
    selectedHandles: [],
    snapRing: null,
    ruler: null,
    outcomes: {},
    lastBarTime: null,
    indicatorLastTimes: [],
    autoScale: true,
    priceRange: [0, 0],
    replayHandles: null,
    replayLines: [],
    replayFills: 0,
    replayClosed: 0,
    alertLevels: [],
    crosshair: null,
    lockGlyphs: 0,
    lockedHint: false,
    lineBells: [],
    plusButton: null,
  };
  (window as unknown as { __sandchartDebug: ChartDebug }).__sandchartDebug = debug;
}

export function chartDebug(): ChartDebug | null {
  return debug;
}
