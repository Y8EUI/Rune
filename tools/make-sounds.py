"""Makes the editor's twenty sound effects, Rune's own: python tools/make-sounds.py [folder]. The short ones are wood and sand, the
long ones glass and air. Nothing is downloaded, and every random number has a fixed seed. Needs numpy."""
import os
import sys
import wave
import numpy as np

RATE = 48000; TAU = 2 * np.pi


def T(s): return np.arange(int(RATE * s)) / RATE
def rng(n): return np.random.default_rng(n)
def noise(s, seed): return rng(seed).standard_normal(int(RATE * s))
def lp(x, hz, order=2):
    X = np.fft.rfft(x, len(x) * 2); f = np.fft.rfftfreq(len(x) * 2, 1 / RATE)
    return np.fft.irfft(X / np.sqrt(1 + (f / hz) ** (2 * order)))[:len(x)]
def hp(x, hz): return x - lp(x, hz)
def bp(x, lo, hi): return hp(lp(x, hi), lo)
def svf(x, hz, q=.8, kind='band'):
    """A filter that moves: `hz` a list of the same length."""
    low = band = 0.0; out = np.empty(len(x)); f = 2 * np.sin(np.pi * np.minimum(hz, 7500) / RATE)
    for i in range(len(x)):
        low += f[i] * band; high = x[i] - low - q * band; band += f[i] * high
        out[i] = band if kind == 'band' else low
    return out
def glide(s, a, b, c=1.0):
    t = T(s); f = a * (b / a) ** ((t / s) ** c); return np.sin(TAU * np.cumsum(f) / RATE)
def path(s, a, b, c=1.0): t = T(s); return a * (b / a) ** ((t / s) ** c)
def hump(s, at=.5, p=2.0):
    t = T(s) / s; return np.where(t < at, (t / at) ** p, ((1 - t) / (1 - at)) ** p)
def mallet(hz, s=.6, tau=.16, bright=.05, click=.01):
    t = T(s); x = np.exp(-t / tau) * np.sin(TAU * hz * t) + bright * np.exp(-t / (tau * .2)) * np.sin(TAU * 3.95 * hz * t) + click * np.exp(-t / .004) * noise(s, 5)
    return (1 - np.exp(-t / .003)) * x
def glass(hz, s=1.0, tau=.35, a=.6):
    t = T(s); m = a * np.exp(-t / (tau * .4)); x = np.sin(TAU * hz * t + m * np.sin(TAU * hz * 2.76 * t)) * np.exp(-t / tau) + .25 * np.sin(TAU * hz * 2.003 * t) * np.exp(-t / (tau * .6))
    return (1 - np.exp(-t / .004)) * x
def mix(s, *parts):
    out = np.zeros(int(RATE * s))
    for at, x, g in parts:
        i = int(at * RATE); n = min(len(x), len(out) - i); out[i:i + n] += x[:n] * g
    return out
def room(x, wet=.2, tau=.12, tone=3000, seed=3):
    n = int(RATE * tau * 4); h = noise(tau * 4, seed)[:n] * np.exp(-np.arange(n) / RATE / tau); h[:int(.006 * RATE)] = 0
    h = lp(h, tone); h /= np.sqrt((h ** 2).sum()); size = len(x) + n
    return x + wet * np.fft.irfft(np.fft.rfft(x, size) * np.fft.rfft(h, size), size)[:len(x)]
def save(path_, x, peak=.8):
    x = x - x.mean(); e = int(.004 * RATE); f = int(min(.06 * RATE, len(x) / 4)); x[:e] *= np.linspace(0, 1, e); x[-f:] *= np.linspace(1, 0, f)
    x = x * (peak / np.abs(x).max())
    with wave.open(path_, 'wb') as w: w.setnchannels(1); w.setsampwidth(2); w.setframerate(RATE); w.writeframes((x * 32767).astype('<i2').tobytes())
def sand(s, a, b, seed, at=.5, q=.9, p=2.0): return svf(noise(s, seed), path(s, a, b), q) * hump(s, at, p)
def grains(s, n, seed, lo=1500, hi=5000):
    r = rng(seed); out = np.zeros(int(RATE * s))
    for _ in range(n):
        i = int(r.random() * (len(out) - 900)); k = np.arange(800) / RATE; out[i:i + 800] += np.sin(TAU * r.uniform(lo, hi) * k) * np.exp(-k / .0025) * r.uniform(.2, 1)
    return out
