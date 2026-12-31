"""Makes the sound of a saved clip, Rune's own: python tools/save-sound.py [file]. Two soft wooden notes, a fourth apart. Needs numpy."""
import sys
import wave
import numpy as np

RATE = 48000


def lowpass(x, hz):
    spectrum = np.fft.rfft(x, len(x) * 2)
    f = np.fft.rfftfreq(len(x) * 2, 1 / RATE)
    return np.fft.irfft(spectrum / np.sqrt(1 + (f / hz) ** 4))[:len(x)]


def note(hz, seconds):
    t = np.arange(int(RATE * seconds)) / RATE
    # A soft mallet: it takes a moment to begin, and next to nothing rings above the note itself.
    x = np.exp(-t / .17) * np.sin(2 * np.pi * hz * t) + .02 * np.exp(-t / .03) * np.sin(2 * np.pi * 3.95 * hz * t)
    return lowpass((1 - np.exp(-t / .008)) ** 2 * x, 1300)


def room(x, wet, tau):
    n = int(RATE * .5)
    h = np.random.default_rng(3).standard_normal(n) * np.exp(-np.arange(n) / RATE / tau)
    h[:int(.008 * RATE)] = 0
    h = lowpass(h, 1600)
    h /= np.sqrt((h ** 2).sum())
    size = len(x) + n
    return x + wet * np.fft.irfft(np.fft.rfft(x, size) * np.fft.rfft(h, size), size)[:len(x)]


out = np.zeros(int(RATE * .75))
for start, hz, level in ((0, 329.63, .85), (.105, 440, .7)):
    at = int(start * RATE)
    n = note(hz, .64)
    out[at:at + len(n)] += n[:len(out) - at] * level
out = room(out, .22, .11)
out -= out.mean()
fade = int(.06 * RATE)
out[-fade:] *= np.linspace(1, 0, fade)
out *= .5 / np.abs(out).max()
with wave.open(sys.argv[1] if len(sys.argv) > 1 else "assets/sounds/save.wav", "wb") as w:
    w.setnchannels(1)
    w.setsampwidth(2)
    w.setframerate(RATE)
    w.writeframes((out * 32767).astype("<i2").tobytes())
