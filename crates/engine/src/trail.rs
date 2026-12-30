//! Where the pointer was while the replay records a screen, for the editor's zoom that follows it: eight times a second, on
//! the sound's thread, which is awake anyway. Only its place on that screen is kept, for as long as the replay is; a hidden
//! pointer (a game that holds it), or one on another screen, leaves nothing.
use rune_core::packet::{SECOND, Ticks};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::Win32::UI::WindowsAndMessaging::{CURSOR_SHOWING, CURSORINFO, GetCursorInfo};

const EVERY: Ticks = SECOND / 10;
/// Times are kept in hundredths of a second.
const UNIT: Ticks = SECOND / 100;

type Rect = (i32, i32, i32, i32);
struct Trail { screen: Rect, keep: u32, last: Ticks, points: VecDeque<(u32, u16, u16)> }
static ON: AtomicBool = AtomicBool::new(false);
static TRAIL: Mutex<Trail> = Mutex::new(Trail { screen: (0, 0, 0, 0), keep: 0, last: 0, points: VecDeque::new() });

/// The screen whose picture is recorded, and the replay's length; None: nothing is kept.
pub fn watch(screen: Option<Rect>, seconds: u32) {
    let mut t = TRAIL.lock().unwrap_or_else(|e| e.into_inner());
    match screen {
        Some(s) => { if s != t.screen { t.points.clear(); t.screen = s; } t.keep = (seconds + 5) * 100; }
        None => t.points = VecDeque::new(),
    }
    ON.store(screen.is_some(), Relaxed);
}
/// Called again and again by a thread that is awake.
pub fn look(now: Ticks) {
    if !ON.load(Relaxed) { return; }
    let mut t = TRAIL.lock().unwrap_or_else(|e| e.into_inner());
    if now - t.last < EVERY { return; }
    t.last = now;
    let mut c = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    if unsafe { GetCursorInfo(&mut c) }.is_err() || c.flags != CURSOR_SHOWING { return; }
    t.add(now, (c.ptScreenPos.x, c.ptScreenPos.y));
}
/// The points of the `seconds` before `end`: how long before it, and shares of the screen, the oldest first.
pub fn last(end: Ticks, seconds: f64) -> Vec<(f64, f32, f32)> { TRAIL.lock().unwrap_or_else(|e| e.into_inner()).last(end, seconds) }

impl Trail {
    fn add(&mut self, now: Ticks, (x, y): (i32, i32)) {
        let (l, t, r, b) = self.screen;
        if x < l || y < t || x >= r || y >= b { return; }
        let share = |v: i32, from: i32, to: i32| ((v - from) as f32 / (to - from - 1).max(1) as f32 * 65535.0) as u16;
        let at = (now / UNIT) as u32;
        while self.points.front().is_some_and(|p| at.wrapping_sub(p.0) > self.keep) { self.points.pop_front(); }
        self.points.push_back((at, share(x, l, r), share(y, t, b)));
    }
    fn last(&self, end: Ticks, seconds: f64) -> Vec<(f64, f32, f32)> {
        let end = (end / UNIT) as u32;
        self.points.iter().map(|p| (end.wrapping_sub(p.0) as i32 as f64 / 100.0, p.1 as f32 / 65535.0, p.2 as f32 / 65535.0)).filter(|p| (0.0..=seconds).contains(&p.0)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn points_of_the_end_only() {
        let mut t = Trail { screen: (100, 0, 1101, 501), keep: 1000, last: 0, points: VecDeque::new() };
        for i in 0..200 { t.add(i * EVERY, (100 + i as i32 * 5, 250)); }
        t.add(200 * EVERY, (50, 10)); // another screen's
        assert_eq!(t.points.len(), 101, "ten seconds are kept");
        let l = t.last(199 * EVERY, 2.0);
        assert_eq!(l.len(), 21);
        assert!((l[0].0 - 2.0).abs() < 1e-9 && l[20].0 == 0.0 && (l[20].1 - 0.995).abs() < 1e-3 && (l[20].2 - 0.5).abs() < 1e-3);
        assert_eq!(t.last(150 * EVERY, 1.0).len(), 11, "nothing after the end");
    }
}
