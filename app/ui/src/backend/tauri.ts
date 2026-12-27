import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { SettingValue } from "../settings";
import type {
  AgentSessionEvent,
  Alert,
  Backend,
  ComputedIndicator,
  ConnectionState,
  IndicatorResult,
  LiveEvent,
  Marker,
  UpdateProgress,
} from "./types";

/** `compute_indicators` as Rust sends it: JSON has no NaN, so a gap is `null`. */
interface WireResult {
  instance: string;
  result:
    | {
        ok: Omit<ComputedIndicator, "series"> & {
          series: { id: string; data: { values: (number | null)[] } | { markers: Marker[] } }[];
        };
      }
    | { err: string };
}

/** `null` becomes NaN, never 0, so a gap stays a gap. */
function fromWire(r: WireResult): IndicatorResult {
  if ("err" in r.result) return { instance: r.instance, result: r.result };
  const { series, ...rest } = r.result.ok;
  return {
    instance: r.instance,
    result: {
      ok: {
        ...rest,
        series: series.map((s) => ({
          id: s.id,
          data: "values" in s.data
            ? { values: Float64Array.from(s.data.values, (v) => v ?? NaN) }
            : s.data,
        })),
      },
    },
  };
}

let reset: Promise<void> | null = null;

/**
 * Drops live streams a previous page load left behind. Runs once; every later call
 * returns the same promise, and `subscribeLive` waits for it so a new stream is never
 * dropped by a late reset.
 */
export function resetSubscriptions(): Promise<void> {
  reset ??= invoke<void>("unsubscribe_all").catch((e: unknown) => console.error("unsubscribe_all failed", e));
  return reset;
}

