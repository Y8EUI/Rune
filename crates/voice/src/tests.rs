use super::*;
use rune_core::settings::VoiceSensitivity;
use std::sync::atomic::AtomicUsize;

pub fn models() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models") }
fn path(name: &str) -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name) }
/// Speech made with Windows's voices, 16 kHz.
pub fn fixture(name: &str) -> Vec<f32> { phrase::read_wav(&path(&format!("{name}.wav"))).unwrap() }
/// ONNX Runtime's answers, as little-endian floats.
pub fn numbers(name: &str) -> Vec<f32> { std::fs::read(path(name)).unwrap().chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() }
pub fn temp(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    std::env::temp_dir().join(format!("rune-voice-{name}-{}-{}", std::process::id(), N.fetch_add(1, Relaxed)))
}

struct Rig { v: VoiceTrigger, dir: PathBuf, heard: Arc<Mutex<Vec<Heard>>>, at: std::cell::Cell<Ticks> }
impl Rig {
    fn new(phrases: &[(Action, &str)]) -> Rig {
        let dir = temp("trigger");
        std::fs::create_dir_all(&dir).unwrap();
        for (a, who) in phrases { for r in 0..3 { std::fs::copy(path(&format!("pos_{who}_r{}.wav", r + 1)), phrase::file(&dir, *a, r)).unwrap(); } }
        let heard = Arc::new(Mutex::new(vec![]));
        let h = heard.clone();
        let v = VoiceTrigger::new(models(), dir.clone(), || {}, move |x| h.lock().unwrap().push(x));
        v.mic(true);
        Rig { v, dir, heard, at: std::cell::Cell::new(SECOND) }
    }
    fn on(&self, sensitivity: VoiceSensitivity) { self.v.configure(&Voice { enabled: true, sensitivity, ..Default::default() }); }
    fn count(&self) -> usize { self.heard.lock().unwrap().len() }
    /// 16 kHz sound then silence, as a microphone gives it: 10 ms at a time. Faster than life, but no faster than it listens.
    fn say(&self, x: &[f32], silence: f64) {
        let mut all: Vec<f32> = x.iter().flat_map(|v| [*v; 3]).collect();
        all.resize(all.len() + (silence * 48000.0) as usize, 0.0);
        for (i, b) in all.chunks(480).enumerate() {
            self.v.feed(b, self.at.get());
            self.at.set(self.at.get() + SECOND / 100);
            while i % 20 == 19 && self.v.0.gate().as_ref().is_some_and(|g| g.queue.waiting() > 8) { std::thread::sleep(Duration::from_millis(1)); }
        }
    }
    fn wait(&self, what: &str, mut f: impl FnMut() -> bool) {
        let t = Instant::now();
        while !f() { assert!(t.elapsed() < Duration::from_secs(20), "{what}: {:?}", self.v.status()); std::thread::sleep(Duration::from_millis(5)); }
    }
    fn settle(&self) { std::thread::sleep(Duration::from_millis(400)); }
}
impl Drop for Rig { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); } }

#[test]
fn nothing_runs_until_there_is_something_to_listen_for() {
    let r = Rig::new(&[]);
    r.on(VoiceSensitivity::Normal);
    assert!(!r.v.listening() && r.v.0.state().thread.is_none() && r.v.0.gate().is_none());
    r.v.test();
    assert!(!r.v.listening(), "nothing to test");
    r.v.enroll(Action::Clip);
    assert!(r.v.listening() && r.v.status().state == "enrolling");
    r.v.cancel();
    assert!(!r.v.listening());
    r.wait("the thread ends and lets go of everything", || r.v.0.state().thread.is_none() && r.v.0.gate().is_none());
}

#[test]
fn five_samples_make_a_phrase_then_saying_it_acts_once() {
    let r = Rig::new(&[]);
    r.on(VoiceSensitivity::Normal);
    r.v.enroll(Action::Clip);
    for n in 1..=5 {
        r.say(&fixture(&format!("pos_en_v1_r{}", n - 1)), 1.5);
        r.wait("the sample", || { let s = r.v.status(); s.samples >= n || s.has_phrase });
    }
    r.wait("the phrase", || r.v.status().has_phrase);
    let s = r.v.status();
    assert_eq!((s.state.as_str(), s.message.as_deref()), ("listening", Some("voice.enrolled")));
    for other in ["near_v1_5", "chat_v1_1"] { r.say(&fixture(other), 1.5); }
    r.settle();
    assert_eq!(r.count(), 0, "like words and chatter do nothing");
    let from = r.at.get();
    r.say(&fixture("pos_en_v1_r0"), 1.5);
    r.wait("the phrase acts", || r.count() == 1);
    let h = r.heard.lock().unwrap()[0];
    assert!(h.action == Action::Clip && (h.since - from).abs() < SECOND, "{} {from}", h.since);
    r.say(&fixture("pos_en_v1_r4"), 1.5);
    r.settle();
    assert_eq!(r.count(), 1, "said twice in a row it is one wish");
    r.at.set(r.at.get() + 5 * SECOND);
    r.say(&fixture("pos_en_v1_r3"), 1.5);
    r.wait("later it is another clip", || r.count() == 2);
}

