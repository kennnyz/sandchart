import { useRef, type KeyboardEvent, type PointerEvent } from "react";

const MARKS = [0, 25, 50, 75, 100];

/** The percent at the pointer's x on `track`, a whole number in 0–100. */
function pctAt(track: HTMLElement, clientX: number): number {
  const r = track.getBoundingClientRect();
  return r.width > 0 ? Math.round(Math.min(1, Math.max(0, (clientX - r.left) / r.width)) * 100) : 0;
}

/**
 * The size of an order as a percent (0–100) of the most it can be: drag or click the track,
 * click a mark (25, 50, 75, 100), or use the arrow keys (1 %), Page Up and Page Down (10 %),
 * Home and End.
 */
export function SizeSlider({ pct, label, disabled, onChange }: { pct: number; label: string; disabled: boolean; onChange: (pct: number) => void }) {
  const trackRef = useRef<HTMLDivElement>(null);
  const set = (p: number) => {
    // Even at the shown percent: a size typed above the most shows 100 %, and 100 % sets the most.
    if (!disabled) onChange(Math.min(100, Math.max(0, p)));
  };

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (disabled || e.button !== 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    e.currentTarget.focus();
    set(pctAt(e.currentTarget, e.clientX));
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) set(pctAt(e.currentTarget, e.clientX));
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const step: Record<string, number> = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1, PageUp: 10, PageDown: -10 };
    let next: number;
    if (e.key in step) next = pct + step[e.key]!;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = 100;
    else return;
    e.preventDefault();
    set(next);
  };

  return (
    <div className="ticket-slider">
      <div className="ticket-slider-bar">
        <div
          ref={trackRef}
          className="ticket-slider-track"
          role="slider"
          tabIndex={disabled ? -1 : 0}
          aria-label={label}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={pct}
          aria-valuetext={`${pct} %`}
          aria-disabled={disabled}
          data-testid="ticket-slider"
          onPointerDown={onPointerDown}
          onPointerMove={onPointerMove}
          onKeyDown={onKeyDown}
        >
          <div className="ticket-slider-fill" style={{ width: `${pct}%` }} />
          <div className="ticket-slider-thumb" style={{ left: `${pct}%` }} />
        </div>
        {/* The marks lie over the track, outside the slider: a click sets that percent exactly. */}
        {MARKS.map((m) => (
          <button
            key={m}
            type="button"
            tabIndex={-1}
            className="ticket-slider-mark"
            data-on={m <= pct}
            data-testid={`ticket-slider-${m}`}
            aria-label={`${m} %`}
            disabled={disabled}
            style={{ left: `${m}%` }}
            onClick={() => {
              set(m);
              trackRef.current?.focus();
            }}
          />
        ))}
      </div>
      <span className="ticket-slider-value mono" data-testid="ticket-slider-value">
        {pct} %
      </span>
    </div>
  );
}
