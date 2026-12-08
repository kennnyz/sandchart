import type { Icon } from "../../icons";
import type { Anchor, DrawingBody, DrawingKind, PositionOutcome } from "../../backend/types";
import type { ChartTheme } from "../theme";
import type { Coords } from "./geometry";
import { brushTool } from "./tools/brush";
import { channelTool } from "./tools/channel";
import { fibTool } from "./tools/fib";
import { hlineTool } from "./tools/hline";
import { hrayTool } from "./tools/hray";
import { noteTool } from "./tools/note";
import { textTool } from "./tools/text";
import { arrowTool } from "./tools/arrow";
import { longTool, shortTool } from "./tools/position";
import { rectTool } from "./tools/rect";
import { extendedTool, rayTool } from "./tools/ray";
import { trendTool } from "./tools/trend";
import { vlineTool } from "./tools/vline";

/**
 * How a tool is placed: `clicks` points, one per click (or press, drag and release).
 * With `stroke` the points follow the pressed pointer instead, and the drawing is made
 * on release from at least `clicks` of them.
 */
export type Placement = { clicks: number; stroke?: boolean };

/** Moves anchors and prices by one screen offset (rigid on screen, also on a log scale). */
export interface Mover {
  anchor(a: Anchor): Anchor;
  price(p: number): number;
}

/** What a tool paints with. The core sets stroke, fill, width and dash from it first. */
export interface Look {
  /** Resolved palette colour. */
  color: string;
  /** Line width in CSS px. */
  width: number;
  dash: boolean;
  dpr: number;
  theme: ChartTheme;
}

/**
 * A tool in the rail: one per drawing kind, except the position, which is placed as a
 * long or as a short, and the trend line, which is also placed as a ray or an extended line.
 */
export type ToolId = Exclude<DrawingKind, "position"> | "long" | "short" | "ray" | "extended";

/** The rail groups, top to bottom. A tool names its group; the rail is built from `TOOLS`. */
export type ToolGroup = "lines" | "fib" | "zones" | "positions" | "notes" | "studies";

export const TOOL_GROUPS: readonly ToolGroup[] = ["lines", "fib", "zones", "positions", "notes", "studies"];

/** A point in CSS px of the price plot. */
export interface Point {
  x: number;
  y: number;
}

/** A box in CSS px of the price plot: `left <= right`, `top <= bottom`. */
export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/**
 * One drawing tool. The chart core knows tools only through this contract: a new tool is
 * one module listed in `TOOLS` (plus its `DrawingBody` variant and validation in Rust).
 * `G` is the tool's screen geometry, made by `layout` once per frame and drawing, and
 * then used by `paint`, `hitTest` and `handles`; it may cache a Path2D inside itself.
 */
