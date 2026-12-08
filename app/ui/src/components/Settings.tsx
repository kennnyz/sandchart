import { X } from "lucide-react";
import { useEffect, useRef, useState, useSyncExternalStore, type KeyboardEvent, type ReactNode } from "react";
import { version } from "../../package.json";
import { CANDLE_PRESETS, type CandlePreset } from "../chart/candleColors";
import { dark, light } from "../chart/theme";
import { CHART_TYPES } from "../chart/types/registry";
import type { Backend, DataInfo } from "../backend/types";
import { toProblem } from "../backend/types";
import { hasRing, restoreFocus } from "../focus";
import { t } from "../i18n";
import { shortcutSections } from "../shortcuts";
import { playAlertSound } from "../sound";
import { settings, settingsLoadError, startSettings } from "../state/appSettings";
import type { DrawingStore } from "../state/drawings";
import type { ModuleStore } from "../state/modules";
import type { ReplayStore } from "../state/replay";
import { useSetting } from "../state/settings";
import type { UpdateStore } from "../state/update";
import { ModuleRow } from "./ModuleRow";
import { useDismiss } from "./useDismiss";
import { updateStatusText } from "./VersionPopover";

export const SETTINGS_SECTIONS = ["appearance", "chart", "modules", "data", "shortcuts", "about"] as const;
export type SettingsSection = (typeof SETTINGS_SECTIONS)[number];
/** The sections whose controls show stored settings: without the settings they are off. */
const STORED_SECTIONS: readonly SettingsSection[] = ["appearance", "chart", "about"];

export interface SettingsProps {
  section: SettingsSection;
  onSection: (s: SettingsSection) => void;
  onClose: () => void;
  drawings: DrawingStore;
  replay: ReplayStore;
  updates: UpdateStore;
  modules: ModuleStore;
  backend: Pick<Backend, "getDataInfo">;
}

/** One of a few choices, as a row of buttons; the arrow keys move the choice. */
function Segment<T extends string>(p: {
  label: string;
  value: T;
  options: readonly (readonly [value: T, text: string])[];
  onChange: (v: T) => void;
  testid: string;
}) {
  const onKey = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (step === 0) return;
    e.preventDefault();
    const at = p.options.findIndex(([v]) => v === p.value);
    const next = p.options[(at + step + p.options.length) % p.options.length]![0];
    p.onChange(next);
    e.currentTarget.querySelector<HTMLElement>(`[data-value="${next}"]`)?.focus();
  };
  return (
    <div className="settings-seg" role="radiogroup" aria-label={p.label} data-testid={p.testid} onKeyDown={onKey}>
      {p.options.map(([v, text]) => (
        <button
          key={v}
          type="button"
          role="radio"
          aria-checked={v === p.value}
          tabIndex={v === p.value ? 0 : -1}
          data-value={v}
          className="text-button"
          onClick={() => p.onChange(v)}
        >
          {text}
        </button>
      ))}
    </div>
  );
}

function Row({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <div className="settings-row">
      <span className="settings-label">
        {label}
        {hint && <span className="settings-hint">{hint}</span>}
      </span>
      {children}
    </div>
  );
}

/** A setting that is on or off: the whole row is the switch. */
function SwitchRow(p: { label: string; hint?: string; on: boolean; onChange: (on: boolean) => void; testid: string }) {
  return (
    <button type="button" className="settings-row settings-switch" role="switch" aria-checked={p.on} data-testid={p.testid} onClick={() => p.onChange(!p.on)}>
      <span className="settings-label">
        {p.label}
        {p.hint && <span className="settings-hint">{p.hint}</span>}
      </span>
      <span className="switch" />
    </button>
  );
}

