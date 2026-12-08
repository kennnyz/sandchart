import url from "./assets/alert.wav";

/** The shortest gap between two alert sounds: a burst of alerts sounds once. */
export const SOUND_GAP_MS = 2000;

let audio: HTMLAudioElement | null = null;
let last = -Infinity;

function element(): HTMLAudioElement | null {
  if (typeof Audio === "undefined") return null;
  audio ??= new Audio(url);
  return audio;
}

/**
 * Plays the alert sound at `volume` (0 to 1), unless one played less than `SOUND_GAP_MS` ago.
 * A refused play (no audio device, a missing codec) is only logged: the toast still shows.
 */
export function playAlertSound(volume = 1, now = Date.now()): void {
  const a = element();
  if (!a || now - last < SOUND_GAP_MS) return;
  last = now;
  a.volume = volume;
  a.currentTime = 0;
  a.play().catch((e: unknown) => console.error("the alert sound did not play", e));
}

/**
 * WebKit plays sound only after a user gesture: the first press in the window starts and stops
 * the element silently, so the first alert after launch is heard too.
 */
export function primeAlertSound(): void {
  const prime = () => {
    const a = element();
    if (!a || last !== -Infinity) return;
    a.volume = 0;
    a.play()
      .then(() => a.pause())
      .catch(() => {});
  };
  window.addEventListener("pointerdown", prime, { once: true, capture: true });
}
