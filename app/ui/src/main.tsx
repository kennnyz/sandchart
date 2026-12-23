import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { keepsNativeMenu } from "./chart/drawings/keys";
import { settings, startSettings } from "./state/appSettings";
import { primeAlertSound } from "./sound";
import "./styles.css";

// The web view's own menu never shows over the app, except in text fields and dev builds
// (see `keepsNativeMenu`). The chart opens its own menu on drawings.
window.addEventListener("contextmenu", (e) => {
  if (!keepsNativeMenu(e.target)) e.preventDefault();
});

primeAlertSound(() => settings.get("alerts.sound"));

const root = document.getElementById("root");
if (!root) throw new Error("missing #root");

// The first frame is painted in the cached theme; the app renders once the settings are read,
// so nothing is drawn with one value and redrawn with another. Without them it runs on defaults.
document.documentElement.dataset.theme = settings.get("appearance.theme");
void startSettings().then(() =>
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  ),
);
