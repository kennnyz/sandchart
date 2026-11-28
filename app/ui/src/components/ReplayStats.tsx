import { ChevronDown, ChevronUp } from "lucide-react";
import { memo, useMemo, useState } from "react";
import type { MarkNote, ReplayTrade } from "../backend/types";
import { chartDebug } from "../chart/debug";
import { formatCrosshairTime, formatPrice } from "../chart/format";
import { formatR } from "../chart/replay";
import { t, useLanguage, type Language } from "../i18n";
import type { ReplayController } from "../state/replay";

const DASH = "—";
/** Notes the list mounts at first, newest first; each "older" row adds as many again. */
export const NOTES_PAGE = 200;

/** The newest `limit` notes, newest first. */
export function newestNotes(notes: readonly MarkNote[], limit: number): MarkNote[] {
  return notes.slice(Math.max(0, notes.length - limit)).reverse();
}

const NoteRow = memo(function NoteRow({ note, onNote }: { note: MarkNote; onNote: (time: number) => void; lang: Language }) {
  const debug = chartDebug();
  if (debug) debug.noteRowRenders++;
  return (
    <tr className="replay-note-row" data-testid="replay-note-row" data-time={note.time} title={t("replay.notes.show")} onClick={() => onNote(note.time)}>
      <td className="mono">{fillTime(note.time)}</td>
      <td className="replay-note-cell" dir="auto">
        {note.text}
      </td>
    </tr>
  );
});

/**
 * The session's notes, newest first: NOTES_PAGE at a time, rendered again only when the notes
 * (a new marks view) or the language change, never with the bars.
 */
const NotesList = memo(function NotesList({ notes, onNote, lang }: { notes: readonly MarkNote[]; onNote: (time: number) => void; lang: Language }) {
  const [limit, setLimit] = useState(NOTES_PAGE);
  const shown = useMemo(() => newestNotes(notes, limit), [notes, limit]);
  const older = notes.length - shown.length;
  return (
    <div className="replay-trades" id="replay-trades" data-testid="replay-notes" tabIndex={0} aria-label={t("replay.notes")}>
      <table>
        <colgroup>
          <col className="c-time" />
          <col />
        </colgroup>
        <thead>
          <tr>
            <th scope="col">{t("replay.notes.time")}</th>
            <th scope="col">{t("replay.notes.text")}</th>
          </tr>
        </thead>
        <tbody>
          {shown.map((n, i) => (
            // A note's place from the oldest is its identity: notes are only ever added at the end.
            <NoteRow key={notes.length - 1 - i} note={n} onNote={onNote} lang={lang} />
          ))}
          {older > 0 && (
            <tr>
              <td colSpan={2}>
                <button className="text-button" data-testid="replay-notes-older" onClick={() => setLimit((l) => l + NOTES_PAGE)}>
                  {t("replay.notes.older", { n: older })}
                </button>
              </td>
            </tr>
          )}
        </tbody>
      </table>
    </div>
  );
});

/** Coloured only by sign: up above zero, down below, plain at zero. */
function signClass(r: number): string | undefined {
  const s = formatR(r);
  return s === "0.0R" ? undefined : r > 0 ? "up" : "down";
}

function Stat({ id, label, value, tone }: { id: string; label: string; value: string; tone?: string }) {
  return (
    <div className="replay-stat">
      <span className="label">{label}</span>
      <span className={tone ? `value mono ${tone}` : "value mono"} data-testid={`replay-stat-${id}`}>
        {value}
      </span>
    </div>
  );
}

/**
 * When a fill happened: the close time of the candle it filled on, to the minute in UTC, the
 * same on every chart timeframe and update interval.
 */
export const fillTime = (ms: number) => formatCrosshairTime(ms, "1m");

/** Why a trade ended, or that it has not. */
const EXIT_LABEL: Record<ReplayTrade["reason"], string> = {
  take: "replay.trades.take",
  stop: "replay.trades.stop",
  manual: "replay.trades.manual",
  open: "replay.trades.open",
  unfinished: "replay.trades.unfinished",
};

/**
 * One row of the trades table. The controller keeps a closed trade's object as it is, so a step
 * renders only the open trade's row again, however long the list (`lang` changes the text).
 */
const TradeRow = memo(function TradeRow({ tr, n, scale }: { tr: ReplayTrade; n: number; scale: number; lang: Language }) {
  return (
    <tr data-testid="replay-trade" data-reason={tr.reason}>
      <td className="mono">{n}</td>
      <td>{t(tr.side === "long" ? "replay.trades.long" : "replay.trades.short")}</td>
      <td className="mono" data-testid="replay-trade-entry" data-time={tr.entryFillTime}>
        {fillTime(tr.entryFillTime)}
      </td>
      <td className="price mono" data-testid="replay-trade-entry-price">
        {formatPrice(tr.entryPrice, scale)}
      </td>
      <td className="price mono" data-testid="replay-trade-stop">
        {formatPrice(tr.initialStop, scale)}
      </td>
      <td className={tr.exitFillTime === null ? "muted" : "mono"} data-testid="replay-trade-exit" data-time={tr.exitFillTime ?? ""}>
        {tr.exitFillTime === null
          ? t(EXIT_LABEL[tr.reason])
          : `${fillTime(tr.exitFillTime)} · ${t(EXIT_LABEL[tr.reason])}${tr.ambiguous ? " ?" : ""}`}
      </td>
      <td className="price mono" data-testid="replay-trade-exit-price">
        {tr.exitPrice === null ? DASH : formatPrice(tr.exitPrice, scale)}
      </td>
      <td className={`num mono ${signClass(tr.r) ?? ""}`}>{formatR(tr.r)}</td>
    </tr>
  );
});

