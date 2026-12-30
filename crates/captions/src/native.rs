//! CrispASR 0.8.55's C functions (built on whisper.cpp): Whisper through whisper.cpp's own, the Arabic model through a session. Sizes and
//! offsets are of that version's crispasr.h and crispasr_session.h: to be checked again should it ever change.
use crate::Failure;
use rune_core::captions::{self, Caption, Chances, Word};
use rune_core::warn;
use rune_win::wide;
use std::ffi::{CStr, CString, c_char, c_float, c_int, c_void};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{PCSTR, PCWSTR};

/// whisper_context_params: use_gpu at 0, gpu_device at 4.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct ContextParams([u8; 48]);
/// whisper_full_params: whisper.cpp 1.9.5's 304 bytes, then CrispASR's alt_n and grammar_strict.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct FullParams([u8; 312]);
impl FullParams {
    fn set<const N: usize>(&mut self, at: usize, v: [u8; N]) { self.0[at..at + N].copy_from_slice(&v); }
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Token { id: i32, tid: i32, p: f32, plog: f32, pt: f32, ptsum: f32, t0: i64, t1: i64, dtw: i64, vlen: f32 }
/// crispasr_open_params_v1.
#[repr(C)]
#[derive(Default)]
struct OpenParams { version: i32, threads: i32, gpu: i32, verbosity: i32, flash: i32, layers: i32, reserved: [i32; 6] }
const _: () = assert!(size_of::<ContextParams>() == 48 && size_of::<FullParams>() == 312 && size_of::<Token>() == 56 && size_of::<OpenParams>() == 48);

type Ctx = *mut c_void;
macro_rules! functions {
    ($($n:ident = $s:literal : fn($($t:ty),*) $(-> $r:ty)?;)*) => {
        #[derive(Clone, Copy)]
        struct Functions { $($n: unsafe extern "C" fn($($t),*) $(-> $r)?,)* }
        impl Functions {
            fn of(library: HMODULE) -> Option<Functions> {
                // SAFETY: the types are the header's for these names.
                unsafe { Some(Functions { $($n: std::mem::transmute(GetProcAddress(library, PCSTR(concat!($s, "\0").as_ptr()))?),)* }) }
            }
        }
    };
}
functions! {
    context_defaults = "whisper_context_default_params": fn() -> ContextParams;
    full_defaults = "whisper_full_default_params": fn(c_int) -> FullParams;
    open = "whisper_init_from_file_with_params": fn(*const c_char, ContextParams) -> Ctx;
    full = "whisper_full": fn(Ctx, FullParams, *const c_float, c_int) -> c_int;
    lines = "whisper_full_n_segments": fn(Ctx) -> c_int;
    line_t0 = "whisper_full_get_segment_t0": fn(Ctx, c_int) -> i64;
    line_t1 = "whisper_full_get_segment_t1": fn(Ctx, c_int) -> i64;
    line_text = "whisper_full_get_segment_text": fn(Ctx, c_int) -> *const c_char;
    no_speech = "whisper_full_get_segment_no_speech_prob": fn(Ctx, c_int) -> c_float;
    tokens = "whisper_full_n_tokens": fn(Ctx, c_int) -> c_int;
    token_text = "whisper_full_get_token_text": fn(Ctx, c_int, c_int) -> *const c_char;
    token = "whisper_full_get_token_data": fn(Ctx, c_int, c_int) -> Token;
    end_token = "whisper_token_eot": fn(Ctx) -> c_int;
    free = "whisper_free": fn(Ctx);
    mel = "whisper_pcm_to_mel": fn(Ctx, *const c_float, c_int, c_int) -> c_int;
    detect = "whisper_lang_auto_detect": fn(Ctx, c_int, c_int, *mut c_float) -> c_int;
    last_language = "whisper_lang_max_id": fn() -> c_int;
    language = "whisper_lang_str": fn(c_int) -> *const c_char;
    log = "whisper_log_set": fn(Option<unsafe extern "C" fn(c_int, *const c_char, *mut c_void)>, *mut c_void);
    session = "crispasr_session_open_with_params": fn(*const c_char, *const c_char, *const OpenParams) -> Ctx;
    session_close = "crispasr_session_close": fn(Ctx);
    session_most = "crispasr_session_set_max_new_tokens_per_second": fn(Ctx, c_float, c_int) -> c_int;
    session_hear = "crispasr_session_transcribe_lang": fn(Ctx, *const c_float, c_int, *const c_char) -> Ctx;
    result_free = "crispasr_session_result_free": fn(Ctx);
    result_lines = "crispasr_session_result_n_segments": fn(Ctx) -> c_int;
    result_text = "crispasr_session_result_segment_text": fn(Ctx, c_int) -> *const c_char;
    result_t0 = "crispasr_session_result_segment_t0": fn(Ctx, c_int) -> i64;
    result_t1 = "crispasr_session_result_segment_t1": fn(Ctx, c_int) -> i64;
    result_words = "crispasr_session_result_n_words": fn(Ctx, c_int) -> c_int;
    word_text = "crispasr_session_result_word_text": fn(Ctx, c_int, c_int) -> *const c_char;
    word_t0 = "crispasr_session_result_word_t0": fn(Ctx, c_int, c_int) -> i64;
    word_t1 = "crispasr_session_result_word_t1": fn(Ctx, c_int, c_int) -> i64;
}
unsafe extern "C" fn quiet(_: c_int, _: *const c_char, _: *mut c_void) {}

/// The loaded engine with at most one model in it.
pub struct Crisp { f: Functions, whisper_file: PathBuf, arabic_file: Option<PathBuf>, whisper: Ctx, arabic: Ctx, codes: Vec<String>, gpu: bool, threads: i32 }

fn bytes(p: *const c_char) -> Vec<u8> { if p.is_null() { vec![] } else { unsafe { CStr::from_ptr(p) }.to_bytes().to_vec() } }
fn text(p: *const c_char) -> String { String::from_utf8_lossy(&bytes(p)).trim().to_string() }
/// Hundredths of a second as seconds.
fn seconds(t: i64) -> f64 { t as f64 / 100.0 }
/// The library takes paths as UTF-8.
fn path(p: &Path) -> CString { CString::new(p.to_string_lossy().into_owned()).unwrap_or_default() }
/// A piece as the library takes it, with quiet added up to `least` samples.
fn floats(piece: &[i16], least: usize) -> Vec<f32> {
    let mut v: Vec<f32> = piece.iter().map(|s| *s as f32 / 32767.0).collect();
    if v.len() < least { v.resize(least, 0.0); }
    v
}

impl Crisp {
    pub fn load(folder: &Path, whisper_file: PathBuf, arabic_file: Option<PathBuf>) -> Result<Crisp, Failure> {
        let file = folder.join("crispasr.dll");
        if !file.is_file() || !whisper_file.is_file() { return Err(Failure::files("the engine or its model is not here")); }
        // The ggml libraries come from beside it, everything else from Windows: never from the folder the program was started in, nor PATH.
        let library = unsafe { LoadLibraryExW(PCWSTR(wide(&file).as_ptr()), None, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map_err(|e| Failure::driver(format!("the engine did not load (it needs a graphics driver with Vulkan): {}", e.code())))?;
        let f = Functions::of(library).ok_or_else(|| Failure::files("the engine is another version"))?;
        // What it would write goes to the same place as our lines to the window.
        unsafe { (f.log)(Some(quiet), std::ptr::null_mut()); }
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get() as i32 / 2).clamp(1, 8);
        // Set to 1, the graphics card is left alone.
        let gpu = std::env::var("RUNE_CAPTIONS_CPU").as_deref() != Ok("1");
        Ok(Crisp { f, whisper_file, arabic_file, whisper: std::ptr::null_mut(), arabic: std::ptr::null_mut(), codes: vec![], gpu, threads })
    }

    /// Whisper, loaded when it is first needed; the Arabic model makes room for it and the other way round.
    fn whisper(&mut self) -> Result<Ctx, Failure> {
        if !self.whisper.is_null() { return Ok(self.whisper); }
        self.let_go();
        let file = path(&self.whisper_file);
        for gpu in if self.gpu { &[true, false][..] } else { &[false] } {
            unsafe {
                let mut p = (self.f.context_defaults)();
                p.0[0] = *gpu as u8;
                self.whisper = (self.f.open)(file.as_ptr(), p);
            }
            if !self.whisper.is_null() { return Ok(self.whisper); }
            if *gpu { warn!("captions: Whisper did not load on the graphics card; trying the processor"); }
        }
        Err(Failure::files("Whisper's model did not load"))
    }
    fn arabic(&mut self) -> Result<Ctx, Failure> {
        if !self.arabic.is_null() { return Ok(self.arabic); }
        self.let_go();
        let Some(file) = &self.arabic_file else { return Err(Failure::files("the Arabic model is not here")) };
        let file = path(file);
        for gpu in if self.gpu { &[true, false][..] } else { &[false] } {
            let p = OpenParams { version: 2, threads: self.threads, gpu: *gpu as i32, flash: *gpu as i32, layers: if *gpu { -1 } else { 0 }, ..Default::default() };
            self.arabic = unsafe { (self.f.session)(file.as_ptr(), c"cohere".as_ptr(), &p) };
            if !self.arabic.is_null() {
                unsafe { (self.f.session_most)(self.arabic, captions::TOKENS_PER_SECOND, captions::MIN_TOKENS); }
                return Ok(self.arabic);
            }
            if *gpu { warn!("captions: the Arabic model did not load on the graphics card; trying the processor"); }
        }
        Err(Failure::files("the Arabic model did not load"))
    }
    fn let_go(&mut self) {
        unsafe {
            if !self.whisper.is_null() { (self.f.free)(self.whisper); }
            if !self.arabic.is_null() { (self.f.session_close)(self.arabic); }
        }
        (self.whisper, self.arabic) = (std::ptr::null_mut(), std::ptr::null_mut());
    }
}

impl crate::worker::Speech for Crisp {
    fn has_arabic(&self) -> bool { self.arabic_file.is_some() }

