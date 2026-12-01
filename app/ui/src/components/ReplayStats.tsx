import { ChevronDown, ChevronUp } from "lucide-react";
import { memo, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { MarkNote, ReplayTrade } from "../backend/types";
import { chartDebug } from "../chart/debug";
import { formatCrosshairTime, formatPrice } from "../chart/format";
import { formatR } from "../chart/replay";
import { t, useLanguage, type Language } from "../i18n";
import type { ReplayController } from "../state/replay";
import { AccountFields } from "./OrderTicket";

const DASH = "—";
/** Notes the list mounts at first, the newest; each "older" row at the top adds as many again. */
export const NOTES_PAGE = 200;
/** How near the end of the list (px) still counts as at its end. */
const END_SLACK = 4;

/** The newest `limit` notes, oldest first (a journal). */
export function newestNotes(notes: readonly MarkNote[], limit: number): readonly MarkNote[] {
  return notes.length > limit ? notes.slice(notes.length - limit) : notes;
}

/**
 * What the list does when notes were added: at its end it follows them (scrolls to the new end);
 * anywhere else it stays where the reader put it and says that there is something new below.
 */
export function followNotes(atEnd: boolean, added: boolean): { scrollToEnd: boolean; unseen: boolean } {
  return { scrollToEnd: atEnd, unseen: added && !atEnd };
}

const NoteRow = memo(function NoteRow({
  note,
  onNote,
  focused,
}: {
  note: MarkNote;
  onNote: (time: number) => void;
  focused: boolean;
  lang: Language;
}) {
  const debug = chartDebug();
  if (debug) debug.noteRowRenders++;
  return (
    <tr
      className="replay-note-row"
      data-testid="replay-note-row"
      data-time={note.time}
      aria-selected={focused}
      title={t("replay.notes.show")}
      onClick={() => onNote(note.time)}
    >
      <td className="mono">{fillTime(note.time)}</td>
      <td className="replay-note-cell" dir="auto">
        {note.text}
      </td>
    </tr>
  );
});

/**
 * The session's notes, oldest first, each with its whole text: the newest NOTES_PAGE, with a row
 * at the top for older ones. At its end it follows new notes; scrolled back, it stays and a row at
 * the bottom offers the new ones. Its rows render again only when the notes (a new marks view),
 * the picked note or the language change, never with the bars.
 */
const NotesList = memo(function NotesList({
  notes,
  onNote,
  focus,
  lang,
}: {
  notes: readonly MarkNote[];
  onNote: (time: number) => void;
  focus: number | null;
  lang: Language;
}) {
  const [limit, setLimit] = useState(NOTES_PAGE);
  const [unseen, setUnseen] = useState(false);
  const shown = useMemo(() => newestNotes(notes, limit), [notes, limit]);
  const older = notes.length - shown.length;
  const box = useRef<HTMLDivElement>(null);
  /** At the end of the list (before this render's rows): it follows new notes. Starts there. */
  const atEnd = useRef(true);
  const count = useRef(notes.length);
  /** Scroll height before more older rows were added at the top, to keep the reader's place. */
  const before = useRef<number | null>(null);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    if (before.current !== null) {
      el.scrollTop += el.scrollHeight - before.current;
      before.current = null;
      return;
    }
    const f = followNotes(atEnd.current, notes.length > count.current);
    count.current = notes.length;
    if (f.scrollToEnd) el.scrollTop = el.scrollHeight;
    if (f.unseen) setUnseen(true);
  }, [shown, notes.length]);
  const onScroll = () => {
    const el = box.current;
    if (!el) return;
    atEnd.current = el.scrollTop + el.clientHeight >= el.scrollHeight - END_SLACK;
    if (atEnd.current) setUnseen(false);
  };
  const toEnd = () => {
    const el = box.current;
    if (el) el.scrollTop = el.scrollHeight;
    atEnd.current = true;
    setUnseen(false);
  };
  return (
    <div
      ref={box}
      className="replay-trades replay-notes"
      id="replay-trades"
      data-testid="replay-notes"
      tabIndex={0}
      aria-label={t("replay.notes")}
      onScroll={onScroll}
    >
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
          {older > 0 && (
            <tr>
              <td colSpan={2}>
                <button
                  className="text-button"
                  data-testid="replay-notes-older"
                  onClick={() => {
                    before.current = box.current?.scrollHeight ?? null;
                    setLimit((l) => l + NOTES_PAGE);
                  }}
                >
                  {t("replay.notes.older", { n: older })}
                </button>
              </td>
            </tr>
          )}
          {shown.map((n, i) => (
            // A note's place from the oldest is its identity: notes are only ever added at the end.
            <NoteRow key={older + i} note={n} onNote={onNote} focused={n.time === focus} lang={lang} />
          ))}
        </tbody>
      </table>
      {unseen && (
        <button className="text-button replay-notes-new" data-testid="replay-notes-new" onClick={toEnd}>
          {t("replay.notes.new")}
        </button>
      )}
    </div>
  );
});

