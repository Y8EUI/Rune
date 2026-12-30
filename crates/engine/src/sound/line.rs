//! A row's sound laid on the engine's clock: samples go where their time says, several captures add up, and a device's
//! own clock running off is taken up a sample at a time.

/// Stereo frames by their number on the clock (48,000 a second from the session's start).
pub struct Line { frames: Box<[[f32; 2]]>, read: i64, loud: i64 }
impl Line {
    /// Room for `frames` at least between the oldest unread one and the newest.
    pub fn new(frames: usize, start: i64) -> Line { Line { frames: vec![[0.0; 2]; frames.next_power_of_two()].into(), read: start, loud: i64::MIN } }
    /// Makes room for more, with what is there.
    pub fn grow(&mut self, frames: usize) {
        if frames <= self.frames.len() { return; }
        let mut l = Line::new(frames, self.read);
        for i in self.read..self.loud.min(self.read + self.frames.len() as i64) { let (from, to) = (self.at(i), l.at(i)); l.frames[to] = self.frames[from]; }
        l.loud = self.loud;
        *self = l;
    }
    /// The oldest frame not taken yet.
    pub fn next(&self) -> i64 { self.read }
    fn at(&self, i: i64) -> usize { i as usize & (self.frames.len() - 1) }
    /// The next `count` frames from `at` on that there is room for: where they lie, in two pieces at most, and which of the `count` each begins with.
    fn pieces(&self, at: i64, count: usize) -> [(std::ops::Range<usize>, usize); 2] {
        let from = (self.read - at).clamp(0, count as i64) as usize;
        let to = count.min((self.read + self.frames.len() as i64 - at).max(0) as usize).max(from);
        let k = self.at(at + from as i64);
        let first = (to - from).min(self.frames.len() - k);
        [(k..k + first, from), (0..to - from - first, from + first)]
    }
    fn heard(&mut self, at: i64, pieces: &[(std::ops::Range<usize>, usize); 2]) {
        let end = pieces.iter().filter(|p| !p.0.is_empty()).map(|p| p.1 + p.0.len()).max();
        if let Some(end) = end { self.loud = self.loud.max(at + end as i64); }
    }
    pub fn add(&mut self, at: i64, count: usize, sample: impl Fn(usize) -> [f32; 2]) {
        let pieces = self.pieces(at, count);
        for (place, from) in &pieces {
            for (i, f) in self.frames[place.clone()].iter_mut().enumerate() { let s = sample(from + i); f[0] += s[0]; f[1] += s[1]; }
        }
        self.heard(at, &pieces);
    }
    /// `add` of frames as they are.
    pub fn add_all(&mut self, at: i64, sound: &[[f32; 2]]) {
        let pieces = self.pieces(at, sound.len());
        for (place, from) in &pieces {
            let to = self.frames[place.clone()].as_flattened_mut();
            for (f, s) in to.iter_mut().zip(sound[*from..].as_flattened()) { *f += s; }
        }
        self.heard(at, &pieces);
    }
    /// Something that is not silence waits in it.
    pub fn any(&self) -> bool { self.loud > self.read }
    /// The next `out.len() / 2` frames; false: nothing but silence, `out` left as it was.
    pub fn take(&mut self, out: &mut [f32]) -> bool {
        let n = out.len() / 2;
        let any = self.any();
        if any {
            for (place, from) in self.pieces(self.read, n) {
                let f = self.frames[place].as_flattened_mut();
                out[from * 2..from * 2 + f.len()].copy_from_slice(f);
                f.fill(0.0);
            }
        }
        self.read += n as i64;
        any
    }
}