    fn languages(&mut self, piece: &[i16]) -> Result<Chances, Failure> {
        let ctx = self.whisper()?;
        let f = self.f;
        unsafe {
            if self.codes.is_empty() { self.codes = (0..=(f.last_language)()).map(|i| text((f.language)(i))).collect(); }
            let mut each = vec![0f32; self.codes.len()];
            // It guesses from a second of sound at least.
            let sound = floats(piece, 16_000);
            let heard = (f.mel)(ctx, sound.as_ptr(), sound.len() as i32, self.threads) == 0 && (f.detect)(ctx, 0, self.threads, each.as_mut_ptr()) >= 0;
            Ok(if heard { self.codes.iter().cloned().zip(each).collect() } else { Chances::new() })
        }
    }

    fn hear(&mut self, piece: &[i16], language: &str, arabic: bool) -> Result<Vec<Caption>, Failure> {
        let code = CString::new(language).unwrap_or_default();
        if arabic { return self.hear_arabic(piece, &code); }
        let ctx = self.whisper()?;
        let f = self.f;
        // Whisper's shortest sound is a second.
        let sound = floats(piece, 17_600);
        unsafe {
            // Beam search: a few candidate lines weighed together, not the first that comes.
            let mut p = (f.full_defaults)(1);
            p.set(4, self.threads.to_le_bytes());
            p.set(24, [0; 4]); // prints nothing
            p.set(28, [1]); // a time for each word
            p.set(40, (2 * captions::MAX_LINE as i32).to_le_bytes()); // the longest line, in bytes: an Arabic letter is two
            p.set(44, [1]); // lines break between words
            p.set(104, (code.as_ptr() as u64).to_le_bytes());
            p.set(112, [0]); // the language is told, not only guessed
            p.set(114, [1]); // no "[Music]"
            let r = (f.full)(ctx, p, sound.as_ptr(), sound.len() as i32);
            if r != 0 { return Err(Failure::other(format!("listening failed ({r})"))); }
            let end = (f.end_token)(ctx);
            Ok((0..(f.lines)(ctx)).filter(|i| (f.no_speech)(ctx, *i) < captions::NO_SPEECH).map(|i| {
                let tokens = (0..(f.tokens)(ctx, i)).filter_map(|k| {
                    let t = (f.token)(ctx, i, k);
                    (t.id < end).then(|| (bytes((f.token_text)(ctx, i, k)), seconds(t.t0), seconds(t.t1)))
                });
                Caption { start: seconds((f.line_t0)(ctx, i)), end: seconds((f.line_t1)(ctx, i)), text: text((f.line_text)(ctx, i)), words: captions::join(tokens), source: None }
            }).collect())
        }
    }
}
impl Crisp {
    fn hear_arabic(&mut self, piece: &[i16], code: &CStr) -> Result<Vec<Caption>, Failure> {
        let session = self.arabic()?;
        let f = self.f;
        let sound = floats(piece, 0);
        unsafe {
            let r = (f.session_hear)(session, sound.as_ptr(), sound.len() as i32, code.as_ptr());
            if r.is_null() { return Ok(vec![]); } // nothing it could write
            let lines = (0..(f.result_lines)(r)).map(|i| {
                let words = (0..(f.result_words)(r, i)).filter_map(|w| {
                    let text = text((f.word_text)(r, i, w));
                    let start = seconds((f.word_t0)(r, i, w));
                    (!text.is_empty()).then(|| Word { start, end: seconds((f.word_t1)(r, i, w)).max(start), text })
                }).collect();
                Caption { start: seconds((f.result_t0)(r, i)), end: seconds((f.result_t1)(r, i)), text: text((f.result_text)(r, i)), words, source: None }
            }).collect();
            (f.result_free)(r);
            Ok(lines)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::Speech;
    /// With the real engine and models on a PC: RUNE_TEST_ENGINE its folder, RUNE_TEST_WHISPER and RUNE_TEST_ARABIC the model files.
    #[test]
    #[ignore = "needs the downloaded engine (22 MB) and models (3 GB)"]
    fn the_engine_hears() {
        let var = |n| std::env::var_os(n).map(PathBuf::from);
        let (Some(folder), Some(whisper)) = (var("RUNE_TEST_ENGINE"), var("RUNE_TEST_WHISPER")) else { panic!("RUNE_TEST_ENGINE and RUNE_TEST_WHISPER are not set") };
        let arabic = var("RUNE_TEST_ARABIC");
        let mut e = Crisp::load(&folder, whisper, arabic).unwrap();
        let piece = |n: &str| -> Vec<i16> {
            let b = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../voice/tests/fixtures").join(n)).unwrap();
            b[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
        };
        let (en, ar) = (piece("chat_v1_1.wav"), piece("pos_ar_v2_r1.wav"));
        let chances = e.languages(&en).unwrap();
        assert!(chances.len() > 50 && captions::dominant([(1.0, &chances)]).as_deref() == Some("en"), "{chances:?}");
        for (p, l, a) in [(&en, "en", false), (&ar, "ar", e.has_arabic()), (&en, "en", false)] {
            let lines = e.hear(p, l, a).unwrap();
            eprintln!("{lines:?}");
            assert!(!lines.is_empty() && lines.iter().all(|c| !c.text.is_empty() && !c.words.is_empty() && c.end >= c.start && c.words[0].start >= 0.0));
        }
        e.let_go();
    }
}
