//! The listening itself, in a process of its own (`RuneStudio.exe --captions-worker`): one line of JSON in, lines of JSON out. When it
//! ends, the model and the graphics card's memory are gone with it, and a crash in the native code takes nothing else along.
use crate::{Ask, Failure, Say, files, native};
use rune_core::captions::{self, Caption, Chances, Role, Source};
use rune_core::packet::SECOND;
use rune_media::AudioReader;
use rune_voice::{BLOCK, CHUNK, L, RATE, Spectra, Third, Vad, VadState};
use std::io::{BufRead, Read, Write};
use std::path::Path;
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode};
use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass, TerminateProcess};

/// What writes down a piece of speech (16 kHz mono).
pub trait Speech {
    fn has_arabic(&self) -> bool;
    /// How likely each language is; empty: it could not say.
    fn languages(&mut self, piece: &[i16]) -> Result<Chances, Failure>;
    /// What is said, in seconds from the piece's start. `arabic`: by the Arabic model.
    fn hear(&mut self, piece: &[i16], language: &str, arabic: bool) -> Result<Vec<Caption>, Failure>;
}

/// Reading the tracks and finding the speech is this share of the progress, guessing the languages the next, the words are the rest.
const FIND: f64 = 0.15;
const GUESS: f64 = 0.10;

/// The program's hidden worker mode; the number to exit with.
pub fn worker() -> i32 {
    // A crash in here never shows Windows's box over a game.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        let _ = SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
    }
    let mut out = std::io::stdout();
    let mut say = |s: Say| {
        let Ok(mut line) = serde_json::to_string(&s) else { return };
        line.push('\n');
        // Nobody listens any more: nothing left to do.
        if out.write_all(line.as_bytes()).and_then(|_| out.flush()).is_err() { end(3); }
    };
    let mut line = String::new();
    let ask = std::io::stdin().lock().read_line(&mut line).ok().and_then(|_| serde_json::from_str::<Ask>(&line).ok());
    let Some(ask) = ask else {
        say(Say::Error { key: crate::FAILED.into(), text: "no request".into() });
        return 2;
    };
    // The window holds our input open: when it is gone, however it went, so are we.
    std::thread::spawn(|| { let _ = std::io::stdin().lock().read_to_end(&mut vec![]); end(3); });
    rune_win::com(true);
    let _ = rune_media::startup();
    let ok = match run(&ask, &mut say) {
        Ok(()) => { say(Say::Done); true }
        Err(f) => { say(Say::Error { key: f.key.into(), text: f.text.replace(['\r', '\n'], " ") }); false }
    };
    // Everything is said. The graphics driver's own clearing up is left out: Windows frees it all.
    end(!ok as u32)
}
fn end(code: u32) -> ! {
    unsafe { let _ = TerminateProcess(GetCurrentProcess(), code); }
    std::process::exit(code as i32)
}

fn run(ask: &Ask, say: &mut dyn FnMut(Say)) -> Result<(), Failure> {
    let mut found = vec![];
    let count = ask.sources.len().max(1) as f64;
    let models = rune_core::paths::asset("models");
    for (i, s) in ask.sources.iter().enumerate() {
        let sound = read(&ask.clip, s, &models, &mut |p| say(Say::Progress { at: FIND * (i as f64 + p) / count }))?;
        found.extend(pieces(s, sound, &mut |note| say(Say::Note { text: note })));
    }
    // No model is loaded when nobody talks.
    if found.is_empty() { return Ok(()); }
    let arabic = files::Part::Arabic;
    let mut speech = native::Crisp::load(&files::engine_folder(), files::Part::Whisper.path(), arabic.present().then(|| arabic.path()))?;
    listen(&found, &ask.language, &ask.ui, &mut speech, say)
}

/// A stretch of speech in one track.
pub struct Piece { pub source: String, pub log: String, pub start: f64, pub sound: Vec<i16> }
impl Piece { fn seconds(&self) -> f64 { self.sound.len() as f64 / RATE as f64 } }

/// A track as it was read: its sound at 16 kHz, the chance of speech in every 32 ms, and for the game's how much of its power is above 8 kHz.
struct Sound { samples: Vec<i16>, chances: Vec<f32>, high: Option<Highs> }

