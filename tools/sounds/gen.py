#!/usr/bin/env python3
"""Makes the sounds of the system (assets/sounds/*.wav, shipped as /sys/sounds).

They are one family: everything is in D major, played by two instruments that
stand for the two bands of the logo. "Amber" is warm and low (soft strings and
a felt piano), "glass" is clear and high (bells). The startup sound lets both
wind around each other and end on one chord; the short sounds are pieces of it.

Run from the repository root: python3 tools/sounds/gen.py [name ...]
Needs numpy and scipy."""
import os
import sys
import wave

import numpy as np
from scipy.signal import butter, fftconvolve, sosfilt

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT = os.path.join(ROOT, "assets", "sounds")
RATE = 48000
NAMES = {"C": 0, "C#": 1, "D": 2, "E": 4, "F#": 6, "G": 7, "A": 9, "B": 11}


def hz(note):
    """Frequency of a note such as "F#4"."""
    return 440.0 * 2 ** ((NAMES[note[:-1]] + 12 * (int(note[-1]) + 1) - 69) / 12)


def time(seconds):
    return np.arange(int(seconds * RATE)) / RATE


def low(x, cut, order=2):
    return sosfilt(butter(order, cut, "low", fs=RATE, output="sos"), x)


def high(x, cut, order=2):
    return sosfilt(butter(order, cut, "high", fs=RATE, output="sos"), x)


class Mix:
    """A stereo track that notes are laid on."""

    def __init__(self, seconds):
        self.dry = np.zeros((2, int(seconds * RATE)))
        self.wet = np.zeros_like(self.dry)

    def add(self, at, x, gain=1.0, pan=0.0, send=0.3):
        """Lays `x` at a time; `pan` from -1 to 1; `send` is the part for the room."""
        i = int(at * RATE)
        n = min(x.shape[-1], self.dry.shape[1] - i)
        a = (pan + 1) * np.pi / 4
        for c, side in enumerate((np.cos(a), np.sin(a))):
            v = (x[c] if x.ndim == 2 else x)[:n] * gain * side
            self.dry[c, i:i + n] += v
            self.wet[c, i:i + n] += v * send

    def master(self, peak, room=1.6, dark=5200, tail=0.25):
        """Adds the room, fades the end out and brings the loudest point to `peak`."""
        rng = np.random.default_rng(12)
        t = time(room)
        out = np.empty_like(self.dry)
        for c in range(2):
            noise = low(rng.standard_normal(len(t)), dark) * 10 ** (-3 * t / room)
            noise[:int(0.012 * RATE)] *= np.linspace(0, 1, int(0.012 * RATE))
            noise /= np.sqrt((noise ** 2).sum())
            out[c] = self.dry[c] + fftconvolve(self.wet[c], noise)[:self.dry.shape[1]]
        out = high(out, 28)
        n = int(tail * RATE)
        out[:, -n:] *= np.cos(np.linspace(0, np.pi / 2, n)) ** 2
        # Rounds peaks off instead of cutting them.
        out = np.tanh(out / np.abs(out).max() * 1.1) / np.tanh(1.1)
        return out * peak


# ---- the instruments -----------------------------------------------------------------


def glass(note, seconds, bright=1.0):
    """A bell of glass: a few partials, the higher ones die sooner."""
    f, t = hz(note), time(seconds)
    x = np.zeros_like(t)
    for ratio, gain, life in ((1, 1.0, 1.0), (2.0, 0.42, 0.62), (3.01, 0.16 * bright, 0.34), (5.43, 0.10 * bright, 0.16), (8.9, 0.05 * bright, 0.07)):
        if f * ratio < 16000:
            x += gain * np.sin(2 * np.pi * f * ratio * t) * np.exp(-t * 5.2 / (seconds * life))
    n = int(0.004 * RATE)
    x[:n] *= np.linspace(0, 1, n)
    return x


def felt(note, seconds):
    """A piano whose hammers are covered with felt: no edge, a little knock."""
    f, t = hz(note), time(seconds)
    x = np.zeros_like(t)
    for k in range(1, 9):
        stretched = f * k * np.sqrt(1 + 0.0004 * k * k)
        for detune in (-0.35, 0.35):
            x += 0.5 / k ** 1.75 * np.sin(2 * np.pi * (stretched + detune) * t) * np.exp(-t * (2.0 + 0.9 * k) / seconds)
    n = int(0.007 * RATE)
    x[:n] *= np.sin(np.linspace(0, np.pi / 2, n)) ** 2
    knock = low(np.random.default_rng(int(f)).standard_normal(len(t)), 420) * np.exp(-t * 90)
    return x + 0.35 * knock


