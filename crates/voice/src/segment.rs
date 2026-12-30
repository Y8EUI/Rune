//! What of the microphone is worth checking: the start of what someone says, after a silence or a breath.
use crate::models::CHUNK;
use std::collections::VecDeque;

const START: f32 = 0.5;
const END: f32 = 0.35;
/// Kept from before the speech: 0.3 s.
pub const PRE_ROLL: usize = 10;
/// Quiet that ends what was said: 0.8 s.
pub const HANGOVER: usize = 25;
/// Quiet after which talk starts afresh: a breath, 0.26 s.
pub const BREATH: usize = 8;
/// A phrase is at most 2.5 s, with room.
pub const MAX_SPEECH: usize = 94;
/// A phrase starts within this many seconds of a checked start (its pre-roll included): words and then the phrase are talk.
pub const STARTS_WITHIN: f64 = 1.6;
const KEEP: usize = PRE_ROLL + MAX_SPEECH + HANGOVER;
/// Starts followed at once: a breath every half second never piles them up.
const MAX_STARTS: usize = 3;

/// Listening, it hands over the start of what is said after a silence or a breath, as long as a phrase can be (`head`), then nothing
/// until the next breath: the phrase said first counts though talk follows, the phrase inside a sentence never does. Recording a phrase
/// (`whole`), it hands over each thing said, up to its pause.
pub struct Segmenter {
    whole: bool,
    head: usize,
    /// The newest chunks, from `first` on (counted since the start).
    kept: VecDeque<[f32; CHUNK]>,
    first: usize,
    /// Starts followed: their first chunk, and the chunk the speech began at.
    starts: Vec<(usize, usize)>,
    speaking: bool,
    quiet: usize,
    /// Quiet chunks, and all chunks, since the last clearly spoken one: a doubtful one between keeps the breath.
    quiet_since: usize,
    since: usize,
}

impl Segmenter {
    pub fn new(whole: bool, head: usize) -> Segmenter {
        Segmenter { whole, head: head.clamp(1, MAX_SPEECH), kept: VecDeque::new(), first: 0, starts: vec![], speaking: false, quiet: 0, quiet_since: 0, since: 0 }
    }
    /// How much of a start to check for a phrase of so many seconds: said a little slower, and a margin.
    pub fn head_for(seconds: f64) -> usize { (((seconds * 1.15 + 0.35) * 16000.0 / CHUNK as f64).ceil() as usize).clamp(16, MAX_SPEECH) }

    /// Forgets everything: the sound starts anew.
    pub fn reset(&mut self) { *self = Segmenter::new(self.whole, self.head); }

