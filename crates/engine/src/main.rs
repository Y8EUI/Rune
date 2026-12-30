//! RuneRecorder.exe: the recorder. It waits by the clock and works only while something is recorded.
#![windows_subsystem = "windows"]
mod app;
mod art;
mod black;
mod camera;
mod capture;
mod chime;
mod cost;
mod displays;
#[cfg(debug_assertions)]
mod fake;
mod games;
mod hotkeys;
mod lag;
mod pads;
mod paint;
mod perf;
mod pipeline;
mod preview;
mod record;
mod recover;
mod replay;
mod selftest;
mod server;
mod shot;
mod sound;
mod store;
mod tips;
mod toast;
mod trail;
mod tray;
mod video;

use rune_core::ipc::Request;
use rune_core::settings::Settings;
use rune_core::{info, text};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;

/// A debug run with made-up picture and sound (RUNE_FAKE=1).
#[cfg(debug_assertions)]
fn fake() -> bool { static F: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *F.get_or_init(|| std::env::var_os("RUNE_FAKE").is_some()) }
#[cfg(not(debug_assertions))]
const fn fake() -> bool { false }

/// What can be asked of a running Rune from a command line (a Stream Deck, a macro).
const ASKS: [(&str, &str); 11] = [("--save", "save"), ("--quick", "quick"), ("--toggle", "toggle"), ("--record", "record"), ("--pause", "pauseRecord"), ("--screenshot", "screenshot"),
    ("--mark", "mark"), ("--delete-last", "deleteLast"), ("--length1", "length1"), ("--length2", "length2"), ("--length3", "length3")];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    // The setup asks before it puts this version in the place of the one before. It changes nothing.
    if has("--check") { std::process::exit(!["models/phrase.bin", "sounds/success.wav", "lang/ar.json"].iter().all(|f| rune_core::paths::asset(f).is_file()) as i32); }
    rune_win::start("engine");
    unsafe { let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
    let (mut settings, mut first_run) = Settings::load(&rune_win::locale());
    // The setup's box.
    for (arg, on) in [("--autostart-on", true), ("--autostart-off", false)] { if has(arg) && settings.general.start_with_windows != on { (settings.general.start_with_windows, first_run) = (on, true); } }
    text::set_language(&settings.general.language);
    if let Some(i) = args.iter().position(|a| a == "--self-test") { std::process::exit(selftest::run(settings, &args[i + 1..])); }

    // The engine this one takes the place of ends first.
    if let Some(pid) = args.iter().position(|a| a == "--after").and_then(|i| args.get(i + 1)).and_then(|p| p.parse().ok()) { wait_for(pid, 30_000); }
    let asks: Vec<String> = ASKS.iter().filter(|a| has(a.0)).map(|a| a.1.to_string()).collect();
    let mut lock = None;
    for _ in 0..if has("--after") { 50 } else { 1 } {
        lock = rune_win::OnlyOne::take(rune_core::info::ENGINE_MUTEX);
        if lock.is_some() { break; }
        std::thread::sleep(Duration::from_millis(100));
    }
    let Some(lock) = lock else {
        // For scripts: what the running one does now, as JSON.
        if has("--status") { if let Some(rune_core::ipc::Reply::Status(s)) = rune_win::pipe::ask(&Request::Status) { println!("{}", serde_json::to_string_pretty(&s).unwrap_or_default()); } return; }
        let one = |r| { rune_win::pipe::ask(&r); };
        if has("--exit") {
            // Back only when it is gone: whoever asked (the installer) wants its files, and a recording is finished first.
            let running = rune_win::pipe::ask(&Request::Status);
            one(Request::Exit);
            if let Some(rune_core::ipc::Reply::Status(s)) = running { wait_for(s.pid, 180_000); }
        } else if has("--restart") { one(Request::Restart); } else if has("--apply") { one(Request::Apply); }
        else if !asks.is_empty() { for id in asks { one(Request::Action { id }); } }
        else if !has("--background") { let _ = rune_win::spawn_beside(rune_core::info::UI_EXE, &[]); }
        return;
    };
    if has("--exit") || has("--restart") || has("--status") { return; }
    info!("Rune {} started{}", rune_core::info::VERSION, if has("--crashed") { " after a crash" } else { "" });
    // Written when it is new or changed just now.
    if first_run { let _ = settings.save(); }
    guard(has("--crashed"));
    rune_win::com(false);
    if !has("--background") { let _ = rune_win::spawn_beside(rune_core::info::UI_EXE, &[]); }
    // A first recording asked for by a crashed one's successor is no toggle: it only starts.
    let record = has("--crashed") && has("--record");
    let first = if record { vec![] } else { asks };
    let again = app::run(settings, first, has("--paused"), record, has("--crashed"));
    drop(lock);
    info!("Rune ended");
    if let Some(paused) = again { start_again(if paused { &["--paused"] } else { &[] }); }
    // What a driver's own threads do at an exit is not waited for.
    std::process::exit(0);
}

fn wait_for(pid: u32, ms: u32) {
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) { WaitForSingleObject(h, ms); let _ = CloseHandle(h); }
    }
}
fn start_again(more: &[&str]) {
    let Ok(exe) = std::env::current_exe() else { return };
    let _ = std::process::Command::new(exe).args(["--background", "--after", &std::process::id().to_string()]).args(more).spawn();
}

/// A crash starts Rune once more, when it had run for a minute and was not started by a crash a moment ago itself.
fn guard(crashed: bool) {
    static BORN: std::sync::OnceLock<(i64, bool)> = std::sync::OnceLock::new();
    static ONCE: std::sync::Once = std::sync::Once::new();
    BORN.get_or_init(|| (rune_win::now(), crashed));
    fn again() {
        ONCE.call_once(|| {
            let Some((born, crashed)) = BORN.get() else { return };
            let ran = (rune_win::now() - born) / rune_core::packet::SECOND;
            if ran < if *crashed { 600 } else { 60 } { return; }
            start_again(if app::RECORDING.load(Relaxed) { &["--crashed", "--record"] } else { &["--crashed"] });
        });
    }
    unsafe extern "system" fn fault(p: *const *const rune_win::crash::Fault) -> i32 {
        unsafe { rune_win::crash::tell(p); }
        again();
        0
    }
    let log = std::panic::take_hook();
    // A panic ends the program in a release build; in a development build only its thread.
    std::panic::set_hook(Box::new(move |p| { log(p); if cfg!(panic = "abort") { again(); } }));
    rune_win::crash::on_fault(fault);
}