def strings(note, seconds, attack, release, cut):
    """Soft strings: seven saws that are slightly apart, wide, opening as they swell."""
    f, t = hz(note), time(seconds)
    out = np.zeros((2, len(t)))
    rng = np.random.default_rng(int(f * 10))
    for i, cents in enumerate((-11, -7, -3, 0, 4, 8, 12)):
        fi = f * 2 ** (cents / 1200)
        phase = 2 * np.pi * (fi * t + rng.random()) + 0.12 * np.sin(2 * np.pi * (4.6 + 0.17 * i) * t)
        saw = np.zeros_like(t)
        for k in range(1, int(min(24, 9000 / fi)) + 1):
            saw += np.sin(k * phase) / k
        side = (i - 3) / 3 * 0.8
        out[0] += saw * np.sqrt((1 - side) / 2)
        out[1] += saw * np.sqrt((1 + side) / 2)
    swell = np.clip(t / attack, 0, 1) ** 1.6 * np.clip((seconds - t) / release, 0, 1) ** 1.4
    closed, open_ = low(out, cut * 0.35), low(out, cut)
    return (closed * (1 - swell) + open_ * swell) * swell / 7


def sub(note, seconds, attack):
    t = time(seconds)
    return np.sin(2 * np.pi * hz(note) * t) * np.clip(t / attack, 0, 1) ** 2 * np.clip((seconds - t) / (seconds * 0.6), 0, 1) ** 1.5


def air(seconds, start, end):
    """Wind through a band that glides from one frequency to another."""
    t = time(seconds)
    x = np.random.default_rng(3).standard_normal((2, len(t)))
    part = np.linspace(0, 1, 9)
    out = np.zeros_like(x)
    for i in range(8):
        f = start * (end / start) ** part[i]
        band = sosfilt(butter(1, (f * 0.7, f * 1.5), "band", fs=RATE, output="sos"), x)
        out += band * np.clip(1 - np.abs(t / seconds * 8 - i - 0.5) / 1.2, 0, 1)
    return out * np.sin(np.pi * t / seconds) ** 1.5


# ---- the sounds ----------------------------------------------------------------------


def startup():
    m = Mix(5.6)
    m.add(0.0, air(1.7, 260, 3200), 0.07, send=0.5)
    # The ground: the fifth comes first, the chord opens when both bands meet.
    m.add(0.0, sub("D2", 5.0, 1.2), 0.34, send=0.0)
    m.add(0.0, strings("D3", 5.2, 1.5, 2.6, 1500), 0.62, send=0.45)
    m.add(0.1, strings("A3", 5.0, 1.6, 2.6, 1900), 0.50, send=0.45)
    m.add(1.15, strings("F#4", 4.2, 0.7, 2.4, 2600), 0.32, send=0.5)
    m.add(1.25, strings("E4", 4.1, 0.9, 2.4, 2300), 0.20, send=0.5)
    # Amber climbs from the left, glass comes down from the right, one after the other.
    for i, n in enumerate(("D4", "A4", "B4", "E5")):
        m.add(0.30 + i * 0.27, felt(n, 2.2), 0.40, -0.65 + i * 0.22, 0.4)
    for i, n in enumerate(("A6", "F#6", "D6", "B5")):
        m.add(0.435 + i * 0.27, glass(n, 1.5), 0.13, 0.7 - i * 0.22, 0.6)
    # They meet.
    for n, g, p in (("D3", 0.55, 0.0), ("A4", 0.42, -0.2), ("D5", 0.46, 0.15), ("F#5", 0.36, 0.0)):
        m.add(1.42, felt(n, 3.6), g, p, 0.45)
    for i, n in enumerate(("D6", "A6", "D7")):
        m.add(1.42 + i * 0.075, glass(n, 3.0), 0.17 - i * 0.035, -0.3 + i * 0.3, 0.7)
    return m.master(0.72, room=2.8, tail=1.2)


def shutdown():
    m = Mix(2.9)
    m.add(0.0, strings("D3", 2.6, 0.25, 2.2, 1500), 0.55, send=0.45)
    m.add(0.0, strings("A3", 2.4, 0.25, 2.0, 1500), 0.40, send=0.45)
    for i, n in enumerate(("F#5", "D5", "A4", "D4")):
        m.add(i * 0.2, felt(n, 2.0), 0.42, 0.45 - i * 0.25, 0.45)
    m.add(0.6, glass("D6", 1.8, 0.5), 0.10, send=0.7)
    return m.master(0.55, room=2.2, tail=0.8)


def short(notes, seconds, step, peak, play=glass, life=0.8, send=0.35, room=0.9):
    m = Mix(seconds)
    for i, n in enumerate(notes):
        m.add(i * step, play(n, life), 0.6, -0.2 + 0.4 * i / max(1, len(notes) - 1), send)
    return m.master(peak, room=room, tail=0.2)


def notify():
    m = Mix(1.3)
    m.add(0.0, felt("D5", 0.8), 0.42, -0.2, 0.3)
    m.add(0.0, glass("A5", 0.8), 0.34, -0.2, 0.4)
    m.add(0.13, glass("D6", 1.1), 0.44, 0.2, 0.5)
    return m.master(0.50, room=1.1)


