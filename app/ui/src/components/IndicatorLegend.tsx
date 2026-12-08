import { Eye, EyeOff, Settings2, X } from "lucide-react";
import { useState, type ReactNode } from "react";
import type { IndicatorInfo, IndicatorInstance, ParamValue } from "../backend/types";
import { formatValue } from "../chart/format";
import { drawsOnVolume, hasOwnPane, layoutPanes } from "../chart/indicators";
import { priceRowsTop } from "../chart/snapshot";
import { TIME_AXIS_HEIGHT, VOLUME_HEIGHT, type ChartTheme } from "../chart/theme";
import { t } from "../i18n";
import { resolvedParams, type IndicatorState } from "../state/indicators";
import type { LegendLine } from "./legendLines";

const PANE_ROWS_INSET = 4;

export interface IndicatorLegendProps {
  state: IndicatorState;
  /** Instance to series id to value at the crosshair bar (or the last one); see `Chart.indicatorValues`. */
  values: Map<string, Map<string, number>>;
  theme: ChartTheme;
  priceScale: number;
  hostHeight: number;
  /** The main legend shows its line of prices: the rows on the price plot go under it. */
  prices: boolean;
  /** The values after each title are shown (the "Indicator values" setting). */
  showValues: boolean;
  /** Extra room above the price rows, for a line the main legend shows under its values. */
  below?: number;
  /** The row of the volume pane; given only when the volume has a pane of its own. */
  volume?: ReactNode;
  /** The volume is not drawn, so neither are the lines that go over it. */
  volumeHidden?: boolean;
  onSettings: (instance: string, row: HTMLElement) => void;
}

function paramText(v: ParamValue): string | null {
  if ("int" in v) return String(v.int);
  if ("float" in v) return String(v.float);
  if ("choice" in v) return v.choice;
  return null; // booleans have no short form
}

/** `SMA 20 close`: the name and the param values in order. */
export function indicatorTitle(info: IndicatorInfo, inst: IndicatorInstance): string {
  const parts = resolvedParams(info.meta, inst.params)
    .map(([, v]) => paramText(v))
    .filter((s): s is string => s !== null);
  return [info.meta.name, ...parts].join(" ");
}

/** Decimals of an indicator value: the price's on the price plot or below 1, else 2. */
function valueDecimals(onPrice: boolean, v: number | undefined, priceScale: number): number {
  return onPrice || (v !== undefined && Math.abs(v) < 1) ? Math.max(2, priceScale) : 2;
}

/** The row of `inst` as text for the chart image: its title and, when `showValues`, the values at the last bar. */
export function indicatorLine(
  state: IndicatorState,
  inst: IndicatorInstance,
  at: Map<string, number> | undefined,
  theme: ChartTheme,
  priceScale: number,
  showValues: boolean,
): LegendLine {
  const info = state.info(inst.moduleId);
  const line: LegendLine = [{ text: info ? indicatorTitle(info, inst) : inst.moduleId, color: theme.fg, gap: 8 }];
  if (!showValues) return line;
  for (const s of info?.meta.series ?? []) {
    if (s.kind !== "line" && s.kind !== "histogram") continue;
    const v = at?.get(s.id);
    const color = theme.indicatorPalette[inst.colors[s.id] ?? s.color] ?? theme.fg;
    line.push({ text: v === undefined ? "—" : formatValue(v, valueDecimals(s.pane === "price", v, priceScale)), color, gap: 8 });
  }
  return line;
}

interface RowProps extends Omit<IndicatorLegendProps, "hostHeight" | "prices"> {
  inst: IndicatorInstance;
  /** Runs a hide, show or remove; a failure is shown under the rows. */
  action: (p: Promise<void>) => void;
}