/// Where one capture's packets go. `blind`: its times are nonsense, the moment a packet is read counts.
#[derive(Default)]
pub struct Place { next: Option<i64>, given: i64, off: f32, blind: bool }
/// Farther off than this (50 ms) is a hole or a jump, not a clock running off; after a loss Windows tells of, 10 ms.
const JUMP: i64 = 2400;
const LOST: i64 = 480;
/// So far off (150 ms) goes a packet without a time before it is taken for a new start.
const LOOSE: i64 = 7200;
/// A packet's place: where it starts, how many frames to make of its own, how many of those were given already, whether it
/// goes on from the last one, and the hole before it.
#[derive(Debug, PartialEq)]
pub struct Put { pub at: i64, pub frames: usize, pub lap: usize, pub joined: bool, pub hole: i64 }
impl Place {
    /// `due`: its place by its time stamp; `read`: its place if it ended just now; `broken`: Windows lost some before it.
    pub fn put(&mut self, due: Option<i64>, read: i64, n: usize, broken: bool) -> Put {
        let due = due.filter(|_| !self.blind);
        let far = |next: i64| match due { Some(d) => (d - next).abs() > if broken { LOST } else { JUMP }, None => (read - next).abs() > LOOSE };
        let to = due.unwrap_or(read);
        let (at, joined) = match self.next {
            Some(next) if !far(next) => {
                if let Some(d) = due { self.off += ((d - next) as f32 - self.off) / 64.0; }
                (next, true)
            }
            _ => { self.off = 0.0; (to, false) }
        };
        let frames = if n < 2 { n } else if self.off > 24.0 { n + 1 } else if self.off < -24.0 { n - 1 } else { n };
        let last = self.next.unwrap_or(at);
        let given = if self.next.is_some() { self.given } else { at };
        self.next = Some(at + frames as i64);
        self.given = given.max(at + frames as i64);
        Put { at, frames, lap: (given - at).clamp(0, frames as i64) as usize, joined, hole: (at - last).max(0) }
    }
    pub fn go_blind(&mut self) -> bool { !std::mem::replace(&mut self.blind, true) }
}
/// Frame `i` of `out` made from `n` frames: the same ones, or stretched by one.
pub fn stretched(src: &[f32], n: usize, out: usize, i: usize) -> [f32; 2] {
    if n == out { return [src[2 * i], src[2 * i + 1]]; }
    let x = i as f32 * (n - 1) as f32 / (out - 1).max(1) as f32;
    let (k, f) = ((x as usize).min(n - 1), x.fract());
    let k1 = (k + 1).min(n - 1);
    [src[2 * k] * (1.0 - f) + src[2 * k1] * f, src[2 * k + 1] * (1.0 - f) + src[2 * k1 + 1] * f]
}
/// The same of one channel.
pub fn stretched_mono(src: &[f32], out: usize, i: usize) -> f32 {
    let n = src.len();
    if n == out { return src[i]; }
    if n < 2 { return src.first().copied().unwrap_or(0.0); }
    let x = i as f32 * (n - 1) as f32 / (out - 1).max(1) as f32;
    let k = (x as usize).min(n - 1);
    src[k] + (src[(k + 1).min(n - 1)] - src[k]) * x.fract()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captures_add_up_in_their_place() {
        let mut l = Line::new(64, 100);
        l.add(96, 8, |i| [i as f32, 0.0]); // four frames too late are dropped
        l.add(102, 2, |_| [1.0, 1.0]);
        let mut out = [9.0; 16];
        assert!(l.take(&mut out));
        assert_eq!(out[..10], [4.0, 0.0, 5.0, 0.0, 7.0, 1.0, 8.0, 1.0, 0.0, 0.0]);
        assert!(!l.take(&mut out));
        l.add(116, 200, |_| [1.0, 0.0]); // never past the room there is
        for _ in 0..8 { assert!(l.take(&mut out)); }
        assert!(!l.take(&mut out));
    }
    #[test]
    fn a_fast_clock_is_taken_up() {
        // A device 200 ppm slow: its 480 frames take a little longer than 10 ms.
        let (mut p, mut worst, mut clock) = (Place::default(), 0f64, 0f64);
        for i in 0..60_000 {
            let Put { at, frames: n, .. } = p.put(Some(clock.round() as i64), 0, 480, false);
            if i > 10_000 { worst = worst.max((at as f64 - clock).abs()); }
            assert!((479..=481).contains(&n));
            clock += 480.096;
        }
        assert!(worst < 60.0, "{worst}");
    }
    #[test]
    fn a_hole_moves_on() {
        let mut p = Place::default();
        let mut put = |due, read, broken| { let r = p.put(due, read, 480, broken); (r.at, r.lap, r.joined, r.hole) };
        assert_eq!(put(Some(1000), 0, false), (1000, 0, false, 0));
        assert_eq!(put(Some(1490), 0, false), (1480, 0, true, 0));
        assert_eq!(put(Some(9000), 0, false), (9000, 0, false, 7040));
        assert_eq!(put(None, 9500, false), (9480, 0, true, 0));
        assert_eq!(put(Some(10_960), 0, true), (10_960, 0, false, 1000), "a loss that was told is a hole");
        assert_eq!(put(None, 90_000, false), (90_000, 0, false, 78_560), "no time stamps after a long silence");
        assert_eq!(put(Some(80_000), 0, false), (80_000, 480, false, 0), "a clock set back gives nothing twice");
        assert_eq!(put(Some(80_480), 0, false), (80_480, 480, true, 0));
    }
    #[test]
    fn a_blind_one_goes_by_the_reads() {
        let mut p = Place::default();
        assert!(p.go_blind() && !p.go_blind());
        assert_eq!(p.put(Some(5), 9000, 480, false).at, 9000);
        assert_eq!(p.put(Some(5), 9900, 480, false).at, 9480);
    }
    #[test]
    fn growing_keeps_what_is_there() {
        let mut l = Line::new(16, 10);
        l.add(12, 14, |i| [i as f32 + 1.0, 0.0]);
        l.grow(100);
        let mut out = [0.0; 40];
        assert!(l.take(&mut out));
        assert_eq!((out[4], out[30], out[32]), (1.0, 14.0, 0.0));
    }
    #[test]
    fn stretching_keeps_the_ends() {
        let src: Vec<f32> = (0..20).map(|x| x as f32).collect();
        assert_eq!(stretched(&src, 10, 11, 0), [0.0, 1.0]);
        assert_eq!(stretched(&src, 10, 11, 10), [18.0, 19.0]);
        assert_eq!(stretched(&src, 10, 9, 8), [18.0, 19.0]);
    }
}
