//! The editor's player. One thread draws, one mixes, a decoder works ahead for each file; all of them sleep while it is paused.
//! The sound is the clock: a picture that comes late is left out, the sound never waits.
use crate::decode::{Decoders, Turn};
use crate::render::{Compositor, Lane, Target};
use crate::sound;
use rune_core::edit::dsp::{BLOCK, Mixer, Tempo};
use rune_core::edit::{Id, Project, What, lim};
use rune_core::packet::{SECOND, Ticks};
use rune_media::{AudioOut, Gpu};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Result;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// A finished picture. Hold it while it is on the screen: it is not drawn over until it is let go.
#[derive(Clone)]
pub struct Shown {
    /// BGRA, on the player's device; `target.handle()` opens it on another device of the same card.
    pub target: Arc<Target>,
    /// Its edit moment, in seconds.
    pub at: f64,
    /// Another number for every picture.
    pub serial: u64,
}

struct State {
    project: Arc<Project>,
    size: (u32, u32),
    playing: bool,
    /// Where it stands (or was told to go).
    at: f64,
    /// Up at every seek, so that the sound follows; and the one the newest picture was made after.
    seeks: u64,
    settled: u64,
    /// Up at everything that changes the picture.
    version: u64,
    speed: f64,
    volume: f32,
    hidden: Vec<Id>,
    lost: bool,
    closing: bool,
    shown: Option<Shown>,
    /// The edit moment at a clock moment, while playing.
    anchor: Option<(Ticks, f64)>,
}
struct Shared { state: Mutex<State>, changed: Condvar, turn: Turn, wake: Arc<dyn Fn() + Send + Sync> }

pub struct Player { shared: Arc<Shared>, thread: Option<std::thread::JoinHandle<()>> }

impl State {
    /// Where it plays, or where it was told to go while no picture of there is made yet.
    fn now(&self) -> f64 { match &self.shown { Some(p) if self.playing && self.settled == self.seeks => p.at, _ => self.at } }
}

