import { Bell, BellOff, X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import type { Alert, AlertDirection, DrawingBody } from "../backend/types";
import type { StyleEdit } from "../chart/drawings/layer";
import { typing } from "../chart/drawings/keys";
import { drawingLabelKey, toolFor } from "../chart/drawings/registry";
import type { DrawingPatch } from "../chart/drawings/state";
import { FIB_LEVELS } from "../chart/drawings/tools/fib";
import { t } from "../i18n";

/** The alert of a drawing an alert can follow; absent for other kinds. */
export interface LineAlert {
  current: Alert | undefined;
  /** A channel: the directions name its edges. */
  edges: boolean;
  /** The level the alert watches now, for a line that can change it (its mode); null without one. */
  levelNow: string | null;
  onSet(direction: AlertDirection): void;
  onRemove(): void;
}

export interface DrawingStyleProps {
  edit: StyleEdit;
  alert?: LineAlert;
  palette: readonly string[];
  hostWidth: number;
  hostHeight: number;
  onChange(patch: DrawingPatch): void;
  onDelete(): void;
  onClose(): void;
  /** Opens the text editor of a drawing that holds text. */
  onEditText(): void;
  /** The chart is on the log price scale. */
  logScale: boolean;
  /** The hint on a sloped line that bends on this price scale is still to be shown. */
  logHint: boolean;
  /** The hint was answered: it is not shown again. */
  onLogHint(): void;
}

const WIDTH = 248;
/** Gap between the point it opened at and the popover. */
const GAP = 12;
const WIDTHS = [1, 2, 3, 4] as const;

/** The default levels, then any other the drawing holds, in order. */
function fibLevels(levels: readonly number[]): number[] {
  return [...new Set([...FIB_LEVELS, ...levels])].sort((a, b) => a - b);
}

function Toggle({ id, label, checked, disabled, onChange }: { id: string; label: string; checked: boolean; disabled?: boolean; onChange(on: boolean): void }) {
  return (
    <div className="ind-field">
      <label htmlFor={id}>{label}</label>
      <input id={id} type="checkbox" checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
    </div>
  );
}

/** The options of the drawing's own kind: extend flags, Fibonacci levels. */
function BodyOptions({ body, onBody, onEditText }: { body: DrawingBody; onBody(b: DrawingBody): void; onEditText(): void }) {
  if (body.kind === "text") {
    return (
      <>
        <div className="ind-field">
          <span id="dstyle-size">{t("drawingStyle.size")}</span>
          <div className="dstyle-widths" role="radiogroup" aria-labelledby="dstyle-size" data-testid="drawing-style-size">
            {(["s", "m", "l"] as const).map((k, size) => (
              <button
                key={k}
                className="dstyle-width"
                role="radio"
                data-testid={`dstyle-size-${k}`}
                aria-checked={body.size === size}
                onClick={() => onBody({ ...body, size })}
              >
                {t(`drawingStyle.size.${k}`)}
              </button>
            ))}
          </div>
        </div>
        <button className="text-button" data-testid="dstyle-edit-text" onClick={onEditText}>
          {t("drawingStyle.editText")}
        </button>
      </>
    );
  }
  if (body.kind === "trend") {
    return (
      <>
        <Toggle id="dstyle-extend-left" label={t("drawingStyle.extendLeft")} checked={body.extendLeft} onChange={(on) => onBody({ ...body, extendLeft: on })} />
        <Toggle id="dstyle-extend-right" label={t("drawingStyle.extendRight")} checked={body.extendRight} onChange={(on) => onBody({ ...body, extendRight: on })} />
      </>
    );
  }
  if (body.kind === "channel") {
    return (
      <>
        <Toggle id="dstyle-extend-left" label={t("drawingStyle.extendLeft")} checked={body.extendLeft} onChange={(on) => onBody({ ...body, extendLeft: on })} />
        <Toggle id="dstyle-extend-right" label={t("drawingStyle.extendRight")} checked={body.extendRight} onChange={(on) => onBody({ ...body, extendRight: on })} />
        <Toggle id="dstyle-mid" label={t("drawingStyle.mid")} checked={body.mid} onChange={(on) => onBody({ ...body, mid: on })} />
      </>
    );
  }
  if (body.kind === "rect") {
    return <Toggle id="dstyle-extend-right" label={t("drawingStyle.extendRight")} checked={body.extendRight} onChange={(on) => onBody({ ...body, extendRight: on })} />;
  }
  if (body.kind === "fib") {
    const on = new Set(body.levels);
    return (
      <fieldset className="dstyle-levels" data-testid="drawing-style-levels">
        <legend>{t("drawingStyle.levels")}</legend>
        {fibLevels(body.levels).map((l) => {
          const checked = on.has(l);
          return (
            <label key={l} className="mono">
              <input
                type="checkbox"
                checked={checked}
                // At least one level stays on: the engine rejects a Fibonacci drawing without levels.
                disabled={checked && on.size === 1}
                onChange={(e) =>
                  onBody({ ...body, levels: fibLevels(body.levels).filter((x) => (x === l ? e.target.checked : on.has(x))) })
                }
              />
              {l}
            </label>
          );
        })}
      </fieldset>
    );
  }
  return null;
}

type Sloped = Extract<DrawingBody, { kind: "trend" | "channel" }>;

/** The body in a mode: `log` is written only when it is set, as the engine writes it. */
function withLog(body: Sloped, log: boolean): Sloped {
  const { log: _, ...rest } = body;
  return log ? { ...rest, log } : rest;
}

/**
 * Where a sloped line is straight: on the linear or on the log price scale (ADR 0015). Under it the
 * level an active alert watches now, and a one-time hint for a line that bends on this scale
 * (a linear line on the log scale, a log line on the linear one).
 */
function LineMode(p: { body: Sloped; onBody(b: DrawingBody): void; levelNow: string | null; logScale: boolean; hint: boolean; onHint(): void }) {
  const { body } = p;
  const anchors = body.kind === "channel" ? [body.a, body.b, body.c] : [body.a, body.b];
  // A log line needs prices above zero.
  const canLog = anchors.every((a) => a.p > 0);
  const flat = body.a.p === body.b.p;
  return (
    <>
      <div className="ind-field">
        <span id="dstyle-straight">{t("drawingStyle.straightOn")}</span>
        <div className="dstyle-widths" role="radiogroup" aria-labelledby="dstyle-straight" data-testid="drawing-style-straight">
          {(["linear", "log"] as const).map((m) => (
            <button
              key={m}
              className="dstyle-width dstyle-mode"
              role="radio"
              data-testid={`dstyle-straight-${m}`}
              aria-checked={!!body.log === (m === "log")}
              disabled={m === "log" && !canLog}
              onClick={() => p.onBody(withLog(body, m === "log"))}
            >
              {t(`drawingStyle.straight.${m}`)}
            </button>
          ))}
        </div>
      </div>
      {p.levelNow !== null && (
        <div className="dstyle-note" data-testid="dstyle-level-now">
          {t("drawingStyle.levelNow", { price: p.levelNow })}
        </div>
      )}
      {p.hint && !!body.log !== p.logScale && !flat && (!p.logScale || canLog) && (
        <div className="dstyle-note dstyle-log-hint" data-testid="dstyle-log-hint">
          <span>{t(p.logScale ? "drawingStyle.logHint" : "drawingStyle.linearHint")}</span>
          <div className="dstyle-log-hint-actions">
            <button
              className="text-button"
              data-testid="dstyle-log-hint-apply"
              onClick={() => {
                p.onBody(withLog(body, p.logScale));
                p.onHint();
              }}
            >
              {t(p.logScale ? "drawingStyle.logHintApply" : "drawingStyle.linearHintApply")}
            </button>
            <button className="text-button" data-testid="dstyle-log-hint-dismiss" onClick={p.onHint}>
              {t("drawingStyle.logHintDismiss")}
            </button>
          </div>
        </div>
      )}
    </>
  );
}

const DIRECTIONS: readonly AlertDirection[] = ["cross", "above", "below"];

/** Direction, and set or remove: a changed direction of a set alert arms it again with it. */
function AlertSection({ alert }: { alert: LineAlert }) {
  const a = alert.current;
  const [direction, setDirection] = useState<AlertDirection>(a?.direction ?? "cross");
  useEffect(() => {
    if (a) setDirection(a.direction);
  }, [a?.direction]);
  return (
    <div className="ind-field dstyle-alert" data-testid="drawing-alert" data-state={a ? (a.active ? "active" : "fired") : "none"}>
      <label htmlFor="dstyle-alert-direction">
        {a && !a.active ? `${t("drawingStyle.alert")} · ${t("drawingStyle.alertFired")}` : t("drawingStyle.alert")}
      </label>
      <div className="dstyle-alert-controls">
        <select
          id="dstyle-alert-direction"
          value={direction}
          onChange={(e) => {
            const d = e.target.value as AlertDirection;
            setDirection(d);
            if (a) alert.onSet(d);
          }}
        >
          {DIRECTIONS.map((d) => (
            <option key={d} value={d}>
              {t(alert.edges ? `drawingStyle.edge.${d}` : `alerts.dir.${d}`)}
            </option>
          ))}
        </select>
        {a ? (
          <button className="text-button dstyle-alert-button" data-testid="drawing-alert-remove" onClick={alert.onRemove}>
            <BellOff size={13} />
            {t("drawingStyle.alertRemove")}
          </button>
        ) : (
          <button className="text-button dstyle-alert-button" data-testid="drawing-alert-set" onClick={() => alert.onSet(direction)}>
            <Bell size={13} />
            {t("drawingStyle.alertCreate")}
          </button>
        )}
      </div>
    </div>
  );
}

/**
 * The look of a drawing in a small dialog next to it: colour slot, width, dash, the
 * options of its kind, its alert (lines only), lock and delete. Every style change applies at once and is one undo step.
 * Esc closes, Tab stays inside.
 */
export function DrawingStyle({ edit, alert, palette, hostWidth, hostHeight, onChange, onDelete, onClose, onEditText, logScale, logHint, onLogHint }: DrawingStyleProps) {
  const ref = useRef<HTMLDivElement>(null);
  const d = edit.drawing;
  const key = drawingLabelKey(d.body);
  const name = key ? t(key) : d.body.kind;
  const controls = toolFor(d.body.kind)?.style;
  const [top, setTop] = useState(edit.y + GAP);
  const left = Math.min(Math.max(8, edit.x - 24), Math.max(8, hostWidth - WIDTH - 8));

  // Below the point when it fits, else above it, never off the chart. After every render: a
  // row that appears (a hint, the level now) makes it taller.
  useLayoutEffect(() => {
    const h = ref.current?.offsetHeight ?? 0;
    const below = edit.y + GAP;
    setTop(below + h <= hostHeight - 8 ? below : Math.max(8, edit.y - GAP - h));
  });

  // On the next frame: the press that opened it would otherwise move focus back to the page.
  useEffect(() => {
    const id = requestAnimationFrame(() => ref.current?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus());
    return () => cancelAnimationFrame(id);
  }, []);

  // A press outside closes it.
  useEffect(() => {
    const onDown = (e: PointerEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) onClose();
    };
    window.addEventListener("pointerdown", onDown, true);
    return () => window.removeEventListener("pointerdown", onDown, true);
  }, [onClose]);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    // ⌘Z / ⇧⌘Z reach the chart's shortcuts; every other key stays here (Enter, Delete, Space work on the controls).
    if ((e.metaKey || e.ctrlKey) && e.code === "KeyZ") return;
    e.stopPropagation();
    // Off a text field, Delete or Backspace does nothing here (WebKit would go back a page).
    if ((e.key === "Backspace" || e.key === "Delete") && !typing(e.target)) {
      e.preventDefault();
    } else if (e.key === "Escape") {
      e.preventDefault();
      onClose();
    } else if (e.key === "Tab") {
      const items = [...(ref.current?.querySelectorAll<HTMLElement>("button, input:not(:disabled), select") ?? [])];
      const i = items.indexOf(document.activeElement as HTMLElement);
      const next = e.shiftKey ? (i <= 0 ? items.length - 1 : i - 1) : i === items.length - 1 ? 0 : i + 1;
      e.preventDefault();
      items[next]?.focus();
    }
  };

  const style = (patch: Partial<typeof d.style>) => onChange({ style: { ...d.style, ...patch } });

  return (
    <div
      ref={ref}
      className="ind-settings dstyle"
      data-testid="drawing-style"
      role="dialog"
      aria-modal="true"
      aria-label={`${t("drawingStyle.title")}: ${name}`}
      style={{ top, left, width: WIDTH }}
      onKeyDown={onKeyDown}
    >
      <div className="ind-settings-header">
        <span>{name}</span>
        <button className="icon-button" aria-label={t("drawingStyle.close")} title={t("drawingStyle.close")} onClick={onClose}>
          <X size={14} />
        </button>
      </div>
      <div className="ind-field">
        <span id="dstyle-color">{t("drawingStyle.color")}</span>
        <div className="ind-swatches" role="radiogroup" aria-labelledby="dstyle-color">
          {palette.map((color, n) => (
            <button
              key={n}
              className="ind-swatch"
              role="radio"
              data-testid={`drawing-color-${n}`}
              aria-checked={n === d.style.color}
              aria-label={t("drawingStyle.swatch", { n: n + 1 })}
              style={{ background: color }}
              onClick={() => style({ color: n })}
            />
          ))}
        </div>
      </div>
      {controls?.width !== false && (
        <div className="ind-field">
          <span id="dstyle-width">{t("drawingStyle.width")}</span>
          <div className="dstyle-widths" role="radiogroup" aria-labelledby="dstyle-width">
            {WIDTHS.map((w) => (
              <button
                key={w}
                className="dstyle-width"
                role="radio"
                data-testid={`drawing-width-${w}`}
                aria-checked={w === d.style.width}
                aria-label={t("drawingStyle.widthN", { n: w })}
                title={t("drawingStyle.widthN", { n: w })}
                onClick={() => style({ width: w })}
              >
                <span style={{ height: w }} />
              </button>
            ))}
          </div>
        </div>
      )}
      {controls?.dash !== false && (
        <Toggle id="dstyle-dash" label={t("drawingStyle.dash")} checked={d.style.dash} onChange={(on) => style({ dash: on })} />
      )}
      <BodyOptions body={d.body} onBody={(body) => onChange({ body })} onEditText={onEditText} />
      {(d.body.kind === "trend" || d.body.kind === "channel") && (
        <LineMode
          body={d.body}
          onBody={(body) => onChange({ body })}
          levelNow={alert?.current?.active ? alert.levelNow : null}
          logScale={logScale}
          hint={logHint}
          onHint={onLogHint}
        />
      )}
      {alert && <AlertSection alert={alert} />}
      <Toggle id="dstyle-lock" label={t("drawingStyle.lock")} checked={d.locked} onChange={(on) => onChange({ locked: on })} />
      <div className="note-editor-footer dstyle-footer">
        <button className="text-button" data-testid="drawing-style-delete" onClick={onDelete}>
          {t("drawingStyle.delete")}
        </button>
      </div>
    </div>
  );
}
