#!/usr/bin/env python3
"""Makes Hearth's interface sound packs (original, synthesised here; no
samples from anywhere else). Python standard library only.

    python3 packaging/sounds/make_sounds.py        # writes themes/*/sounds/*.wav

One pack per theme, eight short sounds each (44.1 kHz, 16-bit mono WAV):
move, select, back, toggle, page, open, close, error.

  default (Embers)          warm wooden mallets, a soft crackle of fire
  winter-ice (Frost)        glassy bells, icy shimmer
  cherry-blossom (Petals)   plucked strings, a little wood block
"""
import math
import os
import random
import struct
import wave

RATE = 44100
ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "themes")


def silence(sec):
    return [0.0] * int(RATE * sec)


def mix(*parts):
    n = max(len(p) for p in parts)
    out = [0.0] * n
    for p in parts:
        for i, v in enumerate(p):
            out[i] += v
    return out


def delay(sig, sec):
    return silence(sec) + sig


def env_exp(n, decay, attack=0.002):
    a = max(1, int(attack * RATE))
    return [(i / a if i < a else 1.0) * math.exp(-(i - a) / (decay * RATE) if i >= a else 0) for i in range(n)]


def tone(freq, sec, decay, partials=((1, 1.0),), attack=0.002, glide=0.0):
    """Sum of sine partials (ratio, gain) with one exponential decay."""
    n = int(sec * RATE)
    e = env_exp(n, decay, attack)
    out = []
    for i in range(n):
        t = i / RATE
        f = freq * (1 + glide * t)
        v = 0.0
        for ratio, g in partials:
            # Higher partials fade faster (like a struck bar).
            v += g * math.sin(2 * math.pi * f * ratio * t) * math.exp(-t * ratio * 3.0)
        out.append(v * e[i])
    return out


def noise(sec, decay, seed, lp=0.5, hp=0.0, attack=0.001):
    """Noise through a one-pole low-pass (lp: 0..1, higher = brighter) and
    an optional one-pole high-pass."""
    rnd = random.Random(seed)
    n = int(sec * RATE)
    e = env_exp(n, decay, attack)
    out, y, prev_x, prev_hp = [], 0.0, 0.0, 0.0
    for i in range(n):
        x = rnd.uniform(-1, 1)
        y += lp * (x - y)
        v = y
        if hp > 0:
            h = hp * (prev_hp + v - prev_x)
            prev_x, prev_hp = v, h
            v = h
        out.append(v * e[i])
    return out


def crackle(sec, pops, seed, gain=0.6):
    """A few short pops, like wood in a fire."""
    rnd = random.Random(seed)
    out = silence(sec)
    for _ in range(pops):
        at = int(rnd.uniform(0, sec * 0.7) * RATE)
        p = noise(0.012, 0.003, rnd.randint(0, 1 << 30), lp=0.9)
        g = gain * rnd.uniform(0.4, 1.0)
        for i, v in enumerate(p):
            if at + i < len(out):
                out[at + i] += v * g
    return out


def pluck(freq, sec, seed, damping=0.996, bright=0.5):
    """Karplus-Strong plucked string."""
    rnd = random.Random(seed)
    period = max(2, int(RATE / freq))
    buf = [rnd.uniform(-1, 1) for _ in range(period)]
    # Soften the pick.
    for _ in range(2):
        buf = [(buf[i] + buf[i - 1]) / 2 for i in range(period)]
    out = []
    n = int(sec * RATE)
    for i in range(n):
        j = i % period
        v = buf[j]
        nxt = buf[(j + 1) % period]
        buf[j] = damping * (bright * v + (1 - bright) * nxt) if bright != 0.5 else damping * 0.5 * (v + nxt)
        out.append(v)
    e = env_exp(n, sec * 0.6, 0.001)
    return [a * b for a, b in zip(out, e)]


def bell(freq, sec, decay):
    # Inharmonic partials of a small glass bell.
    return tone(freq, sec, decay, partials=((1, 1.0), (2.76, 0.45), (5.4, 0.25), (8.93, 0.12)), attack=0.001)


def fade_tail(sig, sec=0.01):
    n = min(len(sig), int(sec * RATE))
    for i in range(n):
        sig[len(sig) - n + i] *= 1 - i / n
    return sig


def normalise(sig, peak_db):
    peak = max(1e-9, max(abs(v) for v in sig))
    k = 10 ** (peak_db / 20) / peak
    return [v * k for v in sig]


def write(path, sig, peak_db=-6.0):
    sig = fade_tail(normalise(sig, peak_db))
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(b"".join(struct.pack("<h", int(max(-1, min(1, v)) * 32767)) for v in sig))


def note(n):
    """MIDI note number to Hz."""
    return 440.0 * 2 ** ((n - 69) / 12)


