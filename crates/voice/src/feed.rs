//! From the microphone's thread to the voice's: the energy gate, and a queue without locks.
use crate::models::CHUNK;
use rune_core::packet::{SECOND, Ticks};
use std::cell::UnsafeCell;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::*};
use std::thread::Thread;

/// One chunk at the microphone's 48 kHz: 32 ms.
pub const BLOCK: usize = CHUNK * 3;
/// Two seconds may wait for a busy processor.
const SLOTS: usize = 64;
/// Chunks (0.4 s) from before the sound that opened the gate.
const BEFORE: usize = 12;
/// Chunks the gate stays open after the last loud one: longer than the pause that ends a phrase.
const HOLD: usize = crate::segment::HANGOVER + 6;
/// The voice's thread wakes once for this many (0.13 s).
const BATCH: usize = 4;

#[derive(Clone)]
pub struct Block {
    pub sound: [f32; BLOCK],
    /// When its first sample was heard.
    pub at: Ticks,
    /// The first after a silence: nothing before it goes on into it.
    pub fresh: bool,
    /// The last before a silence.
    pub end: bool,
    /// The mode it was heard in (`Gate::epoch`).
    pub epoch: u32,
}
impl Block { pub const EMPTY: Block = Block { sound: [0.0; BLOCK], at: 0, fresh: false, end: false, epoch: 0 }; }

/// One writer, one reader; neither ever waits for the other.
pub struct Queue { slots: Box<[UnsafeCell<Block>]>, written: AtomicUsize, read: AtomicUsize }
// SAFETY: a slot is touched by the writer before `written` passes it and by the reader after, until `read` does; `Gate` is the only
// writer and the voice's thread the only reader.
unsafe impl Sync for Queue {}
unsafe impl Send for Queue {}
impl Queue {
    pub fn new() -> Queue {
        Queue { slots: (0..SLOTS).map(|_| UnsafeCell::new(Block::EMPTY)).collect(), written: AtomicUsize::new(0), read: AtomicUsize::new(0) }
    }
    /// False: full.
    fn push(&self, b: &Block) -> bool {
        let w = self.written.load(Relaxed);
        if w.wrapping_sub(self.read.load(Acquire)) >= SLOTS { return false; }
        // SAFETY: the reader is not past this slot yet (see above).
        unsafe { (*self.slots[w % SLOTS].get()).clone_from(b); }
        self.written.store(w.wrapping_add(1), Release);
        true
    }
    /// The oldest block, copied; false: none.
    pub fn pop(&self, into: &mut Block) -> bool {
        let r = self.read.load(Relaxed);
        if r == self.written.load(Acquire) { return false; }
        // SAFETY: written, and the writer leaves it until `read` moves.
        unsafe { into.clone_from(&*self.slots[r % SLOTS].get()); }
        self.read.store(r.wrapping_add(1), Release);
        true
    }
    #[cfg(test)]
    pub fn waiting(&self) -> usize { self.written.load(Acquire).wrapping_sub(self.read.load(Acquire)) }
}

/// Lets through only what is louder than the room: in silence this is all that runs.
pub struct Gate {
    pub(crate) queue: Arc<Queue>,
    reader: Thread,
    now: Box<Block>,
    filled: usize,
    before: VecDeque<Block>,
    /// The room's own power, following quiet down in a moment and noise up slowly.
    room: f32,
    /// Chunks left until it closes; 0: closed.
    open: usize,
    /// The next block sent starts anew (the first ever, or some before it were lost).
    fresh: bool,
    unread: usize,
    /// When the next sample is due; 0: not known yet.
    due: Ticks,
    epoch: u32,
}
/// Under -60 dBFS nobody is heard.
const FLOOR: f32 = 1e-6;
/// Louder than the room by 6 dB opens the gate.
const ABOVE: f32 = 4.0;
/// The room's level rises 1 dB a second, and never past -30 dBFS: louder than that, everything is looked at.
const RISE: f32 = 1.0074;
const MOST: f32 = 1e-3;

