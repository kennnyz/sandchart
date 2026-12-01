import { ArrowLeftRight, X } from "lucide-react";
import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent, type ReactNode } from "react";
import type { Account, OrderSide, OrderType } from "../backend/types";
import { formatPrice, parseTicks } from "../chart/format";
import { t } from "../i18n";
import { defaultLevels, defaultQty, TRADE_RR, type ReplayController, type ReplayView, type TicketRequest } from "../state/replay";

/** Where the ticket remembers whether the size is typed as a quantity or as a quote amount. */
export const QTY_MODE_KEY = "sandchart.replay.qtyMode";
type QtyMode = "qty" | "quote";

/** Parts per million in one percent: a fee is typed in percent with this many decimals. */
const FEE_SCALE = 4;
const MAX_FEE_PPM = 100_000;

function readMode(): QtyMode {
  try {
    return localStorage.getItem(QTY_MODE_KEY) === "quote" ? "quote" : "qty";
  } catch {
    return "qty";
  }
}

function saveMode(m: QtyMode): void {
  try {
    localStorage.setItem(QTY_MODE_KEY, m);
  } catch {
    // No storage: the choice lasts while the app is open.
  }
}

const pow10 = (n: number) => 10n ** BigInt(n);
const roundDiv = (a: bigint, b: bigint) => (a + b / 2n) / b;
/** The quote value of `qty` at `price`, in quote price ticks. */
export const valueOf = (qty: number, price: number, qtyScale: number) => roundDiv(BigInt(qty) * BigInt(price), pow10(qtyScale));
/** The whole quantity ticks `amount` (quote price ticks) buys at `price`. */
const qtyFor = (amount: number, price: number, qtyScale: number) => (price > 0 ? Number((BigInt(amount) * pow10(qtyScale)) / BigInt(price)) : 0);

/** The most whole quantity ticks `free` (quote price ticks) pays for at `price`, fee included. */
export function affordableQty(free: number, price: number, feePpm: number, qtyScale: number): number {
  if (free <= 0 || price <= 0) return 0;
  return Number((BigInt(free) * pow10(qtyScale) * 1_000_000n) / (BigInt(price) * BigInt(1_000_000 + feePpm)));
}

/** A decimal with its trailing zeros (and a bare point) dropped: "0.1000" -> "0.1". */
const trimmed = (s: string) => (s.includes(".") ? s.replace(/0+$/, "").replace(/\.$/, "") : s);

/** The take of `stop` at TRADE_RR R from `entry`, or null where none is on that side of zero. */
function autoTake(buy: boolean, entry: number, stop: number): number | null {
  const take = entry + (buy ? 1 : -1) * TRADE_RR * Math.abs(entry - stop);
  return take > 0 ? take : null;
}

/**
 * The order ticket (as TradingView's order panel): side, Market or Limit, the price of a limit,
 * the size as a quantity or a quote amount (the choice is remembered), and while flat the stop
 * and take of the position it opens. Until typed over, the size risks about 1 % of the balance
 * to the stop (no more than the free funds buy), the stop is 1.5 % away and the take at 2R. It shows the risk to the stop and the
 * fee; the engine checks the order and its refusal shows as the replay's message.
 */
