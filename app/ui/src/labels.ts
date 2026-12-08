import { AGENT_CANDLES_DIFFER, type ProblemCode, type TimeframeCode } from "./backend/types";
import type { AgentStatus } from "./state/replay";
import { isMac } from "./chart/drawings/keys";
import { getLanguage, t } from "./i18n";

/** "⌘K" on macOS, "Ctrl K" elsewhere. */
export function shortcutLabel(key: string): string {
  return isMac ? `⌘${key}` : `Ctrl ${key}`;
}

/** "⌥T" on macOS, "Alt T" elsewhere. */
export function altShortcutLabel(key: string): string {
  return isMac ? `⌥${key}` : `Alt ${key}`;
}

/** The Delete key as printed on this platform's keyboard. */
export function deleteKeyLabel(): string {
  return isMac ? "⌫" : "Del";
}

/** The Enter key as printed on this platform's keyboard. */
export function enterKeyLabel(): string {
  return isMac ? "↵" : "Enter";
}

/** Display name of a data source id ("binance" -> "Binance"); unknown ids as they are. */
export function sourceName(source: string): string {
  const key = `source.${source}`;
  const name = t(key);
  return name === key ? source : name;
}

/** The string of `key`, or undefined when there is none (a module or a purpose newer than the strings). */
export function optional(key: string): string | undefined {
  const text = t(key);
  return text === key ? undefined : text;
}

/** Display name of a module id ("binance" -> "Binance spot"); unknown ids as they are. */
export function moduleTitle(id: string): string {
  return optional(`module.${id}.title`) ?? id;
}

const BANNER_KEYS: Record<ProblemCode, string> = {
  module_off: "banner.moduleOff",
  network: "banner.network",
  rate_limited: "banner.rateLimited",
  blocked: "banner.blocked",
  other: "banner.other",
  unsafe_ticks: "banner.unsafeTicks",
};

/**
 * The banner sentence for a problem: what went wrong, then what the chart shows.
 * `cachedUpTo` is the clock time of the newest candle on the chart, null without one.
 * For `module_off`, `source` is the module's name.
 */
export function bannerText(code: ProblemCode, source: string, cachedUpTo: string | null): string {
  const cause = t(BANNER_KEYS[code], { source });
  if (code === "unsafe_ticks" || code === "module_off") return cause;
  const shown = cachedUpTo === null ? t("banner.noCache") : t("banner.cachedUpTo", { time: cachedUpTo });
  return `${cause} ${shown}`;
}

/** The agent status banner's words: the engine's known refusal translated, any other after a translated prefix. */
export function agentStatusText(st: AgentStatus): string {
  if (st.kind !== "failed") return t(`agent.${st.kind}`);
  if (st.message === AGENT_CANDLES_DIFFER) return t("agent.failed.candles");
  return st.message ? t("agent.failed.other", { message: st.message }) : t("agent.failed");
}

const UNITS = { m: "minute", h: "hour", d: "day", w: "week", M: "month" } as const;

/** A timeframe in words, as the timeframe window says what it understood: "15 minutes", "1 день". */
export function timeframeWords(tf: TimeframeCode): string {
  const n = Number(tf.slice(0, -1));
  const unit = UNITS[tf.slice(-1) as keyof typeof UNITS];
  const form = new Intl.PluralRules(getLanguage()).select(n);
  return t(`timeframe.${unit}.${form === "one" || form === "few" || form === "many" ? form : "other"}`, { n });
}