impl Player {
    /// Paused at the start. `wake` is called from another thread when there is a new picture ([`Player::shown`]) or playing ended.
    pub fn new(gpu: &Arc<Gpu>, project: Arc<Project>, size: (u32, u32), wake: Arc<dyn Fn() + Send + Sync>) -> Result<Player> {
        Player::with(gpu, project, size, wake, Decoders::new(gpu, false))
    }
    fn with(gpu: &Arc<Gpu>, project: Arc<Project>, size: (u32, u32), wake: Arc<dyn Fn() + Send + Sync>, decoders: Decoders) -> Result<Player> {
        let state = State { project, size, playing: false, at: 0., seeks: 0, settled: 0, version: 1, speed: 1., volume: 1., hidden: vec![], lost: false, closing: false, shown: None, anchor: None };
        let shared = Arc::new(Shared { state: Mutex::new(state), changed: Condvar::new(), turn: Arc::new(AtomicU64::new(0)), wake });
        let (s, gpu) = (shared.clone(), gpu.clone());
        let (tell, told) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new().name("player".into()).spawn(move || {
            rune_win::com(true);
            let started = rune_media::startup();
            match started.clone().and_then(|_| Compositor::new(&gpu)) {
                Ok(c) => { let _ = tell.send(Ok(())); drawing(&s, c, &gpu, decoders); }
                Err(e) => { let _ = tell.send(Err(e)); }
            }
            if started.is_ok() { rune_media::shutdown(); }
        }).map_err(|_| E_FAIL)?;
        told.recv().unwrap_or(Err(E_FAIL.into()))?;
        Ok(Player { shared, thread: Some(thread) })
    }
    fn change(&self, f: impl FnOnce(&mut State)) {
        {
            let mut s = lock(&self.shared.state);
            f(&mut s);
            s.version += 1;
        }
        // Whoever waits for an older picture gives up: only the newest wish counts.
        self.shared.turn.fetch_add(1, Ordering::AcqRel);
        self.shared.changed.notify_all();
    }
    /// The edit as it is now; playing goes on.
    pub fn set_project(&self, p: Arc<Project>) { self.change(|s| { s.at = lim(s.at, 0., p.output()); s.project = p; }) }
    /// The picture's size in pixels, best the size it is shown at.
    pub fn set_size(&self, width: u32, height: u32) {
        let size = (width.clamp(16, 7680) & !1, height.clamp(16, 7680) & !1);
        if lock(&self.shared.state).size != size { self.change(|s| s.size = size) }
    }
    /// Goes to an edit moment exactly; called again and again while a hand drags, the newest wins.
    pub fn seek(&self, at: f64) { self.change(|s| { s.at = lim(at, 0., s.project.output()); s.seeks += 1; }) }
    /// From its end it starts over.
    pub fn play(&self) {
        self.change(|s| {
            if s.playing || s.project.output() <= 0. { return; }
            if s.at >= s.project.output() - 0.02 { s.at = 0.; }
            s.playing = true;
            s.seeks += 1;
        })
    }
    pub fn pause(&self) { self.change(|s| if s.playing { s.at = s.now(); s.playing = false; }) }
    pub fn toggle(&self) { if self.playing() { self.pause() } else { self.play() } }
    pub fn playing(&self) -> bool { lock(&self.shared.state).playing }
    /// Pictures on (or back), exactly; playing stops.
    pub fn step(&self, pictures: i32) {
        self.change(|s| {
            let fps = s.project.fps();
            s.at = s.now();
            s.playing = false;
            s.at = lim(((s.at * fps + 0.1).floor() + pictures as f64) / fps, 0., s.project.output());
            s.seeks += 1;
        })
    }
    /// How fast it plays (0.25 to 4), the pitch kept.
    pub fn set_speed(&self, speed: f64) { self.change(|s| { s.at = s.now(); s.speed = lim(speed, 0.25, 4.); s.seeks += 1; }) }
    /// 0..1, of the preview only.
    pub fn set_volume(&self, volume: f32) { self.change(|s| s.volume = volume.clamp(0., 1.)) }
    /// Items left out of the picture (a text while it is typed in place).
    pub fn hide(&self, items: &[Id]) { if lock(&self.shared.state).hidden != items { self.change(|s| s.hidden = items.to_vec()) } }
    /// Where it stands, in edit seconds.
    pub fn time(&self) -> f64 { lock(&self.shared.state).now() }
    /// The edit moment that was heard at a clock moment (`win::now`) while playing: where a voice-over's first sample belongs.
    pub fn time_at(&self, clock: Ticks) -> Option<f64> {
        let s = lock(&self.shared.state);
        s.anchor.map(|(q, at)| at + (clock - q) as f64 / SECOND as f64 * s.speed)
    }
    /// The newest picture.
    pub fn shown(&self) -> Option<Shown> { lock(&self.shared.state).shown.clone() }
    /// The graphics card went away (a driver restart): make a new `Gpu` and a new player.
    pub fn lost(&self) -> bool { lock(&self.shared.state).lost }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.change(|s| s.closing = true);
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

// ---------------------------------------------------------------- the pictures

/// The edit's moment by the sound's position, smoothed: the sound card tells its place in jumps.
struct Clock { base: f64, speed: f64, at: Option<(Ticks, f64)> }
impl Clock {
    fn now(&mut self, heard: Ticks) -> f64 {
        let q = rune_win::now();
        let sound = self.base + heard as f64 / SECOND as f64 * self.speed;
        let Some((then, was)) = self.at else {
            if heard > 0 { self.at = Some((q, sound)); }
            return sound;
        };
        let guess = was + (q - then) as f64 / SECOND as f64 * self.speed;
        let off = sound - guess;
        let now = if off.abs() > 0.08 * self.speed.max(1.) { sound } else { (guess + off * 0.05).max(was) };
        self.at = Some((q, now));
        now
    }
}

/// Waits until the card has drawn everything: another device may then read it.
struct Fence(Option<ID3D11Query>);
impl Fence {
    fn new(gpu: &Gpu) -> Fence {
        let mut q = None;
        unsafe { let _ = gpu.device.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut q)); }
        Fence(q)
    }
    fn wait(&self, gpu: &Gpu) {
        let Some(q) = &self.0 else { return unsafe { gpu.context.Flush() } };
        unsafe {
            gpu.context.End(q);
            gpu.context.Flush();
            let from = rune_win::now();
            // S_FALSE (not yet) is no error: the answer itself is read.
            let mut done = 0i32;
            while gpu.context.GetData(q, Some(&mut done as *mut i32 as _), 4, 0).is_ok() && done == 0 && rune_win::now() - from < SECOND / 4 { std::thread::sleep(Duration::from_micros(500)); }
        }
    }
}