impl Gate {
    pub fn new(queue: Arc<Queue>, reader: Thread, epoch: u32) -> Gate {
        Gate { queue, reader, now: Box::new(Block::EMPTY), filled: 0, before: VecDeque::with_capacity(BEFORE), room: FLOOR, open: 0, fresh: true, unread: 0, due: 0, epoch }
    }
    /// Another mode begins: what was heard until now has no part in it.
    pub fn epoch(&mut self, epoch: u32) {
        if self.epoch != epoch { (self.epoch, self.filled, self.open, self.fresh) = (epoch, 0, 0, true); self.before.clear(); }
    }
    /// 48 kHz mono, first heard at `at`.
    pub fn feed(&mut self, mut x: &[f32], mut at: Ticks) {
        // The microphone stopped for a while (unplugged, another one chosen): what was half said is over.
        if self.due != 0 && (at - self.due).abs() > SECOND / 5 {
            self.filled = 0;
            self.before.clear();
            self.fresh = true;
        }
        self.due = at + x.len() as Ticks * SECOND / 48_000;
        while !x.is_empty() {
            if self.filled == 0 { self.now.at = at; }
            let n = x.len().min(BLOCK - self.filled);
            self.now.sound[self.filled..self.filled + n].copy_from_slice(&x[..n]);
            self.filled += n;
            x = &x[n..];
            at += n as Ticks * SECOND / 48_000;
            if self.filled == BLOCK { self.filled = 0; self.block(); }
        }
    }
    fn block(&mut self) {
        // The loudest and the quietest third: a word's start is not averaged away, and the room is heard between words.
        let mut power = [0f32; 3];
        for (p, x) in power.iter_mut().zip(self.now.sound.chunks_exact(CHUNK)) {
            let mut s = [0f32; 16];
            for x in x.chunks_exact(16) { for i in 0..16 { s[i] += x[i] * x[i]; } }
            *p = s.iter().sum::<f32>() / CHUNK as f32;
        }
        let (loud, low) = (power[0].max(power[1]).max(power[2]), power[0].min(power[1]).min(power[2]));
        // Broken sound (not a number) is silence.
        if !loud.is_finite() || !low.is_finite() { self.now.sound.fill(0.0); }
        let speaks = loud.is_finite() && loud > (self.room * ABOVE).max(FLOOR);
        self.room = (self.room * RISE).min(MOST);
        if low < self.room { self.room += (low.max(FLOOR / ABOVE) - self.room) * 0.2; }
        if speaks {
            if self.open == 0 {
                self.fresh = true;
                while let Some(b) = self.before.pop_front() { self.send(b); }
            }
            self.open = HOLD;
        }
        let mut b = (*self.now).clone();
        (b.fresh, b.end) = (false, false);
        if self.open == 0 {
            if self.before.len() == BEFORE { self.before.pop_front(); }
            self.before.push_back(b);
            return;
        }
        self.open -= 1;
        b.end = self.open == 0;
        let end = b.end;
        self.send(b);
        if end || self.unread >= BATCH { self.unread = 0; self.reader.unpark(); }
    }
    fn send(&mut self, mut b: Block) {
        (b.fresh, b.epoch) = (self.fresh, self.epoch);
        self.fresh = !self.queue.push(&b);
        self.unread += 1;
    }
}