def drop():
    """A drop of water: one tone that slides up and is gone."""
    m = Mix(0.9)
    for start, pan, gain in ((0.0, -0.15, 0.5), (0.11, 0.2, 0.34)):
        t = time(0.32)
        slide = 620 + 900 * (1 - np.exp(-t * 26))
        x = np.sin(2 * np.pi * np.cumsum(slide) / RATE) * np.exp(-t * 17) * np.minimum(1, t / 0.004)
        m.add(start, x, gain, pan, 0.5)
    return m.master(0.42, room=0.9)


def bell():
    """One bell that rings for a while."""
    m = Mix(1.8)
    m.add(0.0, glass("F#5", 1.7, 1.6), 0.5, -0.1, 0.5)
    m.add(0.0, glass("C#6", 1.3, 0.6), 0.16, 0.25, 0.5)
    return m.master(0.44, room=1.3)


def wood():
    """Two knocks on wooden bars."""
    m = Mix(0.8)
    for start, note, pan in ((0.0, "A4", -0.2), (0.12, "D5", 0.2)):
        t = time(0.4)
        x = sum(g * np.sin(2 * np.pi * hz(note) * k * t) * np.exp(-t * d) for k, g, d in ((1, 1.0, 14), (3.93, 0.32, 34), (9.2, 0.10, 70)))
        m.add(start, x * np.minimum(1, t / 0.002), 0.5, pan, 0.3)
    return m.master(0.46, room=0.7)


def error():
    m = Mix(0.75)
    for at, n in ((0.0, "A3"), (0.0, "E4"), (0.12, "G3"), (0.12, "C#4")):
        m.add(at, felt(n, 0.55), 0.5, send=0.18)
    return m.master(0.55, room=0.6)


def alarm():
    """Repeats without a gap: the length is that of eight steps."""
    m = Mix(3.2)
    for i, n in enumerate(("D5", "A5", "F#5", "A5", "B5", "A5", "F#5", "E5")):
        m.add(i * 0.4, felt(n, 0.9), 0.40, -0.3, 0.25)
        m.add(i * 0.4, glass(n, 0.8), 0.30, 0.3, 0.35)
    for i, n in enumerate(("D3", "G3")):
        m.add(i * 1.6, felt(n, 1.6), 0.5, send=0.2)
    return m.master(0.68, room=0.8, tail=0.06)


def volume():
    m = Mix(0.16)
    m.add(0.0, felt("D5", 0.14), 0.6, send=0.1)
    m.add(0.0, glass("D6", 0.10, 0.4), 0.25, send=0.1)
    return m.master(0.5, room=0.12, tail=0.05)


def camera():
    m = Mix(0.32)
    rng = np.random.default_rng(5)
    for at, cut, g in ((0.0, 2600, 1.0), (0.085, 1700, 0.8)):
        t = time(0.07)
        m.add(at, high(low(rng.standard_normal(len(t)), cut * 2.4), cut * 0.4) * np.exp(-t * 95), 0.6 * g, send=0.12)
        m.add(at, np.sin(2 * np.pi * cut * 0.21 * t) * np.exp(-t * 70), 0.35 * g, send=0.05)
    return m.master(0.42, room=0.3, tail=0.08)


def trash():
    m = Mix(0.55)
    m.add(0.0, air(0.42, 2600, 380), 0.8, send=0.15)
    m.add(0.24, felt("D3", 0.28), 0.35, send=0.1)
    return m.master(0.40, room=0.4, tail=0.12)


SOUNDS = {
    "startup": startup,
    "shutdown": shutdown,
    "notify": notify,
    "notify-drop": drop,
    "notify-bell": bell,
    "notify-wood": wood,
    "error": error,
    "done": lambda: short(("D5", "F#5", "A5", "D6"), 1.2, 0.075, 0.50),
    "lock": lambda: short(("A5", "D5"), 0.8, 0.10, 0.42, felt, 0.6),
    "unlock": lambda: short(("D5", "A5", "D6"), 1.0, 0.085, 0.45, felt, 0.8),
    "alarm": alarm,
    "volume": volume,
    "camera": camera,
    "trash": trash,
}


def main():
    os.makedirs(OUT, exist_ok=True)
    for name in sys.argv[1:] or SOUNDS:
        x = SOUNDS[name]()
        # Noise below one step hides that the quiet end has few steps.
        x = x * 32767 + np.random.default_rng(1).triangular(-1, 0, 1, x.shape)
        with wave.open(os.path.join(OUT, name + ".wav"), "wb") as w:
            w.setnchannels(2)
            w.setsampwidth(2)
            w.setframerate(RATE)
            w.writeframes(np.clip(np.round(x), -32768, 32767).astype("<i2").T.tobytes())
        print(f"sound {name} {x.shape[1] / RATE:.2f} s")


if __name__ == "__main__":
    main()
