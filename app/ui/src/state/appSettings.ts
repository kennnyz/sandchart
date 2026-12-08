import { backend } from "../backend";
import { toProblem } from "../backend/types";
import { pageStorage, readBoot, writeBoot } from "../boot";
import { resolveLanguage, setLanguage } from "../i18n";
import { SettingsStore, loadSettings } from "./settings";

/** The app's settings. Until `startSettings` resolves it holds the defaults and the cached theme and language. */
export const settings = new SettingsStore(backend);

const boot = readBoot(pageStorage());
settings.apply({ "appearance.theme": boot.theme, "appearance.language": boot.language });

// The language of the texts and the first-frame cache follow the settings.
settings.subscribe((key) => {
  if (key !== "appearance.theme" && key !== "appearance.language") return;
  const language = settings.get("appearance.language");
  if (key === "appearance.language") setLanguage(resolveLanguage(language));
  writeBoot(pageStorage(), { theme: settings.get("appearance.theme"), language });
});

let loadError: string | null = null;

/** Why the settings could not be read at the last try; null when they were. */
export function settingsLoadError(): string | null {
  return loadError;
}

/**
 * Reads the settings from the engine: once before the first render, and again when the user asks
 * after a failure. It never rejects: without the settings the app runs on the defaults.
 */
export async function startSettings(): Promise<void> {
  try {
    await loadSettings(settings, backend, pageStorage());
    loadError = null;
  } catch (e) {
    console.error("reading the settings failed", e);
    loadError = toProblem(e).message;
  }
}