/**
 * The replay's results under the replay bar, from the engine: a row of statistics over the
 * closed trades and the open trade's R, and below it the trades, newest first. It folds to the
 * row (remembered by the controller).
 */
export function ReplayStats({ replay: r, onNote }: { replay: ReplayController; onNote: (time: number) => void }) {
  const lang = useLanguage();
  const view = r.view;
  if (!view) return null;
  const notes = r.marks?.notes ?? [];
  const tab = notes.length > 0 ? r.resultsTab : "trades";
  const s = view.stats;
  const none = s.count === 0;
  const open = view.open;
  // Folded until there is a trade to list, then as the user left it (remembered).
  const empty = view.trades.length === 0 && notes.length === 0;
  const collapsed = r.resultsCollapsed || empty;
  const trades = view.trades.map((tr, i) => ({ tr, n: i + 1 })).reverse();
  return (
    <section className="replay-results" aria-label={t("replay.stats")} data-testid="replay-stats" data-collapsed={collapsed}>
      <div className="replay-results-head">
        <button
          className="text-button with-icon replay-results-toggle"
          data-testid="replay-results-toggle"
          aria-expanded={!collapsed}
          aria-controls="replay-trades"
          title={empty ? t("replay.results.empty") : collapsed ? t("replay.results.expand") : t("replay.results.collapse")}
          disabled={empty}
          onClick={() => r.toggleResults()}
        >
          {collapsed ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
          {t("replay.results")}
        </button>
        {notes.length > 0 && (
          <div className="replay-tabs" role="tablist" aria-label={t("replay.results")}>
            {(["trades", "notes"] as const).map((id) => (
              <button
                key={id}
                role="tab"
                className="text-button replay-tab"
                data-testid={`replay-tab-${id}`}
                aria-selected={tab === id}
                aria-controls="replay-trades"
                onClick={() => {
                  r.setResultsTab(id);
                  if (r.resultsCollapsed) r.toggleResults();
                }}
              >
                {/* The trade count is in the statistics already. */}
                {id === "trades" ? t("replay.trades") : <>{t("replay.notes")} <span className="mono">{notes.length}</span></>}
              </button>
            ))}
          </div>
        )}
        <div className="replay-stats-row">
          <Stat id="trades" label={t("replay.stats.trades")} value={String(s.count)} />
          <Stat id="win-rate" label={t("replay.stats.winRate")} value={none ? DASH : `${Math.round(s.winRate * 100)}%`} />
          <Stat id="total-r" label={t("replay.stats.totalR")} value={formatR(s.totalR)} tone={signClass(s.totalR)} />
          <Stat
            id="average-r"
            label={t("replay.stats.averageR")}
            value={none ? DASH : formatR(s.averageR)}
            tone={none ? undefined : signClass(s.averageR)}
          />
          <Stat
            id="profit-factor"
            label={t("replay.stats.profitFactor")}
            value={s.profitFactor === null ? DASH : s.profitFactor.toFixed(2)}
          />
          <Stat id="max-drawdown" label={t("replay.stats.maxDrawdown")} value={`${s.maxDrawdownR.toFixed(1)}R`} />
          <Stat id="losing-streak" label={t("replay.stats.losingStreak")} value={String(s.longestLosingStreak)} />
          <Stat
            id="open-r"
            label={t("replay.stats.open")}
            value={open ? formatR(open.r) : DASH}
            tone={open ? signClass(open.r) : undefined}
          />
        </div>
      </div>
      {!collapsed && tab === "notes" && <NotesList notes={notes} onNote={onNote} lang={lang} />}
      {!collapsed && tab === "trades" && (
        <div className="replay-trades" id="replay-trades" data-testid="replay-trades" tabIndex={0} aria-label={t("replay.stats")}>
          <table>
            {/* Fixed widths, so the columns never move as trades come and go. */}
            <colgroup>
              <col className="c-n" />
              <col className="c-side" />
              <col className="c-time" />
              <col className="c-price" />
              <col className="c-price" />
              <col className="c-exit" />
              <col className="c-price" />
              <col className="c-r" />
            </colgroup>
            <thead>
              <tr>
                <th scope="col">#</th>
                <th scope="col">{t("replay.trades.side")}</th>
                <th scope="col">{t("replay.trades.entry")}</th>
                <th scope="col" className="price">
                  {t("replay.trades.entryPrice")}
                </th>
                <th scope="col" className="price" title={t("replay.trades.stopPrice.title")}>
                  {t("replay.trades.stopPrice")}
                </th>
                <th scope="col">{t("replay.trades.exit")}</th>
                <th scope="col" className="price">
                  {t("replay.trades.exitPrice")}
                </th>
                <th scope="col" className="num" title={t("replay.trades.r.title")} data-testid="replay-trades-r">
                  {t("replay.trades.r")}
                </th>
              </tr>
            </thead>
            <tbody>
              {trades.map(({ tr, n }) => (
                <TradeRow key={n} tr={tr} n={n} scale={view.instrument.priceScale} lang={lang} />
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
