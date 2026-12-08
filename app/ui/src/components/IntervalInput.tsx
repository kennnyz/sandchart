import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { TIMEFRAME_CODES, type TimeframeCode } from "../backend/types";
import { typeLatin } from "../chart/drawings/keys";
import { t } from "../i18n";
import { timeframeWords } from "../labels";
import { tfLabel } from "./TimeframePicker";
import { parseInterval } from "../timeframes";

export interface IntervalInputProps {
  /** The digit typed at the chart that opened the window. */
  initial: string;
  onPick: (tf: TimeframeCode) => void;
  onClose: () => void;
}

/**
 * The timeframe window: a digit typed at the chart opens it with the digit in the field, the
 * line under the field says how the text is understood, ↵ picks it. Esc, a click outside and
 * a lost focus close it; nothing closes it on a timer.
 */
export function IntervalInput({ initial, onPick, onClose }: IntervalInputProps) {
  const [text, setText] = useState(initial);
  const inputRef = useRef<HTMLInputElement>(null);
  const tf = parseInterval(text, TIMEFRAME_CODES);

  useEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }, []);

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (typeLatin(e.nativeEvent, e.currentTarget)) return;
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (!tf) return;
      onPick(tf);
      onClose();
    }
  };

  return (
    <div className="scrim interval-scrim" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="interval" data-testid="interval" role="dialog" aria-label={t("interval.label")}>
        <div className="interval-title">{t("interval.label")}</div>
        <input
          ref={inputRef}
          className="mono"
          data-testid="interval-input"
          value={text}
          spellCheck={false}
          autoComplete="off"
          aria-describedby="interval-meaning"
          onChange={(e) => setText(e.target.value)}
          onKeyDown={onKeyDown}
          onBlur={onClose}
        />
        <div id="interval-meaning" className="interval-meaning" data-testid="interval-meaning" data-tf={tf ?? ""} data-ok={tf !== null}>
          {tf ? `${tfLabel(tf)} · ${timeframeWords(tf)}` : text.trim() === "" ? "" : t("interval.none")}
        </div>
        {!tf && text.trim() !== "" && (
          <div className="interval-choices mono" data-testid="interval-choices">
            {TIMEFRAME_CODES.map(tfLabel).join(" ")}
          </div>
        )}
        <div className="interval-hint">{t("interval.hint")}</div>
      </div>
    </div>
  );
}
