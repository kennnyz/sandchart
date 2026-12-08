import { Camera, Check, ChevronDown, PowerOff, RefreshCw, Wifi, WifiOff, type LucideIcon, Rewind, Moon, PanelRightOpen, Settings, SquareFunction, Sun } from "lucide-react";
import type { ConnectionState, InstrumentId, TimeframeCode } from "../backend/types";
import { t } from "../i18n";
import type { ReplayPhase } from "../state/replay";
import { altShortcutLabel, shortcutLabel, sourceName } from "../labels";
import { TimeframePicker } from "./TimeframePicker";
import { ChartTypeButton } from "./ChartTypeButton";
import type { ChartTypeId } from "../chart/types/registry";

export interface TopBarProps {
  current: InstrumentId | null;
  tf: TimeframeCode;
  onTf: (tf: TimeframeCode) => void;
  chartType: ChartTypeId;
  onChartType: (id: ChartTypeId) => void;
  logScale: boolean;
  onLogScale: (on: boolean) => void;
  connection: ConnectionState;
  /** The open pair's module is off: the connection says nothing about it. */
  moduleOff: boolean;
  theme: "dark" | "light";
  onTheme: (t: "dark" | "light") => void;
  onSettings: () => void;
  /** Copies an image of the chart. */
  onCopyImage: () => void;
  /** An image was just copied: the camera shows a check. */
  copied: boolean;
  onSearch: () => void;
  onIndicators: () => void;
  /** Off: the button starts picking a replay start; otherwise it ends the replay. */
  replayPhase: ReplayPhase;
  onReplay: () => void;
  /** When the watchlist is hidden, a button here brings it back. */
  watchlistHidden: boolean;
  onShowWatchlist: () => void;
}

const CONN_ICONS: Record<ConnectionState | "off", LucideIcon> = {
  connected: Wifi,
  connecting: RefreshCw,
  reconnecting: RefreshCw,
  offline: WifiOff,
  off: PowerOff,
};

/** The brand mark from assets/brand (viewBox 0 0 342 350), filled with `fg`. */
function LogoMark() {
  return (
    <svg viewBox="0 0 342 350" aria-hidden="true">
      <polygon points="140,0 342,0 289,140 87,140" />
      <polygon points="87,140 254,210 131,210" />
      <polygon points="53,210 254,210 201,350 0,350" />
    </svg>
  );
}

export function TopBar(p: TopBarProps) {
  const connection = t(p.moduleOff ? "conn.moduleOff" : `conn.${p.connection}`);
  const connState = p.moduleOff ? "off" : p.connection;
  // In the compact top bar the state is an icon of its own instead of a dot and a word.
  const ConnIcon = CONN_ICONS[connState];
  return (
    <header className="topbar">
      <div className="brand">
        <LogoMark />
        <span className="wordmark">{t("app.name")}</span>
      </div>
      <div className="divider" />
      <button
        className="symbol-button"
        data-testid="symbol-button"
        title={t("topbar.symbol.title", { shortcut: shortcutLabel("K") })}
        onClick={p.onSearch}
      >
        <span className="symbol mono">{p.current?.symbol ?? ""}</span>
        <span className="source">{p.current ? sourceName(p.current.source) : ""}</span>
        <ChevronDown size={14} />
      </button>
      <TimeframePicker value={p.tf} onChange={p.onTf} />
      <ChartTypeButton value={p.chartType} onChange={p.onChartType} />
      <div className="divider" />
      <button
        className="log-switch"
        role="switch"
        aria-checked={p.logScale}
        title={t("topbar.log.title")}
        onClick={() => p.onLogScale(!p.logScale)}
      >
        {t("topbar.log")}
        <span className="switch" />
      </button>
      <div className="divider" />
      <button
        className="text-button with-icon"
        data-testid="indicators-button"
        aria-haspopup="dialog"
        title={t("indicators.button")}
        onClick={p.onIndicators}
      >
        <SquareFunction size={14} />
        <span className="topbar-label">{t("indicators.button")}</span>
      </button>
      <button
        className="text-button with-icon"
        data-testid="replay-button"
        aria-pressed={p.replayPhase !== "off"}
        title={p.replayPhase === "off" ? t("replay.button.title") : t("replay.exit")}
        disabled={!p.current}
        onClick={p.onReplay}
      >
        <Rewind size={14} />
        <span className="topbar-label">{t("replay.button")}</span>
      </button>
      <div className="spacer" />
      <div className="connection" data-testid="connection" data-state={connState} title={connection} role="status" aria-label={connection}>
        <span className="dot" data-state={connState} />
        <span className="topbar-label">{connection}</span>
        <ConnIcon className="conn-icon" size={16} aria-hidden="true" />
      </div>
      <button
        className="icon-button"
        data-testid="camera-button"
        title={`${t("snapshot.button")} (${altShortcutLabel("C")})`}
        aria-label={t("snapshot.button")}
        data-copied={p.copied}
        onClick={p.onCopyImage}
      >
        {p.copied ? <Check size={16} /> : <Camera size={16} />}
      </button>
      <button
        className="icon-button"
        data-testid="theme-button"
        title={p.theme === "dark" ? t("topbar.theme.toLight") : t("topbar.theme.toDark")}
        onClick={() => p.onTheme(p.theme === "dark" ? "light" : "dark")}
      >
        {p.theme === "dark" ? <Moon size={16} /> : <Sun size={16} />}
      </button>
      <button
        className="icon-button"
        data-testid="settings-button"
        aria-haspopup="dialog"
        title={t("settings.open.title", { shortcut: shortcutLabel(",") })}
        aria-label={t("settings.title")}
        onClick={p.onSettings}
      >
        <Settings size={16} />
      </button>
      {p.watchlistHidden && (
        <button
          className="icon-button"
          data-testid="watchlist-show"
          title={t("watchlist.show")}
          onClick={p.onShowWatchlist}
        >
          <PanelRightOpen size={16} />
        </button>
      )}
    </header>
  );
}