export function OrderTicket({ replay: r, view: v, request }: { replay: ReplayController; view: ReplayView; request: TicketRequest }) {
  const { priceScale: ps, qtyScale: qs, base, quote } = v.instrument;
  const [side, setSide] = useState<OrderSide>(request.side);
  const [type, setType] = useState<OrderType>(request.price === null ? "market" : "limit");
  const [priceText, setPriceText] = useState(() => formatPrice(request.price ?? v.close, ps));
  const [mode, setMode] = useState<QtyMode>(readMode);
  /** Null while not typed over: the default is shown and follows the price and stop. */
  const [qtyText, setQtyText] = useState<string | null>(null);
  const [stopText, setStopText] = useState<string | null>(null);
  const [takeText, setTakeText] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const qtyRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    qtyRef.current?.focus();
    qtyRef.current?.select();
  }, []);

  const buy = side === "buy";
  const pos = v.position;
  const flat = pos === null;
  const adds = pos !== null && (pos.side === "long") === buy;
  const entry = type === "market" ? v.close : parseTicks(priceText, ps);
  const entryOk = entry !== null && entry > 0;
  const at = entryOk ? entry : v.close;

  const autoStop = defaultLevels(buy ? "long" : "short", at).stop;
  const stop = stopText === null ? autoStop : parseTicks(stopText, ps);
  const take = takeText === null ? (stop !== null ? autoTake(buy, at, stop) : null) : takeText.trim() === "" ? null : parseTicks(takeText, ps);
  const stopOk = !flat || (stop !== null && stop > 0 && (buy ? stop < at : stop > at));
  const takeOk = !flat || takeText === null || takeText.trim() === "" || (take !== null && (buy ? take > at : take < at));

  /** The stop the size is measured against: the ticket's while flat, the position's when adding. */
  const riskStop = flat ? (stopOk ? stop : null) : adds ? pos.stop : null;
  // A reduce closes the whole position by default; an entry or an add is also held to the free funds.
  const autoQty =
    pos !== null && !adds
      ? pos.qty
      : Math.max(1, Math.min(defaultQty(v.stats.balance, at, riskStop ?? autoStop, qs), affordableQty(v.free, at, v.account.feePpm, qs)));
  const qty =
    qtyText === null ? autoQty : mode === "qty" ? parseTicks(qtyText, qs) : ((a) => (a === null ? null : qtyFor(a, at, qs)))(parseTicks(qtyText, ps));
  const qtyOk = qty !== null && qty >= 1 && Number.isSafeInteger(qty);
  const shownQty = qtyText ?? (mode === "qty" ? formatPrice(autoQty, qs) : formatPrice(Number(valueOf(autoQty, at, qs)), ps));
  const ok = entryOk && qtyOk && stopOk && takeOk && !busy;

  const money = (ticks: bigint) => `${formatPrice(Number(ticks), ps)} ${quote}`;
  const value = qtyOk ? valueOf(qty, at, qs) : null;
  const fee = value !== null ? roundDiv(value * BigInt(v.account.feePpm), 1_000_000n) : null;
  const risk = qtyOk && riskStop !== null ? (BigInt(qty) * BigInt(Math.abs(at - riskStop))) / pow10(qs) : null;
  const riskBp = risk !== null && v.stats.balance > 0 ? roundDiv(risk * 10_000n, BigInt(v.stats.balance)) : null;
  const orderName = t("ticket.order", {
    side: t(buy ? "ticket.order.buy" : "ticket.order.sell"),
    type: t(type === "market" ? "ticket.order.market" : "ticket.order.limit"),
    qty: qtyOk ? formatPrice(qty, qs) : "—",
  });

  const switchMode = () => {
    const next: QtyMode = mode === "qty" ? "quote" : "qty";
    // A typed size stays the same order in the other unit.
    if (qtyText !== null && qtyOk) setQtyText(next === "qty" ? formatPrice(qty, qs) : formatPrice(Number(valueOf(qty, at, qs)), ps));
    setMode(next);
    saveMode(next);
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!ok) return;
    setBusy(true);
    void r
      .placeOrder({
        side,
        type,
        qty,
        ...(type === "limit" ? { price: entry } : {}),
        ...(flat ? { stop: stop!, ...(take !== null ? { take } : {}) } : {}),
      })
      .then(() => {
        setBusy(false);
        // Refused: the ticket stays as typed, under the replay's message.
        if (r.error === null) r.closeTicket();
      });
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopPropagation();
    r.closeTicket();
  };

  const field = (id: string, label: string, input: ReactNode, after?: ReactNode) => (
    <div className="ticket-row">
      <label className="ticket-label" htmlFor={`ticket-${id}`}>
        {label}
      </label>
      {input}
      {after}
    </div>
  );

  return (
    <form
      className="order-ticket"
      role="dialog"
      aria-label={t("ticket.label")}
      data-testid="order-ticket"
      data-side={side}
      data-type={type}
      onSubmit={submit}
      onKeyDown={onKeyDown}
    >
      <div className="ticket-head">
        <div className="ticket-sides" role="radiogroup" aria-label={t("ticket.side")}>
          {(["buy", "sell"] as const).map((s) => (
            <button
              key={s}
              type="button"
              role="radio"
              aria-checked={side === s}
              className={`ticket-side ${s}`}
              data-testid={`ticket-${s}`}
              onClick={() => setSide(s)}
            >
              {t(s === "buy" ? "ticket.title.buy" : "ticket.title.sell", { symbol: base })}
            </button>
          ))}
        </div>
        <button type="button" className="icon-button" data-testid="ticket-close" aria-label={t("ticket.close")} title={t("ticket.close")} onClick={() => r.closeTicket()}>
          <X size={14} />
        </button>
      </div>
      <div className="ticket-types" role="radiogroup" aria-label={t("ticket.type")}>
        {(["market", "limit"] as const).map((k) => (
          <button key={k} type="button" role="radio" aria-checked={type === k} className="text-button ticket-type" data-testid={`ticket-${k}`} onClick={() => setType(k)}>
            {t(k === "market" ? "ticket.market" : "ticket.limit")}
          </button>
        ))}
      </div>
      {type === "limit"
        ? field(
            "price",
            t("ticket.price"),
            <input
              id="ticket-price"
              className="ticket-input mono"
              data-testid="ticket-price"
              inputMode="decimal"
              autoComplete="off"
              spellCheck={false}
              aria-invalid={!entryOk}
              value={priceText}
              onChange={(e) => setPriceText(e.target.value)}
            />,
          )
        : field("price", t("ticket.price"), <span id="ticket-price" className="ticket-value mono" data-testid="ticket-market-price">{t("ticket.marketPrice", { price: formatPrice(v.close, ps) })}</span>)}
      {field(
        "qty",
        mode === "qty" ? t("ticket.qty") : t("ticket.amount"),
        <input
          ref={qtyRef}
          id="ticket-qty"
          className="ticket-input mono"
          data-testid="ticket-qty"
          data-mode={mode}
          inputMode="decimal"
          autoComplete="off"
          spellCheck={false}
          aria-invalid={!qtyOk}
          value={shownQty}
          onChange={(e) => setQtyText(e.target.value)}
        />,
        <>
          <span className="ticket-unit">{mode === "qty" ? base : quote}</span>
          <button
            type="button"
            className="icon-button ticket-swap"
            data-testid="ticket-swap"
            aria-label={t("ticket.swap", { unit: mode === "qty" ? quote : base })}
            title={t("ticket.swap", { unit: mode === "qty" ? quote : base })}
            onClick={switchMode}
          >
            <ArrowLeftRight size={12} />
          </button>
        </>,
      )}
      <div className="ticket-note mono" data-testid="ticket-equivalent">
        {qtyOk ? (mode === "qty" ? `≈ ${money(valueOf(qty, at, qs))}` : `≈ ${formatPrice(qty, qs)} ${base}`) : " "}
      </div>
      {flat ? (
        <>
          {field(
            "stop",
            t("ticket.stop"),
            <input
              id="ticket-stop"
              className="ticket-input mono"
              data-testid="ticket-stop"
              inputMode="decimal"
              autoComplete="off"
              spellCheck={false}
              aria-invalid={!stopOk}
              title={stopOk ? undefined : t(buy ? "ticket.stop.buy" : "ticket.stop.sell")}
              value={stopText ?? formatPrice(autoStop, ps)}
              onChange={(e) => setStopText(e.target.value)}
            />,
          )}
          {field(
            "take",
            t("ticket.take"),
            <input
              id="ticket-take"
              className="ticket-input mono"
              data-testid="ticket-take"
              inputMode="decimal"
              autoComplete="off"
              spellCheck={false}
              placeholder="—"
              aria-invalid={!takeOk}
              title={takeOk ? t("ticket.take.title") : t(buy ? "ticket.take.buy" : "ticket.take.sell")}
              value={takeText ?? (take === null ? "" : formatPrice(take, ps))}
              onChange={(e) => setTakeText(e.target.value)}
            />,
          )}
        </>
      ) : (
        <div className="ticket-note" data-testid="ticket-into">
          {t(adds ? "ticket.adds" : "ticket.reduces")}
        </div>
      )}
      <div className="ticket-facts">
        {risk !== null && riskBp !== null && (
          <div data-testid="ticket-risk">{t("ticket.risk", { money: money(risk), pct: `${formatPrice(Number(riskBp), 2)} %` })}</div>
        )}
        {fee !== null && <div data-testid="ticket-fee">{t("ticket.fee", { money: money(fee) })}</div>}
        <div data-testid="ticket-free">{t("ticket.free", { money: money(BigInt(v.free)) })}</div>
      </div>
      <button type="submit" className={`ticket-submit ${side}`} data-testid="ticket-submit" disabled={!ok}>
        {t("ticket.submit", { order: orderName })}
      </button>
    </form>
  );
}

