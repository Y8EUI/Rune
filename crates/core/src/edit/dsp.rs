//! The edit's sound: one mixer for the preview and the saved file. 48 kHz, stereo, interleaved f32.
use super::*;
use std::collections::HashMap;
use std::sync::Arc;

pub const RATE: i64 = 48_000;
/// Frames mixed at a time: 10 ms.
pub const BLOCK: usize = 480;
/// The shortest fade at an added sound's ends and where two parts that do not follow on meet: no click.
const FLOOR: f64 = 0.005;

/// Which sound to open: a file's track, cleaned. `lane` keeps two readers of one file apart (0: the clip's own).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SoundRef { pub file: String, pub stream: u32, pub clean: Clean, pub even: bool, pub lane: Id }

/// A sound that can be read anywhere, cheapest one block after another.
pub trait PcmSource: Send {
    /// Fills `out` from frame `at` of the file on; silence before its start and after its end.
    fn read(&mut self, at: i64, out: &mut [f32]);
}
/// Opens a sound; none: it cannot be read (it is silent, and asked for once).
pub type Opener = Box<dyn FnMut(&SoundRef) -> Option<Box<dyn PcmSource>> + Send>;

/// An added sound's gain 0..1, straight up and straight down.
pub fn fade_gain(at: f64, length: f64, rise: f64, fall: f64) -> f64 {
    if length <= 0. { return 0.; }
    let floor = FLOOR.min(length / 2.);
    let rise = lim(rise, floor, length - floor);
    let fall = lim(fall, floor, length - rise);
    lim((at / rise).min((length - at) / fall), 0., 1.)
}
/// The whole edit's gain: no fade, no change at all.
pub fn whole_gain(at: f64, length: f64, rise: f64, fall: f64) -> f64 {
    let rise = lim(rise, 0., length);
    let fall = lim(fall, 0., length - rise);
    let mut g = 1f64;
    if rise > 0. { g = g.min(at / rise); }
    if fall > 0. { g = g.min((length - at) / fall); }
    lim(g, 0., 1.)
}

// ---------------------------------------------------------------- speed with the pitch kept

/// WSOLA: output in hops, each the piece of the input near where it should come from that best continues the last one.
pub struct Tempo { last: Option<i64>, tail: Vec<f32>, buf: Vec<f32>, mono: Vec<f32>, want: Vec<f32> }
impl Default for Tempo { fn default() -> Self { Self::new() } }
impl Tempo {
    pub const HOP: usize = 960;
    const FRAME: usize = 2 * Self::HOP;
    const REACH: usize = 480;
    pub fn new() -> Tempo { Tempo { last: None, tail: vec![0.; 2 * Self::HOP], buf: vec![], mono: vec![], want: vec![] } }

    /// The next hop of sound, meant to come from input frame `from`; `read` gives the input anywhere.
    pub fn hop(&mut self, from: f64, read: &mut dyn FnMut(i64, &mut [f32]), out: &mut [f32]) {
        let nominal = from.round() as i64;
        let Some(last) = self.last else {
            self.buf.resize(2 * Self::FRAME, 0.);
            read(nominal, &mut self.buf);
            out[..2 * Self::HOP].copy_from_slice(&self.buf[..2 * Self::HOP]);
            self.keep_tail(0);
            self.last = Some(nominal);
            return;
        };
        let first = nominal - Self::REACH as i64;
        self.buf.resize(2 * (Self::FRAME + 2 * Self::REACH), 0.);
        read(first, &mut self.buf);
        let next = last + Self::HOP as i64; // what would go on from the last piece
        let best = if next >= first && next <= first + 2 * Self::REACH as i64 && next == nominal { (next - first) as usize } else { self.search() };
        for i in 0..Self::HOP {
            let w = 0.5 - 0.5 * (std::f32::consts::PI * (i as f32 + 0.5) / Self::HOP as f32).cos();
            for c in 0..2 { out[2 * i + c] = self.tail[2 * i + c] * (1. - w) + self.buf[2 * (best + i) + c] * w; }
        }
        self.keep_tail(best);
        self.last = Some(first + best as i64);
    }
    fn keep_tail(&mut self, best: usize) {
        self.tail.copy_from_slice(&self.buf[2 * (best + Self::HOP)..2 * (best + Self::FRAME)]);
    }
    /// The offset in the buffer whose sound is most like the tail: every 4th first, then each one near the best.
    fn search(&mut self) -> usize {
        self.mono.clear();
        self.mono.extend(self.buf.chunks_exact(2).map(|f| f[0] + f[1]));
        self.want.clear();
        self.want.extend(self.tail.chunks_exact(2).map(|f| f[0] + f[1]));
        let like = |at: usize, step: usize| {
            let (mut dot, mut power) = (0f32, 1e-6f32);
            for (a, b) in self.mono[at..at + Self::HOP].iter().step_by(step).zip(self.want.iter().step_by(step)) { dot += a * b; power += a * a; }
            dot / power.sqrt()
        };
        let pick = |all: &mut dyn Iterator<Item = usize>, step| all.map(|p| (p, like(p, step))).fold((Self::REACH, f32::MIN), |m, x| if x.1 > m.1 { x } else { m }).0;
        let rough = pick(&mut (0..=2 * Self::REACH).step_by(4), 4);
        pick(&mut (rough.saturating_sub(3)..=(rough + 3).min(2 * Self::REACH)), 1)
    }
}