# --- Embers (default): warm wood, fire ----------------------------------------
def mallet(n, sec=0.35, decay=0.08):
    return tone(note(n), sec, decay, partials=((1, 1.0), (4.0, 0.18), (10.0, 0.05)), attack=0.001)


def embers():
    return {
        "move": (mix(mallet(74, 0.12, 0.025), [v * 0.3 for v in noise(0.02, 0.004, 1, lp=0.6)]), -12),
        "select": (mix(mallet(69, 0.5, 0.09), delay(mallet(76, 0.45, 0.09), 0.06), crackle(0.4, 4, 2, 0.35)), -6),
        "back": (mix(mallet(74, 0.35, 0.07), delay(mallet(67, 0.4, 0.08), 0.07)), -8),
        "toggle": (mix(mallet(81, 0.1, 0.02), [v * 0.5 for v in noise(0.015, 0.003, 3, lp=0.8)]), -10),
        "page": (mix(noise(0.32, 0.09, 4, lp=0.25, attack=0.04), crackle(0.3, 2, 5, 0.2)), -10),
        "open": (mix(mallet(62, 0.9, 0.2), delay(mallet(69, 0.8, 0.2), 0.08), delay(mallet(74, 0.8, 0.22), 0.16), crackle(0.8, 6, 6, 0.3)), -6),
        "close": (mix(mallet(74, 0.6, 0.14), delay(mallet(69, 0.6, 0.14), 0.08), delay(mallet(62, 0.7, 0.16), 0.16)), -7),
        "error": (mix(mallet(50, 0.3, 0.06), delay(mallet(49, 0.35, 0.07), 0.12)), -6),
    }


# --- Frost (winter-ice): glass and ice ------------------------------------------
def frost():
    shimmer = lambda sec, seed: noise(sec, sec * 0.35, seed, lp=0.95, hp=0.97, attack=0.01)
    return {
        "move": (bell(note(96), 0.15, 0.03), -14),
        "select": (mix(bell(note(88), 0.8, 0.18), delay(bell(note(95), 0.7, 0.16), 0.05), [v * 0.2 for v in shimmer(0.5, 11)]), -7),
        "back": (mix(bell(note(93), 0.5, 0.12), delay(bell(note(86), 0.5, 0.12), 0.07)), -9),
        "toggle": (bell(note(100), 0.12, 0.02), -13),
        "page": (mix(shimmer(0.35, 12), [v * 0.4 for v in noise(0.3, 0.08, 13, lp=0.4, attack=0.05)]), -11),
        "open": (mix(bell(note(81), 1.2, 0.3), delay(bell(note(88), 1.1, 0.28), 0.09), delay(bell(note(93), 1.0, 0.26), 0.18), delay([v * 0.25 for v in shimmer(0.8, 14)], 0.1)), -7),
        "close": (mix(bell(note(93), 0.8, 0.2), delay(bell(note(88), 0.8, 0.2), 0.09), delay(bell(note(81), 0.9, 0.24), 0.18)), -8),
        "error": (mix(bell(note(70), 0.4, 0.08), delay(bell(note(69), 0.45, 0.09), 0.12)), -8),
    }


# --- Petals (cherry-blossom): plucked strings, wood block -------------------------
def wood(n, sec=0.08):
    return tone(note(n), sec, 0.012, partials=((1, 1.0), (2.3, 0.4)), attack=0.0005)


def petals():
    # A pentatonic set (D, E, G, A, B) for the plucks.
    return {
        "move": (wood(86), -13),
        "select": (mix(pluck(note(62), 0.7, 21), delay(pluck(note(69), 0.7, 22), 0.07)), -7),
        "back": (mix(pluck(note(69), 0.5, 23), delay(pluck(note(64), 0.55, 24), 0.08)), -8),
        "toggle": (wood(91, 0.06), -12),
        "page": (mix(noise(0.3, 0.08, 25, lp=0.35, attack=0.05), delay(wood(88, 0.05), 0.12)), -11),
        "open": (mix(pluck(note(62), 1.0, 26), delay(pluck(note(67), 1.0, 27), 0.09), delay(pluck(note(71), 1.0, 28), 0.18), delay(pluck(note(74), 1.0, 29), 0.27)), -7),
        "close": (mix(pluck(note(74), 0.8, 30), delay(pluck(note(69), 0.8, 31), 0.09), delay(pluck(note(62), 0.9, 32), 0.18)), -8),
        "error": (mix(pluck(note(50), 0.4, 33, damping=0.99), delay(pluck(note(49), 0.45, 34, damping=0.99), 0.12)), -7),
    }


def main():
    for theme, pack in (("default", embers()), ("winter-ice", frost()), ("cherry-blossom", petals())):
        for name, (sig, peak) in pack.items():
            write(os.path.join(ROOT, theme, "sounds", name + ".wav"), sig, peak)
        print(f"{theme}: {len(pack)} sounds")


if __name__ == "__main__":
    main()
