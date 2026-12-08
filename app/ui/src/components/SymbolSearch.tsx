import { Search } from "lucide-react";
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import type { Backend, Instrument } from "../backend/types";
import { t } from "../i18n";
import { moduleTitle, sourceName } from "../labels";
import { typeLatin } from "../chart/drawings/keys";

export type SearchMode = "open" | "add";

export interface SymbolSearchProps {
  backend: Backend;
  /** What ↵ and a click do; ⇧ does the other one. "add" when opened from the watchlist. */
  mode: SearchMode;
  /** The module to turn on when no module with pairs is on: there is nothing to find. */
  offModule: string | null;
  onModuleSettings: () => void;
  onOpen: (i: Instrument) => void;
  onAdd: (i: Instrument) => void;
  onClose: () => void;
  /** Text already in the field: the letter typed at the chart that opened the search. */
  initialQuery?: string;
}

/** The symbol with the part matching `query` emphasised. */
function Highlight({ text, query }: { text: string; query: string }) {
  const q = query.trim().toUpperCase();
  const at = q ? text.indexOf(q) : -1;
  if (at < 0) return <>{text}</>;
  return (
    <>
      {text.slice(0, at)}
      <b>{text.slice(at, at + q.length)}</b>
      {text.slice(at + q.length)}
    </>
  );
}

/**
 * Search dialog. From ⌘K or the symbol button ↵ opens the pair and ⇧↵ adds it to the
 * watchlist; from the watchlist's add button the two are swapped.
 */
export function SymbolSearch({ backend, mode, offModule, onModuleSettings, onOpen, onAdd, onClose, initialQuery = "" }: SymbolSearchProps) {
  const kindFor = (shift: boolean): SearchMode => (shift ? (mode === "add" ? "open" : "add") : mode);
  const [query, setQuery] = useState(initialQuery);
  const [results, setResults] = useState<{ query: string; items: Instrument[] } | null>(null);
  const [selected, setSelected] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  // Enter pressed before the results for the typed text arrived: act when they do.
  const pending = useRef<SearchMode | null>(null);

  useEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    el.focus();
    // The caret after the typed letter: WebKit would select it, and the next key replace it.
    el.setSelectionRange(el.value.length, el.value.length);
  }, []);

  useEffect(() => {
    let alive = true;
    backend
      .searchInstruments(query)
      .then((items) => {
        if (!alive) return;
        setResults({ query, items });
        setSelected(0);
      })
      .catch((e: unknown) => console.error("search failed", e));
    return () => {
      alive = false;
    };
  }, [backend, query]);

  const current = results?.query === query ? results.items : null;

  const act = (kind: SearchMode, item: Instrument | undefined) => {
    if (!item) return;
    if (kind === "open") onOpen(item);
    else onAdd(item);
    onClose();
  };

  useEffect(() => {
    if (!current || !pending.current) return;
    const kind = pending.current;
    pending.current = null;
    act(kind, current[0]);
    // Runs once per result set; `act` closes over the latest callbacks.
  }, [current]);

  useEffect(() => {
    listRef.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [selected]);

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (typeLatin(e.nativeEvent, e.currentTarget)) return;
    const n = current?.length ?? 0;
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      if (n) setSelected((s) => (s + 1) % n);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (n) setSelected((s) => (s - 1 + n) % n);
    } else if (e.key === "Enter") {
      e.preventDefault();
      const kind = kindFor(e.shiftKey);
      if (current) act(kind, current[selected]);
      else pending.current = kind;
    }
  };

  const items = current ?? results?.items ?? [];
  return (
    <div className="scrim" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="search" data-testid="search" role="dialog" aria-label={t("search.label")}>
        <div className="search-input-row">
          <Search size={16} />
          <input
            ref={inputRef}
            className="mono"
            data-testid="search-input"
            value={query}
            placeholder={t("search.placeholder")}
            spellCheck={false}
            autoComplete="off"
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={onKeyDown}
          />
          <kbd className="key">{t("search.esc")}</kbd>
        </div>
        <div className="search-results" ref={listRef} role="listbox">
          {items.map((it, i) => (
            <div
              key={`${it.id.source}/${it.id.symbol}`}
              className="search-row"
              data-testid="search-row"
              role="option"
              aria-selected={i === selected}
              onPointerMove={() => setSelected(i)}
              onClick={(e) => act(kindFor(e.shiftKey), it)}
            >
              <span className="sym mono">
                <Highlight text={it.id.symbol} query={query} />
              </span>
              <span className="name">
                {it.base} / {it.quote}
              </span>
              <span className="src">{sourceName(it.id.source)}</span>
              <span className="enter mono">{i === selected ? "↵" : ""}</span>
            </div>
          ))}
          {offModule ? (
            <div className="search-none search-off" data-testid="search-off">
              <span>{t("search.moduleOff", { name: moduleTitle(offModule) })}</span>
              <button
                type="button"
                className="text-button bordered"
                data-testid="search-off-settings"
                onClick={() => {
                  onClose();
                  onModuleSettings();
                }}
              >
                {t("banner.openSettings")}
              </button>
            </div>
          ) : (
            current && current.length === 0 && <div className="search-none">{t("search.none", { q: query })}</div>
          )}
        </div>
        <div className="search-footer mono">
          <span>{t(mode === "add" ? "search.footerAdd" : "search.footer")}</span>
          {!offModule && <span>{t("search.count", { n: items.length })}</span>}
        </div>
      </div>
    </div>
  );
}