// ---------------------------------------------------------------- an even loudness

/// Quiet stretches brought up towards the loud ones, slowly: pieces of 250 ms, fifteen of them weighed.
pub struct Even { inner: Box<dyn PcmSource>, gains: HashMap<i64, f32>, piece: Vec<f32> }
impl Even {
    const PIECE: i64 = 12_000;
    const SIDE: i64 = 7;
    const MOST: f32 = 10.;
    pub fn new(inner: Box<dyn PcmSource>) -> Even { Even { inner, gains: HashMap::new(), piece: vec![0.; 2 * Self::PIECE as usize] } }
    /// The gain a piece alone would take (none before the file's start). Kept: two bytes and a key each quarter second.
    fn own(&mut self, n: i64) -> Option<f32> {
        if n < 0 { return None; }
        if let Some(g) = self.gains.get(&n) { return Some(*g); }
        self.inner.read(n * Self::PIECE, &mut self.piece);
        let peak = self.piece.iter().fold(0f32, |m, v| m.max(v.abs()));
        // Silence asks for nothing: it takes its neighbours' gain.
        let g = if peak < 0.003 { -1. } else { (0.89 / peak).min(Self::MOST) };
        self.gains.insert(n, g);
        Some(g)
    }
    fn gain(&mut self, n: i64) -> f32 {
        let (mut sum, mut all, mut least) = (0., 0., f32::MAX);
        for d in -Self::SIDE..=Self::SIDE {
            let Some(g) = self.own(n + d).filter(|g| *g > 0.) else { continue };
            let w = (-(d * d) as f32 / 18.).exp();
            sum += g * w;
            all += w;
            if d.abs() <= 1 { least = least.min(g); }
        }
        // Never so much that the piece itself or the ones beside it would be over the top.
        if all > 0. { (sum / all).min(least) } else { 1. }
    }
}
impl PcmSource for Even {
    fn read(&mut self, at: i64, out: &mut [f32]) {
        let n = at.div_euclid(Self::PIECE);
        let frames = (out.len() / 2) as i64;
        // Gains hold at the middles of the pieces and go straight between them.
        let mut gains: Vec<f32> = vec![];
        for k in n - 1..=(at + frames).div_euclid(Self::PIECE) + 1 { gains.push(self.gain(k)); }
        self.inner.read(at, out);
        for (i, f) in out.chunks_exact_mut(2).enumerate() {
            let x = (at + i as i64 - (n - 1) * Self::PIECE) as f32 / Self::PIECE as f32 - 0.5;
            let k = (x as usize).min(gains.len() - 2);
            let g = gains[k] + (gains[k + 1] - gains[k]) * (x - k as f32).clamp(0., 1.);
            f[0] *= g;
            f[1] *= g;
        }
    }
}

// ---------------------------------------------------------------- the limiter

/// Keeps the mix under the top without a click: the gain goes down over the block before a peak and comes back slowly.
struct Limiter { held: Vec<f32>, allowed: f32, knot: f32 }
impl Limiter {
    const TOP: f32 = 0.98;
    fn new() -> Limiter { Limiter { held: vec![], allowed: 1., knot: 1. } }
    /// Takes the next block, gives the one before it.
    fn push(&mut self, next: &mut Vec<f32>) {
        let peak = next.iter().fold(0f32, |m, v| m.max(v.abs()));
        let allowed = if peak > Self::TOP { Self::TOP / peak } else { 1. };
        let to = self.allowed.min(allowed).min(self.knot + 0.06);
        std::mem::swap(&mut self.held, next);
        if self.knot < 1. || to < 1. {
            let n = (next.len() / 2).max(1) as f32;
            for (i, f) in next.chunks_exact_mut(2).enumerate() { let g = self.knot + (to - self.knot) * i as f32 / n; f[0] *= g; f[1] *= g; }
        }
        (self.allowed, self.knot) = (allowed, to);
    }
}