fn drawing(shared: &Shared, mut c: Compositor, gpu: &Arc<Gpu>, mut decoders: Decoders) {
    let fence = Fence::new(gpu);
    let mut targets: Vec<Arc<Target>> = vec![];
    let mut line: Option<Line> = None;
    let mut clock = Clock { base: 0., speed: 1., at: None };
    let (mut drawn, mut seeks, mut serial, mut last, mut running) = (0u64, u64::MAX, 0u64, -1i64, false);
    let mut idle = false;
    loop {
        // What is wished now; asleep while nothing is.
        let (project, size, playing, wished, version, seek, speed, volume, turn) = {
            let mut s = lock(&shared.state);
            loop {
                if s.closing { return; }
                if s.lost { s = shared.changed.wait(s).unwrap_or_else(|e| e.into_inner()); continue; }
                if s.playing || s.version != drawn { break; }
                if running && let Some(l) = &line { l.pause(); running = false; }
                if idle { s = shared.changed.wait(s).unwrap_or_else(|e| e.into_inner()); continue; }
                // Paused for a while: the sound card and the decoders are let go.
                let (next, t) = shared.changed.wait_timeout(s, Duration::from_secs(20)).unwrap_or_else(|e| e.into_inner());
                s = next;
                if t.timed_out() && !s.playing && s.version == drawn { drop(s); line = None; decoders.close(); c.forget(); targets.clear(); idle = true; s = lock(&shared.state); }
            }
            c.hidden.clone_from(&s.hidden);
            (s.project.clone(), s.size, s.playing, s.at, s.version, s.seeks, s.speed, s.volume, shared.turn.load(Ordering::Acquire))
        };
        idle = false;
        let (fps, end) = (project.fps().min(60.), project.output());
        let mut at = wished;
        if playing {
            if line.as_ref().is_none_or(|l| l.gone()) && let Some(old) = line.replace(Line::new(project.clone())) { drop(old); seeks = u64::MAX; }
            let Some(l) = &line else { continue };
            l.set(&project, volume);
            if !running || seek != seeks {
                l.start(wished, speed);
                clock = Clock { base: wished, speed, at: None };
                (seeks, running, last) = (seek, true, -1);
            }
            let now = clock.now(l.heard());
            lock(&shared.state).anchor = clock.at;
            if now >= end {
                l.pause();
                running = false;
                let mut s = lock(&shared.state);
                if s.playing && s.seeks == seek { s.playing = false; s.at = end; s.version += 1; drop(s); (shared.wake)(); }
                continue;
            }
            // As many pictures a second at a higher speed, further apart.
            let rate = fps / speed.max(1.);
            let n = (now * rate + 1e-6).floor() as i64;
            if n == last && version == drawn {
                // A high resolution wait up to the next picture, but short enough to follow a wish.
                let left = ((n + 1) as f64 / rate - now) / speed;
                std::thread::sleep(Duration::from_secs_f64(lim(left, 0.0005, 0.016)));
                continue;
            }
            last = n;
            at = n as f64 / rate;
        } else if running && let Some(l) = &line { l.pause(); running = false; }

        // A picture nobody holds any more is drawn over.
        targets.retain(|t| (t.width, t.height) == size || Arc::strong_count(t) > 1);
        let free = targets.iter().find(|t| Arc::strong_count(t) == 1 && (t.width, t.height) == size).cloned();
        let target = match free.map_or_else(|| Target::new(gpu, size.0, size.1, DXGI_FORMAT_B8G8R8A8_UNORM, true).map(Arc::new), Ok) {
            Ok(t) => { if !targets.iter().any(|x| Arc::ptr_eq(x, &t)) && targets.len() < 4 { targets.push(t.clone()); } t }
            Err(_) => { failed(shared, gpu); continue }
        };
        decoders.begin(if playing { None } else { Some((shared.turn.clone(), turn)) });
        let m = project.moment(at);
        let part = m.and_then(|m| project.parts.get(m.now.part));
        decoders.step = part.map_or(1. / fps, |k| k.speed * if playing { speed.max(1.) } else { 1. } / fps * if k.reversed { -1. } else { 1. });
        // A tenth of a picture on: a moment that lies on a picture's first instant never rounds to the one before.
        let made = c.draw_on(&target, &project, (at + 0.1 / project.fps()).min(end), &mut decoders);
        if made.is_err() { failed(shared, gpu); if !playing { drawn = version; } continue; }
        fence.wait(gpu);
        serial += 1;
        {
            let mut s = lock(&shared.state);
            s.shown = Some(Shown { target, at, serial });
            s.settled = seek;
            drawn = version;
        }
        (shared.wake)();
        if playing { ahead(&project, at, &mut decoders); }
    }
}
fn failed(shared: &Shared, gpu: &Gpu) {
    if gpu.check().is_err() {
        rune_core::warn!("the editor's graphics device was lost");
        let mut s = lock(&shared.state);
        (s.lost, s.playing) = (true, false);
        drop(s);
        (shared.wake)();
    } else { std::thread::sleep(Duration::from_millis(50)); }
}
/// What comes on within a second gets its decoder ready.
fn ahead(p: &Project, at: f64, decoders: &mut Decoders) {
    const SOON: f64 = 0.8;
    let Some((i, begin)) = p.playing(at) else { return };
    let next = begin + p.part_seconds(i) - p.crossing(i) / 2.;
    if next - at < SOON && let Some(k) = p.parts.get(i + 1) && let Some((n, from)) = p.file_of(i + 1) && !p.sources[n].still {
        let first = if k.reversed { k.end } else { k.start - p.crossing(i) / 2. * k.speed };
        decoders.prepare(Lane::Clip { file: n, part: i + 1 }, &p.sources[n].file, first - from);
    }
    let Some(source) = p.to_source(at) else { return };
    for item in p.items.iter().filter(|x| x.start > source && x.start < source + SOON && p.is_shown(x)) {
        if let What::Video(v) = &item.what { decoders.prepare(Lane::Over(item.id), &v.file, v.from); }
    }
}

