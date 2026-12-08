#!/usr/bin/env python3
"""Writes app/ui/src/assets/alert.wav, the sound a fired alert plays.

Two tones, 880 Hz then 1320 Hz, each with a short attack and a smooth decay; about 0.35 s,
mono, 22 050 Hz, 16-bit. Standard library only, so the file can be rebuilt anywhere:

    python3 scripts/make_alert_sound.py
"""

import math
import struct
import wave
from pathlib import Path

RATE = 22_050
# (frequency in Hz, start in s, length in s)
TONES = [(880.0, 0.0, 0.16), (1320.0, 0.14, 0.21)]
LENGTH = 0.35
PEAK = 0.6
ATTACK = 0.005
OUT = Path(__file__).resolve().parent.parent / "app" / "ui" / "src" / "assets" / "alert.wav"


def sample(t: float) -> float:
    v = 0.0
    for freq, start, length in TONES:
        x = t - start
        if 0.0 <= x < length:
            # Linear attack, then an exponential decay that reaches about -40 dB at the end.
            env = min(1.0, x / ATTACK) * math.exp(-4.6 * x / length)
            v += env * math.sin(2 * math.pi * freq * x)
    return max(-1.0, min(1.0, PEAK * v))


def main() -> None:
    n = int(RATE * LENGTH)
    frames = b"".join(struct.pack("<h", round(sample(i / RATE) * 32767)) for i in range(n))
    OUT.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(OUT), "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(frames)
    print(f"wrote {OUT} ({OUT.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