function Row({ state, values, theme, priceScale, showValues, volumeHidden, onSettings, inst, action }: RowProps) {
  const info = state.info(inst.moduleId);
  const name = info?.meta.name ?? inst.moduleId;
  const result = inst.hidden ? undefined : state.result(inst.instance);
  const at = values.get(inst.instance);
  const error = result?.error ?? null;
  // The agent's (a replay's marks): shown, never changed here.
  const agent = state.isAgent(inst.instance);
  return (
    <div
      className="ind-row"
      data-testid="indicator-legend-row"
      data-instance={inst.instance}
      data-hidden={inst.hidden}
      data-error={error !== null}
      data-agent={agent}
    >
      <span className="ind-title" data-testid="indicator-title">
        {info ? indicatorTitle(info, inst) : name}
      </span>
      {agent && (
        <span className="ind-badge ind-agent" data-testid="indicator-agent" title={t("agent.tag.title")}>
          {t("agent.tag")}
        </span>
      )}
      {info &&
        at &&
        showValues &&
        info.meta.series.map((s) => {
          if (s.kind !== "line" && s.kind !== "histogram") return null;
          const v = at.get(s.id);
          const color = theme.indicatorPalette[inst.colors[s.id] ?? s.color] ?? theme.fg;
          const decimals = valueDecimals(s.pane === "price", v, priceScale);
          return (
            <span key={s.id} className="ind-value mono" data-testid="indicator-value" style={{ color }}>
              {v === undefined ? "—" : formatValue(v, decimals)}
            </span>
          );
        })}
      {volumeHidden && drawsOnVolume(inst.moduleId) && (
        <span className="ind-badge" data-testid="indicator-volume-hidden">
          {t("indicators.volumeHidden")}
        </span>
      )}
      {info?.repaints && (
        <span className="ind-badge" data-testid="indicator-repaints">
          {t("indicators.repaints")}
        </span>
      )}
      {error !== null && (
        <span className="ind-error" data-testid="indicator-error" style={{ color: theme.down }}>
          {t("indicators.failed", { name, error })}
        </span>
      )}
      {!agent && (
        <span className="ind-actions">
          <button
            className="ind-action"
            aria-label={inst.hidden ? t("indicators.show") : t("indicators.hide")}
            title={inst.hidden ? t("indicators.show") : t("indicators.hide")}
            onClick={() => action(state.update(inst.instance, { hidden: !inst.hidden }))}
          >
            {inst.hidden ? <EyeOff size={14} /> : <Eye size={14} />}
          </button>
          {info && (
            <button
              className="ind-action"
              aria-label={t("indicators.settings")}
              title={t("indicators.settings")}
              onClick={(e) => onSettings(inst.instance, e.currentTarget.closest<HTMLElement>(".ind-row")!)}
            >
              <Settings2 size={14} />
            </button>
          )}
          <button
            className="ind-action"
            aria-label={t("indicators.remove")}
            title={t("indicators.remove")}
            onClick={() => action(state.remove(inst.instance))}
          >
            <X size={14} />
          </button>
        </span>
      )}
    </div>
  );
}

/**
 * One row per chart indicator: on the price plot under the main legend, or at the top
 * of its own pane (laid out like the chart lays the panes out).
 */
export function IndicatorLegend(props: IndicatorLegendProps) {
  const { state, hostHeight } = props;
  const own = state.layers().filter(hasOwnPane);
  const layout = layoutPanes(hostHeight - TIME_AXIS_HEIGHT, own.length, props.volume ? VOLUME_HEIGHT : 0);
  const { panes } = layout;
  const paneOf = new Map(own.map((l, i) => [l.instance, i]));
  const all = state.allInstances();
  const priceRows = all.filter((i) => !paneOf.has(i.instance));
  const [error, setError] = useState<string | null>(null);
  const action = (p: Promise<void>) => {
    setError(null);
    p.catch((e: unknown) => setError(e instanceof Error ? e.message : String(e)));
  };
  return (
    <>
      {(priceRows.length > 0 || error !== null) && (
        <div className="ind-legend" data-pane="price" style={{ top: priceRowsTop(props.prices ? 2 : 1) + (props.below ?? 0) }}>
          {priceRows.map((inst) => (
            <Row key={inst.instance} {...props} inst={inst} action={action} />
          ))}
          {error !== null && (
            <span className="ind-error" data-testid="indicator-action-error" role="alert" style={{ color: props.theme.down }}>
              {error}
            </span>
          )}
        </div>
      )}
      {layout.volume && (
        <div className="ind-legend" data-pane="volume" data-testid="volume-legend" style={{ top: layout.volume.top + PANE_ROWS_INSET }}>
          {props.volume}
        </div>
      )}
      {all.map((inst) => {
        const pane = paneOf.get(inst.instance);
        if (pane === undefined) return null;
        return (
          <div key={inst.instance} className="ind-legend" data-pane="own" style={{ top: panes[pane]!.top + PANE_ROWS_INSET }}>
            <Row {...props} inst={inst} action={action} />
          </div>
        );
      })}
    </>
  );
}