    /// The next chunk and how likely it is speech; each segment it completes (it is its last chunk) goes to `found`.
    pub fn push(&mut self, chunk: &[f32; CHUNK], chance: f32, found: &mut dyn FnMut(&[f32])) {
        let now = self.first + self.kept.len();
        self.kept.push_back(*chunk);
        let spoken = chance >= START;
        let (quiet_before, since_before) = (self.quiet_since, self.since);
        self.quiet = if chance < END { self.quiet + 1 } else { 0 };
        self.quiet_since += (chance < END) as usize;
        self.since += 1;
        if spoken { (self.quiet_since, self.since) = (0, 0); }
        let over = self.quiet >= HANGOVER;
        let mut i = 0;
        while i < self.starts.len() {
            let (from, began) = self.starts[i];
            if over || !self.whole && now + 1 - began >= self.head { self.hand(from, found); self.starts.remove(i); } else { i += 1; }
        }
        if spoken && (!self.speaking || !self.whole && quiet_before >= BREATH) && self.starts.len() < MAX_STARTS {
            // From the silence or the breath on: no words from before it.
            let back = if self.speaking { since_before.min(PRE_ROLL) } else { PRE_ROLL };
            self.starts.push((now.saturating_sub(back).max(self.first), now));
        }
        if spoken { self.speaking = true; } else if over { self.speaking = false; }
        let from = self.starts.iter().map(|s| s.0).min().unwrap_or(usize::MAX).min((now + 1).saturating_sub(PRE_ROLL)).max((now + 1).saturating_sub(KEEP));
        while self.first < from { self.kept.pop_front(); self.first += 1; }
    }
    /// The sound stops here (nothing but quiet follows): what was being followed is complete.
    pub fn end(&mut self, found: &mut dyn FnMut(&[f32])) {
        for (from, _) in std::mem::take(&mut self.starts) { self.hand(from, found); }
        self.reset();
    }
    fn hand(&self, from: usize, found: &mut dyn FnMut(&[f32])) {
        let all: Vec<f32> = self.kept.iter().skip(from.saturating_sub(self.first).max(self.kept.len().saturating_sub(KEEP))).flatten().copied().collect();
        found(&all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn feed(s: &mut Segmenter, chunks: usize, chance: f32) -> Vec<usize> {
        let mut found = vec![];
        for _ in 0..chunks { s.push(&[0.0; CHUNK], chance, &mut |x| found.push(x.len() / CHUNK)); }
        found
    }
    #[test]
    fn a_phrase_on_its_own_comes_at_its_pause() {
        let mut s = Segmenter::new(false, MAX_SPEECH);
        assert!(feed(&mut s, 10, 0.05).is_empty() && feed(&mut s, 30, 0.9).is_empty() && feed(&mut s, HANGOVER - 1, 0.05).is_empty());
        assert_eq!(feed(&mut s, 1, 0.05), [PRE_ROLL + 30 + HANGOVER]);
        // The sound ending early completes it too.
        feed(&mut s, 30, 0.9);
        let mut n = 0;
        s.end(&mut |_| n += 1);
        s.end(&mut |_| n += 1);
        assert_eq!(n, 1);
    }
    #[test]
    fn a_comma_pause_keeps_the_phrase_whole() {
        let mut s = Segmenter::new(false, MAX_SPEECH);
        let mut found = vec![];
        for (n, p) in [(10, 0.05), (15, 0.9), (18, 0.05), (15, 0.9), (40, 0.05)] { found.extend(feed(&mut s, n, p)); }
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], PRE_ROLL + 15 + 18 + 15 + HANGOVER);
    }
    #[test]
    fn the_start_of_talk_is_checked_once_and_again_after_a_breath() {
        let mut s = Segmenter::new(false, 60);
        feed(&mut s, 10, 0.05);
        assert_eq!(feed(&mut s, 200, 0.9), [PRE_ROLL + 60]);
        assert!(feed(&mut s, 100, 0.9).is_empty());
        assert!(feed(&mut s, BREATH - 1, 0.05).is_empty() && feed(&mut s, 80, 0.9).is_empty(), "a gap inside a sentence");
        feed(&mut s, BREATH, 0.05);
        assert_eq!(feed(&mut s, 80, 0.9), [BREATH + 60], "from the breath on");
        feed(&mut s, BREATH + 2, 0.05);
        feed(&mut s, 1, 0.4);
        assert_eq!(feed(&mut s, 80, 0.9), [PRE_ROLL + 60], "a doubtful chunk keeps the breath");
        assert!(feed(&mut s, 40, 0.05).is_empty());
    }
    #[test]
    fn recording_takes_each_thing_said_whole() {
        let mut s = Segmenter::new(true, 16);
        feed(&mut s, 10, 0.05);
        assert!(feed(&mut s, 150, 0.9).is_empty());
        assert_eq!(feed(&mut s, 40, 0.05), [KEEP], "too long: its end, so that it can be called too long");
        let mut found = vec![];
        for (n, p) in [(15, 0.9), (18, 0.05), (15, 0.9), (40, 0.05)] { found.extend(feed(&mut s, n, p)); }
        assert_eq!(found, [PRE_ROLL + 15 + 18 + 15 + HANGOVER]);
        assert_eq!(Segmenter::head_for(1.0), 47);
    }
}
