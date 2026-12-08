import { useSyncExternalStore } from "react";
import { pageStorage, readBoot } from "../boot";
import en from "./en.json";
import ru from "./ru.json";

export type Language = "en" | "ru";
export type MessageKey = keyof typeof en;

const STRINGS: Record<Language, Record<string, string>> = { en, ru };
/** `ru*` -> Russian, anything else -> English. */
export function detectLanguage(navigatorLanguage: string | undefined): Language {
  return navigatorLanguage?.toLowerCase().startsWith("ru") ? "ru" : "en";
}

/** The language the setting `appearance.language` stands for: `auto` follows the system. */
export function resolveLanguage(setting: Language | "auto"): Language {
  return setting === "auto" ? detectLanguage(typeof navigator === "undefined" ? undefined : navigator.language) : setting;
}

// The first frame uses the cached choice; the settings set the language once they are read.
let language: Language = resolveLanguage(readBoot(pageStorage()).language);
const listeners = new Set<() => void>();

export function getLanguage(): Language {
  return language;
}

/** Switches the language and re-renders every `useLanguage` user. The choice is kept as a setting. */
export function setLanguage(lang: Language): void {
  if (lang === language) return;
  language = lang;
  for (const l of listeners) l();
}

/** The string for `key` in the current language, `{name}` placeholders filled from `vars`. */
export function t(key: MessageKey | (string & {}), vars?: Record<string, string | number>): string {
  const s = STRINGS[language][key] ?? STRINGS.en[key] ?? key;
  return vars ? s.replace(/\{(\w+)\}/g, (m, name: string) => (name in vars ? String(vars[name]) : m)) : s;
}

function subscribe(cb: () => void): () => void {
  listeners.add(cb);
  return () => listeners.delete(cb);
}

/** The current language; the component re-renders when it changes. */
export function useLanguage(): Language {
  return useSyncExternalStore(subscribe, getLanguage, getLanguage);
}