/**
 * The session's starting balance (in quote) and fee (in percent), applied on Enter or when the
 * field is left; off with a hint once an order was given (the engine would refuse it then).
 */
export function AccountFields({
  account,
  priceScale,
  quote,
  locked,
  onChange,
}: {
  account: Account;
  priceScale: number;
  quote: string;
  locked: boolean;
  onChange: (a: Account) => void;
}) {
  const balanceShown = formatPrice(account.balance, priceScale);
  const feeShown = trimmed(formatPrice(account.feePpm, FEE_SCALE));
  const [balance, setBalance] = useState(balanceShown);
  const [fee, setFee] = useState(feeShown);
  // The engine's account is what shows once it changes (a start, a refusal, another session).
  useEffect(() => setBalance(balanceShown), [balanceShown]);
  useEffect(() => setFee(feeShown), [feeShown]);
  const b = parseTicks(balance, priceScale);
  const f = parseTicks(fee, FEE_SCALE);
  const bOk = b !== null && b > 0;
  const fOk = f !== null && f <= MAX_FEE_PPM;
  const commit = () => {
    if (!bOk || !fOk || (b === account.balance && f === account.feePpm)) return;
    onChange({ balance: b, feePpm: f });
  };
  const title = locked ? t("account.locked") : t("account.title", { quote });
  const keys = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter") {
      e.preventDefault();
      commit();
    } else if (e.key === "Escape") {
      setBalance(balanceShown);
      setFee(feeShown);
    }
  };
  return (
    <div className="account-fields" data-testid="account-fields" data-locked={locked} title={title}>
      <label className="account-field">
        <span className="account-name">{t("account.balance")}</span>
        <input
          className="account-input mono"
          data-testid="account-balance"
          aria-label={t("account.balance")}
          inputMode="decimal"
          autoComplete="off"
          spellCheck={false}
          disabled={locked}
          aria-invalid={!bOk}
          value={balance}
          onChange={(e) => setBalance(e.target.value)}
          onBlur={commit}
          onKeyDown={keys}
        />
        <span className="account-unit">{quote}</span>
      </label>
      <label className="account-field">
        <span className="account-name">{t("account.fee")}</span>
        <input
          className="account-input fee mono"
          data-testid="account-fee"
          aria-label={t("account.fee")}
          inputMode="decimal"
          autoComplete="off"
          spellCheck={false}
          disabled={locked}
          aria-invalid={!fOk}
          value={fee}
          onChange={(e) => setFee(e.target.value)}
          onBlur={commit}
          onKeyDown={keys}
        />
        <span className="account-unit">%</span>
      </label>
    </div>
  );
}