fn read(clip: &Path, source: &Source, models: &Path, progress: &mut dyn FnMut(f64)) -> Result<Sound, Failure> {
    // No path in the message: it holds the user's name.
    let failed = |e: windows::core::Error| Failure::clip(format!("the clip's sound was not read ({})", e.code()));
    let mut reader = AudioReader::open(clip, source.track).map_err(failed)?;
    let length = reader.duration() as f64 / SECOND as f64;
    take(&mut |out| reader.read(out).map_err(failed), length, source.role, models, progress)
}
/// `next` adds the next piece of 48 kHz stereo; false: that was all.
fn take(next: &mut dyn FnMut(&mut Vec<f32>) -> Result<bool, Failure>, length: f64, role: Role, models: &Path, progress: &mut dyn FnMut(f64)) -> Result<Sound, Failure> {
    let mut vad = Vad::load(models).map_err(|e| Failure::other(format!("the speech detector is missing ({e})")))?;
    let length = length.max(0.001);
    let (mut third, mut state) = (Third::new(), VadState::default());
    let mut s = Sound { samples: Vec::with_capacity((length.min(36_000.0) * RATE as f64) as usize), chances: vec![], high: (role == Role::Game).then(Highs::new) };
    let (mut stereo, mut mono, mut shown) = (vec![], vec![], 0.0);
    let mut going = true;
    while going {
        stereo.clear();
        going = next(&mut stereo)?;
        let before = mono.len();
        mono.extend(stereo.chunks_exact(2).map(|f: &[f32]| { let v = (f[0] + f[1]) * 0.5; if v.is_finite() { v } else { 0.0 } }));
        if let Some(h) = &mut s.high { h.push(mono[before..].iter().copied()); }
        if !going { mono.resize(mono.len().next_multiple_of(BLOCK), 0.0); }
        let mut used = 0;
        while let Some(block) = mono.get(used..used + BLOCK).and_then(|b| <&[f32; BLOCK]>::try_from(b).ok()) {
            let mut chunk = [0f32; CHUNK];
            third.run(block, &mut chunk);
            s.chances.push(vad.hear(&mut state, &chunk));
            s.samples.extend(chunk.iter().map(|v| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16));
            used += BLOCK;
        }
        mono.drain(..used);
        let at = (s.samples.len() as f64 / RATE as f64 / length).min(1.0);
        if at - shown >= 0.01 { shown = at; progress(at); }
    }
    Ok(s)
}

/// The track's stretches of speech; a game's own characters are told from its players.
fn pieces(source: &Source, s: Sound, note: &mut dyn FnMut(String)) -> Vec<Piece> {
    let regions = captions::regions(&s.chances, CHUNK as f64 / RATE as f64);
    // The detector hears shapes, not loudness: hiss far under the voice of the same track is nobody, and a model would make words of it.
    let loud: Vec<f32> = s.samples.chunks(CHUNK).map(|c| (c.iter().map(|&v| (v as f32).powi(2)).sum::<f32>() / c.len() as f32).sqrt()).collect();
    let floor = (loud.iter().copied().fold(0.0, f32::max) / 60.0).max(8.0);
    captions::pieces(&regions).into_iter().filter_map(|(from, to)| {
        let at = |t: f64| ((t * RATE as f64).round() as usize).min(s.samples.len());
        let sound = s.samples.get(at(from)..at(to)).filter(|p| p.len() >= RATE / 4)?;
        if !loud.get(at(from) / CHUNK..at(to).div_ceil(CHUNK).min(loud.len())).is_some_and(|l| l.iter().any(|&v| v > floor)) { return None; }
        let mut p = Piece { source: source.key(), log: source.log_name(), start: from, sound: sound.to_vec() };
        if let Some(h) = &s.high && p.seconds() < captions::CHARACTER_SECONDS {
            let share = h.share(from, to);
            let character = captions::is_character(share, p.seconds());
            // What was measured, never what was said.
            note(format!("{} at {from:.1} s for {:.1} s: {:.3} % above 8 kHz: a {}", p.log, p.seconds(), share * 100.0, if character { "character" } else { "player" }));
            if character { p.source = captions::CHARACTERS.into(); p.log = captions::CHARACTERS.into(); }
        }
        Some(p)
    }).collect()
}