// ---------------------------------------------------------------- the mixer

/// A part being stretched: how many hops it gave, and sound made but not used yet.
struct Stretch { part: usize, tempo: Tempo, hops: i64, left: Vec<f32>, used: u64 }
struct Opened { source: Option<Box<dyn PcmSource>>, used: u64 }

pub struct Mixer {
    project: Arc<Project>,
    open: Opener,
    opened: HashMap<SoundRef, Opened>,
    /// The next edit frame to be mixed (a block ahead of what was given out).
    at: i64,
    end: i64,
    blocks: u64,
    limiter: Limiter,
    primed: bool,
    /// The parts being stretched (two while they cross).
    tempos: Vec<Stretch>,
    /// Each thing's gain at the end of the last block, so a level moved is not heard as a step.
    gains: HashMap<(Id, u32), f32>,
    scratch: Vec<f32>,
}

fn frames(seconds: f64) -> i64 { (seconds * RATE as f64).round() as i64 }

impl Mixer {
    pub fn new(project: Arc<Project>, open: Opener) -> Mixer {
        let end = frames(project.output());
        Mixer { project, open, opened: HashMap::new(), at: 0, end, blocks: 0, limiter: Limiter::new(), primed: false, tempos: vec![], gains: HashMap::new(), scratch: vec![] }
    }
    /// Another version of the edit, going on from the same edit moment.
    pub fn set_project(&mut self, project: Arc<Project>) {
        let at = self.position();
        self.end = frames(project.output());
        self.project = project;
        (self.at, self.primed, self.limiter) = (at, false, Limiter::new());
        self.tempos.clear();
    }
    pub fn seek(&mut self, seconds: f64) { self.seek_frame(frames(seconds.max(0.))) }
    fn seek_frame(&mut self, at: i64) {
        (self.at, self.primed, self.limiter) = (at, false, Limiter::new());
        self.tempos.clear();
        self.gains.clear();
    }
    /// The edit frame the next block given out starts at.
    pub fn position(&self) -> i64 { if self.primed { self.at - BLOCK as i64 } else { self.at } }
    pub fn at_end(&self) -> bool { self.position() >= self.end }

    /// The next [`BLOCK`] frames (silence past the end).
    pub fn next(&mut self, out: &mut Vec<f32>) {
        if !self.primed { let mut first = self.mixed(); self.limiter.push(&mut first); self.primed = true; }
        *out = self.mixed();
        self.limiter.push(out);
    }