// Command arguments are camelCase here; Tauri maps them to the snake_case Rust names.
export const tauriBackend: Backend = {
  searchInstruments: (query) => invoke("search_instruments", { query }),
  getCandles: (id, tf, before) =>
    invoke("get_candles", {
      source: id.source,
      symbol: id.symbol,
      tf,
      before: before ?? null,
    }),
  async subscribeLive(id, tf, onEvent) {
    await resetSubscriptions();
    // The channel exists before the call, so no event can arrive before it is listening.
    const channel = new Channel<LiveEvent>();
    channel.onmessage = onEvent;
    const subscription = await invoke<number>("subscribe_live", {
      source: id.source,
      symbol: id.symbol,
      tf,
      onEvent: channel,
    });
    return () => {
      channel.onmessage = () => {};
      void invoke("unsubscribe_live", { id: subscription });
    };
  },
  getWatchlist: () => invoke("get_watchlist"),
  setWatchlist: (ids) => invoke("set_watchlist", { ids }),
  getWatchlistQuotes: () => invoke("get_watchlist_quotes"),
  getConnection: () => invoke("get_connection"),
  onConnection: (cb) =>
    listen<ConnectionState>("connection", (e) => cb(e.payload)),
  instrumentsReady: () => invoke("get_instruments_ready"),
  onInstrumentsSynced: (cb) => listen("instruments-synced", () => cb()),
  listIndicators: () => invoke("list_indicators"),
  // Tauri 2 deserializes a Rust `Vec<u8>` from a JSON array, not from a typed array.
  inspectIndicator: (bytes) => invoke("inspect_indicator", { bytes: Array.from(bytes) }),
  installIndicator: (bytes) => invoke("install_indicator", { bytes: Array.from(bytes) }),
  removeIndicator: (id) => invoke("remove_indicator", { id }),
  getChartIndicators: () => invoke("get_chart_indicators"),
  setChartIndicators: (items) => invoke("set_chart_indicators", { items }),
  async computeIndicators(id, tf, fromTime) {
    const wire = await invoke<WireResult[]>("compute_indicators", {
      source: id.source,
      symbol: id.symbol,
      tf,
      fromTime,
    });
    return wire.map(fromWire);
  },
  getDrawings: (id) => invoke("get_drawings", { source: id.source, symbol: id.symbol }),
  saveDrawing: (drawing) => invoke("save_drawing", { drawing }),
  deleteDrawing: (id) => invoke("delete_drawing", { id }),
  saveDrawings: (drawings) => invoke("save_drawings", { drawings }),
  deleteDrawings: (ids) => invoke("delete_drawings", { ids }),
  getPositionOutcomes: (id, tf, positions) =>
    invoke("get_position_outcomes", { source: id.source, symbol: id.symbol, tf, positions }),
  replayStart: (id, base, startTime) =>
    invoke("replay_start", { source: id.source, symbol: id.symbol, base, startTime }),
  replayStep: (n) => invoke("replay_step", { n }),
  replaySetBase: (base) => invoke("replay_set_base", { base }),
  replayCommand: (command) => invoke("replay_command", { command }),
  replaySetAccount: (account) => invoke("replay_set_account", { account }),
  replayState: (tf, cursor, tradesFrom) => invoke("replay_state", { tf, cursor, tradesFrom }),
  replaySave: () => invoke("replay_save"),
  // A typed array goes as the raw request body: up to 32 MiB without a JSON array of numbers.
  replayOpen: (bytes) => invoke("replay_open", bytes),
  replayExit: () => invoke("replay_exit"),
  snapshotSave: (png, name) => invoke("snapshot_save", png, { headers: { "x-file-name": name } }),
  snapshotCopy: (png) => invoke("snapshot_copy", png),
  replayMarks: (tf) => invoke("replay_marks", { tf }),
  async replayMarkIndicators(tf, fromTime) {
    const wire = await invoke<WireResult[]>("replay_mark_indicators", { tf, fromTime });
    return wire.map(fromWire);
  },
  agentSessions: () => invoke("agent_sessions"),
  replayFollow: (id) => invoke("replay_follow", { id }),
  replayUnfollow: () => invoke("replay_unfollow"),
  replayFollowStatus: () => invoke("replay_follow_status"),
  replayFollowPause: (paused) => invoke("replay_follow_pause", { paused }),
  replayFollowSeek: (cut) => invoke("replay_follow_seek", { cut }),
  replayFollowStep: (forward) => invoke("replay_follow_step", { forward }),
  replayReview: () => invoke("replay_review"),
  replayFollowSpeed: (barsPerSecond) => invoke("replay_follow_speed", { barsPerSecond }),
  onAgentSession(cb) {
    const unlisten = listen<AgentSessionEvent>("agent-session", (e) => cb(e.payload));
    return () => void unlisten.then((stop) => stop());
  },
  getAlerts: () => invoke("get_alerts"),
  setAlert: (alert) => invoke("set_alert", { alert }),
  rearmAlert: (id) => invoke("rearm_alert", { id }),
  deleteAlert: (id) => invoke("delete_alert", { id }),
  onAlertFired: (cb) => listen<Alert>("alert-fired", (e) => cb(e.payload)),
  onAlertsChanged: (cb) => listen("alerts-changed", () => cb()),
  getSettings: () => invoke("get_settings"),
  setSetting: (key, value) => invoke("set_setting", { key, value }),
  importLegacySettings: (old) => invoke("import_legacy_settings", { old }),
  onSettingsChanged: (cb) => listen<Record<string, SettingValue>>("settings-changed", (e) => cb(e.payload)),
  getModules: () => invoke("get_modules"),
  setModuleEnabled: (id, enabled, consentRev) => invoke("set_module_enabled", { id, enabled, consentRev }),
  clearModuleData: (id) => invoke("clear_module_data", { id }),
  getDataInfo: () => invoke("get_data_info"),
  onModulesChanged: (cb) => listen("modules-changed", () => cb()),
  setLanguage: (lang) => invoke("set_language", { lang }),
  checkUpdate: () => invoke("check_update"),
  async installUpdate(onProgress) {
    const channel = new Channel<UpdateProgress>();
    channel.onmessage = onProgress;
    await invoke<void>("install_update", { onProgress: channel });
  },
};