/** Four candles of a preset on the ground of each theme, so the choice is seen before it is made. */
function CandleSample({ preset }: { preset: CandlePreset }) {
  // Open, close, high, low in a 0..40 box (y grows down): up, down, up, down.
  const bars = [
    [30, 14, 10, 34],
    [16, 28, 12, 32],
    [26, 8, 4, 30],
    [12, 24, 8, 28],
  ] as const;
  return (
    <div className="candle-sample" data-testid="candle-sample" data-preset={preset}>
      {[dark, light].map((th) => {
        const colors = CANDLE_PRESETS[preset][th.name];
        return (
          <svg key={th.name} width="64" height="40" viewBox="0 0 64 40" style={{ background: th.bg }} aria-hidden="true">
            {bars.map(([o, c, hi, lo], i) => {
              const side = c <= o ? colors.up : colors.down;
              const x = 8 + i * 14;
              return (
                <g key={i}>
                  <line x1={x + 3.5} x2={x + 3.5} y1={hi} y2={lo} stroke={side.wick} />
                  <rect x={x + 0.5} y={Math.min(o, c) + 0.5} width={6} height={Math.abs(o - c) - 1} fill={side.body} stroke={side.border} />
                </g>
              );
            })}
          </svg>
        );
      })}
    </div>
  );
}

function Appearance() {
  const theme = useSetting(settings, "appearance.theme");
  const language = useSetting(settings, "appearance.language");
  const watchlist = useSetting(settings, "layout.watchlistVisible");
  const candles = useSetting(settings, "appearance.candles");
  return (
    <>
      <div className="ind-section">{t("settings.group.interface")}</div>
      <Row label={t("settings.theme")}>
        <Segment
          label={t("settings.theme")}
          testid="settings-theme"
          value={theme}
          options={[
            ["dark", t("settings.theme.dark")],
            ["light", t("settings.theme.light")],
          ]}
          onChange={(v) => void settings.set("appearance.theme", v)}
        />
      </Row>
      <Row label={t("settings.language")}>
        <Segment
          label={t("settings.language")}
          testid="settings-language"
          value={language}
          options={[
            ["auto", t("settings.language.auto")],
            // A language is named in itself, whatever the UI language.
            ["en", "English"],
            ["ru", "Русский"],
          ]}
          onChange={(v) => void settings.set("appearance.language", v)}
        />
      </Row>
      <div className="ind-section">{t("settings.group.candles")}</div>
      <Row label={t("settings.candles.title")}>
        <Segment
          label={t("settings.candles.title")}
          testid="settings-candles"
          value={candles}
          options={[
            ["mono", t("settings.candles.mono")],
            ["classic", t("settings.candles.classic")],
            ["safe", t("settings.candles.safe")],
          ]}
          onChange={(v) => void settings.set("appearance.candles", v)}
        />
      </Row>
      <CandleSample preset={candles} />
      <div className="ind-section">{t("settings.group.layout")}</div>
      <SwitchRow
        label={t("settings.watchlist")}
        hint={t("settings.watchlist.hint")}
        testid="settings-watchlist"
        on={watchlist}
        onChange={(on) => void settings.set("layout.watchlistVisible", on)}
      />
    </>
  );
}

