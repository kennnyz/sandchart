/**
 * The theme and the language for the first frame. The settings live in the engine and arrive
 * after the page starts; this one `localStorage` key keeps a copy of the two that the first
 * frame shows, so a light theme does not start with a dark frame. It is a cache: the engine's
 * answer replaces it.
 */

export interface Boot {
  theme: "dark" | "light";
  language: "auto" | "en" | "ru";
}

export const BOOT_KEY = "sandchart.boot";

type Reader = Pick<Storage, "getItem">;
type Writer = Pick<Storage, "setItem">;

/** The page's `localStorage`, or null where there is none (tests, blocked storage). */
export function pageStorage(): Storage | null {
  try {
    return globalThis.localStorage ?? null;
  } catch {
    return null;
  }
}

function read(storage: Reader | null, key: string): string | null {
  try {
    return storage?.getItem(key) ?? null;
  } catch {
    return null;
  }
}

/**
 * The cached theme and language. Without a cache (the first start after an update from 0.7) the
 * old `sandchart.theme` and `sandchart.lang` keys are read once; without those, the defaults.
 */
export function readBoot(storage: Reader | null): Boot {
  let cached: Partial<Boot> = {};
  try {
    const parsed: unknown = JSON.parse(read(storage, BOOT_KEY) ?? "null");
    if (typeof parsed === "object" && parsed !== null) cached = parsed as Partial<Boot>;
  } catch {
    // An unreadable cache is no cache.
  }
  const oldTheme = read(storage, "sandchart.theme");
  const oldLang = read(storage, "sandchart.lang");
  return {
    theme: cached.theme === "light" || cached.theme === "dark" ? cached.theme : oldTheme === "light" ? "light" : "dark",
    language:
      cached.language === "en" || cached.language === "ru" || cached.language === "auto"
        ? cached.language
        : oldLang === "en" || oldLang === "ru"
          ? oldLang
          : "auto",
  };
}

export function writeBoot(storage: Writer | null, boot: Boot): void {
  try {
    storage?.setItem(BOOT_KEY, JSON.stringify(boot));
  } catch {
    // No storage: the next start shows the defaults for one frame.
  }
}
