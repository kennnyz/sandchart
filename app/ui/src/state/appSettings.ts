import { backend } from "../backend";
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

/** Reads the settings from the engine; called once, before the first render. */
export function startSettings(): Promise<void> {
  return loadSettings(settings, backend, pageStorage());
}