    fn source<'a>(opened: &'a mut HashMap<SoundRef, Opened>, open: &mut Opener, now: u64, r: SoundRef) -> Option<&'a mut Box<dyn PcmSource>> {
        let o = opened.entry(r).or_insert_with_key(|r| Opened { source: open(r), used: now });
        o.used = now;
        o.source.as_mut()
    }

    fn mixed(&mut self) -> Vec<f32> {
        let mut out = vec![0f32; 2 * BLOCK];
        self.blocks += 1;
        let (from, project) = (self.at, self.project.clone());
        self.at += BLOCK as i64;
        if from >= self.end { return out; }
        self.clip(&project, from, &mut out);
        self.added(&project, from, &mut out);
        let s = &project.sound;
        if s.fade_in > 0. || s.fade_out > 0. {
            let length = project.output();
            for (i, f) in out.chunks_exact_mut(2).enumerate() {
                let g = whole_gain((from + i as i64) as f64 / RATE as f64, length, s.fade_in, s.fade_out) as f32;
                f[0] *= g;
                f[1] *= g;
            }
        }
        let past = (from + BLOCK as i64 - self.end).max(0) as usize;
        if past > 0 { let n = out.len(); out[n - 2 * past.min(BLOCK)..].fill(0.); }
        // A file not heard for ten seconds is closed.
        if self.blocks % 200 == 0 { let now = self.blocks; self.opened.retain(|_, o| now - o.used < 1000); }
        out
    }

    /// The clip's own sound (and the videos' over it, which follow the footage), part by part. Parts that cross are heard
    /// together, one going as the other comes.
    fn clip(&mut self, p: &Project, from: i64, out: &mut [f32]) {
        let to = from + BLOCK as i64;
        let mut at = 0i64;
        let mut crossing = 0f64; // of the cut before the part
        for i in 0..p.parts.len() {
            let k = &p.parts[i];
            let (seconds, begin) = (p.part_seconds(i), at);
            let len = frames(seconds);
            at += len;
            let next = p.crossing(i);
            let (lead, trail) = (frames(crossing / 2.), frames(next / 2.));
            crossing = next;
            if begin - lead >= to { break; }
            if k.hold > 0. || k.reversed { continue; }
            let ramp = p.ramp_at(i);
            let (lead, trail) = if ramp.is_some() { (0, 0) } else { (lead, trail) };
            let (a, b) = (from.max(begin - lead), to.min(begin + len + trail));
            if a >= b { continue; }
            let mut piece = vec![0f32; 2 * (b - a) as usize];
            if ramp.is_none() && k.speed == 1. {
                self.bus(p, i, frames(k.start) + a - begin, &mut piece);
            } else {
                self.stretched(p, i, ramp, a - begin, &mut piece);
            }
            // Where this part does not follow on from the one before (or the next from it), five milliseconds of fade.
            let follows = |x: usize, y: usize| { let (x, y) = (&p.parts[x], &p.parts[y]); x.end == y.start && x.speed == y.speed && x.hold == 0. && y.hold == 0. && !y.reversed && !x.reversed && !x.ramp && !y.ramp };
            let soft = frames(FLOOR).min(len / 2).max(1);
            let edge = |over: i64, cut: bool| if over > 0 { (over, 2 * over) } else if cut { (0, soft) } else { (0, 0) };
            let ((r0, rise), (f0, fall)) = (edge(lead, i > 0 && !follows(i - 1, i)), edge(trail, i + 1 < p.parts.len() && !follows(i, i + 1)));
            for (n, f) in piece.chunks_exact_mut(2).enumerate() {
                let x = a - begin + n as i64;
                let mut g = 1f32;
                if x + r0 < rise { g = (x + r0) as f32 / rise as f32; }
                if len + f0 - x < fall { g = g.min((len + f0 - x) as f32 / fall as f32); }
                let o = 2 * ((a - from) as usize + n);
                out[o] += f[0] * g;
                out[o + 1] += f[1] * g;
            }
        }
        let now = self.blocks;
        self.tempos.retain(|t| t.used == now);
    }

    fn stretched(&mut self, p: &Project, i: usize, ramp: Option<Ramp>, from: i64, out: &mut [f32]) {
        let hop = Tempo::HOP as i64;
        let on = self.tempos.iter().position(|t| t.part == i && t.hops * hop - t.left.len() as i64 / 2 == from);
        // Begun at the hop before the moment, so that its first piece is already in step.
        let (mut t, mut skip) = match on {
            Some(n) => (self.tempos.swap_remove(n), 0),
            None => (Stretch { part: i, tempo: Tempo::new(), hops: from.div_euclid(hop), left: vec![], used: 0 }, from.rem_euclid(hop) as usize),
        };
        let k = &p.parts[i];
        let mut made = vec![0f32; 2 * Tempo::HOP];
        while t.left.len() < out.len() {
            let u = (t.hops * hop) as f64 / RATE as f64;
            let x = ramp.as_ref().map_or(u * k.speed, |r| r.source_at(u));
            t.tempo.hop((k.start + x) * RATE as f64, &mut |at, buf| self.bus(p, i, at, buf), &mut made);
            t.hops += 1;
            t.left.extend_from_slice(&made[2 * skip..]);
            skip = 0;
        }
        out.copy_from_slice(&t.left[..out.len()]);
        t.left.drain(..out.len());
        t.used = self.blocks;
        self.tempos.push(t);
    }

    /// Part `i`'s sound tracks at their levels from source frame `at` on, at the recorded speed.
    fn bus(&mut self, p: &Project, i: usize, at: i64, out: &mut [f32]) {
        out.fill(0.);
        let Some((n, begin)) = p.file_of(i) else { return };
        let (k, s, now) = (&p.parts[i], &p.sources[n], self.blocks);
        let second = |frame: i64| frame as f64 / RATE as f64;
        let (a, b) = (second(at), second(at + out.len() as i64 / 2));
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.resize(out.len(), 0.);
        if !k.detached {
            for (j, stream) in s.own_tracks().enumerate() {
                let own = p.sound.levels.heard(j) * k.levels.heard(j);
                let r = SoundRef { file: s.file.clone(), stream: stream as u32, clean: p.sound.clean.get(j).copied().unwrap_or_default(), even: p.sound.even, lane: 0 };
                self.add(r, at - frames(begin), (1 << 60 | i as Id, j as u32), own * p.piece_level(j, a), own * p.piece_level(j, b), &mut scratch, out, now);
            }
        }
        for item in p.items.iter().filter(|x| x.start < b && x.end > a) {
            let What::Video(v) = &item.what else { continue };
            if !v.has_sound || v.muted || !p.is_heard(item) || !p.is_shown(item) { continue; }
            let gain = |t: f64| item.volume_at(t - item.start) * fade_gain(t - item.start, item.length(), v.fade_in, v.fade_out);
            let r = SoundRef { file: v.file.clone(), stream: 0, clean: Clean::Off, even: false, lane: item.id };
            self.add(r, at + frames(v.from - item.start), (item.id, 0), gain(a), gain(b), &mut scratch, out, now);
        }
        self.scratch = scratch;
    }

    fn added(&mut self, p: &Project, from: i64, out: &mut [f32]) {
        let (a, b, now) = (from as f64 / RATE as f64, (from + BLOCK as i64) as f64 / RATE as f64, self.blocks);
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.resize(out.len(), 0.);
        for item in p.items.iter().filter(|x| x.start < b && x.end > a) {
            let What::Sound(s) = &item.what else { continue };
            if !p.is_heard(item) { continue; }
            let gain = |t: f64| item.volume_at(t - item.start) * fade_gain(t - item.start, item.length(), s.fade_in, s.fade_out);
            let r = SoundRef { file: s.file.clone(), stream: s.stream, clean: s.clean, even: false, lane: item.id };
            self.add(r, from + frames(s.from - item.start), (item.id, 0), gain(a), gain(b), &mut scratch, out, now);
        }
        self.scratch = scratch;
    }

    #[allow(clippy::too_many_arguments)]
    fn add(&mut self, r: SoundRef, at: i64, key: (Id, u32), start: f64, end: f64, scratch: &mut [f32], out: &mut [f32], now: u64) {
        let g0 = self.gains.insert(key, end as f32).unwrap_or(start as f32);
        let g1 = end as f32;
        if g0 == 0. && g1 == 0. { return; }
        let Some(s) = Self::source(&mut self.opened, &mut self.open, now, r) else { return };
        s.read(at, scratch);
        let step = (g1 - g0) / (out.len() / 2) as f32;
        for (i, (o, f)) in out.chunks_exact_mut(2).zip(scratch.chunks_exact(2)).enumerate() {
            let g = g0 + step * i as f32;
            o[0] += f[0] * g;
            o[1] += f[1] * g;
        }
    }
}