#[test]
fn the_phrase_counts_on_its_own_or_first_never_inside_talk() {
    let r = Rig::new(&[(Action::Clip, "en_v1")]);
    r.on(VoiceSensitivity::Easy);
    let gap = vec![0f32; 2400];
    let (a, b, p) = (fixture("chat_v1_1"), fixture("chat_v1_2"), fixture("pos_en_v1_r0"));
    let (a, b) = (phrase::trim(&a), phrase::trim(&b));
    r.say(&[&a[a.len() - 24000..], &gap, phrase::trim(&p), &gap, &b[..24000]].concat(), 2.0);
    r.settle();
    assert_eq!(r.count(), 0, "inside talk");
    r.say(&[phrase::trim(&p), &gap[..], &b[..24000]].concat(), 2.0);
    r.wait("said first, talk after it", || r.count() == 1);
}

#[test]
fn two_phrases_each_do_their_own_and_a_test_does_nothing() {
    let r = Rig::new(&[(Action::Clip, "en_v1"), (Action::Shot, "ar_v2")]);
    r.on(VoiceSensitivity::Normal);
    r.say(&fixture("pos_ar_v2_r0"), 1.5);
    r.wait("the screenshot", || r.count() == 1);
    r.say(&fixture("pos_en_v1_r0"), 1.5);
    r.wait("the clip, right after", || r.count() == 2);
    assert_eq!(r.heard.lock().unwrap().iter().map(|h| h.action).collect::<Vec<_>>(), [Action::Shot, Action::Clip]);
    r.v.test();
    r.say(&fixture("chat_v1_2"), 1.5);
    r.wait("not matched", || r.v.status().heard == Some(false));
    r.say(&fixture("pos_ar_v2_r4"), 1.5);
    r.wait("matched", || r.v.status().heard == Some(true));
    let s = r.v.status();
    assert!(s.heard_shot && s.strength.unwrap() > 0.6 && r.count() == 2);
    r.v.delete(Action::Shot);
    assert!(!r.v.status().has_shot_phrase && r.v.status().has_phrase);
    r.v.configure(&Voice::default());
    r.wait("off: nothing left running", || r.v.0.state().thread.is_none());
}

#[test]
fn a_second_phrase_like_the_first_is_refused() {
    let r = Rig::new(&[(Action::Clip, "en_v1")]);
    r.v.enroll(Action::Shot);
    r.say(&fixture("pos_en_v1_r0"), 1.5);
    r.wait("too close", || r.v.status().message.as_deref() == Some("voice.err.tooClose"));
    assert!(r.v.status().for_shot && r.v.status().samples == 0);
}

#[test]
fn damaged_files_are_said_so_and_never_stop_it() {
    let r = Rig::new(&[(Action::Clip, "en_v1"), (Action::Shot, "ar_v2")]);
    std::fs::write(phrase::file(&r.dir, Action::Clip, 1), b"RIFF").unwrap();
    r.on(VoiceSensitivity::Normal);
    r.say(&fixture("pos_ar_v2_r0"), 1.5);
    r.wait("the other phrase still acts", || r.count() == 1);
    assert!(!r.v.status().has_phrase, "to be recorded again");
    let broken = VoiceTrigger::new(r.dir.clone(), r.dir.clone(), || {}, |_| {});
    broken.configure(&Voice { enabled: true, ..Default::default() });
    let mut at = SECOND;
    r.wait("missing models", || { broken.feed(&[0.3; 4800], at); at += SECOND / 10; broken.status().state == "error" });
    assert!(!broken.listening());
}

#[test]
fn the_line_stays_clear_of_this_voices_talk() {
    let heard = |talk: &[(f64, usize)]| { let mut t = Talk::default(); for (s, n) in talk { for _ in 0..*n { t.add(*s); } } t };
    assert_eq!((heard(&[]).line(0.0), heard(&[(-0.2, 29)]).line(0.0)), (0.0, 0.0), "not enough heard yet");
    assert_eq!(heard(&[(-6.0, 150), (-3.0, 50)]).line(0.0), 0.0);
    assert!((heard(&[(-6.0, 180), (-0.5, 20)]).line(0.0) - 0.5).abs() < 1e-9);
    assert_eq!(heard(&[(2.0, 100)]).line(0.0), 1.0, "never deaf");
    assert_eq!(heard(&[(f64::NAN, 100), (f64::NEG_INFINITY, 9)]).0.len(), 0);
}