def kick(s, a, b, tau, c=.35): t = T(s); f = b + (a - b) * np.exp(-t / .045); return np.sin(TAU * np.cumsum(f) / RATE) * np.exp(-t / tau)
air = lambda s, a, b, seed, at=.5: svf(noise(s, seed), path(s, a, b), 1.4) * hump(s, at, 1.6)
WOOD = {
 'whoosh-low': lambda: sand(.85, 140, 900, 12, .5) + .35 * glide(.85, 60, 95) * hump(.85),
 'pop': lambda: mix(.2, (0, glide(.07, 260, 720) * hump(.07, .3, 1), 1), (.02, mallet(784, .16, .03), .3)),
 'click': lambda: mix(.08, (0, mallet(1180, .08, .012, .2, .3), 1)),
 'hit': lambda: mix(.4, (0, kick(.35, 210, 74, .09), 1), (0, bp(noise(.09, 14), 300, 2600) * np.exp(-T(.09) / .015), .35)),
 'scratch': lambda: mix(.45, (0, sand(.2, 700, 3000, 19, .7, .4), 1), (.2, sand(.22, 3200, 600, 20, .3, .4), .9)),
 'camera': lambda: mix(.3, (0, mallet(900, .06, .01, .3, .5), .8), (.0, bp(noise(.05, 21), 1200, 5200) * np.exp(-T(.05) / .009), .4), (.085, mallet(620, .1, .016, .2, .4), .7), (.085, bp(noise(.06, 22), 700, 3600) * np.exp(-T(.06) / .012), .35)),
 'swipe': lambda: sand(.26, 900, 5200, 23, .4),
 'tick': lambda: mix(.09, (0, mallet(1760, .09, .01, .1, .12), 1)),
 'error': lambda: room(mix(.6, (0, mallet(311, .3, .09, .06), 1), (.14, mallet(233, .4, .13, .06), 1)), .15, .08, 1500),
 'success': lambda: room(mix(1.1, (0, mallet(523.25, .5, .14), .8), (.1, mallet(659.25, .5, .15), .8), (.2, mallet(987.77, .9, .26), .9)), .25, .16),
 'coin': lambda: room(mix(.8, (0, mallet(1318.5, .14, .05, .1), .7), (.075, mallet(1975.5, .7, .18, .06), 1)), .2, .12, 5000),
 'heartbeat': lambda: lp(mix(1.5, (0, kick(.4, 82, 46, .1), 1), (.24, kick(.4, 70, 42, .12), .75), (.8 - .02, kick(.4, 82, 46, .1), 1), (1.02, kick(.4, 70, 42, .12), .75)), 220),
}
GLASS = {
 'whoosh': lambda: room(air(.7, 900, 5200, 111, .6) + .12 * glide(.7, 420, 1250) * hump(.7, .6), .3, .15, 6000),
 'ding': lambda: room(glass(1318.5, 1.6, .5, .5), .35, .35, 7000),
 'boom': lambda: room(mix(2.4, (0, kick(2.2, 95, 31, .8), 1), (0, lp(noise(2.0, 115), 160) * np.exp(-T(2.0) / .5), 1.2)), .5, .6, 500),
 'riser': lambda: room(sum(glide(2.6, f, f * 3, 1.3) for f in (110, 111.2, 165, 220.7)) * (T(2.6) / 2.6) ** 2 * .3 + air(2.6, 400, 7000, 117, .98), .25, .2, 6000),
 'drop': lambda: room(mix(1.5, (0, glide(1.3, 330, 32, .45) * np.exp(-T(1.3) / .6), 1), (0, glass(660, .8, .12), .12)), .35, .4, 900),
 'laser': lambda: room(sum(glide(.4, 3000 * k, 260 * k, .5) for k in (1, 1.01)) * np.exp(-T(.4) / .12), .25, .15, 6000),
 'glitch': lambda: mix(.45, *[(.03 * i, np.round(np.sin(TAU * rng(130 + i).uniform(200, 2600) * T(.024)) * 3) / 3, rng(160 + i).uniform(.2, 1)) for i in range(14) if i % 5 != 3]),
 'rewind': lambda: room(glass(880, 1.1, .4)[::-1] * .8 + air(1.1, 500, 4000, 124, .95), .15, .1),
}

to = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets", "sounds")
for name, make in {**WOOD, **GLASS}.items():
    save(os.path.join(to, name + ".wav"), np.asarray(make(), float))
