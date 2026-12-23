import { afterEach, describe, expect, it, vi } from "vitest";

class FakeAudio {
  static plays: number[] = [];
  volume = 1;
  currentTime = 5;
  constructor(readonly src: string) {}
  play(): Promise<void> {
    FakeAudio.plays.push(this.volume);
    return Promise.resolve();
  }
  pause(): void {}
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  FakeAudio.plays = [];
});

describe("alert sound", () => {
  it("plays the bundled sound at most once in two seconds, from the start", async () => {
    vi.stubGlobal("Audio", FakeAudio);
    const { playAlertSound, SOUND_GAP_MS } = await import("./sound");
    playAlertSound(0.7, 10_000);
    playAlertSound(0.7, 10_000 + SOUND_GAP_MS - 1);
    expect(FakeAudio.plays).toEqual([0.7]);
    playAlertSound(1, 10_000 + SOUND_GAP_MS);
    expect(FakeAudio.plays).toEqual([0.7, 1]);
  });

  it("does nothing without audio", async () => {
    const { playAlertSound } = await import("./sound");
    expect(() => playAlertSound()).not.toThrow();
  });

  it("starts silently on the first press, once, and only while the sound is on", async () => {
    const target = new EventTarget();
    vi.stubGlobal("Audio", FakeAudio);
    vi.stubGlobal("window", target);
    const { primeAlertSound } = await import("./sound");
    let on = false;
    primeAlertSound(() => on);
    target.dispatchEvent(new Event("pointerdown"));
    expect(FakeAudio.plays).toEqual([]);
    on = true;
    target.dispatchEvent(new Event("pointerdown"));
    target.dispatchEvent(new Event("pointerdown"));
    expect(FakeAudio.plays).toEqual([0]);
  });
});