// ---------------------------------------------------------------- waveforms

/// A sound's loudness for its waveform: the loudest sample of each fiftieth of a second.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Peaks { pub data: Vec<u8>, frames: usize, now: f32 }
impl Peaks {
    pub const PER_SECOND: usize = 50;
    const EACH: usize = RATE as usize / Self::PER_SECOND;
    pub fn of(data: Vec<u8>) -> Peaks { Peaks { data, ..Peaks::default() } }
    pub fn push(&mut self, sound: &[f32]) {
        for f in sound.chunks_exact(2) {
            self.now = self.now.max(f[0].abs()).max(f[1].abs());
            self.frames += 1;
            if self.frames == Self::EACH { self.end(); }
        }
    }
    /// Closes the last, shorter piece.
    pub fn end(&mut self) {
        if self.frames > 0 { self.data.push((self.now.min(1.) * 255.).round() as u8); (self.frames, self.now) = (0, 0.); }
    }
    /// The loudest between two moments of the file, 0..1.
    pub fn between(&self, a: f64, b: f64) -> f32 {
        let n = |t: f64| ((t * Self::PER_SECOND as f64).max(0.) as usize).min(self.data.len());
        self.data[n(a)..n(b).max((n(a) + 1).min(self.data.len()))].iter().max().map_or(0., |v| *v as f32 / 255.)
    }
}