/// How much of a 48 kHz track's power is above 8 kHz, frame by frame (2048 samples every 1024).
struct Highs { spectra: Spectra, frames: Vec<(f32, f32)>, held: Vec<f32> }
impl Highs {
    const FRAME: usize = 2048;
    const STEP: usize = 1024;
    fn new() -> Highs {
        let window = (0..Self::FRAME).map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / (Self::FRAME - 1) as f64).cos()) as f32).collect();
        Highs { spectra: Spectra::new(window), frames: vec![], held: vec![] }
    }
    /// The next mono samples.
    fn push(&mut self, x: impl Iterator<Item = f32>) {
        self.held.extend(x);
        let mut at = 0;
        while self.held.len() >= at + Self::FRAME {
            let lanes = ((self.held.len() - at - Self::FRAME) / Self::STEP + 1).min(8);
            self.spectra.run(&self.held[at..], Self::STEP, lanes);
            let from = 8000 * Self::FRAME / 48_000;
            let sum = |bins: &[L], lane: usize| bins.iter().map(|b| b[lane]).sum::<f32>();
            for lane in 0..lanes {
                let high = sum(&self.spectra.power[from..Self::FRAME / 2], lane);
                self.frames.push((sum(&self.spectra.power[..from], lane) + high, high));
            }
            at += lanes * Self::STEP;
        }
        self.held.drain(..at);
    }
    fn share(&self, from: f64, to: f64) -> f64 {
        let step = Self::STEP as f64 / 48_000.0;
        let (first, last) = ((from / step).ceil() as usize, ((to / step) as usize).saturating_sub(1).min(self.frames.len()));
        let (all, high) = self.frames.get(first..last).unwrap_or(&[]).iter().fold((0f64, 0f64), |s, f| (s.0 + f.0 as f64, s.1 + f.1 as f64));
        if all > 0.0 { high / all } else { 0.0 }
    }
}