// ---------------------------------------------------------------- the sound

struct Mixing { ready: VecDeque<f32>, start: Option<(f64, f64)>, project: Option<Arc<Project>>, running: bool, closing: bool }
/// The mixer working a fifth of a second ahead of the sound card.
struct Line { shared: Arc<(Mutex<Mixing>, Condvar)>, out: Option<AudioOut>, thread: Option<std::thread::JoinHandle<()>>, project: std::cell::RefCell<Arc<Project>>, volume: std::cell::Cell<f32>, began: std::cell::Cell<Ticks> }
/// Samples kept ahead.
const READY: usize = 2 * 48_000 / 5;

impl Line {
    fn new(project: Arc<Project>) -> Line {
        let shared = Arc::new((Mutex::new(Mixing { ready: VecDeque::with_capacity(READY * 2), start: None, project: None, running: false, closing: false }), Condvar::new()));
        let (s, p) = (shared.clone(), project.clone());
        let thread = std::thread::Builder::new().name("mix".into()).spawn(move || { rune_win::com(true); mixing(&s, sound::mixer(p)); }).ok();
        let s = shared.clone();
        let fill = Box::new(move |out: &mut [f32]| {
            let mut m = lock(&s.0);
            let n = out.len().min(m.ready.len()) & !1;
            for (o, v) in out.iter_mut().zip(m.ready.drain(..n)) { *o = v; }
            drop(m);
            s.1.notify_all();
            n / 2
        });
        // Without a sound card it plays by the PC's clock.
        let out = AudioOut::open(None, fill).inspect_err(|e| rune_core::info!("the editor plays without sound: {e}")).ok();
        Line { shared, out, thread, project: std::cell::RefCell::new(project), volume: std::cell::Cell::new(-1.), began: std::cell::Cell::new(0) }
    }
    fn gone(&self) -> bool { self.thread.as_ref().is_none_or(|t| t.is_finished()) }
    fn set(&self, p: &Arc<Project>, volume: f32) {
        if self.volume.replace(volume) != volume && let Some(o) = &self.out { o.set_volume(volume); }
        if !Arc::ptr_eq(&self.project.borrow(), p) {
            *self.project.borrow_mut() = p.clone();
            lock(&self.shared.0).project = Some(p.clone());
            self.shared.1.notify_all();
        }
    }
    fn start(&self, at: f64, speed: f64) {
        if let Some(o) = &self.out { o.pause(); }
        let mut m = lock(&self.shared.0);
        m.ready.clear();
        (m.start, m.running) = (Some((at, speed)), true);
        self.shared.1.notify_all();
        // A first piece is there before the card asks.
        let (m, _) = self.shared.1.wait_timeout_while(m, Duration::from_millis(400), |m| m.start.is_some() || m.ready.len() < READY / 4).unwrap_or_else(|e| e.into_inner());
        drop(m);
        if let Some(o) = &self.out { o.flush(); o.play(); }
        self.began.set(rune_win::now());
    }
    fn pause(&self) {
        if let Some(o) = &self.out { o.pause(); }
        lock(&self.shared.0).running = false;
    }
    fn heard(&self) -> Ticks {
        match &self.out {
            Some(o) => {
                let p = o.position();
                // A card that says nothing for a second is no clock.
                if p == 0 && rune_win::now() - self.began.get() > SECOND { rune_win::now() - self.began.get() - SECOND } else { p }
            }
            None => rune_win::now() - self.began.get(),
        }
    }
}
impl Drop for Line {
    fn drop(&mut self) {
        self.out = None;
        lock(&self.shared.0).closing = true;
        self.shared.1.notify_all();
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

fn mixing(shared: &(Mutex<Mixing>, Condvar), mut mixer: Mixer) {
    let mut fast = Fast { tempo: Tempo::new(), hops: 0, kept: VecDeque::new(), begin: 0 };
    let (mut speed, mut origin) = (1f64, 0i64);
    let mut out = vec![];
    loop {
        {
            let mut m = lock(&shared.0);
            loop {
                if m.closing { return; }
                if m.start.is_some() || m.project.is_some() || (m.running && m.ready.len() < READY) { break; }
                m = shared.1.wait(m).unwrap_or_else(|e| e.into_inner());
            }
            if let Some(p) = m.project.take() { mixer.set_project(p); }
            if let Some((at, s)) = m.start.take() {
                m.ready.clear();
                mixer.seek(at);
                speed = s;
                origin = mixer.position();
                fast = Fast { tempo: Tempo::new(), hops: 0, kept: VecDeque::new(), begin: origin };
            }
            if !m.running { continue; }
        }
        if speed == 1. { mixer.next(&mut out); } else { fast.next(&mut mixer, origin, speed, &mut out); }
        let mut m = lock(&shared.0);
        if m.start.is_none() { m.ready.extend(&out); }
        shared.1.notify_all();
    }
}
/// The whole mix played faster or slower.
struct Fast { tempo: Tempo, hops: i64, kept: VecDeque<f32>, begin: i64 }
impl Fast {
    fn next(&mut self, mixer: &mut Mixer, origin: i64, speed: f64, out: &mut Vec<f32>) {
        out.resize(2 * Tempo::HOP, 0.);
        let from = origin as f64 + (self.hops * Tempo::HOP as i64) as f64 * speed;
        let (kept, begin) = (&mut self.kept, &mut self.begin);
        let mut block = vec![];
        self.tempo.hop(from, &mut |at, buf| {
            let end = at + buf.len() as i64 / 2;
            while *begin + (kept.len() as i64 / 2) < end { mixer.next(&mut block); kept.extend(&block); }
            let old = (at - 2 * BLOCK as i64 - *begin).clamp(0, kept.len() as i64 / 2);
            kept.drain(..2 * old as usize);
            *begin += old;
            for (i, v) in buf.iter_mut().enumerate() { let n = 2 * (at - *begin) + i as i64; *v = if n >= 0 { kept.get(n as usize).copied().unwrap_or(0.) } else { 0. }; }
        }, out);
        self.hops += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::tests::{clip, fake, gpu};
    use crate::render::tests::at;
    use std::time::Instant;

    fn grey(gpu: &Gpu, s: &Shown) -> i32 { at(&s.target.pixels(gpu).unwrap(), 64, 0.5, 0.5)[1] }
    fn until(what: &str, f: impl Fn() -> bool) { let from = Instant::now(); while !f() { assert!(from.elapsed() < Duration::from_secs(8), "waited for {what}"); std::thread::sleep(Duration::from_millis(1)); } }

    #[test]
    fn it_scrubs_steps_and_plays_in_time() {
        let Some(gpu) = gpu() else { return };
        let woken = Arc::new(AtomicU64::new(0));
        let w = woken.clone();
        let p = Player::with(&gpu, Arc::new(clip("clip.mp4")), (64, 36), Arc::new(move || { w.fetch_add(1, Ordering::Relaxed); }), Decoders::with(&gpu, false, fake(300))).unwrap();
        until("the first picture", || p.shown().is_some());
        assert_eq!(grey(&gpu, &p.shown().unwrap()), 40);
        // A hand that drags: only where it stops matters, and that is exact.
        for i in 0..200 { p.seek(i as f64 * 0.02); if i % 7 == 0 { std::thread::sleep(Duration::from_millis(2)); } }
        until("where the hand stopped", || p.shown().is_some_and(|s| (s.at - 3.98).abs() < 1e-6));
        assert_eq!(grey(&gpu, &p.shown().unwrap()), 40 + 238 - 160);
        p.step(1);
        until("one on", || p.shown().is_some_and(|s| s.at > 3.98 && grey(&gpu, &s) == 40 + 239 - 160));
        p.step(-2);
        until("two back", || p.shown().is_some_and(|s| grey(&gpu, &s) == 40 + 237 - 160));
        // It plays by the clock, each picture its own moment's, none out of order.
        for speed in [1., 2.] {
            p.set_speed(speed);
            p.seek(1.);
            let before = woken.load(Ordering::Relaxed);
            p.play();
            until("playing", || p.time() > 1.02);
            let (from, start, mut last, mut seen) = (Instant::now(), p.time(), 0., 0);
            while from.elapsed() < Duration::from_millis(900) {
                if let Some(s) = p.shown() && s.at != last {
                    assert!(s.at > last, "never back: {} after {last}", s.at);
                    let n = (s.at * 60. + 0.1) as i32;
                    let off = (40 + n % 160) - grey(&gpu, &s);
                    assert!((0..=6).contains(&off) || off < -140, "at {} its picture is {off} old", s.at);
                    (last, seen) = (s.at, seen + 1);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            let past = (p.time() - start) / from.elapsed().as_secs_f64();
            assert!((past - speed).abs() < 0.12 * speed, "x{speed}: went {past} seconds a second");
            eprintln!("x{speed}: {seen} pictures in 0.9 s, {} wakes", woken.load(Ordering::Relaxed) - before);
            p.pause();
        }
        let still = p.time();
        std::thread::sleep(Duration::from_millis(80));
        let quiet = woken.load(Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!((p.time(), woken.load(Ordering::Relaxed)), (still, quiet), "paused is still");
        // To the end: it stops there, and playing again starts over.
        p.set_speed(1.);
        p.seek(5.8);
        p.play();
        until("the end", || !p.playing());
        assert!((p.time() - 6.).abs() < 1e-6);
        p.play();
        until("over again", || p.playing() && p.time() < 1. && p.time() > 0.02);
        // An edit made while it plays goes in at once.
        p.set_project(Arc::new(clip("clip.mp4").with_parts(&[0], |k| k.speed = 0.5)));
        std::thread::sleep(Duration::from_millis(200));
        assert!(p.playing());
    }
}