function Chart({ drawings, replay }: Pick<SettingsProps, "drawings" | "replay">) {
  useSyncExternalStore(drawings.subscribe, drawings.version);
  useSyncExternalStore(replay.subscribe, replay.version);
  const qtyMode = useSetting(settings, "replay.qtyMode");
  const sound = useSetting(settings, "alerts.sound");
  const volume = useSetting(settings, "alerts.volume");
  const chartType = useSetting(settings, "chart.type");
  const volumeMode = useSetting(settings, "chart.volumeMode");
  const restoreLast = useSetting(settings, "chart.restoreLast");
  const countdown = useSetting(settings, "chart.countdown");
  const typeToSearch = useSetting(settings, "chart.typeToSearch");
  const snapshotMark = useSetting(settings, "chart.snapshotMark");
  const snapshotAlerts = useSetting(settings, "chart.snapshotAlerts");
  const legendPrices = useSetting(settings, "chart.legendPrices");
  const legendValues = useSetting(settings, "chart.legendIndicatorValues");
  return (
    <>
      <div className="ind-section">{t("settings.group.chart")}</div>
      <Row label={t("settings.chart.type")}>
        <Segment
          label={t("settings.chart.type")}
          testid="settings-chart-type"
          value={chartType}
          options={CHART_TYPES.map((ct) => [ct.id, t(ct.labelKey)] as const)}
          onChange={(v) => void settings.set("chart.type", v)}
        />
      </Row>
      <Row label={t("settings.chart.volume")}>
        <Segment
          label={t("settings.chart.volume")}
          testid="settings-volume"
          value={volumeMode}
          options={[
            ["overlay", t("settings.chart.volume.overlay")],
            ["pane", t("settings.chart.volume.pane")],
            ["hidden", t("settings.chart.volume.hidden")],
          ]}
          onChange={(v) => void settings.set("chart.volumeMode", v)}
        />
      </Row>
      <SwitchRow
        label={t("settings.chart.countdown")}
        testid="settings-countdown"
        on={countdown}
        onChange={(on) => void settings.set("chart.countdown", on)}
      />
      <SwitchRow
        label={t("settings.chart.legendPrices")}
        hint={t("settings.chart.legend.hint")}
        testid="settings-legend-prices"
        on={legendPrices}
        onChange={(on) => void settings.set("chart.legendPrices", on)}
      />
      <SwitchRow
        label={t("settings.chart.legendValues")}
        testid="settings-legend-values"
        on={legendValues}
        onChange={(on) => void settings.set("chart.legendIndicatorValues", on)}
      />
      <SwitchRow
        label={t("settings.chart.typeToSearch")}
        hint={t("settings.chart.typeToSearch.hint")}
        testid="settings-type-to-search"
        on={typeToSearch}
        onChange={(on) => void settings.set("chart.typeToSearch", on)}
      />
      <SwitchRow
        label={t("settings.chart.restoreLast")}
        testid="settings-restore-last"
        on={restoreLast}
        onChange={(on) => void settings.set("chart.restoreLast", on)}
      />
      <div className="ind-section">{t("settings.group.image")}</div>
      <SwitchRow
        label={t("settings.snapshot.mark")}
        testid="settings-snapshot-mark"
        on={snapshotMark}
        onChange={(on) => void settings.set("chart.snapshotMark", on)}
      />
      <SwitchRow
        label={t("settings.snapshot.alerts")}
        hint={t("settings.snapshot.includes")}
        testid="settings-snapshot-alerts"
        on={snapshotAlerts}
        onChange={(on) => void settings.set("chart.snapshotAlerts", on)}
      />
      <div className="ind-section">{t("settings.group.drawings")}</div>
      <SwitchRow
        label={t("settings.magnet")}
        testid="settings-magnet"
        on={drawings.state.magnet}
        onChange={(on) => on !== drawings.state.magnet && drawings.state.toggleMagnet()}
      />
      <div className="ind-section">{t("settings.group.replay")}</div>
      <Row label={t("settings.replay.qtyMode")}>
        <Segment
          label={t("settings.replay.qtyMode")}
          testid="settings-qty-mode"
          value={qtyMode}
          options={[
            ["qty", t("settings.replay.qtyMode.qty")],
            ["quote", t("settings.replay.qtyMode.quote")],
          ]}
          onChange={(v) => replay.state.setQtyMode(v)}
        />
      </Row>
      <SwitchRow
        label={t("settings.replay.resultsCollapsed")}
        testid="settings-results-collapsed"
        on={replay.state.resultsCollapsed}
        onChange={(on) => on !== replay.state.resultsCollapsed && replay.state.toggleResults()}
      />
      <div className="ind-section">{t("settings.group.alerts")}</div>
      <SwitchRow
        label={t("settings.alertsSound")}
        hint={t("settings.alertsSound.hint")}
        testid="settings-alerts-sound"
        on={sound}
        onChange={(on) => void settings.set("alerts.sound", on)}
      />
      <Row label={t("settings.alertsVolume")}>
        <span className="settings-volume">
          <input
            type="range"
            min={0}
            max={100}
            step={5}
            value={volume}
            disabled={!sound}
            aria-label={t("settings.alertsVolume")}
            data-testid="settings-alerts-volume"
            onChange={(e) => void settings.set("alerts.volume", Number(e.target.value))}
          />
          <span className="mono">{volume}%</span>
          <button type="button" className="text-button" data-testid="settings-test-sound" disabled={!sound} onClick={() => playAlertSound(volume / 100)}>
            {t("settings.testSound")}
          </button>
        </span>
      </Row>
    </>
  );
}

