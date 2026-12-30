//! RuneStudio.exe: the window. It exists only while it is open; the recorder is a program of its own.
#![windows_subsystem = "windows"]
mod clips;
#[cfg(debug_assertions)]
mod demo;
mod editor;
mod engine_link;
mod entrance;
mod instance;
mod live;
mod pages;
mod picture;
mod playback;
mod player;
mod scene;
mod share;
mod shell;
mod welcome;

use rune_core::settings::Settings;
use rune_core::{info, text, warn};
use rune_uikit::{Theme, WindowOptions, run_with};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The hidden modes: this program started by itself, by the recorder or by the uninstaller. No window.
    match args.first().map(String::as_str) {
        Some(rune_gaming::steam::HELPER_FLAG) => std::process::exit(rune_gaming::steam::helper_main(&args[1..])),
        Some(rune_captions::WORKER) => { rune_win::start("captions"); std::process::exit(rune_captions::worker()) }
        Some("--check") => std::process::exit(!starts() as i32),
        Some("--look-for-update") => { rune_win::start("studio"); rune_share::update::look(); return; }
        Some("--uninstall-cleanup") => { rune_win::start("studio"); return clean_up(); }
        #[cfg(debug_assertions)]
        Some("--render") => { rune_win::start("render"); std::process::exit(demo::render(&args[1..])) }
        _ => {}
    }
    let Some(lock) = rune_win::OnlyOne::take(info::UI_MUTEX) else {
        if !instance::hand_over(&args) { warn!("the open window does not answer"); }
        return;
    };
    rune_win::start("studio");
    let (settings, first_run) = Settings::load(&rune_win::locale());
    text::set_language(&settings.general.language);
    // The recorder may have been first and written the file already: no window was ever open then.
    let memory = shell::Memory::load();
    let first_run = first_run || (memory.is_none() && !rune_core::paths::local().join("welcomed").exists());
    let asked = shell::Args::parse(&args);
    let page = asked.page.unwrap_or(shell::PageId::Status);
    let options = WindowOptions {
        title: shell::TITLE.into(), size: (1120.0, 740.0), min_size: (720.0, 520.0), placement: memory.map(|m| m.placement), theme: Theme::from(&settings.appearance), icon: 1, ..Default::default()
    };
    let open = run_with(options, |ui| { let ctx = shell::Ctx::new(settings, first_run, ui.waker(), false); shell::Shell::new(ui, ctx, asked, page) });
    if let Err(e) = &open { warn!("no window: {e}"); }
    drop(lock);
    // What a driver's own threads do at an exit is not waited for.
    std::process::exit(open.is_err() as i32);
}

/// The setup asks before it puts this version in the place of the one before: whether it starts here at all. It changes nothing.
fn starts() -> bool {
    let whole = ["uifonts/Alexandria-Regular.ttf", "lang/ar.json", "sounds/success.wav"].iter().all(|f| rune_core::paths::asset(f).is_file());
    whole && rune_uikit::Stage::new(200.0, 100.0, 1.0, Theme::own()).is_ok()
}

/// Uninstall: what Rune changed outside its own folders goes back (looks an earlier version put beside games, a screen's colours), and its
/// working files go: the captions engine, the sites' sign-ins, pictures. Settings, drafts and Smart Save's phrases stay.
fn clean_up() {
    use rune_core::paths;
    if paths::settings_file().exists() { rune_gaming::leftovers::clean(&rune_gaming::leftovers::programs(&Settings::load(&rune_win::locale()).0.more)); }
    if paths::local().join("colours-restore.txt").exists() {
        // Starting puts back what an earlier run left; it ends with everything restored.
        drop(rune_gaming::vibrance::Vibrance::start(|_| {}));
    }
    for d in ["captions", "WebView", "replay", "Share", "Shaders", "Waves", "steam-icons", "steam-shots", "thumbs", "updates"] {
        let d = paths::local().join(d);
        if d.is_dir() && let Err(e) = std::fs::remove_dir_all(&d) { warn!("clean up: {}: {e}", d.display()); }
    }
    // A replay a crash left on another drive; one of another account's that runs stays.
    for d in 'A'..='Z' {
        let d = std::path::PathBuf::from(format!("{d}:\\.rune"));
        for f in std::fs::read_dir(&d).into_iter().flatten().flatten() { if rune_core::library::unused(&f.path()) { let _ = std::fs::remove_file(f.path()); } }
        let _ = std::fs::remove_dir(&d);
    }
    let _ = std::fs::remove_file(paths::local().join("signed-in.txt"));
}
