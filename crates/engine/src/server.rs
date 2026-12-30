//! The pipe the window (and `RuneRecorder.exe --save` and its like) speaks to: its thread sleeps in Windows between two asks.
use crate::app::{Bus, Event};
use crate::{camera, capture, displays, games, sound};
use rune_core::ipc::*;
use rune_core::warn;
use std::sync::{Mutex, mpsc};
use std::time::Duration;

pub fn start(bus: Bus) {
    let run = move || {
        rune_win::com(true);
        loop {
            let done = rune_win::pipe::serve(|r| Some(answer(&bus, r)));
            if let Err(e) = done { warn!("pipe: {e}"); }
            std::thread::sleep(Duration::from_secs(2));
        }
    };
    if let Err(e) = std::thread::Builder::new().name("Pipe".into()).stack_size(256 << 10).spawn(run) { warn!("pipe: no thread: {e}"); }
}
static HANGS: Mutex<bool> = Mutex::new(false);
fn answer(bus: &Bus, r: Request) -> Reply {
    if matches!(r, Request::Caps) { return Reply::Caps(Box::new(caps())); }
    let (to, from) = mpsc::channel();
    bus.send(Event::Ask(r, to));
    from.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| {
        // Written down once each time: what the log says before it is what it hangs in.
        if !std::mem::replace(&mut *HANGS.lock().unwrap_or_else(|e| e.into_inner()), true) { warn!("the recorder's main thread does not answer for 5 s"); }
        Reply::Error { text: "busy".into() }
    })
}

/// What this PC has, looked up when asked.
fn caps() -> Caps {
    let screens = displays::all();
    let (encoders, gpu) = encoders(screens.iter().find(|s| s.primary).map_or("", |s| &s.device));
    let (default_speaker, default_mic, hands_free) = sound::devices::defaults();
    Caps {
        monitors: screens.into_iter().map(|s| { let (width, height) = s.shown(); Monitor { id: s.id, name: s.name, width, height, hz: s.hz, primary: s.primary, hdr: s.hdr } }).collect(),
        windows: games::windows().into_iter().map(|a| Named { id: format!("{}:{}:{}.exe", a.title.replace(':', "#3A"), a.class.replace(':', "#3A"), a.exe), name: if a.title.is_empty() { a.exe } else { a.title } }).collect(),
        mics: sound::devices::list(false), speakers: sound::devices::list(true), cameras: camera::list(), default_speaker, default_mic, hands_free, encoders, gpu, audio_apps: playing(), open_apps: open(),
    }
}
/// The card's formats. Asked of the driver once a run: it takes a device.
fn encoders(device: &str) -> (Vec<String>, String) {
    static KNOWN: Mutex<Option<(Vec<String>, String)>> = Mutex::new(None);
    let mut k = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = &*k { return k.clone(); }
    if rune_media::startup().is_err() { return Default::default(); }
    let found = rune_media::Gpu::new(capture::card_for(device).0.as_ref()).map(|g| (rune_media::encoders(&g).into_iter().map(|c| format!("{c:?}").to_lowercase()).collect(), g.name.clone()));
    rune_media::shutdown();
    match found { Ok(f) => k.insert(f).clone(), Err(e) => { warn!("card: {e}"); Default::default() } }
}
/// The programs with a window, by the names people know them by.
fn open() -> Vec<Named> {
    const SHELL: [&str; 11] = ["explorer", "ApplicationFrameHost", "TextInputHost", "ShellExperienceHost", "StartMenuExperienceHost", "SearchHost", "SearchApp", "LockApp", "ShellHost", "Widgets", "SystemSettings"];
    let mut v: Vec<Named> = vec![];
    for a in games::windows() {
        if SHELL.iter().any(|s| s.eq_ignore_ascii_case(&a.exe)) || v.iter().any(|n| n.id.eq_ignore_ascii_case(&a.exe)) { continue; }
        let name = a.path.as_deref().and_then(games::product).unwrap_or_else(|| a.exe.clone());
        v.push(Named { id: a.exe, name });
    }
    v
}
/// The programs with sound now, each once.
fn playing() -> Vec<Named> {
    let Ok(e) = sound::devices::enumerator() else { return vec![] };
    let pids = sound::devices::players(&e, &[]).all;
    let mut v: Vec<Named> = vec![];
    for (pid, _, name) in rune_win::fore::processes() {
        if !pids.contains(&pid) || name.eq_ignore_ascii_case("RuneRecorder") || name.eq_ignore_ascii_case("RuneStudio") || v.iter().any(|n| n.id.eq_ignore_ascii_case(&name)) { continue; }
        v.push(Named { id: name.clone(), name });
    }
    v.sort_by_key(|n| n.name.to_lowercase());
    v
}
