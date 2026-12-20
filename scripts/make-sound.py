"""Makes res/saved.wav, the sound of a saved clip: three soft kalimba plucks and a small room.

Everything is computed here, so it is ours like the rest. Needs numpy: python scripts/make-sound.py
"""
import wave
from pathlib import Path

import numpy as np

RATE = 48_000
# Nothing is above 7 kHz, so half the rate sounds the same and keeps the program small.
SAVED_RATE = RATE // 2
SECONDS = 1.2
# When, which tone (E5, A5, B5), how loud, and from where (-1 left, 1 right).
PLUCKS = [(0.0, 659.255, 1.0, -0.3), (0.1, 880.0, 1.0, 0.0), (0.2, 987.767, 0.8, 0.3)]
# A kalimba's tongue: ratio to its tone, loudness, seconds to fade.
PARTIALS = [(1, 1, 0.38), (2, 0.1, 0.2), (5.8, 0.05, 0.04)]
PEAK = 0.229


def times(seconds):
    return np.arange(round(seconds * RATE)) / RATE


def lowpass(sound, cut):
    hz = np.fft.rfftfreq(len(sound), 1 / RATE)
    return np.fft.irfft(np.fft.rfft(sound, axis=0) / np.sqrt(1 + (hz / cut) ** 4)[:, None], len(sound), axis=0)


def pluck(tone, seconds):
    x = times(seconds)
    sound = sum(loud * np.sin(2 * np.pi * tone * ratio * x) * np.exp(-x / fade) for ratio, loud, fade in PARTIALS)
    return sound * (0.5 - 0.5 * np.cos(np.pi * np.clip(x / 0.004, 0, 1)))


def room(sound, amount=0.3, fade=0.35):
    x = times(fade * 4)
    rng = np.random.default_rng(7)
    rng.standard_normal(345_600)  # The room that was chosen by ear comes after this many.
    echo = lowpass(rng.standard_normal((len(x), 2)) * np.exp(-x / fade)[:, None], 3500)
    echo *= np.clip(x / 0.012, 0, 1)[:, None]
    echo /= np.sqrt((echo**2).sum(axis=0))
    both = len(sound) + len(echo)
    wet = np.fft.irfft(np.fft.rfft(sound, both, axis=0) * np.fft.rfft(echo, both, axis=0), both, axis=0)
    return sound + amount * wet[: len(sound)]


def saved_sound():
    sound = np.zeros((round(SECONDS * RATE), 2))
    for at, tone, loud, side in PLUCKS:
        start = round(at * RATE)
        angle = (side + 1) * np.pi / 4
        one = loud * pluck(tone, SECONDS)[: len(sound) - start]
        sound[start:] += one[:, None] * [np.cos(angle), np.sin(angle)]
    sound = lowpass(room(sound), 7000)
    fade = round(0.12 * RATE)
    sound[-fade:] *= (0.5 + 0.5 * np.cos(np.linspace(0, np.pi, fade)))[:, None]
    return sound * PEAK / np.abs(sound).max()


def halved(sound):
    """At `SAVED_RATE`, without what that rate cannot hold."""
    half = len(sound) // 2
    return np.fft.irfft(np.fft.rfft(sound, axis=0)[: half // 2 + 1], half, axis=0) / 2


if __name__ == "__main__":
    samples = (halved(saved_sound()) * 32767).round().astype("<i2")
    out = Path(__file__).parent.parent / "res" / "saved.wav"
    with wave.open(str(out), "wb") as file:
        file.setnchannels(2)
        file.setsampwidth(2)
        file.setframerate(SAVED_RATE)
        file.writeframes(samples.tobytes())
    print(f"{out}: {out.stat().st_size} bytes")