/// Every piece told its language and written down: Arabic by the Arabic model when it is here, everything else by Whisper, one model at a
/// time. Each piece's lines are said as they come.
pub fn listen(pieces: &[Piece], language: &str, ui: &str, speech: &mut dyn Speech, say: &mut dyn FnMut(Say)) -> Result<(), Failure> {
    let auto = captions::language(language) == captions::AUTO;
    let mut candidates = captions::candidates(language, ui, None);
    let told: Vec<String> = if !auto && candidates.len() == 1 { vec![candidates[0].clone(); pieces.len()] } else {
        let mut chances = Vec::with_capacity(pieces.len());
        for (i, p) in pieces.iter().enumerate() {
            chances.push(speech.languages(&p.sound)?);
            say(Say::Progress { at: FIND + GUESS * (i + 1) as f64 / pieces.len() as f64 });
        }
        if auto { candidates = captions::candidates(language, ui, captions::dominant(pieces.iter().map(Piece::seconds).zip(&chances)).as_deref()); }
        pieces.iter().zip(&chances).map(|(p, c)| {
            let l = captions::likeliest(&candidates, c).to_string();
            let each: Vec<String> = candidates.iter().map(|k| format!("{k} {:.3}", c.get(k).copied().unwrap_or(0.0))).collect();
            say(Say::Note { text: format!("{} at {:.1} s for {:.1} s: {}: {l}", p.log, p.start, p.seconds(), each.join(" ")) });
            l
        }).collect()
    };
    let total = pieces.iter().map(Piece::seconds).sum::<f64>().max(1e-3);
    let (mut done, own) = (0.0, speech.has_arabic());
    for arabic in [false, true] { // Whisper is loaded already when it guessed
        for (p, l) in pieces.iter().zip(&told).filter(|(_, l)| (own && *l == "ar") == arabic) {
            let lines = captions::placed(speech.hear(&p.sound, l, arabic)?, p.start, p.seconds(), &p.source);
            if !lines.is_empty() { say(Say::Lines { lines }); }
            done += p.seconds();
            say(Say::Progress { at: FIND + GUESS + (1.0 - FIND - GUESS) * done / total });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake { arabic: bool, chances: Vec<Chances>, asked: Vec<String>, guesses: usize }
    impl Speech for Fake {
        fn has_arabic(&self) -> bool { self.arabic }
        fn languages(&mut self, _: &[i16]) -> Result<Chances, Failure> { self.guesses += 1; Ok(self.chances[self.guesses - 1].clone()) }
        fn hear(&mut self, p: &[i16], l: &str, arabic: bool) -> Result<Vec<Caption>, Failure> {
            self.asked.push(format!("{}{l}{}", if arabic { "A:" } else { "W:" }, p[0]));
            Ok(vec![Caption { start: 0.5, end: 99.0, text: format!("said {l}"), ..Default::default() }, Caption { end: 1.0, text: "((((((".into(), ..Default::default() }])
        }
    }
    fn heard(language: &str, ui: &str, arabic: bool, chances: &[(&str, f32)]) -> (Vec<Caption>, Fake, f64) {
        let pieces: Vec<Piece> = (0..3).map(|i| Piece { source: "Game".into(), log: "Game".into(), start: i as f64 * 10.0, sound: vec![i as i16; RATE * 2] }).collect();
        let mut f = Fake { arabic, chances: chances.iter().map(|c| Chances::from([(c.0.to_string(), c.1)])).collect(), asked: vec![], guesses: 0 };
        let (mut lines, mut at) = (vec![], 0.0);
        listen(&pieces, language, ui, &mut f, &mut |s| match s {
            Say::Lines { lines: l } => lines.extend(l),
            Say::Progress { at: p } => { assert!(p >= at); at = p; }
            _ => {}
        }).unwrap();
        (lines, f, at)
    }
    #[test]
    fn each_piece_goes_to_the_model_of_its_language() {
        let mixed = [("ar", 0.9), ("en", 0.8), ("ar", 0.7)];
        let (lines, f, at) = heard("ar", "en", true, &mixed);
        assert_eq!(f.asked.join(" "), "W:en1 A:ar0 A:ar2");
        assert!(lines.len() == 3 && (at - 1.0).abs() < 1e-9);
        assert_eq!((lines[0].start, lines[0].end, lines[0].source.as_deref()), (10.5, 12.0, Some("Game")));
        assert_eq!(heard("auto", "ar", false, &mixed).1.asked.join(" "), "W:ar0 W:en1 W:ar2");
        let (_, f, _) = heard("en", "ar", true, &mixed);
        assert_eq!((f.guesses, f.asked.join(" ").as_str()), (0, "W:en0 W:en1 W:en2"));
        assert_eq!(heard("auto", "en", false, &[("fr", 0.9), ("fr", 0.9), ("is", 0.6)]).1.asked.join(" "), "W:fr0 W:fr1 W:en2");
    }
    #[test]
    fn a_track_is_read_and_its_speech_found() {
        let wav = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../voice/tests/fixtures/chat_v1_1.wav")).unwrap();
        let mut stereo = wav[44..].chunks_exact(2).flat_map(|b| [i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0; 6]).collect::<Vec<f32>>().into_iter();
        let source = Source { track: 0, role: Role::Microphone, label: "Microphone".into(), on: true };
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models");
        let mut steps = vec![];
        let mut next = |out: &mut Vec<f32>| { out.extend(stereo.by_ref().take(1920)); Ok(stereo.len() > 0) };
        let s = take(&mut next, 5.16, source.role, &models, &mut |p| steps.push(p)).unwrap();
        assert!((s.samples.len() as i32 - 82_560).abs() < 1200, "{}", s.samples.len());
        assert!(steps.len() > 20 && steps.is_sorted() && *steps.last().unwrap() > 0.95);
        let mut notes = vec![];
        let p = pieces(&source, s, &mut |n| notes.push(n));
        assert!(p.len() == 1 && p[0].start < 0.5 && p[0].seconds() > 4.0, "{} {}", p[0].start, p[0].seconds());
        assert!(p[0].source == "Microphone" && notes.is_empty() && p[0].sound.iter().any(|v| v.unsigned_abs() > 2000));
    }
    #[test]
    fn players_voice_chat_has_nothing_above_8_khz() {
        let tone = |hz: f64, amp: f64| (0..96_000).map(move |i| (amp * (std::f64::consts::TAU * hz * i as f64 / 48_000.0).sin()) as f32);
        let share = |x: Vec<f32>| {
            let mut h = Highs::new();
            for part in x.chunks(960) { h.push(part.iter().copied()); }
            assert!(h.frames.len() >= 85, "{}", h.frames.len());
            h.share(0.2, 1.8)
        };
        assert!(share(tone(1000.0, 0.3).collect()) < 0.001);
        let full = share(tone(1000.0, 0.3).zip(tone(12_000.0, 0.3)).map(|(a, b)| a + b).collect());
        assert!((full - 0.5).abs() < 0.01, "{full}");
        assert_eq!(share(vec![0.0; 96_000]), 0.0);
    }
}