function Modules({ modules, updates }: Pick<SettingsProps, "modules" | "updates">) {
  useSyncExternalStore(modules.subscribe, modules.version);
  useSyncExternalStore(updates.subscribe, updates.version);
  const s = modules.state;
  // The candle counts move while the app runs: read them when the section opens.
  useEffect(() => void s.load(), [s]);
  // A refused switch is said in its row; it does not wait there for the next visit.
  useEffect(() => () => s.dismiss(), [s]);
  return (
    <>
      <p className="settings-note module-intro">{t("modules.intro")}</p>
      {s.loadError !== null && (
        <div className="settings-hint pop-error" data-testid="modules-load-error">
          {t("modules.loadFailed", { error: s.loadError })}
        </div>
      )}
      {s.list.map((m) => (
        <ModuleRow key={m.id} module={m} modules={s} autoCheck={updates.state.auto} />
      ))}
    </>
  );
}

/** "46.0": megabytes with one decimal. */
function megabytes(bytes: number): string {
  return (bytes / (1024 * 1024)).toFixed(1);
}

function Data({ modules, backend }: Pick<SettingsProps, "modules" | "backend">) {
  useSyncExternalStore(modules.subscribe, modules.version);
  const [info, setInfo] = useState<DataInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    backend
      .getDataInfo()
      .then((i) => alive && setInfo(i))
      .catch((e: unknown) => alive && setError(toProblem(e).message));
    return () => {
      alive = false;
    };
  }, [backend]);
  return (
    <>
      <div className="ind-section">{t("settings.group.data")}</div>
      <div className="settings-row settings-value">
        <span className="settings-label">{t("settings.dataFolder")}</span>
        <span className="mono selectable" data-testid="settings-data-folder">
          {info?.dataDir ?? (error === null ? "…" : "—")}
        </span>
      </div>
      <Row label={t("settings.dbSize")}>
        <span className="mono" data-testid="settings-db-size">
          {info ? t("settings.dbSize.value", { n: megabytes(info.dbBytes) }) : error === null ? "…" : "—"}
        </span>
      </Row>
      {error !== null && (
        <div className="settings-hint pop-error" data-testid="settings-data-error">
          {error}
        </div>
      )}
      <div className="ind-section">{t("settings.group.network")}</div>
      <Row label={t("modules.allowed")} hint={t("modules.allowed.hint")}>
        <span className="mono" data-testid="settings-allowed-hosts">
          {modules.state.loaded ? modules.state.allowedHosts() : "…"}
        </span>
      </Row>
    </>
  );
}

function Shortcuts() {
  const typeToSearch = useSetting(settings, "chart.typeToSearch");
  return (
    <div className="shortcuts-body" data-testid="shortcuts">
      {shortcutSections(typeToSearch).map((s) => (
        <section key={s.id} className="shortcuts-section" data-testid={`shortcuts-${s.id}`}>
          <div className="ind-section">{s.title}</div>
          {s.rows.map((r) => (
            <div key={r.keys} className="shortcuts-row">
              <span>{r.label}</span>
              <kbd className="mono">{r.keys}</kbd>
            </div>
          ))}
        </section>
      ))}
    </div>
  );
}

function About({ updates }: Pick<SettingsProps, "updates">) {
  useSyncExternalStore(updates.subscribe, updates.version);
  const s = updates.state;
  const checkFailed = s.phase === "error" && s.failed === "check";
  const busy = s.phase === "checking" || s.phase === "downloading" || s.phase === "installing" || s.phase === "restarting";
  return (
    <>
      <div className="settings-about">
        Sandchart <span className="mono">{version}</span>
      </div>
      <div className="ind-section">{t("settings.group.updates")}</div>
      <div className="settings-row settings-check">
        <button className="text-button bordered" data-testid="settings-update-check" disabled={busy} onClick={() => void s.checkNow()}>
          {checkFailed ? t("update.retry") : t("update.check")}
        </button>
        <span className={checkFailed ? "settings-hint pop-error" : "settings-hint"} data-testid="settings-update-status">
          {updateStatusText(s)}
        </span>
      </div>
      <SwitchRow label={t("update.auto")} hint={t("update.hosts")} testid="settings-update-auto" on={s.auto} onChange={(on) => s.setAuto(on)} />
    </>
  );
}