#[test]
fn a_second_try_counts_more_and_a_repeat_is_one_wish() {
    let mut e = Ear::default();
    let mut say = |points: f64, at: f64| { let at = (at * SECOND as f64) as Ticks; let line = e.line(1.0, at); e.hear(points, line, points > line.0, at, 0) };
    assert_eq!([say(0.5, 1.0), say(0.5, 3.0)], [Why::Under, Why::Again]);
    assert_eq!([say(2.0, 6.0), say(2.0, 9.0), say(2.0, 12.0), say(2.0, 14.0)], [Why::Repeat, Why::Repeat, Why::Repeat, Why::Said], "ten seconds at the most");
    assert_eq!([say(0.5, 30.0), say(0.5, 39.0)], [Why::Under; 2], "too late to be the same try");
    assert_eq!([say(-3.0, 60.0), say(0.5, 62.0)], [Why::Under; 2], "the first was nothing like it");
    assert_eq!(say(2.0, 80.0), Why::Said);
    assert_eq!(say(2.0, 85.0), Why::Said, "five seconds later it is another clip");
}

#[test]
fn the_phrase_further_over_its_own_line_acts() {
    let line = [1.0, 0.0];
    assert_eq!(pick([Some(0.8), Some(-0.1)], line), None);
    assert_eq!(pick([None, None], line), None);
    assert_eq!(pick([Some(1.1), None], line), Some(Action::Clip));
    assert_eq!(pick([Some(0.9), Some(0.1)], line), Some(Action::Shot));
    assert_eq!(pick([Some(1.5), Some(0.9)], line), Some(Action::Shot));
    assert_eq!(pick([Some(3.0), Some(0.9)], line), Some(Action::Clip));
}

/// Processor time for a second of sound; run in release: `cargo test -p rune-voice --release --target x86_64-unknown-linux-gnu -- --ignored --nocapture cost`.
#[test]
#[ignore = "a measurement, not a check"]
fn cost() {
    let time = |what: &str, seconds: f64, f: &mut dyn FnMut()| {
        f();
        let t = Instant::now();
        let mut n = 0;
        while t.elapsed() < Duration::from_millis(700) { f(); n += 1; }
        let us = t.elapsed().as_secs_f64() * 1e6 / n as f64;
        eprintln!("{what}: {us:.1} us{}", if seconds > 0.0 { format!(", {:.1} us a second of sound ({:.4} % of a core)", us / seconds, us / seconds / 1e4) } else { String::new() });
    };
    let mut l = (Vad::load(&models()).unwrap(), Embedder::load(&models()).unwrap());
    let speech = fixture("chat_v1_1");
    let chunk: [f32; CHUNK] = speech[8000..8512].try_into().unwrap();
    let mut st = VadState::default();
    time("detector, one chunk", 0.032, &mut || { std::hint::black_box(l.0.hear(&mut st, &chunk)); });
    time("embedding 5.2 s", 0.0, &mut || { std::hint::black_box(l.1.embed(&speech)); });
    time("loading the models", 0.0, &mut || { std::hint::black_box((Vad::load(&models()).unwrap(), Embedder::load(&models()).unwrap())); });
    let mut noise = vec![0f32; 480_000];
    let mut s = 1u32;
    for v in &mut noise { s ^= s << 13; s ^= s >> 17; s ^= s << 5; *v = (s as f32 / u32::MAX as f32 - 0.5) * 0.02; }
    // The whole path on this thread: the gate, then what it lets through.
    let talk: Vec<f32> = [&speech[..], &vec![0.0; 32000], &fixture("chat_v1_2"), &vec![0.0; 48000]].concat().iter().flat_map(|v| [*v; 3]).collect();
    for (what, x) in [("silence", vec![0f32; 480_000]), ("steady noise", noise), ("talk", talk)] {
        let r = Rig::new(&[(Action::Clip, "en_v1"), (Action::Shot, "ar_v2")]);
        r.v.0.state().settings.enabled = true;
        let q = Arc::new(Queue::new());
        let mut g = Gate::new(q.clone(), std::thread::current(), 0);
        let mut l = Listener::new(&r.v.0);
        assert!(l.follow());
        let mut b = Block::EMPTY;
        let mut at = SECOND;
        time(what, x.len() as f64 / 48000.0, &mut || for x in x.chunks(480) {
            g.feed(x, at);
            at += SECOND / 100;
            while q.pop(&mut b) { l.block(&b); }
        });
    }
}
