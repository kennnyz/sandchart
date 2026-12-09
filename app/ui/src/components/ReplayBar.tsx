import {
  CalendarDays,
  Check,
  ChevronDown,
  ChevronsDown,
  ChevronsUp,
  CircleX,
  Eye,
  EyeOff,
  FastForward,
  FolderOpen,
  MousePointerClick,
  Pause,
  Play,
  History,
  Rewind,
  Save,
  SkipForward,
  StepBack,
  StepForward,
  Unplug,
  X,
} from "lucide-react";
import { useEffect, useRef, useState, type ChangeEvent, type MouseEvent } from "react";
import { TIMEFRAME_CODES, type Instrument } from "../backend/types";
import { formatCrosshairTime, parseUtcDateTime } from "../chart/format";
import { getLanguage, t } from "../i18n";
import {
  baseChoices,
  defaultBalance,
  DEFAULT_FEE_PPM,
  FOLLOW_SPEEDS,
  MAX_REPLAY_FILE_MIB,
  REPLAY_KEYS,
  replayKeyAction,
  SPEEDS,
  watchKeyAction,
  type FollowSpeed,
  type ReplayController,
} from "../state/replay";
import { Menu, type MenuItem } from "./Menu";
import { AccountFields, OrderTicket } from "./OrderTicket";
import { fillTime } from "./ReplayStats";
import { tfLabel } from "./TimeframePicker";

export interface ReplayBarProps {
  replay: ReplayController;
  /** Open time of the first and last loaded bar, the range a start date can be picked from. */
  range: [number, number] | null;
  /** A start date was picked (UTC midnight of the day). */
  onDate: (time: number) => void;
  /** The chart's pair: the account of a replay started from it is typed in its quote. */
  instrument: Instrument | null;
}

const KEYS = REPLAY_KEYS;
const titled = (name: string, shortcut: string) => t("replay.shortcut", { name, shortcut });

/**
 * A click does not move focus to a button (as in WebKit), so Space after a click on a control
 * plays or pauses instead of pressing that button again. Tab still focuses them.
 */
const keepFocus = (e: MouseEvent<HTMLDivElement>) => {
  if ((e.target as HTMLElement).closest("button")) e.preventDefault();
};

type MenuId = "select" | "speed" | "interval" | "agents" | "followSpeed";

const DAY = 86_400_000;

/** "5 minutes ago", "now": how long ago `time` was, in the UI's language. */
export function agoText(time: number, now: number): string {
  const s = Math.round((time - now) / 1000);
  const f = new Intl.RelativeTimeFormat(getLanguage(), { numeric: "auto" });
  if (Math.abs(s) < 60) return f.format(s, "second");
  if (Math.abs(s) < 3600) return f.format(Math.round(s / 60), "minute");
  if (Math.abs(s) < 86_400) return f.format(Math.round(s / 3600), "hour");
  return f.format(Math.round(s / 86_400), "day");
}

/**
 * A control that may go off by its own press (a pause at the newest, a step onto the start): it
 * stays focusable and says it is off (`aria-disabled`), so focus never drops to the page.
 */
function off(isOff: boolean, act: () => void): { "aria-disabled": boolean; onClick: () => void } {
  return { "aria-disabled": isOff, onClick: () => (isOff ? undefined : act()) };
}

const followSpeedLabel = (s: FollowSpeed) => (s === null ? t("agent.live") : `${s}x`);

/**
 * The replay controls, centred under the chart. While a start is picked: the hint, a date,
 * Open and Cancel. While replaying: Select bar, Play, Step, speed, update interval, jump to
 * real time, Buy, Sell, Close trade, Save, Open and Exit. It also owns the replay keys and
 * stops Play when the window is hidden.
 */