/** Coloured only by sign: up above zero, down below, plain at zero. */
function signClass(r: number): string | undefined {
  const s = formatR(r);
  return s === "0.0R" ? undefined : r > 0 ? "up" : "down";
}

/** A money amount in ticks with its sign shown for gains; plain at zero. */
const signedMoney = (ticks: number, scale: number) => (ticks > 0 ? "+" : "") + formatPrice(ticks, scale);
const signedPct = (pct: number) => (pct > 0 ? "+" : "") + pct.toFixed(2) + "%";
const moneyTone = (n: number): string | undefined => (n > 0 ? "up" : n < 0 ? "down" : undefined);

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
const TradeRow = memo(function TradeRow({
  tr,
  n,
  scale,
  qtyScale,
}: {
  tr: ReplayTrade;
  n: number;
  scale: number;
  qtyScale: number;
  lang: Language;
}) {
  return (
    <tr data-testid="replay-trade" data-reason={tr.reason}>
      <td className="mono">{n}</td>
      <td>{t(tr.side === "long" ? "replay.trades.long" : "replay.trades.short")}</td>
      <td className="mono" data-testid="replay-trade-entry" data-time={tr.entryFillTime}>
        {fillTime(tr.entryFillTime)}
      </td>
      <td className="num mono" data-testid="replay-trade-fills">
        {tr.fills.length}
      </td>
      <td className="price mono" data-testid="replay-trade-qty">
        {formatPrice(tr.qty, qtyScale)}
      </td>
      <td className="price mono" data-testid="replay-trade-entry-price">
        {formatPrice(tr.entryPrice, scale)}
      </td>
      <td className={tr.exitFillTime === null ? "muted" : "mono"} data-testid="replay-trade-exit" data-time={tr.exitFillTime ?? ""}>
        {tr.exitFillTime === null
          ? t(EXIT_LABEL[tr.reason])
          : `${fillTime(tr.exitFillTime)} · ${t(EXIT_LABEL[tr.reason])}${tr.ambiguous ? " ?" : ""}`}
      </td>
      <td className="price mono" data-testid="replay-trade-exit-price">
        {tr.exitPrice === null ? DASH : formatPrice(tr.exitPrice, scale)}
      </td>
      <td className={moneyTone(tr.pnl) ? `price mono ${moneyTone(tr.pnl)}` : "price mono"} data-testid="replay-trade-pnl">
        {signedMoney(tr.pnl, scale)}
      </td>
      <td className="price mono" data-testid="replay-trade-fees">
        {formatPrice(tr.fees, scale)}
      </td>
      <td className={signClass(tr.r) ? `num mono ${signClass(tr.r)}` : "num mono"}>{formatR(tr.r)}</td>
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
  const tab = r.shownTab;
  const s = view.stats;
  const none = s.count === 0;
  const open = view.open;
  const { priceScale: ps, quote } = view.instrument;
  const money = (ticks: number) => `${formatPrice(ticks, ps)} ${quote}`;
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
      {/* Open while there is no trade yet too: the account can still be set then. */}
      {tab === "trades" && (!collapsed || !r.accountLocked) && (
        <div className="replay-stats-row replay-money-row" data-testid="replay-money">
          <Stat
            id="net-pnl"
            label={t("replay.stats.closedPnl")}
            value={`${signedMoney(s.netPnl, ps)} ${quote}`}
            tone={moneyTone(s.netPnl)}
          />
          {open && (
            <Stat
              id="open-pnl"
              label={t("replay.stats.openPnl")}
              value={`${signedMoney(open.pnl, ps)} ${quote}`}
              tone={moneyTone(open.pnl)}
            />
          )}
          <Stat id="return" label={t("replay.stats.return")} value={signedPct(s.returnPct)} tone={moneyTone(s.returnPct)} />
          <Stat id="fees" label={t("replay.stats.fees")} value={`${formatPrice(s.fees, ps)} ${quote}`} />
          <Stat id="balance" label={t("replay.stats.balance")} value={money(s.balance)} />
          <Stat
            id="money-drawdown"
            label={t("replay.stats.moneyDrawdown")}
            value={`${formatPrice(s.maxDrawdown, ps)} ${quote} (${s.maxDrawdownPct.toFixed(2)}%)`}
          />
          <AccountFields
            account={view.account}
            priceScale={view.instrument.priceScale}
            quote={view.instrument.quote}
            locked={r.accountLocked}
            onChange={(a) => void r.setAccount(a)}
          />
        </div>
      )}
      {!collapsed && tab === "notes" && <NotesList notes={notes} onNote={onNote} focus={r.focusedNote} lang={lang} />}
      {!collapsed && tab === "trades" && (
        <div className="replay-trades" id="replay-trades" data-testid="replay-trades" tabIndex={0} aria-label={t("replay.stats")}>
          <table className="replay-trades-table">
            {/* Fixed widths, so the columns never move as trades come and go. */}
            <colgroup>
              <col className="c-n" />
              <col className="c-side" />
              <col className="c-time" />
              <col className="c-fills" />
              <col className="c-qty" />
              <col className="c-price" />
              <col className="c-exit" />
              <col className="c-price" />
              <col className="c-money" />
              <col className="c-fee" />
              <col className="c-r" />
            </colgroup>
            <thead>
              <tr>
                <th scope="col">#</th>
                <th scope="col">{t("replay.trades.side")}</th>
                <th scope="col">{t("replay.trades.entry")}</th>
                <th scope="col" className="num" title={t("replay.trades.fills.title")}>
                  {t("replay.trades.fills")}
                </th>
                <th scope="col" className="price" title={t("replay.trades.qty.title")}>
                  {t("replay.trades.qty")}
                </th>
                <th scope="col" className="price" title={t("replay.trades.entryPrice.title")}>
                  {t("replay.trades.entryPrice")}
                </th>
                <th scope="col">{t("replay.trades.exit")}</th>
                <th scope="col" className="price" title={t("replay.trades.exitPrice.title")}>
                  {t("replay.trades.exitPrice")}
                </th>
                <th scope="col" className="price" title={t("replay.trades.pnl.title")}>
                  {t("replay.trades.pnl")}
                </th>
                <th scope="col" className="price">
                  {t("replay.trades.fees")}
                </th>
                <th scope="col" className="num" title={t("replay.trades.r.title")} data-testid="replay-trades-r">
                  {t("replay.trades.r")}
                </th>
              </tr>
            </thead>
            <tbody>
              {trades.map(({ tr, n }) => (
                <TradeRow key={n} tr={tr} n={n} scale={ps} qtyScale={view.instrument.qtyScale} lang={lang} />
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