export interface ToolDef<B extends DrawingBody = DrawingBody, G = unknown> {
  id: ToolId;
  kind: B["kind"];
  group: ToolGroup;
  /** i18n key of the tool's name. */
  labelKey: string;
  /** i18n key of a stored drawing's name when it differs by its body (a trend with one extend flag is a ray). */
  labelKeyOf?(body: B): string;
  icon: Icon;
  /** `KeyboardEvent.code` of its shortcut with Alt (⌥ on macOS). */
  code: string;
  placement: Placement;
  /** The tool stays picked after a placement, until Esc or another tool. */
  sticky?: boolean;
  /** The body from the placed points; also called with the mouse as the last point, for the preview. */
  create(points: Anchor[], c: Coords): B;
  /** Times the drawing spans, for culling; ±Infinity where it runs to the plot edge. */
  timeSpan(body: B): [number, number];
  /** `outcome` is the engine's result for a stored position; none while it is placed or dragged. */
  layout(body: B, c: Coords, outcome?: PositionOutcome): G;
  /** Draws on a context in CSS px, clipped to the price plot. */
  paint(ctx: CanvasRenderingContext2D, g: G, look: Look): void;
  /** Whether (x, y) is on the body, within `tol` px. Handles are tested by the core. */
  hitTest(g: G, x: number, y: number, tol: number): boolean;
  /** Whether any painted part lies in `box` (the ⌘-drag selection box). */
  touches(g: G, box: Box): boolean;
  /** Points the user can drag, in the index order `moveHandle` takes. */
  handles(g: G): Point[];
  /** Index of a handle that moves the whole drawing, as a drag of its body does. */
  grip?: number;
  /** Points marked while it is selected that are not handles: a press there moves the drawing. */
  markers?(g: G): Point[];
  moveBy(body: B, m: Mover): B;
  /**
   * Handle `index` dragged to `a`; `horizontal` (Shift) puts it at the price of the other
   * end. Returns `body` itself when the result would be invalid.
   */
  moveHandle(body: B, index: number, a: Anchor, horizontal: boolean): B;
  /** Style controls the popover leaves out; all show by default. A text has no width or dash. */
  style?: { width?: false; dash?: false };
  /** Prices to tag on the price axis in the drawing's colour. */
  axisPrices?(body: B): number[];
  /** Times to tag on the time axis in the drawing's colour (a vertical line). */
  axisTimes?(body: B): number[];
  /** Extra painting on the overlay while the pointer is over the drawing (a tooltip). */
  paintHover?(ctx: CanvasRenderingContext2D, g: G, look: Look, c: Coords): void;
  /**
   * The drawing holds text written in an editor. Placing it opens the editor first, and
   * nothing is stored until it is saved with text; Enter or a double-click edits it.
   */
  text?: {
    get(body: B): string;
    set(body: B, text: string): B;
    /** Where the editor opens, in CSS px of the price plot. */
    at(g: G): Point;
    /** The engine's limit, in what `count` counts. */
    max: number;
    /** What the limit counts: UTF-8 bytes of a bar note, characters of a label. */
    count(text: string): number;
    /** i18n key of the counter under the editor, with `n` and `max`. */
    counterKey: string;
    /** The text cut to what the engine takes, as it is typed. */
    limit(text: string): string;
    /** i18n keys of the editor's title and placeholder. */
    titleKey: string;
    placeholderKey: string;
    /** The menu's Settings opens the style popover, which can open the editor, instead of the editor. */
    styled?: true;
  };
}

/** Erases a tool's own body and geometry types: the registry hands each tool only its own kind. */
function erase<B extends DrawingBody, G>(t: ToolDef<B, G>): ToolDef {
  return t as unknown as ToolDef;
}

/** Every tool in toolbar order, group by group. Tools import only types from this file. */
export const TOOLS: readonly ToolDef[] = [
  erase(trendTool),
  erase(rayTool),
  erase(extendedTool),
  erase(hlineTool),
  erase(hrayTool),
  erase(vlineTool),
  erase(channelTool),
  erase(fibTool),
  erase(rectTool),
  erase(longTool),
  erase(shortTool),
  erase(textTool),
  erase(arrowTool),
  erase(noteTool),
  erase(brushTool),
];

// The first tool of a kind paints it: the long and the short paint any position alike.
const BY_KIND = new Map<DrawingKind, ToolDef>();
for (const t of TOOLS) if (!BY_KIND.has(t.kind)) BY_KIND.set(t.kind, t);
const BY_ID = new Map<ToolId, ToolDef>(TOOLS.map((t) => [t.id, t]));

/** The tool that paints and edits a drawing kind; undefined for a kind this version cannot draw. */
export function toolFor(kind: DrawingKind): ToolDef | undefined {
  return BY_KIND.get(kind);
}

/** i18n key of a stored drawing's name; null for a kind this version cannot draw. */
export function drawingLabelKey(body: DrawingBody): string | null {
  const tool = toolFor(body.kind);
  return tool ? (tool.labelKeyOf?.(body) ?? tool.labelKey) : null;
}

/** The tools of a group in rail order. */
export function toolsOf(group: ToolGroup): ToolDef[] {
  return TOOLS.filter((t) => t.group === group);
}

/** The rail tool with this id. */
export function toolById(id: ToolId): ToolDef | undefined {
  return BY_ID.get(id);
}