export function ReplayBar({ replay: r, range, onDate, instrument }: ReplayBarProps) {
  const fileRef = useRef<HTMLInputElement>(null);
  const dateRef = useRef<HTMLInputElement>(null);
  /** The open dropdown, under the button it belongs to (window px). */
  const [menu, setMenu] = useState<{ id: MenuId; x: number; y: number } | null>(null);
  /** "Pick a date" was chosen: the date field takes focus once picking starts. */
  const [wantDate, setWantDate] = useState(false);
  /** The typed start time (UTC), and why it cannot start there. */
  const [dateText, setDateText] = useState("");
  const [dateError, setDateError] = useState<string | null>(null);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // While the order ticket is open no replay key acts (it would step under it or reopen it
      // empty); Esc closes it wherever focus is.
      if (r.ticket !== null) {
        if (e.key === "Escape" && !e.defaultPrevented) {
          e.preventDefault();
          r.closeTicket();
        }
        return;
      }
      // No replay key while a question, a dialog or a menu is open: the key is theirs.
      if (r.confirming !== null || document.querySelector('[role="dialog"], [role="alertdialog"], [role="menu"]')) return;
      // The watch bar's own keys; nothing else of the replay's keys works then.
      if (r.phase === "on" && r.watching) {
        const w = watchKeyAction(e);
        if (!w) return;
        e.preventDefault();
        if (w === "play") void r.watchTogglePlay();
        else if (w === "back") void r.watchStep(false);
        else if (w === "forward") void r.watchStep(true);
        else void r.watchToNewest();
        return;
      }
      const action = replayKeyAction(e, r.phase, r.readOnly);
      if (!action) return;
      e.preventDefault();
      if (action === "step") void r.step(e.repeat);
      else if (action === "play") r.togglePlay();
      else if (action === "buy") r.openTicket("buy");
      else if (action === "sell") r.openTicket("sell");
      else if (action === "close") void r.closeTrade();
      else r.cancelPick();
    };
    const onVisible = () => r.visibility(document.visibilityState === "hidden");
    window.addEventListener("keydown", onKey);
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      window.removeEventListener("keydown", onKey);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [r]);

  // Esc answers the question with "no".
  const confirming = r.confirming;
  useEffect(() => {
    if (!confirming) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      setWantDate(false);
      r.cancelConfirm();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [confirming, r]);

  // Esc closes a dropdown wherever focus is (WebKit does not focus a clicked button).
  const menuOpen = menu !== null;
  useEffect(() => {
    if (!menuOpen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      setMenu(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [menuOpen]);

  // The Watch button takes no focus, so focus may still be on the top bar's Replay button, where
  // Space would end the replay: nothing keeps focus once a follow starts.
  const followingId = r.following?.id;
  useEffect(() => {
    if (followingId === undefined) return;
    const el = document.activeElement;
    if (el instanceof HTMLElement && el.tagName === "BUTTON" && !el.closest(".replay-bar")) el.blur();
  }, [followingId]);

  const picking = r.phase === "picking";
  // Only while picking: the agent sessions are read again every few seconds and on focus, so one
  // started after Replay was pressed is offered too.
  useEffect(() => {
    if (!picking) return;
    const stop = r.pollAgentSessions();
    const onFocus = () => r.readAgentSessions();
    window.addEventListener("focus", onFocus);
    return () => {
      stop();
      window.removeEventListener("focus", onFocus);
    };
  }, [picking, r]);

  useEffect(() => {
    if (!picking || !wantDate) return;
    setWantDate(false);
    dateRef.current?.focus();
  }, [picking, wantDate]);

  const onFile = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    // Cleared so that picking the same file again fires `change` again.
    e.target.value = "";
    if (!file) return;
    if (file.size > MAX_REPLAY_FILE_MIB * 1024 * 1024) {
      // In the engine's words, so it reads the same as a refusal from the engine.
      r.refuseFile(`the replay file is ${Math.floor(file.size / 2 ** 20)} MiB; the limit is ${MAX_REPLAY_FILE_MIB} MiB`);
      return;
    }
    void file.arrayBuffer().then((b) => r.open(new Uint8Array(b)));
  };

  /** The menu was open when the press on its own button began (that press closed it). */
  const wasOpen = useRef<MenuId | null>(null);
  const menuButton = (id: MenuId) => ({
    "aria-haspopup": "menu" as const,
    "aria-expanded": menu?.id === id,
    onPointerDown: () => {
      wasOpen.current = menu?.id === id ? id : null;
    },
    onClick: (e: MouseEvent<HTMLButtonElement>) => {
      const closing = wasOpen.current === id || menu?.id === id;
      wasOpen.current = null;
      if (closing) {
        setMenu(null);
        return;
      }
      const box = e.currentTarget.getBoundingClientRect();
      setMenu({ id, x: box.left, y: box.top });
    },
  });
  const closeMenu = () => setMenu(null);

  const openButton = (
    <>
      <button
        className="text-button with-icon"
        data-testid="replay-open"
        title={t("replay.openTitle")}
        onClick={() => fileRef.current?.click()}
      >
        <FolderOpen size={14} />
        <span className="replay-label">{t("replay.open")}</span>
      </button>
      <input
        ref={fileRef}
        type="file"
        accept=".replay"
        hidden
        data-testid="replay-file"
        aria-label={t("replay.openTitle")}
        onChange={onFile}
      />
    </>
  );

  // Watch an agent's session: one goes at once, several open a list (pair, base, last update).
  const sessions = r.agentSessions;
  // Opening the list reads the sessions again, so their times are fresh.
  const agentsMenu = menuButton("agents");
  const agentsButton = {
    ...agentsMenu,
    onClick: (e: MouseEvent<HTMLButtonElement>) => {
      if (menu?.id !== "agents") r.readAgentSessions();
      agentsMenu.onClick(e);
    },
  };
  const watchButton = sessions.length > 0 && (
    <button
      className="text-button with-icon"
      data-testid="replay-watch"
      title={t("agent.watch.title")}
      {...(sessions.length > 1 ? agentsButton : { onClick: () => void r.follow(sessions[0]!.id) })}
    >
      <Eye size={14} />
      <span className="replay-label">{t("agent.watch")}</span>
      {sessions.length > 1 && <ChevronDown size={12} />}
    </button>
  );
  const agentMenu = menu?.id === "agents" && sessions.length > 1 && (
    <Menu
      items={sessions.map((a) => ({
        id: a.id,
        label: t("agent.session", {
          symbol: a.symbol,
          base: tfLabel(a.base),
          time: fillTime(a.cut),
          ago: agoText(a.updatedAt, Date.now()),
        }),
        onSelect: () => {
          closeMenu();
          void r.follow(a.id);
        },
      }))}
      label={t("agent.sessions")}
      testId="replay-agents-menu"
      x={menu.x}
      y={menu.y}
      width={window.innerWidth}
      height={menu.y}
      fixed
      onClose={closeMenu}
    />
  );

  if (picking) {
    return (
      <div className="replay-bar" role="toolbar" aria-label={t("replay.controls")} data-testid="replay-bar" onMouseDown={keepFocus}>
        <div className="replay-controls">
          <Rewind size={14} className="replay-icon" />
          <span className="replay-hint" data-testid="replay-hint">
            {t("replay.hint")}
          </span>
          <form
            className="replay-date-form"
            onSubmit={(e) => {
              e.preventDefault();
              const at = parseUtcDateTime(dateText);
              if (at === null) setDateError(t("replay.date.invalid"));
              else if (range && (at < range[0] - (range[0] % DAY) || at > range[1])) {
                setDateError(t("replay.date.range", { from: fillTime(range[0]), to: fillTime(range[1]) }));
              } else {
                setDateError(null);
                onDate(at);
              }
            }}
          >
            <input
              ref={dateRef}
              type="text"
              inputMode="numeric"
              spellCheck={false}
              autoComplete="off"
              className="replay-date mono"
              data-testid="replay-date"
              aria-label={t("replay.date")}
              aria-invalid={dateError !== null}
              title={t("replay.date")}
              placeholder={t("replay.date.placeholder")}
              value={dateText}
              onChange={(e) => {
                setDateText(e.target.value);
                setDateError(null);
              }}
              onKeyDown={(e) => {
                // Typing keys are not replay keys; Esc still puts the picking away.
                if (e.key === "Escape") {
                  e.preventDefault();
                  r.cancelPick();
                }
              }}
            />
            <button type="submit" className="text-button" data-testid="replay-date-go">
              {t("replay.date.go")}
            </button>
          </form>
          {dateError && (
            <span className="replay-file-error" data-testid="replay-date-error" title={dateError}>
              {dateError}
            </span>
          )}
          {instrument && (
            <>
              <div className="divider" />
              <AccountFields
                account={r.startAccount ?? { balance: defaultBalance(instrument.priceScale), feePpm: DEFAULT_FEE_PPM }}
                priceScale={instrument.priceScale}
                quote={instrument.quote}
                locked={false}
                onChange={(a) => r.setStartAccount(a, instrument.priceScale)}
              />
            </>
          )}
          <div className="divider" />
          {openButton}
          {watchButton}
        </div>
        <button
          className="icon-button replay-exit"
          data-testid="replay-cancel"
          aria-label={t("replay.cancel")}
          title={t("replay.cancel")}
          onClick={() => r.cancelPick()}
        >
          <X size={16} />
        </button>
        {agentMenu}
      </div>
    );
  }

  const v = r.view;
  const finished = r.finished;
  const atEnd = v?.atEnd ?? true;
  const hasOpen = v?.position != null;
  // Steps and commands are refused once the backtest ended at real time; the tooltip says why.
  const stepTitle = (name: string, key: string) =>
    finished ? t("replay.realTime.title") : atEnd ? t("replay.endTitle") : titled(name, key);
  const tradeTitle = (name: string, key: string, off: string | null) =>
    finished ? t("replay.realTime.title") : (off ?? titled(name, key));

  const pickBar = (date: boolean) => {
    closeMenu();
    setWantDate(date);
    void r.selectBar();
  };
  let items: MenuItem[] = [];
  let menuLabel = "";
  if (menu?.id === "select") {
    menuLabel = t("replay.selectBar");
    items = [
      { id: "chart", label: t("replay.selectBar.onChart"), icon: MousePointerClick, onSelect: () => pickBar(false) },
      { id: "date", label: t("replay.selectBar.date"), icon: CalendarDays, onSelect: () => pickBar(true) },
    ];
  } else if (menu?.id === "speed") {
    menuLabel = t("replay.speed");
    items = SPEEDS.map((s) => ({
      id: String(s),
      label: `${s}x`,
      icon: r.speed === s ? Check : undefined,
      checked: r.speed === s,
      title: t("replay.speedValue", { n: s }),
      onSelect: () => {
        closeMenu();
        r.setSpeed(s);
      },
    }));
  } else if (menu?.id === "interval" && v) {
    menuLabel = t("replay.interval");
    items = baseChoices(v.tf, v.base, v.cut, TIMEFRAME_CODES).map(({ tf, stepTo }) => ({
      id: tf,
      label: tfLabel(tf),
      icon: v.base === tf ? Check : undefined,
      checked: v.base === tf,
      disabled: stepTo !== null,
      title: stepTo !== null ? t("replay.interval.stepTo", { time: formatCrosshairTime(stepTo, "1m") }) : undefined,
      onSelect: () => {
        closeMenu();
        void r.setBase(tf);
      },
    }));
  }
  const intervalLabel = t("replay.interval.value", { tf: v ? tfLabel(v.base) : "" });

  const confirmTitle =
    confirming === "exit" ? "replay.confirm.exit.title" : confirming === "switch" ? "replay.confirm.switch.title" : "replay.confirm.title";
  // Select bar asks over its button, exit and a pair switch over the X.
  const confirmBox = confirming && (
    <div
      className={confirming === "select" ? "replay-confirm" : "replay-confirm at-exit"}
      role="alertdialog"
      aria-labelledby="replay-confirm-title"
      aria-describedby="replay-confirm-text"
      data-testid="replay-confirm"
      data-kind={confirming}
    >
      <div id="replay-confirm-title" className="replay-confirm-title">
        {t(confirmTitle)}
      </div>
      <div id="replay-confirm-text" className="replay-confirm-text">
        {t("replay.confirm.text")}
      </div>
      <div className="replay-confirm-actions">
        <button
          className="text-button"
          data-testid="replay-confirm-cancel"
          onClick={() => {
            setWantDate(false);
            r.cancelConfirm();
          }}
        >
          {t("replay.cancel")}
        </button>
        <button className="text-button bordered" data-testid="replay-confirm-ok" onClick={() => void r.confirm()}>
          {t("replay.confirm.ok")}
        </button>
        <button className="text-button bordered" data-testid="replay-confirm-save" autoFocus onClick={() => void r.saveFirst()}>
          {t("replay.confirm.save")}
        </button>
      </div>
    </div>
  );

  const following = r.following;
  const review = r.review;
  if (following || review) {
    const st = r.status;
    const paused = st?.paused ?? false;
    const atStart = st?.atStart ?? true;
    const atTarget = st?.atTarget ?? true;
    const symbol = following?.symbol ?? review!.symbol;
    const base = following?.base ?? review!.base;
    const live = r.newestIsLive;
    const newestLabel = live ? t("agent.goLive") : t("review.toEnd");
    /** Playing: not paused, and not at the end of what can ever come. */
    const playing = !paused && !(atTarget && !live);
    const speedItems: MenuItem[] = [...FOLLOW_SPEEDS, null].map((s) => ({
      id: s === null ? "live" : String(s),
      label: followSpeedLabel(s),
      icon: r.followSpeed === s ? Check : undefined,
      checked: r.followSpeed === s,
      title: s === null ? t("agent.live.title") : t("agent.speedValue", { n: s }),
      onSelect: () => {
        closeMenu();
        void r.setFollowSpeed(s);
      },
    }));
    const speedText = followSpeedLabel(r.followSpeed);
    return (
      <div
        className="replay-bar"
        role="toolbar"
        aria-label={t("replay.controls")}
        data-testid="replay-bar"
        data-cut={v?.cut ?? ""}
        data-following={following?.id ?? ""}
        data-review={review ? (review.agent ? "agent" : "own") : ""}
        data-paused={paused}
        onMouseDown={keepFocus}
      >
        <div className="replay-controls">
          <span className="replay-agent" data-testid="replay-agent" title={following ? t("agent.label.title") : t("review.label.title")}>
            {following ? <Eye size={14} /> : <History size={14} />}
            <span className="replay-label">{t(following ? "agent.label" : "review.label", { symbol, base: tfLabel(base) })}</span>
            {/* In a narrow bar: the mode in one word (drawn by CSS, so the label's text stays one). */}
            <span className="replay-short" data-short={t(following ? "agent.short" : "review.short")} />
          </span>
          <div className="divider" />
          <button
            className="icon-button"
            data-testid="watch-back"
            aria-label={t("review.back")}
            title={titled(t("review.back"), "←")}
            {...off(atStart, () => void r.watchStep(false))}
          >
            <StepBack size={16} />
          </button>
          <button
            className="icon-button"
            data-testid="watch-play"
            aria-label={playing ? t("replay.pause") : t("replay.play")}
            aria-pressed={playing}
            title={titled(playing ? t("replay.pause") : t("replay.play"), KEYS.play)}
            // At the newest there is nothing to play, unless an agent may still bring more.
            {...off(atTarget && (paused || !live), () => void r.watchTogglePlay())}
          >
            {playing ? <Pause size={16} /> : <Play size={16} />}
          </button>
          <button
            className="icon-button"
            data-testid="watch-forward"
            aria-label={t("review.forward")}
            title={titled(t("review.forward"), "→")}
            {...off(atTarget, () => void r.watchStep(true))}
          >
            <StepForward size={16} />
          </button>
          <button
            className="text-button with-icon mono replay-follow-speed"
            data-testid="replay-follow-speed"
            {...menuButton("followSpeed")}
            // Nothing is left to show at any speed once an ended session is shown to its end.
            disabled={v?.atEnd ?? false}
            aria-label={`${t("agent.speed")}: ${speedText}`}
            title={r.followSpeed === null ? t("agent.live.title") : t("agent.speedValue", { n: r.followSpeed })}
          >
            {speedText}
            <ChevronDown size={12} />
          </button>
          <span className="replay-time mono" data-testid="replay-time" data-time={v?.cut ?? ""} title={t("replay.time")}>
            {v ? fillTime(v.cut) : ""}
          </span>
          {/* Its own width whatever it says, so the bar keeps its size as the lag changes. */}
          <span
            className="replay-behind mono"
            data-testid="replay-behind"
            data-behind={r.behind}
            data-waiting={r.waiting}
            data-paused={paused}
            title={r.waiting ? t("agent.waiting.title") : paused ? t("review.paused.title") : t("agent.behind.title")}
          >
            {r.waiting
              ? t("agent.waiting")
              : [paused ? t("review.paused") : "", r.behind > 0 ? t(r.behind === 1 ? "agent.behind.one" : "agent.behind", { n: r.behind }) : ""]
                  .filter(Boolean)
                  .join(" ")}
          </span>
          <button
            className="text-button with-icon"
            data-testid="watch-newest"
            title={titled(live ? t("review.live.title") : t("review.toEnd.title"), "End")}
            {...off(atTarget && (!paused || !live), () => void r.watchToNewest())}
          >
            <SkipForward size={14} />
            <span className="replay-label">{newestLabel}</span>
          </button>
          <div className="divider" />
          <button className="text-button with-icon" data-testid="replay-save" title={t("replay.saveTitle")} onClick={() => void r.save()}>
            <Save size={14} />
            <span className="replay-label">{t("replay.save")}</span>
          </button>
          {following ? (
            <button
              className="text-button with-icon"
              data-testid="replay-disconnect"
              title={t("agent.disconnect.title")}
              onClick={() => void r.disconnect()}
            >
              <Unplug size={14} />
              <span className="replay-label">{t("agent.disconnect")}</span>
            </button>
          ) : (
            !review!.agent && (
              <button className="text-button with-icon" data-testid="review-close" title={t("review.close.title")} onClick={() => void r.closeReview()}>
                <X size={14} />
                <span className="replay-label">{t("review.close")}</span>
              </button>
            )
          )}
        </div>
        {/* An agent's session left by Disconnect: only Save and Exit, never a step or a trade. */}
        {review?.agent && (
          <button
            className="icon-button replay-exit"
            data-testid="replay-exit"
            aria-label={t("replay.exit")}
            title={t("replay.exit")}
            onClick={() => void r.requestExit()}
          >
            <X size={16} />
          </button>
        )}
        {confirming && confirming !== "select" && confirming !== "stopWatching" && confirmBox}
        {menu?.id === "followSpeed" && (
          <Menu
            key={menu.id}
            items={speedItems}
            label={t("agent.speed")}
            testId="replay-follow-speed-menu"
            x={menu.x}
            y={menu.y}
            width={window.innerWidth}
            height={menu.y}
            fixed
            compact
            onClose={closeMenu}
          />
        )}
      </div>
    );
  }

  return (
    <div
      className="replay-bar"
      role="toolbar"
      aria-label={t("replay.controls")}
      data-testid="replay-bar"
      data-cut={v?.cut ?? ""}
      data-finished={finished}
      onMouseDown={keepFocus}
    >
      <div className="replay-controls">
        <div className="replay-anchor">
          <button
            className="text-button with-icon"
            data-testid="replay-select"
            {...menuButton("select")}
            title={t("replay.selectBar.title")}
          >
            <Rewind size={14} />
            <span className="replay-label">{t("replay.selectBar")}</span>
            <ChevronDown size={12} />
          </button>
          {confirming === "select" && confirmBox}
        </div>
        <div className="divider" />
        <button
          className="icon-button"
          data-testid="replay-play"
          aria-label={r.playing ? t("replay.pause") : t("replay.play")}
          aria-pressed={r.playing}
          title={r.playing ? titled(t("replay.pause"), KEYS.play) : stepTitle(t("replay.play"), KEYS.play)}
          disabled={(atEnd || finished) && !r.playing}
          onClick={() => r.togglePlay()}
        >
          {r.playing ? <Pause size={16} /> : <Play size={16} />}
        </button>
        <button
          className="icon-button"
          data-testid="replay-step"
          aria-label={t("replay.step")}
          title={stepTitle(t("replay.step"), KEYS.step)}
          disabled={atEnd || finished}
          onClick={() => void r.step()}
        >
          <StepForward size={16} />
        </button>
        <button
          className="text-button with-icon mono"
          data-testid="replay-speed"
          {...menuButton("speed")}
          aria-label={`${t("replay.speed")}: ${r.speed}x`}
          title={t("replay.speedValue", { n: r.speed })}
        >
          {r.speed}x
          <ChevronDown size={12} />
        </button>
        <button
          className="text-button with-icon mono"
          data-testid="replay-interval"
          {...menuButton("interval")}
          aria-label={intervalLabel}
          title={intervalLabel}
          disabled={!v}
        >
          {v ? tfLabel(v.base) : ""}
          <ChevronDown size={12} />
        </button>
        <button
          className="icon-button"
          data-testid="replay-jump"
          aria-label={t("replay.jump")}
          title={finished ? t("replay.realTime.title") : atEnd ? t("replay.endTitle") : t("replay.jump")}
          disabled={atEnd || finished}
          onClick={() => void r.jumpToEnd()}
        >
          <FastForward size={16} />
        </button>
        <span className="replay-time mono" data-testid="replay-time" data-time={v?.cut ?? ""} title={t("replay.time")}>
          {v ? fillTime(v.cut) : ""}
        </span>
        <div className="divider" />
        <div className="replay-anchor replay-trade-buttons">
          <button
            className="text-button with-icon"
            data-testid="replay-buy"
            aria-haspopup="dialog"
            aria-expanded={r.ticket?.side === "buy"}
            title={tradeTitle(t("replay.buy"), KEYS.buy, null)}
            disabled={finished}
            onClick={() => r.openTicket("buy")}
          >
            <ChevronsUp size={14} />
            <span className="replay-label">{t("replay.buy")}</span>
          </button>
          <button
            className="text-button with-icon"
            data-testid="replay-sell"
            aria-haspopup="dialog"
            aria-expanded={r.ticket?.side === "sell"}
            title={tradeTitle(t("replay.sell"), KEYS.sell, null)}
            disabled={finished}
            onClick={() => r.openTicket("sell")}
          >
            <ChevronsDown size={14} />
            <span className="replay-label">{t("replay.sell")}</span>
          </button>
          {r.ticket && v && !finished && <OrderTicket key={r.ticket.n} replay={r} view={v} request={r.ticket} />}
        </div>
        <button
          className="text-button with-icon"
          data-testid="replay-close"
          title={tradeTitle(t("replay.closeTrade"), KEYS.close, hasOpen ? null : t("replay.noTrade"))}
          disabled={!hasOpen || finished}
          onClick={() => void r.closeTrade()}
        >
          <CircleX size={14} />
          <span className="replay-label">{t("replay.closeTrade")}</span>
        </button>
        <button
          className="text-button with-icon"
          data-testid="replay-closed-trades"
          aria-pressed={r.closedTradesShown}
          title={t(r.closedTradesShown ? "replay.closedTrades.hide" : "replay.closedTrades.show")}
          onClick={() => r.toggleClosedTrades()}
        >
          {r.closedTradesShown ? <Eye size={14} /> : <EyeOff size={14} />}
          <span className="replay-label">{t("replay.closedTrades")}</span>
        </button>
        <div className="divider" />
        <button className="text-button with-icon" data-testid="replay-save" title={t("replay.saveTitle")} onClick={() => void r.save()}>
          <Save size={14} />
          <span className="replay-label">{t("replay.save")}</span>
        </button>
        {openButton}
        {/* A slot of its own width whatever it says, so the centred bar never shifts. A session that
            can no longer move (a file at its end, a finished one) can be reviewed from its start. */}
        <span className="replay-status">
          {r.reviewable && (
            <button
              className="text-button with-icon replay-review"
              data-testid="replay-review"
              aria-label={t("review.fromStart")}
              title={t("review.fromStart.title")}
              onClick={() => void r.reviewFromStart()}
            >
              <History size={16} />
              {/* Only where the bar has room (see styles.css); the tooltip says it always. */}
              <span className="replay-review-label">{t("review.fromStart")}</span>
            </button>
          )}
          {finished ? (
            <span className="replay-end" data-testid="replay-real-time" title={t("replay.realTime.title")}>
              {t("replay.realTime")}
            </span>
          ) : v?.newerError ? (
            <span className="replay-end" data-testid="replay-newer-error" title={`${t("replay.newerFailed")}\n${v.newerError}`}>
              {t("replay.newerFailed.short")}
            </span>
          ) : (
            atEnd && (
              <span className="replay-end" title={t("replay.endTitle")}>
                {t("replay.end")}
              </span>
            )
          )}
        </span>
      </div>
      <button
        className="icon-button replay-exit"
        data-testid="replay-exit"
        aria-label={t("replay.exit")}
        title={t("replay.exit")}
        onClick={() => void r.requestExit()}
      >
        <X size={16} />
      </button>
      {confirming && confirming !== "select" && confirming !== "stopWatching" && confirmBox}
      {menu && items.length > 0 && (
        <Menu
          key={menu.id}
          items={items}
          label={menuLabel}
          testId={`replay-${menu.id}-menu`}
          x={menu.x}
          y={menu.y}
          width={window.innerWidth}
          // Only the room above the button: the menu always opens upwards, over the chart.
          height={menu.y}
          fixed
          compact={menu.id === "speed"}
          onClose={closeMenu}
        />
      )}
    </div>
  );
}