/**
 * The settings window: sections on the left, the chosen one on the right. A change applies at
 * once. Esc, × or a press outside closes it; while it is open the rest of the app is inert, so
 * Tab stays inside.
 */
export function Settings(p: SettingsProps) {
  const scrimRef = useRef<HTMLDivElement>(null);
  const ref = useRef<HTMLDivElement>(null);
  useDismiss(true, p.onClose, ref);
  const failure = useSyncExternalStore(
    (cb) => settings.subscribe(() => cb()),
    () => settings.failure,
  );
  const [loadError, setLoadError] = useState(settingsLoadError);

  // The rest of the app takes no focus while the window is open; focus goes into the window
  // and back to where it was on close.
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    const ring = hasRing(before);
    const scrim = scrimRef.current;
    const others = [...(scrim?.parentElement?.children ?? [])].filter((el): el is HTMLElement => el !== scrim && el instanceof HTMLElement && !el.inert);
    for (const el of others) el.inert = true;
    ref.current?.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')?.focus();
    return () => {
      for (const el of others) el.inert = false;
      if (before) restoreFocus(before, ring);
    };
  }, []);

  const onTabKey = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (step === 0) return;
    e.preventDefault();
    const at = SETTINGS_SECTIONS.indexOf(p.section);
    const next = SETTINGS_SECTIONS[(at + step + SETTINGS_SECTIONS.length) % SETTINGS_SECTIONS.length]!;
    p.onSection(next);
    e.currentTarget.querySelector<HTMLElement>(`#settings-tab-${next}`)?.focus();
  };

  const retry = () => void startSettings().then(() => setLoadError(settingsLoadError()));

  return (
    <div className="scrim" ref={scrimRef}>
      <div ref={ref} className="ind-dialog settings" role="dialog" aria-modal="true" aria-label={t("settings.title")} data-testid="settings">
        <div className="ind-dialog-header">
          <span>{t("settings.title")}</span>
          <button className="icon-button" aria-label={t("settings.close")} title={t("settings.close")} data-testid="settings-close" onClick={p.onClose}>
            <X size={16} />
          </button>
        </div>
        <div className="settings-main">
          <div className="settings-nav" role="tablist" aria-orientation="vertical" aria-label={t("settings.title")} onKeyDown={onTabKey}>
            {SETTINGS_SECTIONS.map((s) => (
              <button
                key={s}
                id={`settings-tab-${s}`}
                type="button"
                role="tab"
                aria-selected={s === p.section}
                aria-controls="settings-panel"
                tabIndex={s === p.section ? 0 : -1}
                className="settings-tab"
                data-testid={`settings-tab-${s}`}
                onClick={() => p.onSection(s)}
              >
                {t(`settings.section.${s}`)}
              </button>
            ))}
          </div>
          <div className="settings-panel" id="settings-panel" role="tabpanel" aria-labelledby={`settings-tab-${p.section}`} data-section={p.section}>
            {/* Without the settings the controls would show defaults that are not the user's. */}
            <fieldset className="settings-fields" disabled={loadError !== null && STORED_SECTIONS.includes(p.section)}>
              {p.section === "appearance" && <Appearance />}
              {p.section === "chart" && <Chart drawings={p.drawings} replay={p.replay} />}
              {p.section === "modules" && <Modules modules={p.modules} updates={p.updates} />}
              {p.section === "data" && <Data modules={p.modules} backend={p.backend} />}
              {p.section === "shortcuts" && <Shortcuts />}
              {p.section === "about" && <About updates={p.updates} />}
            </fieldset>
            {(p.section === "appearance" || p.section === "chart") && <p className="settings-note">{t("settings.applied")}</p>}
          </div>
        </div>
        {loadError !== null && (
          <div className="ind-dialog-error" data-testid="settings-load-error">
            <span>{t("settings.loadFailed", { error: loadError })}</span>
            <button className="text-button bordered" onClick={retry}>
              {t("settings.retry")}
            </button>
          </div>
        )}
        {failure && (
          <div className="ind-dialog-error" data-testid="settings-save-error">
            {t("settings.saveFailed", { error: failure.message })}
          </div>
        )}
      </div>
    </div>
  );
}
