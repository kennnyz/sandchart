import { ChevronDown, ChevronRight } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { ModuleHost, ModuleInfo } from "../backend/types";
import { t } from "../i18n";
import { moduleTitle, optional } from "../labels";
import type { ModuleController } from "../state/modules";

/** "1 204 310": thousands apart, in every language. */
export function formatCount(n: number): string {
  return String(n).replace(/\B(?=(\d{3})+$)/g, " ");
}

/** A host as the user types it: the port only when it is not the scheme's own. */
function hostName(h: ModuleHost): string {
  const usual = h.scheme === "http" || h.scheme === "ws" ? 80 : 443;
  return h.port === usual ? h.name : `${h.name}:${h.port}`;
}

export interface ModuleRowProps {
  module: ModuleInfo;
  modules: ModuleController;
  /** The update check runs by itself; shown in the row of the module that has no data. */
  autoCheck: boolean;
}

/**
 * One module in the settings: what it is, its switch, and behind the arrow the hosts it
 * contacts and the button that deletes its cached candles.
 */
export function ModuleRow({ module: m, modules, autoCheck }: ModuleRowProps) {
  const [open, setOpen] = useState(false);
  const [asking, setAsking] = useState<"clear" | "consent" | null>(null);
  /** What the last clearing deleted, for the live region. */
  const [cleared, setCleared] = useState("");
  // The question's buttons go away with it: focus moves to a control that stays.
  const [focusOn, setFocusOn] = useState<{ el: "clear" | "switch" } | null>(null);
  const clearRef = useRef<HTMLButtonElement>(null);
  const switchRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (focusOn) (focusOn.el === "clear" ? clearRef : switchRef).current?.focus();
  }, [focusOn]);
  useEffect(() => {
    if (m.enabled) setCleared("");
  }, [m.enabled]);
  const cancel = () => {
    setFocusOn({ el: asking === "clear" ? "clear" : "switch" });
    setAsking(null);
  };
  // Esc answers the question only. Caught on the window before the settings' own listener,
  // which would close the whole window.
  useEffect(() => {
    if (!asking) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      cancel();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [asking]);
  const confirm = () => {
    const n = formatCount(m.candles);
    setAsking(null);
    void modules.clear(m.id).then(() => {
      // Refused: the button is still there.
      if (modules.failed !== null) return setFocusOn({ el: "clear" });
      setCleared(t("modules.clear.done", { n }));
      setFocusOn({ el: "switch" });
    });
  };
  const title = moduleTitle(m.id);
  const desc = optional(`module.${m.id}.desc`);
  /** What the user is without while the module is off. */
  const offHint = m.switch === "fixed" ? undefined : optional(`module.${m.id}.off`);
  const busy = modules.busy.has(m.id);
  const failed = modules.failed?.id === m.id ? modules.failed : null;
  const data =
    m.sources.length === 0
      ? t(autoCheck ? "modules.autoCheck.on" : "modules.autoCheck.off")
      : m.candles > 0
        ? t("modules.candles", { n: formatCount(m.candles) })
        : t("modules.noData");
  const detail = `module-detail-${m.id}`;
  return (
    <div className="module" data-testid={`module-${m.id}`} data-enabled={m.enabled}>
      <div className="module-head">
        <button
          type="button"
          className="icon-button"
          aria-expanded={open}
          aria-controls={detail}
          aria-label={t(open ? "modules.hide" : "modules.show", { name: title })}
          title={t(open ? "modules.hide" : "modules.show", { name: title })}
          data-testid={`module-expand-${m.id}`}
          onClick={() => {
            if (asking) cancel();
            setOpen(!open);
          }}
        >
          {open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
        </button>
        <div className="module-main">
          <div className="module-title">{title}</div>
          {desc && <div className="settings-hint">{desc}</div>}
          {offHint && <div className="settings-hint">{offHint}</div>}
          <div className="settings-hint mono" data-testid={`module-meta-${m.id}`}>
            {t("modules.hosts", { n: m.hosts.length })} · {data}
          </div>
        </div>
        {m.switch === "fixed" ? (
          <span className="settings-hint module-fixed">{t("modules.state.fixed")}</span>
        ) : (
          <button
            type="button"
            ref={switchRef}
            className="settings-switch module-switch"
            role="switch"
            aria-checked={m.enabled}
            aria-label={title}
            disabled={busy}
            data-testid={`module-switch-${m.id}`}
            onClick={() => {
              if (m.switch === "opt_in" && !m.enabled) {
                setAsking("consent");
                setOpen(true);
              } else {
                void modules.setEnabled(m.id, !m.enabled);
              }
            }}
          >
            <span className="settings-hint">{t(m.enabled ? "modules.state.on" : "modules.state.off")}</span>
            <span className="switch" />
          </button>
        )}
      </div>
      {failed && (
        <div className="module-error" role="alert" data-testid={`module-error-${m.id}`}>
          <div className="pop-error">{t(`modules.failed.${failed.action}`, { name: title })}</div>
          <div className="settings-hint selectable">{t("modules.failed.detail", { error: failed.message })}</div>
        </div>
      )}
      {open && (
        <div className="module-detail" id={detail}>
          <table className="module-hosts">
            <thead>
              <tr>
                <th>{t("modules.col.host")}</th>
                <th>{t("modules.col.kind")}</th>
                <th>{t("modules.col.purpose")}</th>
                <th>{t("modules.col.when")}</th>
              </tr>
            </thead>
            <tbody>
              {m.hosts.map((h) => (
                <tr key={`${h.scheme}://${h.name}:${h.port}`}>
                  <td className="mono selectable">{hostName(h)}</td>
                  <td>{h.scheme === "wss" || h.scheme === "ws" ? "WS" : "REST"}</td>
                  <td>{optional(`host.purpose.${h.purpose}`) ?? h.purpose}</td>
                  <td>{t(`modules.role.${h.role}`)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {asking === "consent" && (
            <div className="module-ask" role="dialog" aria-labelledby={`${detail}-consent`} data-testid={`module-consent-${m.id}`}>
              <div id={`${detail}-consent`}>
                <div>{t("modules.consent.title", { name: title })}</div>
                <div className="settings-hint">{t("modules.consent.text")}</div>
              </div>
              <button type="button" className="text-button" autoFocus onClick={cancel}>
                {t("modules.clear.cancel")}
              </button>
              <button
                type="button"
                className="text-button bordered"
                data-testid={`module-consent-ok-${m.id}`}
                onClick={() => {
                  setAsking(null);
                  void modules.setEnabled(m.id, true, m.rev).then(() => setFocusOn({ el: "switch" }));
                }}
              >
                {t("modules.consent.enable")}
              </button>
            </div>
          )}
          {m.sources.length > 0 && asking !== "consent" &&
            (asking === "clear" ? (
              <div className="module-ask" role="alertdialog" aria-labelledby={`${detail}-ask`} data-testid={`module-clear-ask-${m.id}`}>
                <div id={`${detail}-ask`}>
                  <div>{t("modules.clear.title", { name: title })}</div>
                  <div className="settings-hint">{t("modules.clear.text", { n: formatCount(m.candles) })}</div>
                </div>
                {/* Focus is on Cancel: Enter must not delete by accident. */}
                <button type="button" className="text-button" autoFocus data-testid={`module-clear-cancel-${m.id}`} onClick={cancel}>
                  {t("modules.clear.cancel")}
                </button>
                <button
                  type="button"
                  className="text-button bordered"
                  data-testid={`module-clear-ok-${m.id}`}
                  onClick={confirm}
                >
                  {t("modules.clear")}
                </button>
              </div>
            ) : (
              <div className="module-clear">
                <button
                  ref={clearRef}
                  type="button"
                  className="text-button bordered"
                  disabled={m.enabled || m.candles === 0 || busy}
                  data-testid={`module-clear-${m.id}`}
                  onClick={() => setAsking("clear")}
                >
                  {t("modules.clear")}
                </button>
                {m.enabled && <span className="settings-hint">{t("modules.clear.hint")}</span>}
                <span className="settings-hint" role="status" aria-live="polite" data-testid={`module-status-${m.id}`}>
                  {cleared}
                </span>
              </div>
            ))}
        </div>
      )}
    </div>
  );
}