/// 48 kHz to 16 kHz: a low-pass at 7.2 kHz, then every third sample.
pub struct Third { kernel: Vec<f32>, x: Vec<f32> }
const TAPS: usize = 127;
impl Third {
    pub fn new() -> Third {
        let (cut, m) = (7200.0 / 48000.0, (TAPS - 1) as f64);
        let tau = std::f64::consts::TAU;
        let h: Vec<f64> = (0..TAPS).map(|i| {
            let t = i as f64 - m / 2.0;
            let sinc = if t == 0.0 { 2.0 * cut } else { (tau * cut * t).sin() / (std::f64::consts::PI * t) };
            sinc * (0.42 - 0.5 * (tau * i as f64 / m).cos() + 0.08 * (2.0 * tau * i as f64 / m).cos())
        }).collect();
        let sum: f64 = h.iter().sum();
        Third { kernel: h.iter().map(|v| (v / sum) as f32).collect(), x: vec![0.0; TAPS - 1 + BLOCK] }
    }
    pub fn reset(&mut self) { self.x.fill(0.0); }
    pub fn run(&mut self, block: &[f32; BLOCK], out: &mut [f32; CHUNK]) {
        self.x.copy_within(BLOCK.., 0);
        self.x[TAPS - 1..].copy_from_slice(block);
        // The kernel is the same both ways round.
        for (i, o) in out.iter_mut().enumerate() { *o = crate::math::dot(&self.kernel, &self.x[i * 3..][..TAPS]); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tone(hz: f32, amp: f32, n: usize) -> Vec<f32> { (0..n).map(|i| amp * (std::f32::consts::TAU * hz * i as f32 / 48000.0).sin()).collect() }
    fn drain(q: &Queue) -> Vec<Block> { let mut v = vec![]; let mut b = Block::EMPTY; while q.pop(&mut b) { v.push(b.clone()); } v }

    #[test]
    fn a_third_of_the_rate_keeps_speech_and_drops_what_is_above() {
        let run = |hz| {
            let mut t = Third::new();
            let mut out = vec![];
            for b in tone(hz, 0.5, BLOCK * 30).chunks_exact(BLOCK) { let mut o = [0.0; CHUNK]; t.run(b.try_into().unwrap(), &mut o); out.extend(o); }
            (out[1000..].iter().map(|v| v * v).sum::<f32>() / (out.len() - 1000) as f32).sqrt()
        };
        assert!((run(1000.0) - 0.5 / 2f32.sqrt()).abs() < 0.01);
        assert!(run(12000.0) < 0.01);
    }
    #[test]
    fn silence_and_a_steady_noise_stay_behind_the_gate() {
        let q = Arc::new(Queue::new());
        let mut g = Gate::new(q.clone(), std::thread::current(), 0);
        for _ in 0..200 { g.feed(&[0.0; 480], 1); }
        g.feed(&[f32::NAN; 4800], 1);
        assert!(drain(&q).is_empty());
        let mut sent = 0;
        for i in 0..6000 { g.feed(&tone(200.0, 0.01, 480), 1 + i * SECOND / 100); if i > 4500 { sent += drain(&q).len(); } else { drain(&q); } }
        assert_eq!(sent, 0, "a fan that has been on for a while");
    }
    #[test]
    fn a_word_goes_through_with_what_came_before_it_and_its_pause() {
        let q = Arc::new(Queue::new());
        let mut g = Gate::new(q.clone(), std::thread::current(), 0);
        let mut at = SECOND;
        let mut got = vec![];
        let mut put = |g: &mut Gate, amp: f32, blocks: usize| for _ in 0..blocks { g.feed(&tone(300.0, amp, 480), at); at += SECOND / 100; got.extend(drain(&q)); };
        put(&mut g, 0.0, 100);
        put(&mut g, 0.1, 32);
        put(&mut g, 0.0, 200);
        assert!(got[0].fresh && got.iter().skip(1).all(|b| !b.fresh));
        assert!(got.last().unwrap().end && got.iter().filter(|b| b.end).count() == 1);
        assert!((got.len() as i32 - (BEFORE + 11 + HOLD) as i32).abs() <= 2, "{}", got.len());
        for w in got.windows(2) { assert!((w[1].at - w[0].at - 320_000).abs() < 400); }
        // A reader that sleeps too long loses the newest, and is told that the sound starts anew.
        for i in 0..400 { g.feed(&tone(300.0, 0.1 + i as f32 * 0.001, 480), at); at += SECOND / 100; }
        assert_eq!(drain(&q).len(), SLOTS);
        for i in 0..20 { g.feed(&tone(300.0, 0.6 + i as f32 * 0.01, 480), at); at += SECOND / 100; }
        assert!(drain(&q)[0].fresh);
    }
}
