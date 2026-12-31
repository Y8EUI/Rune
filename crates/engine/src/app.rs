//! The engine's main thread: one hidden window that sleeps until Windows, the window of Rune or a thread of ours has
//! something to say, and decides what runs.
use crate::games::{self, Games};
use crate::hotkeys::{self, Hotkeys};
use crate::pipeline::{self, Hooks, Pipeline, Want};
use crate::record::Done;
use crate::replay::{Job, Saved};
use crate::sound::Sound;
use crate::toast::{self, Icon};
use crate::tray::{self, Item, Tray};
use crate::{chime, displays, lag, perf, shot, tips, trail};
use rune_core::ipc::*;
use rune_core::library::{self, Kind};
use rune_core::marks::{Marks, PathList};
use rune_core::mp4::FileMeta;
use rune_core::names::{self, Stamp};
use rune_core::packet::{SECOND, Ticks};
use rune_core::settings::{CaptureMode, Settings};
use rune_core::{info, text, warn};
use rune_gaming::trophies::{self, Card, Watcher};
use rune_gaming::vibrance::Vibrance;
use rune_voice::{Action, VoiceTrigger};
use rune_win::{cloud, now};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, mpsc};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const WAKE: u32 = WM_APP;
const BAR: u32 = WM_APP + 2;
/// Every few seconds while something records; the next look at the window in front; soon again; the monitor's end; keys on again.
const TICK: usize = 1;
const FRONT: usize = 2;
const SOON: usize = 3;
const LISTEN: usize = 4;
const TYPED: usize = 5;
const FLASH: usize = 6;
const TROPHY: usize = 7;
const TROPHY_CLIP: usize = 8;
/// Events that came while the app was at work inside a call.
const DRAIN: usize = 9;
/// The next look for a newer Rune.
const UPDATE: usize = 11;
const UPDATE_MS: u32 = 6 * 3600 * 1000;
/// The PC has been locked for a while.
const LOCKED: usize = 10;
/// The other screens are looked after.
const SIDES: usize = 12;
/// A lock shorter than this keeps the replay, as leaving a game for as long does.
const LOCK_MS: u32 = 15_000;
const TICK_MS: u32 = 5000;
/// A recording stops with this much left on its disk; below the second the user is told.
const FULL: u64 = 1 << 30;
const LOW: u64 = 10 << 30;

/// What threads tell the main one.
pub enum Event {
    Built(u32, Result<Box<Pipeline>, String>),
    Closed(u32),
    /// A session ended by itself.
    Lost(u32, String),
    Saved(Result<Saved, String>, String, bool),
    /// The last run's replay, which ended without closing it, was looked at.
    Recovered(Option<(Saved, String)>),
    Tip(Tip),
    Recorded(Done),
    /// Of another screen than the main one (`Side`), by its id: its session, its end, its clip, its recording.
    Side(u32, String, Result<Box<Pipeline>, String>),
    SideLost(u32, String, String),
    SideSaved(Result<Saved, String>, String),
    SideRecorded(String, Done),
    Shot(Result<PathBuf, String>, String, bool),
    Action(String),
    Heard(Action, Ticks),
    Trophy(Card),
    /// The recording's colours changed.
    Colours(f64),
    Ask(Request, mpsc::Sender<Reply>),
}
/// Said once, when no game is in front.
pub enum Tip { Recorder(tips::Recorder), Update(String) }
/// Hands events to the main thread from any other.
#[derive(Clone)]
pub struct Bus { to: mpsc::Sender<Event>, window: isize }
impl Bus {
    pub fn send(&self, e: Event) { if self.to.send(e).is_ok() { unsafe { let _ = PostMessageW(Some(HWND(self.window as _)), WAKE, WPARAM(0), LPARAM(0)); } } }
}

/// The session of recording there is. The number tells a late answer from the one waited for.
enum Engine { Off, Busy, On(Box<Pipeline>) }
/// Another screen recorded beside the main one (`Capture::every_screen`): a session with a picture of its own and the main one's sound.
struct Side { id: String, folder: String, state: SideState, /** Built then. */ since: Ticks, failures: u32, /** Its part of the recording under way was begun. */ records: bool }
enum SideState { Busy, On(Box<Pipeline>), /** Tried again then. */ Off(Ticks, String) }
impl Side { fn on(&self) -> Option<&Pipeline> { match &self.state { SideState::On(p) => Some(p), _ => None } } }

/// Set while a recording runs: a crash starts Rune again with one.
pub static RECORDING: AtomicBool = AtomicBool::new(false);

struct App {
    window: HWND, bus: Bus, events: mpsc::Receiver<Event>, settings: Settings, engine: Engine, number: u32,
    games: Games, looks: u32, hotkeys: Hotkeys, tray: Tray, voice: Arc<VoiceTrigger>, vibrance: Option<Vibrance>, colours: bool, trophies: Option<Watcher>, cards: trophies::Queue,
    /// The replay stopped by the user; the PC asleep, locked, locked for long, or with nobody at its screens (another user, a remote desktop that left).
    paused: bool, asleep: bool, locked: bool, locked_long: bool, gone: bool, leaving: Option<bool>,
    /// The last build's trouble, and when it is tried again. `again`: something changed while a session was built or let go.
    error: Option<String>, retry: Ticks, failures: u32, again: bool,
    saving: bool, /** When the save under way was asked for. */ asked: Ticks, record: Record, marks: Vec<Ticks>, last_clip: Option<PathBuf>, last_shot: Option<PathBuf>, pointer: Vec<(f64, f32, f32)>, undo: Option<PathBuf>, /** The same moment on the other screens. */ undo_more: Vec<PathBuf>, flash: bool,
    listener: Option<Sound>, asked_levels: Ticks, awake: bool, typing: bool, guard: lag::Guard, told_behind: bool, low_disk: Ticks, stopped_pictures: u32, folder_note: Option<String>, trimmed: bool, settings_wait: bool,
    /// `alone`: since when the replay runs, for the one look at who else records (then 0). `spatial`: spatial sound is on; when it was looked at.
    ease: lag::Ease, card: Option<perf::CardMeter>,
    /// `folders`: each screen's, by its id. `side_work`: clips and recordings of other screens still being written.
    sides: Vec<Side>, folders: Vec<(String, String)>, side_work: usize,
    tips: Vec<Tip>, alone: Option<Ticks>, spatial: Arc<AtomicBool>, spatial_look: Ticks,
}
/// The full recording: asked for (the encoder's first picture is waited for), running, or ending.
enum Record { No, Asked(Ticks), On { name: String, path: PathBuf, since: Ticks, paused: bool }, Ending { name: String, path: PathBuf } }

thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });

/// Runs until Rune exits. Some: a new one starts in its place, its replay paused or not.
pub fn run(settings: Settings, first: Vec<String>, paused: bool, record: bool, crashed: bool) -> Option<bool> {
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance.into(), lpszClassName: w!("RuneEngine"), ..Default::default() };
        RegisterClassW(&class);
        // Not a message-only window: those hear no broadcast.
        let window = match CreateWindowExW(WS_EX_TOOLWINDOW, w!("RuneEngine"), w!("Rune engine"), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance.into()), None) {
            Ok(w) => w,
            Err(e) => { warn!("no window: {e}"); return None; }
        };
        WINDOW.set(window.0 as isize);
        let (to, events) = mpsc::channel();
        let bus = Bus { to, window: window.0 as isize };
        crate::server::start(bus.clone());
        APP.with(|a| *a.borrow_mut() = Some(App::new(window, bus, events, settings, paused, record)));
        TASKBAR.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        // An app raised to administrator (this one never needs it) would else not hear Explorer.
        let _ = ChangeWindowMessageFilterEx(window, TASKBAR.get(), MSGFLT_ALLOW, None);
        let _ = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(front), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        let _ = WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION);
        shell_bar(window, true);
        with(|a| { a.start(crashed); for f in first { a.action(&f, false); } });
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 { DispatchMessageW(&m); }
        let app = APP.with(|a| a.borrow_mut().take());
        let restart = app.as_ref().filter(|a| a.leaving == Some(true)).map(|a| a.paused);
        drop(app);
        // What a save left to do (its marks, its place in the lists) is a matter of moments.
        let until = now() + 10 * SECOND;
        while UNDER_WAY.load(Relaxed) > 0 && now() < until { std::thread::sleep(Duration::from_millis(20)); }
        restart
    }
}
/// The shell tells its bars when a window fills a screen or stops to.
fn shell_bar(window: HWND, on: bool) {
    let mut bar = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: window, uCallbackMessage: BAR, ..Default::default() };
    unsafe { SHAppBarMessage(if on { ABM_NEW } else { ABM_REMOVE }, &mut bar); }
}
thread_local! {
    static TASKBAR: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static WINDOW: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    /// Hotkeys pressed while the app was at work inside a call.
    static MISSED: RefCell<Vec<usize>> = const { RefCell::new(vec![]) };
}

/// Something for the app; nothing while it is at work already (Windows calls back into the window from inside some calls).
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> { APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f))) }

unsafe extern "system" fn front(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) { if with(App::front_changed).is_none() { later(FRONT, 200); } }
/// A timer of the window, from where the app cannot be reached.
fn later(id: usize, ms: u32) { unsafe { SetTimer(Some(HWND(WINDOW.get() as _)), id, ms, None); } }

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WAKE => {
            // One at a time: an event may open a menu or end the loop.
            loop {
                match with(|a| a.events.try_recv().ok()) { Some(Some(e)) => { with(|a| a.event(e)); } Some(None) => break, None => { later(DRAIN, 50); break; } }
            }
        }
        WM_HOTKEY => if with(|a| a.key(wp.0)).is_none() { MISSED.with(|m| m.borrow_mut().push(wp.0)); later(DRAIN, 50); },
        WM_INPUT => { with(|a| for id in a.hotkeys.look() { a.action(&id, false); }); return unsafe { DefWindowProcW(h, m, wp, lp) }; }
        WM_TIMER if wp.0 == DRAIN => {
            unsafe { let _ = KillTimer(Some(h), DRAIN); let _ = PostMessageW(Some(h), WAKE, WPARAM(0), LPARAM(0)); }
            for id in MISSED.with(|m| std::mem::take(&mut *m.borrow_mut())) { unsafe { let _ = PostMessageW(Some(h), WM_HOTKEY, WPARAM(id), LPARAM(0)); } }
        }
        WM_TIMER => { with(|a| a.timer(wp.0)); }
        tray::MESSAGE => match lp.0 as u32 & 0xFFFF {
            WM_LBUTTONUP | tray::KEY_SELECT => open_window(&[]),
            WM_CONTEXTMENU => { if let Some(items) = with(|a| a.menu()) && let Some(id) = tray::menu(h, items, (wp.0 as u16 as i16 as i32, (wp.0 >> 16) as u16 as i16 as i32)) { with(|a| a.chosen(id)); } }
            _ => {}
        },
        WM_MEASUREITEM => { if let Some(m) = unsafe { (lp.0 as *mut MEASUREITEMSTRUCT).as_mut() } { tray::measure(m); } return LRESULT(1); }
        WM_DRAWITEM => { if let Some(d) = unsafe { (lp.0 as *const DRAWITEMSTRUCT).as_ref() } { tray::draw_item(d); } return LRESULT(1); }
        BAR => { if wp.0 as u32 == ABN_FULLSCREENAPP { with(App::front_changed); } }
        WM_DISPLAYCHANGE => { with(|a| a.soon(1500)); }
        WM_DEVICECHANGE => { with(|a| a.hotkeys.devices_changed()); return LRESULT(1); }
        WM_POWERBROADCAST => { with(|a| a.power(wp.0 as u32)); return LRESULT(1); }
        WM_WTSSESSION_CHANGE => { with(|a| a.session(wp.0 as u32)); }
        WM_QUERYENDSESSION => return LRESULT(1),
        WM_ENDSESSION => { if wp.0 != 0 { with(App::windows_ends); } }
        WM_CLOSE => { with(|a| a.leave(false)); }
        WM_DESTROY => { shell_bar(h, false); unsafe { PostQuitMessage(0) } }
        _ if m != 0 && m == TASKBAR.get() => { with(|a| a.tray.again()); shell_bar(h, true); }
        _ => return unsafe { DefWindowProcW(h, m, wp, lp) },
    }
    LRESULT(0)
}
/// Starts the window, or brings the open one forward; the click that asked for it lets it come to the front.
pub fn open_window(args: &[&str]) { unsafe { let _ = AllowSetForegroundWindow(ASFW_ANY); } if let Err(e) = rune_win::spawn_beside(rune_core::info::UI_EXE, args) { warn!("the window did not open: {e}"); } }
fn local_stamp() -> Stamp {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    Stamp { year: t.wYear as i32, month: t.wMonth as u8, day: t.wDay as u8, hour: t.wHour as u8, minute: t.wMinute as u8, second: t.wSecond as u8 }
}
fn size(bytes: u64) -> String { let gb = bytes as f64 / (1u64 << 30) as f64; text::ltr(&if gb >= 1.0 { format!("{gb:.1} {}", text::t("unit.gb")) } else { format!("{} {}", bytes >> 20, text::t("unit.mb")) }) }
fn detail(seconds: f64, bytes: u64) -> String { format!("{} • {}", text::duration(seconds as u64), size(bytes)) }

impl App {
    fn new(window: HWND, bus: Bus, events: mpsc::Receiver<Event>, settings: Settings, paused: bool, record: bool) -> App {
        let (b, v) = (bus.clone(), bus.clone());
        let phrases = rune_core::paths::local().join("voice");
        if let Some(original) = rune_core::paths::original_settings_file() { rune_voice::take_over(&original.with_file_name("voice"), &phrases); }
        let voice = VoiceTrigger::new(rune_core::paths::asset("models"), phrases,
            // At a game's own level, in a process that runs a step above it.
            || unsafe { let _ = windows::Win32::System::Threading::SetThreadPriority(windows::Win32::System::Threading::GetCurrentThread(), windows::Win32::System::Threading::THREAD_PRIORITY_LOWEST); },
            move |h| v.send(Event::Heard(h.action, h.since)));
        App {
            window, hotkeys: Hotkeys::new(window, move |a| b.send(Event::Action(a))), tray: Tray::new(window), bus, events, settings, engine: Engine::Off, number: 0, games: Games::new(), looks: 0,
            voice: Arc::new(voice), vibrance: None, colours: false, trophies: None, cards: Default::default(), paused, asleep: false, locked: false, locked_long: false, gone: false, leaving: None, error: None, retry: 0, failures: 0, again: false, saving: false, asked: 0,
            record: if record { Record::Asked(now()) } else { Record::No }, marks: vec![], last_clip: None, last_shot: None, pointer: vec![], undo: None, undo_more: vec![], sides: vec![], folders: vec![], side_work: 0, flash: false, listener: None, asked_levels: 0, awake: false, typing: false,
            guard: Default::default(), told_behind: false, low_disk: 0, stopped_pictures: 0, folder_note: None, trimmed: false, settings_wait: false, ease: Default::default(), card: None, tips: vec![], alone: None, spatial: Default::default(), spatial_look: 0,
        }
    }
    fn timer_in(&self, id: usize, ms: u32) { unsafe { SetCoalescableTimer(Some(self.window), id, ms, None, if ms > 1000 { ms / 5 } else { 0 }); } }
    fn stop_timer(&self, id: usize) { unsafe { let _ = KillTimer(Some(self.window), id); } }
    fn soon(&self, ms: u32) { self.timer_in(SOON, ms); }

    fn start(&mut self, crashed: bool) {
        self.keys();
        self.voice.configure(&self.settings.voice);
        // A run that ended badly may have left a screen in a game's colours: starting gives it its own back.
        if rune_core::paths::local().join("colours-restore.txt").exists() { let b = self.bus.clone(); self.vibrance = Some(Vibrance::start(move |k| b.send(Event::Colours(k)))); }
        self.side_things();
        autostart(self.settings.general.start_with_windows);
        self.clips_folder();
        let folder = self.settings.clips();
        let begun = std::time::SystemTime::now();
        // Half-written clips of a run that ended badly.
        let drive = self.settings.replay.disk_drive.clone();
        // Before a replay of this run takes their place.
        let left = crate::recover::take(drive.as_deref(), &folder);
        let (bus, per_app) = (self.bus.clone(), self.settings.output.per_app_folders);
        in_time(move || {
            library::clear_parts(&folder, begun);
            crate::store::sweep(drive.as_deref(), &folder);
            for l in left { bus.send(Event::Recovered(l.save(&folder, per_app, crashed))); }
        });
        // Looks an earlier version put beside games.
        let old = rune_gaming::leftovers::programs(&self.settings.more);
        if !old.is_empty() { behind(move || rune_gaming::leftovers::clean(&old)); }
        self.last_clip = None;
        if !rune_core::paths::own_data() {
            if tips::updated() { toast::show_offer(&text::tf("toast.updated", &[&text::ltr(rune_core::info::VERSION)]), &text::t("toast.updatedDetail"), Icon::Tip, &["--page", "about"]); }
        }
        self.timer_in(UPDATE, 90_000);
        self.front_changed();
        self.update();
    }
    /// WM_HOTKEY.
    fn key(&mut self, id: usize) { if let Some(id) = self.hotkeys.told(id) { self.action(&id, false); } }
    fn keys(&mut self) {
        if self.typing { return; }
        let keys: Vec<(String, String)> = self.settings.hotkeys.by_action(&self.settings.replay).into_iter().filter(|k| !k.1.is_empty()).collect();
        self.hotkeys.set(&keys);
    }
    /// Game colours and trophies: only what is on has a thread.
    fn side_things(&mut self) {
        let c = &self.settings.colours;
        if !c.games.is_empty() || self.vibrance.is_some() {
            let v = self.vibrance.get_or_insert_with(|| { let b = self.bus.clone(); Vibrance::start(move |k| b.send(Event::Colours(k))) });
            self.colours = v.configure(c);
            if !self.colours { self.vibrance = None; }
        }
        match (self.settings.trophies.on, self.trophies.is_some()) {
            (true, false) => { let b = self.bus.clone(); self.trophies = Watcher::start(move |c| b.send(Event::Trophy(c))); }
            (false, true) => self.trophies = None,
            _ => {}
        }
    }

    // ------------------------------------------------------------ what should run

    fn window_mode(&self) -> bool { self.settings.capture.mode == CaptureMode::Window && !self.settings.capture.apps.is_empty() }
    fn waits_for_game(&self) -> bool { self.settings.capture.mode == CaptureMode::Screen && self.settings.general.only_when_gaming && self.games.now.is_none() }
    /// Every screen is recorded: the primary one in the main session, each other one beside it.
    fn every_screen(&self) -> bool { self.settings.capture.mode == CaptureMode::Screen && self.settings.capture.every_screen }
    fn away(&self) -> bool { self.asleep || self.locked_long || self.gone }
    fn wants_replay(&self) -> bool { self.settings.replay.enabled && !self.paused && !self.away() && !self.waits_for_game() && self.leaving.is_none() }
    fn records(&self) -> bool { !matches!(self.record, Record::No) }

    /// Brings what runs in line with what should.
    fn update(&mut self) {
        let (replay, any) = (self.wants_replay(), self.wants_replay() || self.records());
        match &mut self.engine {
            Engine::Busy => self.again = true,
            Engine::On(p) if any => {
                if p.replay_on() != replay { p.replay(replay); info!("replay: {}", if replay { "running" } else { "stopped" }); }
                for s in &mut self.sides { if let SideState::On(p) = &mut s.state && p.replay_on() != replay { p.replay(replay); } }
            }
            Engine::On(_) => self.build(false),
            Engine::Off if any && now() >= self.retry => self.build(true),
            Engine::Off if any => self.soon(((self.retry - now()) / 10_000).clamp(100, 600_000) as u32),
            Engine::Off => {
                self.error = None;
                self.failures = 0;
                if self.leaving.is_some() { self.tray.hide(); unsafe { let _ = DestroyWindow(self.window); } return; }
                // The start's and the last session's memory goes back once, not again and again.
                if !std::mem::replace(&mut self.trimmed, true) { self.stop_timer(TICK); perf::busy(false); perf::trim(); }
            }
        }
        self.listen();
        self.show();
    }
    /// Lets the session go, and builds a new one when asked to; on a thread of its own, as both take a while.
    fn build(&mut self, new: bool) {
        let old = match std::mem::replace(&mut self.engine, Engine::Busy) { Engine::On(p) => Some(*p), _ => None };
        let sides = std::mem::take(&mut self.sides);
        self.stop_timer(SIDES);
        self.number += 1;
        let (n, bus) = (self.number, self.bus.clone());
        self.again = false;
        self.guard.reset();
        self.told_behind = false;
        (self.ease, self.card) = Default::default();
        if !new { spawn("Close", move || { drop(sides); drop(old); bus.send(Event::Closed(n)); }); return; }
        // Only one capture of the microphone at a time.
        self.listener = None;
        self.trimmed = false;
        perf::busy(true);
        let clips = self.clips_folder();
        let chosen = if self.window_mode() { games::chosen_window(&self.settings.capture.apps, None) } else { None };
        let (window, game) = (chosen.as_ref().map(|a| a.hwnd), chosen.map_or(self.games.now.as_ref().map_or(0, |g| g.pid), |a| a.pid));
        let Some(screen) = self.screen() else {
            self.engine = Engine::Off;
            self.retry = now() + 5 * SECOND;
            return;
        };
        let want = Want { settings: self.settings.clone(), window, game, colours: self.colours_on(screen.monitor, self.vibrance.as_ref().map_or(0.0, Vibrance::recording)), screen, replay: self.wants_replay(), clips, voice: self.hears(), beside: None };
        // It costs one look a packet while Smart Save does not listen, and spares a new session when it begins to.
        let v = self.voice.clone();
        let ear: crate::sound::Ear = Box::new(move |s: &[f32], t| v.feed(s, t));
        let b = bus.clone();
        spawn("Build", move || {
            rune_win::com(true);
            drop(sides);
            let p = Pipeline::build(want, old, Hooks { lost: Box::new(move |e| b.send(Event::Lost(n, e))), ear: Some(ear) });
            bus.send(Event::Built(n, p.map(Box::new)));
        });
    }
    fn hears(&self) -> bool { self.settings.voice.enabled || self.voice.trying() }
    fn screen(&self) -> Option<displays::Screen> {
        if self.every_screen() {
            // The one in the main session stays there while it is chosen: what the replay holds is of it. Else the primary one, or any chosen one.
            let (mut all, now) = (displays::all(), self.pipeline().map(|p| &p.want().screen.id));
            let chosen = |s: &displays::Screen| self.settings.capture.takes(&s.id);
            let n = all.iter().position(|s| chosen(s) && Some(&s.id) == now).or_else(|| all.iter().position(|s| chosen(s) && s.primary)).or_else(|| all.iter().position(chosen));
            return match n { Some(n) => Some(all.swap_remove(n)), None => displays::pick("", None) };
        }
        if self.settings.capture.mode == CaptureMode::Window { return displays::pick("", None); }
        displays::pick(&self.settings.capture.monitor_id, self.games.now.as_ref().map(|g| g.hwnd))
    }
    /// A game's colours belong to the screen it is on.
    fn colours_on(&self, monitor: isize, k: f64) -> f64 { if self.every_screen() && self.games.now.as_ref().is_some_and(|g| displays::on(g.hwnd) != monitor) { 0.0 } else { k } }
    fn colour(&mut self, k: f64) {
        let of = |a: &App, p: &Pipeline| a.colours_on(p.want().screen.monitor, k);
        let main = self.pipeline().map_or(k, |p| of(self, p));
        let sides: Vec<f64> = self.sides.iter().map(|s| s.on().map_or(0.0, |p| of(self, p))).collect();
        if let Engine::On(p) = &mut self.engine { p.colours(main); }
        for (s, k) in self.sides.iter_mut().zip(sides) { if let SideState::On(p) = &mut s.state { p.colours(k); } }
    }

    // ------------------------------------------------------------ every screen

    /// Where a screen's clips go: the clips folder, or its own folder in it when each has one.
    fn root(&mut self, clips: &Path, screen: &str) -> PathBuf { clips.join(self.screen_folder(screen)) }
    /// "" when screens have none.
    fn screen_folder(&mut self, screen: &str) -> String {
        if !self.every_screen() { return String::new(); }
        if !self.folders.iter().any(|f| f.0 == screen) { self.name_screens(&displays::all()); }
        self.folders.iter().find(|f| f.0 == screen).map(|f| f.1.clone()).unwrap_or_default()
    }
    fn name_screens(&mut self, all: &[displays::Screen]) {
        let names = names::screen_folders(&all.iter().map(|s| (s.id.as_str(), s.name.as_str())).collect::<Vec<_>>());
        self.folders = all.iter().map(|s| s.id.clone()).zip(names).collect();
        // The library looks for games inside them.
        let clips = self.settings.clips();
        let folders: Vec<PathBuf> = self.folders.iter().map(|f| clips.join(&f.1)).collect();
        in_time(move || for f in folders { if let Err(e) = PathList::screens().set(&f, true) { warn!("screens list: {e}"); } });
    }
    /// Brings the other screens' sessions in line with the screens there are.
    fn look_at_screens(&mut self) {
        let Some(p) = self.pipeline() else { return };
        let (main, router, t) = (p.want().screen.id.clone(), p.router(), now());
        let mut gone = vec![];
        if !self.every_screen() { gone.append(&mut self.sides); } else {
            let all = displays::all();
            self.name_screens(&all);
            let mut i = 0;
            while i < self.sides.len() { if self.sides[i].id == main || !self.settings.capture.takes(&self.sides[i].id) || !all.iter().any(|s| s.id == self.sides[i].id) { gone.push(self.sides.remove(i)); } else { i += 1; } }
            for screen in all.into_iter().filter(|s| s.id != main && self.settings.capture.takes(&s.id)).collect::<Vec<_>>() {
                let folder = self.screen_folder(&screen.id);
                let n = self.sides.iter().position(|s| s.id == screen.id).unwrap_or_else(|| {
                    self.sides.push(Side { id: screen.id.clone(), folder: String::new(), state: SideState::Off(0, String::new()), since: 0, failures: 0, records: false });
                    self.sides.len() - 1
                });
                self.sides[n].folder = folder;
                match &mut self.sides[n].state {
                    SideState::On(p) => p.screen(screen),
                    SideState::Off(when, _) if t >= *when => self.build_side(n, screen, router.clone()),
                    _ => {}
                }
            }
        }
        if !gone.is_empty() { info!("screens: {} no longer recorded", gone.len()); spawn("Close", move || drop(gone)); }
        // The next try of one that failed.
        if let Some(when) = self.sides.iter().filter_map(|s| match s.state { SideState::Off(when, _) => Some(when), _ => None }).min() { self.timer_in(SIDES, ((when - t) / 10_000).clamp(100, 600_000) as u32); }
    }
    /// The user's settings without the camera: it is on the main screen's picture.
    fn side_settings(&self) -> Settings { let mut s = self.settings.clone(); s.camera.enabled = false; s }
    fn build_side(&mut self, n: usize, screen: displays::Screen, router: Arc<crate::replay::Router>) {
        let clips = self.clips_folder();
        let k = self.vibrance.as_ref().map_or(0.0, Vibrance::recording);
        let want = Want { settings: self.side_settings(), window: None, game: 0, colours: self.colours_on(screen.monitor, k), screen, replay: self.wants_replay(), clips, voice: false, beside: Some(router) };
        let old = std::mem::replace(&mut self.sides[n].state, SideState::Busy);
        self.sides[n].records = false;
        let (id, number, bus) = (self.sides[n].id.clone(), self.number, self.bus.clone());
        spawn("Build", move || {
            rune_win::com(true);
            drop(old);
            let (b, i) = (bus.clone(), id.clone());
            let p = Pipeline::build(want, None, Hooks { lost: Box::new(move |e| b.send(Event::SideLost(number, i, e))), ear: None });
            bus.send(Event::Side(number, id, p.map(Box::new)));
        });
    }
    fn side_built(&mut self, id: String, r: Result<Box<Pipeline>, String>) {
        let Some(n) = self.sides.iter().position(|s| s.id == id) else { return };
        match r {
            Ok(mut p) => {
                // What changed while it was built.
                if p.apply(&self.side_settings(), false) { drop(p); self.sides[n].state = SideState::Off(0, String::new()); return self.look_at_screens(); }
                let replay = self.wants_replay();
                if p.replay_on() != replay { p.replay(replay); }
                (self.sides[n].state, self.sides[n].since) = (SideState::On(p), now());
                self.record_sides();
            }
            Err(e) => self.side_failed(n, e),
        }
    }
    /// One screen's trouble leaves the others alone.
    fn side_failed(&mut self, n: usize, e: String) {
        let s = &mut self.sides[n];
        s.failures += 1;
        s.records = false;
        warn!("screen {}: {e}", s.folder);
        let when = now() + match s.failures { 1 => 3, 2 => 15, 3 => 60, _ => 300 } * SECOND;
        let told = s.failures == 3;
        let old = std::mem::replace(&mut s.state, SideState::Off(when, format!("{}: {e}", text::ltr(&s.folder))));
        if told && let SideState::Off(_, words) = &s.state { toast::show(&text::t("status.error"), words, Icon::Warning); }
        spawn("Close", move || drop(old));
        self.timer_in(SIDES, ((when - now()) / 10_000).max(100) as u32);
    }
    /// The recording under way takes in every screen that has pictures.
    fn record_sides(&mut self) {
        let Record::On { name, path, paused: false, .. } = &self.record else { return };
        let (name, file) = (name.clone(), path.file_name().unwrap_or_default().to_os_string());
        let (clips, per_app) = (self.clips_folder(), self.settings.output.per_app_folders);
        let mut again = false;
        for n in 0..self.sides.len() {
            if self.sides[n].records || self.sides[n].on().is_none() { continue; }
            let (id, mut to) = (self.sides[n].id.clone(), clips.join(&self.sides[n].folder));
            if per_app { to.push(&name); }
            let path = names::free(&to.join(&file), None);
            let (meta, bus, i) = (self.meta(&path, &name), self.bus.clone(), id.clone());
            let Some(p) = self.sides[n].on() else { continue };
            match p.record(path, meta, move |d| bus.send(Event::SideRecorded(i, d))) {
                Ok(()) => { info!("recording: {} too", self.sides[n].folder); self.sides[n].records = true; self.side_work += 1; }
                // Its first picture is still to come.
                Err(e) if p.newest() == 0 => { let _ = e; again = true; }
                Err(e) => { warn!("recording: {}: {e}", self.sides[n].folder); self.sides[n].records = true; }
            }
        }
        if again { self.timer_in(SIDES, 100); }
    }
    fn stop_recording(&mut self) {
        if let Some(p) = self.pipeline() { p.stop_recording(); }
        for s in &mut self.sides { if let Some(p) = s.on() { p.stop_recording(); } s.records = false; }
    }
    fn side_recorded(&mut self, id: &str, d: Done) {
        self.side_work = self.side_work.saturating_sub(1);
        if let Some(s) = self.sides.iter_mut().find(|s| s.id == id) && let Some(p) = s.on() && p.recorder().is_some_and(|r| r.path == d.path) { p.recording_done(); }
        info!("recording: {} ({:.1} s, {} MB)", d.path.display(), d.seconds, d.bytes >> 20);
        if d.seconds > 0.0 { self.keep(&d.path, &d.marks, vec![]); } else { let _ = std::fs::remove_file(&d.path); }
        if let Some(e) = &d.error { warn!("recording: {e}"); toast::show(&text::t("toast.recordSaved"), &text::t(reason(e)), Icon::Warning); }
        self.leave_when_done();
    }
    fn side_saved(&mut self, r: Result<Saved, String>, folder: String) {
        self.side_work = self.side_work.saturating_sub(1);
        match r {
            Ok(s) => { info!("clip saved: {} ({:.1} s, {} MB)", s.path.display(), s.seconds, s.bytes >> 20); self.keep(&s.path, &s.marks, vec![]); self.undo_more.push(s.path); }
            Err(why) => { warn!("not saved: {folder}: {why}"); toast::show(&text::t("toast.notSaved"), &format!("{}: {}", text::ltr(&folder), text::t(&why)), Icon::Warning); }
        }
        self.leave_when_done();
    }

    /// A microphone or levels asked for while nothing records: sound alone, encoded nowhere.
    fn listen(&mut self) {
        let idle = matches!(self.engine, Engine::Off);
        let want = idle && self.leaving.is_none() && (now() - self.asked_levels < 4 * SECOND || self.voice.trying());
        if want && self.listener.is_none() {
            let v = self.voice.clone();
            self.listener = Sound::start(pipeline::sound_config(&self.settings, true), self.games.now.as_ref().map_or(0, |g| g.pid), None, Some(Box::new(move |s: &[f32], t| v.feed(s, t))))
                .inspect_err(|e| warn!("sound: {e}")).ok().map(|s| s.0);
        }
        if !want && self.listener.take().is_some() { perf::trim(); }
        if self.listener.is_some() { self.timer_in(LISTEN, 2000); }
        let hears = self.hears();
        if let Engine::On(p) = &mut self.engine { p.hear(hears); }
        let sound = self.sound();
        self.voice.mic(sound.is_some_and(|s| !s.no_mic()));
    }
    fn sound(&self) -> Option<&Sound> { match &self.engine { Engine::On(p) => p.sound(), _ => self.listener.as_ref() } }
    fn pipeline(&self) -> Option<&Pipeline> { match &self.engine { Engine::On(p) => Some(p), _ => None } }

    /// The clips folder, or Videos\Rune while that one cannot be written.
    fn clips_folder(&mut self) -> PathBuf {
        let own = self.settings.clips();
        let refused = match usable(&own) { Ok(()) => { self.folder_note = None; return own; } Err(refused) => refused };
        let other = [rune_core::settings::default_clips(), rune_core::settings::last_clips()].into_iter().find(|f| *f != own && usable(f).is_ok());
        let shown = |p: &Path| text::ltr(&p.to_string_lossy());
        self.folder_note = Some(match &other {
            // Windows's guard for the user's folders, or an antivirus's.
            Some(o) if refused && guarded(&own) => text::tf("status.folderBlocked", &[&shown(&own), &shown(o)]),
            Some(o) => text::tf("status.folderFallback", &[&shown(o)]),
            None => text::t("status.folderNone"),
        });
        other.unwrap_or(own)
    }

    // ------------------------------------------------------------ events

    fn front_changed(&mut self) {
        let changed = self.games.look();
        if self.colours && let (Some(v), Some(a)) = (&self.vibrance, self.games.front()) { v.front(a); }
        if self.window_mode() && matches!(self.engine, Engine::On(_)) {
            let now = self.pipeline().and_then(|p| p.want().window);
            let to = games::chosen_window(&self.settings.capture.apps, now);
            // The chosen app is what the game's row hears.
            if let Engine::On(p) = &mut self.engine && let Some(to) = to { p.window(Some(to.hwnd)); p.game(to.pid); }
        }
        if changed {
            let (game, screen, window) = (self.games.now.as_ref().map_or(0, |g| g.pid), self.screen(), self.window_mode());
            if let Engine::On(p) = &mut self.engine {
                if game != 0 && !window { p.game(game); if let Some(s) = screen && !self.settings_wait { p.screen(s); } }
            } else if let Some(l) = &self.listener { l.game(game); }
            self.guard.reset();
            self.update();
        } else if self.game_moved() && let Some(s) = self.screen() && let Engine::On(p) = &mut self.engine { p.screen(s); }
        // A window may fill its screen a while after it came to the front; a game left is over a while after.
        self.looks = 0;
        self.look_again();
    }
    /// The game played is on another screen than the one recorded, and no screen was chosen.
    fn game_moved(&self) -> bool {
        let (Some(g), Some(p)) = (&self.games.now, self.pipeline()) else { return false };
        self.settings.capture.mode == CaptureMode::Screen && !self.every_screen() && self.settings.capture.monitor_id.is_empty() && self.games.front().is_some_and(|f| f.pid == g.pid) && displays::on(g.hwnd) != p.want().screen.monitor
    }
    fn look_again(&mut self) {
        const LATER: [u32; 4] = [1000, 2500, 6000, 15_000];
        if self.games.waiting() { self.timer_in(FRONT, 16_000); }
        else if self.games.now.is_none() && self.waits_for_game() && let Some(&ms) = LATER.get(self.looks as usize) { self.looks += 1; self.timer_in(FRONT, ms); }
        else { self.stop_timer(FRONT); }
    }
    fn timer(&mut self, id: usize) {
        match id {
            TICK => self.tick(),
            FRONT => { let n = self.looks; if self.games.look() { self.front_changed(); } else { self.looks = n; self.look_again(); } }
            SOON => {
                self.stop_timer(SOON);
                if let Some(v) = &self.vibrance { v.screens_changed(); }
                let screen = self.screen();
                if let (Engine::On(p), Some(s), false) = (&mut self.engine, screen, self.settings_wait) { p.screen(s); }
                self.look_at_screens();
                if matches!(self.record, Record::Asked(_)) { self.try_record(); }
                self.update();
            }
            LOCKED => { self.stop_timer(LOCKED); self.locked_long = self.locked; self.update(); }
            SIDES => { self.stop_timer(SIDES); self.look_at_screens(); self.record_sides(); }
            LISTEN => { self.stop_timer(LISTEN); self.listen(); }
            TYPED => { self.stop_timer(TYPED); self.typing(false); }
            FLASH => { self.stop_timer(FLASH); self.flash = false; self.show(); }
            UPDATE => { self.timer_in(UPDATE, UPDATE_MS); if self.settings.general.check_updates && !rune_core::paths::own_data() { let b = self.bus.clone(); behind(move || if tips::due() && let Some(v) = tips::look_for_update() { b.send(Event::Tip(Tip::Update(v))); }); } }
            TROPHY => { self.stop_timer(TROPHY); self.next_card(); }
            TROPHY_CLIP => { self.stop_timer(TROPHY_CLIP); let (quick, seconds) = trophies::clip_of(&self.settings.replay); self.save(if quick { Which::Quick } else { Which::Last(seconds) }, None); }
            hotkeys::TIMER => for a in self.hotkeys.look() { self.action(&a, false); },
            _ => self.stop_timer(id),
        }
    }
    fn event(&mut self, e: Event) {
        match e {
            Event::Built(n, _) if n != self.number => {}
            Event::Built(_, Ok(p)) => {
                self.engine = Engine::On(p);
                (self.error, self.failures) = (None, 0);
                self.timer_in(TICK, TICK_MS);
                if self.again { self.again = false; self.apply_to_pipeline(); }
                self.look_at_screens();
                self.try_record();
                self.update();
            }
            Event::Built(_, Err(e)) => {
                warn!("pipeline: {e}");
                self.engine = Engine::Off;
                self.failures += 1;
                // Not again and again: the card may be busy for a moment, or never do it.
                self.retry = now() + match self.failures { 1 => 3, 2 => 15, 3 => 60, _ => 300 } * SECOND;
                if self.error.as_deref() != Some(&e) { toast::show(&text::t(if self.records() { "toast.recordFailed" } else { "status.error" }), &e, Icon::Warning); }
                self.error = Some(e);
                self.record = Record::No;
                self.update();
            }
            Event::Closed(n) => if n == self.number {
                self.engine = Engine::Off;
                self.update();
            },
            Event::Lost(n, e) => if n == self.number && matches!(self.engine, Engine::On(_)) {
                warn!("pipeline: lost: {e}");
                // The file ends with what it has; a new one goes on when the card is back.
                let on = matches!(self.record, Record::On { .. });
                self.stop_recording();
                if on { self.record = Record::Asked(now()); }
                // A locked PC shows nothing to record.
                if self.locked { self.locked_long = true; self.build(self.records()); } else { self.build(true); }
                self.show();
            },
            Event::Saved(r, name, voice) => self.saved(r, name, voice),
            Event::Recovered(r) => self.recovered(r),
            Event::Tip(t) => { self.tips.push(t); self.tell(); }
            Event::Recorded(d) => self.recorded(d),
            Event::Side(n, id, r) => if n == self.number { self.side_built(id, r); },
            Event::SideLost(n, id, e) => if n == self.number && let Some(i) = self.sides.iter().position(|s| s.id == id && s.on().is_some()) { self.side_failed(i, e); },
            Event::SideSaved(r, folder) => self.side_saved(r, folder),
            Event::SideRecorded(id, d) => self.side_recorded(&id, d),
            Event::Shot(r, name, voice) => self.shot_taken(r, name, voice),
            Event::Action(a) => self.action(&a, false),
            Event::Heard(Action::Clip, t) => self.save(Which::All, Some(t)),
            Event::Heard(Action::Shot, _) => self.shot(true),
            Event::Trophy(c) => {
                self.cards.add(c);
                self.next_card();
                if self.settings.trophies.save_clip && self.wants_replay() { self.timer_in(TROPHY_CLIP, trophies::CLIP_DELAY_MS as u32); }
            }
            Event::Colours(k) => self.colour(k),
            Event::Ask(r, to) => { let _ = to.send(self.ask(r)); }
        }
    }
    fn next_card(&mut self) {
        let (card, again) = self.cards.next((now() / 10_000) as u64);
        if let Some(c) = card {
            chime::trophy();
            toast::trophy(c);
        }
        if let Some(ms) = again { self.timer_in(TROPHY, ms as u32 + 1); }
    }
    fn power(&mut self, what: u32) {
        match what {
            PBT_APMSUSPEND => { info!("the PC goes to sleep"); self.asleep = true; self.stop_recording(); self.update(); }
            PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => if self.asleep {
                info!("the PC is awake");
                self.asleep = false;
                // The card's driver and the screens take a moment.
                self.retry = now() + 3 * SECOND;
                self.soon(3200);
            },
            _ => {}
        }
    }
    /// Nothing is to be seen on a locked PC, nor by nobody at its screens; a recording under way goes on.
    fn session(&mut self, what: u32) {
        match what {
            WTS_SESSION_LOCK => { self.locked = true; self.timer_in(LOCKED, LOCK_MS); return; }
            WTS_SESSION_UNLOCK => { (self.locked, self.locked_long) = (false, false); self.stop_timer(LOCKED); }
            WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => { self.gone = true; return self.update(); }
            WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => self.gone = false,
            _ => return,
        }
        // Awake for certain, whatever Windows told or did not tell of a sleep.
        self.asleep = false;
        self.retry = 0;
        self.soon(1000);
        self.front_changed();
        self.update();
    }
    /// Windows shuts down: the recording's file is ended in the time there is.
    fn windows_ends(&mut self) {
        info!("Windows ends the session");
        self.stop_recording();
        let until = now() + 4 * SECOND;
        while (self.saving || self.side_work > 0 || matches!(self.record, Record::On { .. } | Record::Ending { .. })) && now() < until {
            match self.events.recv_timeout(Duration::from_millis(100)) { Ok(Event::Recorded(d)) => self.recorded(d), Ok(Event::Saved(r, name, voice)) => self.saved(r, name, voice), Ok(Event::SideSaved(r, folder)) => self.side_saved(r, folder), Ok(Event::SideRecorded(id, d)) => self.side_recorded(&id, d), _ => {} }
        }
        // Windows ends the process as it is: that is no crash.
        if let Engine::On(p) = &mut self.engine { p.replay(false); }
        while UNDER_WAY.load(Relaxed) > 0 && now() < until { std::thread::sleep(Duration::from_millis(20)); }
    }
    fn leave(&mut self, restart: bool) {
        if self.leaving.is_some() { return; }
        info!("leaving{}", if restart { ", to start again" } else { "" });
        self.leaving = Some(restart);
        self.hotkeys.clear();
        if self.saving || matches!(self.record, Record::On { .. }) { toast::show(&text::t("toast.leaving"), &text::t(if restart { "toast.leaving.restart" } else { "toast.leaving.close" }), Icon::Saved); }
        if matches!(self.record, Record::On { .. }) { self.toggle_record(); } else if matches!(self.record, Record::Asked(_)) { self.record = Record::No; }
        self.leave_when_done();
    }
    fn leave_when_done(&mut self) { if self.leaving.is_some() && !self.saving && self.side_work == 0 && !self.records() { self.update(); } }

    // ------------------------------------------------------------ every five seconds while recording

    fn tick(&mut self) {
        let t = now();
        self.show();
        self.note();
        self.tell();
        self.look_around(t);
        let Engine::On(p) = &self.engine else { return };
        let s = p.stats();
        let (due, bad) = (s.due.load(Relaxed), s.late.load(Relaxed) + s.lost.load(Relaxed));
        self.guard.look(t, bad, due);
        self.go_easy(t);
        // Another screen's session that brings no pictures, or whose replay lost its drive.
        for n in 0..self.sides.len() {
            let s = &mut self.sides[n];
            let SideState::On(p) = &mut s.state else { continue };
            if t - s.since > 60 * SECOND { s.failures = 0; }
            if let Some(e) = p.replay_failed() { warn!("replay: {e}"); p.replay_without_disk(); }
            if p.newest() != 0 && t - p.newest() > 10 * SECOND && !self.asleep && !self.locked && !self.gone { self.side_failed(n, "no picture".into()); }
        }
        let Engine::On(p) = &self.engine else { return };
        // No picture out of the encoder for ten seconds while it gets them: it hangs.
        let stuck = p.newest() != 0 && t - p.newest() > 10 * SECOND && !self.away() && !self.locked;
        if self.guard.behind_for(t, 60 * SECOND) && !std::mem::replace(&mut self.told_behind, true) {
            warn!("recording cannot keep up: {:.0} % of the pictures", self.guard.share().unwrap_or(0.0) * 100.0);
            toast::show(&text::t("status.error"), &text::t("status.behind"), Icon::Warning);
            // Another recorder may be the cause.
            self.look_for_recorder();
        }
        if let Some(e) = p.replay_failed() {
            warn!("replay: {e}");
            if let Engine::On(p) = &mut self.engine { p.replay_without_disk(); }
        }
        if stuck && self.stopped_pictures < 3 {
            self.stopped_pictures += 1;
            warn!("no picture for ten seconds: a new session");
            self.event(Event::Lost(self.number, "no picture".into()));
            return;
        }
        if let Record::On { .. } = self.record && let Some(r) = self.pipeline().and_then(Pipeline::recorder) && let Some(free) = perf::free_bytes(&r.path) {
            if free < FULL { warn!("recording: the disk is full"); self.toggle_record(); toast::show(&text::t("toast.recordSaved"), &text::t("toast.notSaved.disk"), Icon::Warning); }
            else { self.low(free, &r.path); }
        }
        self.listen();
    }
    fn low(&mut self, free: u64, on: &Path) {
        let t = now();
        if free >= LOW || self.low_disk != 0 && t - self.low_disk < 6 * 3600 * SECOND { return; }
        self.low_disk = t;
        let drive = crate::store::drive_of(on).unwrap_or_else(|| on.to_string_lossy().into_owned());
        // The folder's limit only puts clips there: emptying it is what makes room.
        let bin = rune_win::recycled(on);
        let words = if bin >= 1 << 30 { text::tf("toast.lowDiskBin", &[&size(free), &text::ltr(&drive), &size(bin)]) } else { text::tf("toast.lowDiskBody", &[&size(free), &text::ltr(&drive)]) };
        toast::show(&text::t("toast.lowDisk"), &words, Icon::Warning);
    }

    // ------------------------------------------------------------ what the user asks for

    fn action(&mut self, id: &str, by_voice: bool) {
        info!("asked: {id}");
        match id {
            "save" => self.save(Which::All, None),
            "quick" => self.save(Which::Quick, None),
            "toggle" => { self.paused = !self.paused; self.retry = 0; self.update(); }
            "record" => self.toggle_record(),
            "pauseRecord" => self.pause_record(),
            "screenshot" => self.shot(by_voice),
            "mark" => self.mark(),
            "exit" => self.leave(false),
            "restart" => self.leave(true),
            "deleteLast" => self.delete_last(),
            _ => if let Some(l) = id.strip_prefix("length").and_then(|n| n.parse::<usize>().ok()).and_then(|n| self.settings.hotkeys.lengths.get(n.wrapping_sub(1))) { let s = l.seconds; self.save(Which::Last(s), None); },
        }
    }
    /// Why there is no replay to save.
    fn off_reason(&self) -> &'static str {
        if !self.settings.replay.enabled { "toast.notSaved.off" } else if self.paused { "toast.notSaved.paused" } else if self.waits_for_game() { "toast.notSaved.waiting" }
        else if self.error.is_some() { "toast.notSaved.failed" } else { "toast.notSaved.starting" }
    }
    fn not_saved(&self, why: &str) {
        warn!("not saved: {why}");
        if why == "toast.notSaved.waiting" && !self.playing() { return toast::show_offer(&text::t("toast.notSaved"), &text::t("toast.waitingDesktop"), Icon::Warning, &["--desktop-too"]); }
        let key = &self.settings.hotkeys.toggle_buffer;
        let why = if why == "toast.notSaved.paused" && !key.is_empty() { text::tf("toast.notSaved.pausedKey", &[&text::ltr(key)]) } else { text::t(why) };
        toast::show(&text::t("toast.notSaved"), &why, Icon::Warning);
    }
    /// The folder of what is recorded now.
    fn name(&mut self, seconds: u32) -> String {
        if self.window_mode() && let Some(p) = self.pipeline() && !p.stats().window_gone.load(Relaxed) && let Some(h) = p.want().window && let Some(a) = rune_win::fore::of_window(HWND(h as _)) { return games::folder_of(&a); }
        self.games.folder(seconds)
    }
    fn meta(&self, path: &Path, name: &str) -> FileMeta {
        let created = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        FileMeta { title: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), game: name.into(), created_unix: created, marks: vec![] }
    }
    /// `heard`: a phrase asked for it, begun then; the clip ends before it.
    fn save(&mut self, which: Which, heard: Option<Ticks>) {
        if self.saving { return self.not_saved("toast.notSaved.busy"); }
        let (held, camera) = match self.pipeline() { Some(p) if p.replay_on() => (p.replay_seconds(), self.settings.camera.enabled && self.settings.camera.separate_file), _ => return self.not_saved(self.off_reason()) };
        if held < 1.0 { return self.not_saved("toast.notSaved.starting"); }
        let want = match which { Which::All => self.settings.replay.seconds, Which::Quick => self.settings.replay.quick_seconds, Which::Last(s) => s.min(self.settings.replay.seconds) };
        let name = self.name(want);
        let clips = self.clips_folder();
        let main = self.pipeline().map(|p| p.want().screen.id.clone()).unwrap_or_default();
        let (root, stamp, per_app) = (self.root(&clips, &main), local_stamp(), self.settings.output.per_app_folders);
        self.marks.retain(|m| now() - m < 21 * 60 * SECOND);
        let path = names::free(&names::clip_file(&root, &name, stamp, per_app, "mp4"), None);
        let Some(p) = self.pipeline() else { return };
        let bytes: u64 = std::iter::once(p).chain(self.sides.iter().filter_map(Side::on)).map(|p| p.save_bytes(want.min(held as u32 + 1))).sum();
        if perf::free_bytes(&clips).is_some_and(|f| f < bytes + (64 << 20)) { return self.not_saved("toast.notSaved.disk"); }
        let t = now();
        let job = Job { until: heard.unwrap_or(t), last: want, meta: self.meta(&path, &name), marks: self.marks.clone(), camera: (camera && matches!(which, Which::All)).then(|| library::camera_of(&path)), path, fresh: self.settings.replay.fresh_after_save };
        // The same moment on every other screen.
        let sides: Vec<(usize, Job)> = self.sides.iter().enumerate().filter(|s| s.1.on().is_some_and(|p| p.replay_on() && p.replay_seconds() >= 1.0)).map(|(n, s)| {
            let path = names::free(&names::clip_file(&clips.join(&s.folder), &name, stamp, per_app, "mp4"), None);
            (n, Job { until: job.until, last: want, meta: self.meta(&path, &name), marks: self.marks.clone(), camera: None, path, fresh: job.fresh })
        }).collect();
        let bus = self.bus.clone();
        // The pointer's way until now, before it is forgotten.
        self.pointer = trail::last(heard.unwrap_or(t), want as f64 + 1.0);
        let Some(p) = self.pipeline() else { return };
        match p.save(job, move |r| bus.send(Event::Saved(r.map_err(|e| { warn!("save: {e}"); reason(&e).into() }), name, heard.is_some()))) {
            Ok(()) => {
                (self.saving, self.asked) = (true, t);
                self.undo_more.clear();
                for (n, job) in sides {
                    let (bus, folder) = (self.bus.clone(), self.sides[n].folder.clone());
                    let Some(p) = self.sides[n].on() else { continue };
                    match p.save(job, move |r| bus.send(Event::SideSaved(r.map_err(|e| { warn!("save: {e}"); reason(&e).into() }), folder))) { Ok(()) => self.side_work += 1, Err(e) => warn!("save: {}: {e}", self.sides[n].folder) }
                }
                // A save during a recording marks its moment too.
                if let Record::On { paused: false, .. } = self.record && let Some(r) = self.pipeline().and_then(Pipeline::recorder) { r.mark(); }
            }
            Err(e) => { warn!("save: {e}"); self.not_saved("toast.notSaved.write"); }
        }
    }
    fn saved(&mut self, r: Result<Saved, String>, name: String, voice: bool) {
        self.saving = false;
        match r {
            Ok(s) => {
                info!("clip saved{}: {} ({:.1} s, {} MB)", if voice { " by voice" } else { "" }, s.path.display(), s.seconds, s.bytes >> 20);
                let pointer = std::mem::take(&mut self.pointer);
                let end = s.seconds + 0.05;
                self.keep(&s.path, &s.marks, pointer.into_iter().filter(|p| p.0 <= end).collect());
                self.last_clip = Some(s.path.clone());
                self.undo = Some(s.path.clone());
                self.flash();
                if self.settings.general.sound_on_save { self.chime(chime::saved); }
                if self.settings.general.toast_on_save {
                    let late = now() - self.asked;
                    let title = if late > 15 * SECOND { let t = rune_win::local(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64) - late / 10_000); text::tf("toast.savedLate", &[&text::ltr(&format!("{}:{:02}", t.hour, t.minute))]) } else { text::t("toast.saved") };
                    self.toast_file(&title, &name, &text::duration(s.seconds.round() as u64), &s.path);
                }
                if let Some(free) = perf::free_bytes(&s.path) { self.low(free, &s.path); }
            }
            Err(why) => self.not_saved(&why),
        }
        self.show();
        self.leave_when_done();
    }
    fn recovered(&mut self, r: Option<(Saved, String)>) {
        if let Engine::On(p) = &mut self.engine { p.more_room(); }
        let Some((s, name)) = r else { return };
        self.keep(&s.path, &[], vec![]);
        self.last_clip.get_or_insert(s.path.clone());
        self.toast_file(&text::t("toast.recovered"), &name, &text::duration(s.seconds.round() as u64), &s.path);
        self.show();
    }
    /// What the replay needs to come back after a crash.
    fn note(&mut self) {
        let name = self.name(0);
        let Some(main) = self.pipeline().map(|p| p.want().screen.id.clone()) else { return };
        let folder = self.screen_folder(&main);
        if let Some((notes, note)) = self.pipeline().and_then(|p| p.note(&name, &folder)) { behind(move || notes.write(note)); }
    }
    /// Under pressure the game goes first; the chosen quality comes back with the end of it.
    fn go_easy(&mut self, t: Ticks) {
        let Engine::On(p) = &self.engine else { return };
        let on = self.settings.video.ease && !self.settings.video.on_cpu;
        let first = self.card.is_none();
        let card = if on { self.card.get_or_insert_with(|| perf::CardMeter::new(p.card())).read() } else { None };
        if card.is_none() && !first && on && self.ease.blind() { info!("pressure: Windows does not say how busy the card is"); }
        let to = if on { self.ease.look(t, self.guard.share(), card) } else if self.ease.step() > 0 { self.ease = Default::default(); Some(0) } else { None };
        let Some(n) = to else { return };
        info!("pressure: step {n} (card {} %, {:.0} % of the pictures late)", card.map_or("?".into(), |c| c.to_string()), self.guard.share().unwrap_or(0.0) * 100.0);
        p.ease(n);
        for p in self.sides.iter().filter_map(Side::on) { p.ease(n); }
        // What was lost before says nothing about now.
        self.guard.reset();
    }
    /// What a user should know once: never over a game.
    fn tell(&mut self) {
        if self.tips.is_empty() || self.playing() { return; }
        match self.tips.remove(0) {
            Tip::Recorder(r) => { toast::show(&text::t("toast.otherRecorder"), &text::tf("toast.otherRecorderDetail", &[&text::ltr(&r.name)]), Icon::Tip); r.told(); }
            // An open window shows it itself.
            Tip::Update(v) => if !rune_win::is_held(rune_core::info::UI_MUTEX) {
                toast::show_file(&text::tf("toast.update", &[&text::ltr(&v)]), &text::t("toast.updateDetail"), Icon::Tip, Some(rune_core::paths::program().join(rune_core::info::UI_EXE)));
                tips::update_told(&v);
            },
        }
    }
    fn look_for_recorder(&self) { let b = self.bus.clone(); behind(move || if let Some(r) = tips::recorder() { info!("another recorder: {}", r.name); b.send(Event::Tip(Tip::Recorder(r))); }); }
    /// Now and then while something records: who else does (once, a minute after the start), and whether spatial sound is on.
    fn look_around(&mut self, t: Ticks) {
        if !matches!(self.engine, Engine::On(_)) { return; }
        match self.alone { None => self.alone = Some(t), Some(since) if since != 0 && t - since > 60 * SECOND => { self.alone = Some(0); self.look_for_recorder(); } _ => {} }
        if t - self.spatial_look < 60 * SECOND && self.spatial_look != 0 { return; }
        self.spatial_look = t;
        if !pipeline::sound_config(&self.settings, false).single_programs() { self.spatial.store(false, Relaxed); return; }
        let s = self.spatial.clone();
        behind(move || s.store(crate::sound::devices::spatial(), Relaxed));
    }
    /// A game, or anything that fills its screen, is in front.
    fn playing(&self) -> bool { rune_win::fore::front().is_some_and(|f| f.full_screen && f.class != "Progman" && f.class != "WorkerW" || self.games.now.as_ref().is_some_and(|g| g.pid == f.pid)) }
    /// A card for a file; away from games a click on it opens the file.
    fn toast_file(&self, title: &str, line: &str, badge: &str, file: &Path) {
        let play = self.playing();
        toast::show_saved(title, line, badge, file.to_path_buf(), !play);
    }
    /// Rune's own lists, the pointer's way inside the clip, the folder's limit, and the cloud's copy alone when the user wants that.
    fn keep(&mut self, path: &Path, marks: &[Ticks], pointer: Vec<(f64, f32, f32)>) {
        let (path, folder, limit, free) = (path.to_path_buf(), self.settings.clips(), self.settings.output.max_folder_gb, self.settings.output.free_local_copies);
        let marks: Vec<f64> = marks.iter().map(|&m| m as f64 / SECOND as f64).collect();
        in_time(move || {
            if let Err(e) = PathList::saved().add(&path) { warn!("clips list: {e}"); }
            if !marks.is_empty() && let Err(e) = Marks::standard().add(&path, &marks) { warn!("marks: {e}"); }
            if !pointer.is_empty() && let Err(e) = rune_core::edit::Pointer::write(&path, &pointer) { warn!("the pointer's way: {e}"); }
            if limit == 0 && !free { return; }
            let clouds = cloud::look();
            if free && cloud::under(&path, &clouds).is_some_and(|f| f.provider.frees()) {
                // Its picture for Explorer and the library first: later the whole file would come back for it.
                thumbnail(&path);
                for f in library::files_of(&path) { cloud::free(&f); }
            }
            let cloud = cloud::under(&folder, &clouds);
            // Google's folder keeps nothing here that could be let go.
            if limit > 0 && cloud.is_none_or(|c| c.provider.frees()) {
                let n = library::clean_up(&folder, limit, cloud.is_some(), &PathList::saved(), &PathList::kept(), &mut |p| match cloud {
                    // Deleted here it would be gone from the cloud as well: only this PC's copy goes.
                    Some(_) => { cloud::free(p); Ok(()) }
                    None => if rune_win::recycle(&[p.to_path_buf()]) { Ok(()) } else { Err(std::io::Error::other("held")) },
                });
                if n > 0 { info!("clips folder: {n} old ones removed"); }
            }
        });
    }
    /// Plays a sound; what records the whole PC leaves it out.
    fn chime(&self, play: fn() -> u32) {
        let ms = play();
        if let Some(s) = self.sound() { s.chime(now() + (ms as i64 + 150) * 10_000); }
    }
    fn flash(&mut self) { self.flash = true; self.timer_in(FLASH, 1500); }

    fn toggle_record(&mut self) {
        match &self.record {
            Record::No => { self.record = Record::Asked(now()); self.retry = 0; self.try_record(); self.update(); }
            // Pressed again before it began.
            Record::Asked(t) if now() - t > SECOND => { self.record = Record::No; self.update(); }
            // A double press.
            Record::On { since, .. } if now() - since < SECOND && self.leaving.is_none() => {}
            Record::On { name, path, .. } => {
                let (name, path) = (name.clone(), path.clone());
                self.stop_recording();
                self.record = Record::Ending { name, path };
                self.show();
            }
            _ => {}
        }
    }
    /// Starts the recording that was asked for, once there are pictures.
    fn try_record(&mut self) {
        let Record::Asked(since) = self.record else { return };
        if !matches!(self.engine, Engine::On(_)) { return; }
        let name = self.name(0);
        let clips = self.clips_folder();
        let Some(main) = self.pipeline().map(|p| p.want().screen.id.clone()) else { return };
        let root = self.root(&clips, &main);
        let path = names::free(&names::clip_file(&root, &name, local_stamp(), self.settings.output.per_app_folders, "mp4"), None);
        let meta = self.meta(&path, &name);
        let Some(p) = self.pipeline() else { return };
        if perf::free_bytes(&clips).is_some_and(|f| f < FULL) { self.record = Record::No; self.not_saved("toast.notSaved.disk"); return self.update(); }
        let bus = self.bus.clone();
        match p.record(path.clone(), meta, move |d| bus.send(Event::Recorded(d))) {
            Ok(()) => {
                info!("recording: started");
                self.record = Record::On { name, path, since: now(), paused: false };
                for s in &mut self.sides { s.records = false; }
                self.record_sides();
                let key = &self.settings.hotkeys.record;
                toast::show(&text::t("toast.recordStarted"), &if key.is_empty() { String::new() } else { text::tf("toast.recordHint", &[&text::ltr(key)]) }, Icon::Saved);
            }
            Err(_) if now() - since < 6 * SECOND => { self.soon(60); return; }
            Err(e) => { warn!("recording: {e}"); self.record = Record::No; toast::show(&text::t("toast.recordFailed"), &text::t(reason(&e)), Icon::Warning); self.update(); }
        }
        self.show();
    }
    fn pause_record(&mut self) {
        let Record::On { paused, .. } = &mut self.record else { return };
        *paused = !*paused;
        let on = *paused;
        let Some(p) = self.pipeline() else { return };
        p.pause_recording(on);
        for p in self.sides.iter().filter(|s| s.records).filter_map(Side::on) { p.pause_recording(on); }
        let d = p.recorder().map(|r| detail(r.seconds(), r.bytes())).unwrap_or_default();
        toast::show(&text::t(if on { "toast.recordPaused" } else { "toast.recordResumed" }), &d, Icon::Saved);
        if !on { self.record_sides(); }
        self.show();
    }
    fn recorded(&mut self, d: Done) {
        // Another one than the recording under way: a lost session's file.
        let mine = match &self.record { Record::On { name, path, .. } | Record::Ending { name, path } if *path == d.path => Some(name.clone()), _ => None };
        if mine.is_some() { self.record = Record::No; if let Some(p) = self.pipeline() { p.recording_done(); } }
        let name = mine.unwrap_or_default();
        info!("recording: {} ({:.1} s, {} MB)", d.path.display(), d.seconds, d.bytes >> 20);
        if d.seconds > 0.0 {
            self.keep(&d.path, &d.marks, vec![]);
            self.last_clip = Some(d.path.clone());
        } else { let _ = std::fs::remove_file(&d.path); }
        match &d.error {
            Some(e) => { warn!("recording: {e}"); toast::show(&text::t("toast.recordSaved"), &text::t(reason(e)), Icon::Warning); }
            None => {
                self.flash();
                if self.settings.general.toast_on_save { self.toast_file(&text::t("toast.recordSaved"), &name, &text::duration(d.seconds as u64), &d.path); }
                if self.settings.general.sound_on_save { self.chime(chime::saved); }
            }
        }
        // Settings changed meanwhile waited for its end.
        self.apply_to_pipeline();
        self.update();
        self.leave_when_done();
    }

    fn shot(&mut self, voice: bool) {
        let name = self.name(0);
        let clips = self.clips_folder();
        // With every screen recorded: of the one the user is on.
        let front = self.games.now.as_ref().map_or_else(|| unsafe { GetForegroundWindow() }.0 as isize, |g| g.hwnd);
        let on = if self.every_screen() { displays::pick("", Some(front)).filter(|s| self.settings.capture.takes(&s.id)).or_else(|| self.screen()) } else { self.screen() };
        let root = on.as_ref().map_or(clips.clone(), |s| self.root(&clips, &s.id));
        let path = names::free(&names::clip_file(&root, &name, local_stamp(), self.settings.output.per_app_folders, "png"), None);
        let copy = self.pipeline().into_iter().chain(self.sides.iter().filter_map(Side::on)).find(|p| !self.every_screen() || on.as_ref().is_some_and(|s| s.id == p.want().screen.id)).map(Pipeline::shot);
        let window = if self.window_mode() { games::chosen_window(&self.settings.capture.apps, None).map(|a| a.hwnd) } else { None };
        let (screen, bus) = (on, self.bus.clone());
        spawn("Screenshot", move || {
            rune_win::com(true);
            unsafe { let _ = windows::Win32::System::Threading::SetThreadPriority(windows::Win32::System::Threading::GetCurrentThread(), windows::Win32::System::Threading::THREAD_PRIORITY_LOWEST); }
            let make = || -> Result<PathBuf, String> {
                let image = match copy.and_then(|rx| rx.recv_timeout(Duration::from_secs(3)).ok()) {
                    Some(Ok(raw)) => raw.image(),
                    _ => shot::alone(&screen.ok_or("no screen")?, window),
                }.map_err(|e| e.to_string())?;
                if let Some(d) = path.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
                let part = names::part(&path);
                rune_media::save_png(&part, &image).map_err(|e| e.to_string())?;
                // Two in one second got the same name: the second one never replaces the first.
                names::settle(&part, &path, Duration::from_secs(1)).inspect_err(|_| { let _ = std::fs::remove_file(&part); }).map_err(|e| e.to_string())
            };
            bus.send(Event::Shot(make(), name, voice));
        });
    }
    fn shot_taken(&mut self, r: Result<PathBuf, String>, name: String, voice: bool) {
        match r {
            Ok(p) => {
                info!("screenshot{}: {}", if voice { " by voice" } else { "" }, p.display());
                self.keep(&p, &[], vec![]);
                self.last_shot = Some(p.clone());
                self.undo = Some(p.clone());
                self.undo_more.clear();
                self.flash();
                if self.settings.general.sound_on_save { self.chime(chime::shot); }
                if self.settings.general.toast_on_save { self.toast_file(&text::t("toast.shot"), &name, "", &p); }
            }
            Err(e) => { warn!("screenshot: {e}"); toast::show(&text::t("toast.shotFailed"), "", Icon::Warning); }
        }
        self.show();
    }
    fn mark(&mut self) {
        let recorder = if let Record::On { paused: false, .. } = self.record { self.pipeline().and_then(Pipeline::recorder) } else { None };
        let replay = self.pipeline().is_some_and(Pipeline::replay_on);
        if !replay && recorder.is_none() { toast::show(&text::t("toast.notMarked"), &text::t(self.off_reason()), Icon::Warning); return; }
        if replay { self.marks.push(now()); }
        if let Some(r) = recorder { r.mark(); }
        toast::show(&text::t("toast.marked"), "", Icon::Saved);
    }
    fn delete_last(&mut self) {
        let Some(p) = self.undo.take() else { return };
        let mut files = library::files_of(&p);
        files.append(&mut self.undo_more);
        info!("deleted: {}", p.display());
        in_time(move || { rune_win::recycle(&files); });
        if self.last_clip.as_ref() == Some(&p) { self.last_clip = None; }
        if self.last_shot.as_ref() == Some(&p) { self.last_shot = None; }
        self.show();
    }

    // ------------------------------------------------------------ settings and answers

    fn apply(&mut self, s: Settings) {
        let old = std::mem::replace(&mut self.settings, s);
        let s = &self.settings;
        text::set_language(&s.general.language);
        if (&s.hotkeys, s.replay.quick_enabled) != (&old.hotkeys, old.replay.quick_enabled) { self.keys(); }
        if self.settings.voice != old.voice { self.voice.configure(&self.settings.voice); }
        if (&self.settings.colours, &self.settings.trophies) != (&old.colours, &old.trophies) { self.side_things(); }
        if self.settings.general.start_with_windows != old.general.start_with_windows { autostart(self.settings.general.start_with_windows); }
        if self.settings.output.folder != old.output.folder { self.clips_folder(); }
        self.retry = 0;
        self.apply_to_pipeline();
        self.front_changed();
        self.update();
    }
    /// Takes the settings over; a session they need anew waits for the end of a recording.
    fn apply_to_pipeline(&mut self) {
        let hears = self.hears();
        let s = self.settings.clone();
        // The main session's screen was turned off: another takes its place.
        let moved = self.every_screen() && self.pipeline().is_some_and(|p| !self.settings.capture.takes(&p.want().screen.id)) && self.screen().is_some_and(|s| self.settings.capture.takes(&s.id));
        let new = match &mut self.engine { Engine::On(p) => p.apply(&s, hears) || moved, Engine::Busy => { self.again = true; false } Engine::Off => false };
        if let Some(l) = &self.listener { l.configure(pipeline::sound_config(&s, true)); }
        self.settings_wait = new && matches!(self.record, Record::On { .. } | Record::Ending { .. });
        if new && !self.settings_wait { info!("settings: a new session"); self.build(true); }
        else if !new && self.every_screen() {
            let s = self.side_settings();
            for x in &mut self.sides { if let SideState::On(p) = &mut x.state && p.apply(&s, false) { x.state = SideState::Off(0, String::new()); x.records = false; } }
            self.look_at_screens();
        }
    }
    fn typing(&mut self, on: bool) {
        if on { self.typing = true; self.hotkeys.clear(); self.timer_in(TYPED, 6000); } else if std::mem::take(&mut self.typing) { self.stop_timer(TYPED); self.keys(); }
    }
    fn ask(&mut self, r: Request) -> Reply {
        match r {
            Request::Action { id } => self.action(&id, false),
            Request::Status => return Reply::Status(Box::new(self.status())),
            Request::Preview => return Reply::Preview { picture: self.pipeline().and_then(Pipeline::preview) },
            Request::Apply => { let (s, _) = Settings::load(&rune_win::locale()); self.apply(s); }
            Request::Live { rows } => { if let Some(s) = self.sound() { s.live(rows); } }
            Request::Levels => { self.asked_levels = now(); self.listen(); return Reply::Levels { rows: self.sound().map(Sound::levels).unwrap_or_default() }; }
            Request::Typing { on } => self.typing(on),
            Request::Voice { op } => {
                match op {
                    VoiceOp::Enroll => self.voice.enroll(Action::Clip), VoiceOp::EnrollShot => self.voice.enroll(Action::Shot), VoiceOp::Test => self.voice.test(), VoiceOp::Cancel => self.voice.cancel(),
                    VoiceOp::Delete => self.voice.delete(Action::Clip), VoiceOp::DeleteShot => self.voice.delete(Action::Shot),
                }
                self.listen();
            }
            Request::TrophyTest => for c in trophies::samples() { self.cards.add(c); self.next_card(); },
            Request::DeleteLast => self.delete_last(),
            Request::Exit => self.leave(false),
            Request::Restart => self.leave(true),
            // Answered on the pipe's thread.
            Request::Caps => return Reply::Error { text: "caps".into() },
        }
        Reply::Ok
    }
    /// The trouble to show, the worst first, and where the window puts it right (`Status::error_fix`).
    fn trouble(&self) -> Option<(String, &'static str)> {
        if let Some(e) = &self.error { return Some((e.clone(), if pipeline::CARD_CANNOT.load(Relaxed) && !self.settings.video.on_cpu { "cpu" } else { "quality" })); }
        let note = self.folder_note.clone().map(|n| (n, "folder"));
        let Some(p) = self.pipeline() else { return note };
        let s = p.stats();
        if self.stopped_pictures >= 3 { return Some((text::t("status.error"), "")); }
        if self.guard.behind_for(now(), 60 * SECOND) { return Some((text::t("status.behind"), "quality")); }
        let capture = |key: &str| Some((text::t(key), "capture"));
        let side = self.sides.iter().find_map(|s| match &s.state { SideState::Off(_, e) if s.failures > 2 => Some((e.clone(), "quality")), _ => None });
        note.or(side).or_else(|| p.facts.notice.clone().map(|n| (n, "quality"))).or_else(|| if s.camera_silent.load(Relaxed) { capture("status.cameraBusy") } else { None }).or_else(|| match self.settings.capture.mode {
            CaptureMode::Window if self.settings.capture.apps.is_empty() => capture("status.captureNoApp"),
            CaptureMode::Window if p.want().window.is_none() => capture("status.captureGone"),
            CaptureMode::Window if s.window_gone.load(Relaxed) => capture(if p.want().window.is_some_and(|h| unsafe { IsWindow(Some(HWND(h as _))) }.as_bool()) { "status.captureNoPicture" } else { "status.captureGone" }),
            _ => None,
        }).or_else(|| p.sound().and_then(Sound::deaf).map(|d| (text::tf("status.audioDevice", &[&text::ltr(&d)]), "audio")))
            .or_else(|| self.spatial.load(Relaxed).then(|| (text::t("status.spatialSound"), "audio")))
    }
    fn status(&mut self) -> Status {
        let p = self.pipeline();
        let r = p.and_then(Pipeline::recorder);
        let (error, error_fix) = self.trouble().map_or((None, String::new()), |(e, f)| (Some(e), f.into()));
        let facts = p.map(|p| p.facts.clone()).unwrap_or_default();
        Status {
            version: rune_core::info::VERSION.into(), pid: std::process::id(), replay: p.is_some_and(Pipeline::replay_on), paused: self.paused, waiting_for_game: self.settings.replay.enabled && !self.paused && self.waits_for_game(),
            replay_seconds: p.map_or(0, |p| p.replay_seconds() as u32), replay_target: self.settings.replay.seconds, replay_on_disk: facts.on_disk,
            recording: matches!(self.record, Record::On { .. }), recording_paused: matches!(self.record, Record::On { paused: true, .. }),
            recording_seconds: r.as_ref().map_or(0.0, |r| r.seconds()), recording_bytes: r.as_ref().map_or(0, |r| r.bytes()),
            settings_wait: self.settings_wait,
            recording_file: match &self.record { Record::On { path, .. } | Record::Ending { path, .. } => Some(path.to_string_lossy().into_owned()), _ => None },
            fps: p.map_or(0.0, |p| p.stats().fps_milli.load(Relaxed) as f64 / 1000.0), dropped: p.map_or(0, |p| p.stats().late.load(Relaxed) + p.stats().lost.load(Relaxed)),
            encoder: facts.encoder, gpu: facts.gpu, width: facts.size.0, height: facts.size.1, game: self.games.now.as_ref().map(|g| g.name.clone()).unwrap_or_default(),
            last_clip: self.last_clip.as_ref().map(|p| p.to_string_lossy().into_owned()), last_shot: self.last_shot.as_ref().map(|p| p.to_string_lossy().into_owned()),
            error, error_fix, clips_folder: self.settings.output.folder.clone(), camera_on: self.settings.camera.enabled && p.is_some_and(|p| !p.stats().camera_silent.load(Relaxed)),
            quiet_rows: self.sound().map(Sound::quiet).unwrap_or_default(), keys_taken: self.hotkeys.taken.clone(), voice: self.voice.status(),
        }
    }

    // ------------------------------------------------------------ the icon

    fn show(&mut self) {
        let recording = matches!(self.record, Record::On { .. });
        RECORDING.store(recording, Relaxed);
        let hold = matches!(self.record, Record::On { paused: false, .. });
        if std::mem::replace(&mut self.awake, hold) != hold { unsafe { SetThreadExecutionState(if hold { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }); } }
        let on = self.pipeline().is_some_and(Pipeline::replay_on);
        // Shares of a screen fit only a clip that is a picture of that screen, whole.
        let whole = self.settings.capture.mode == CaptureMode::Screen && !(self.settings.camera.enabled && self.settings.camera.layout == rune_core::settings::CameraLayout::Vertical);
        trail::watch(self.pipeline().filter(|_| on && whole).map(|p| p.want().screen.rect), self.settings.replay.seconds);
        let key = |k: &str, id: &str| if k.is_empty() { String::new() } else { text::tf(id, &[k]) };
        let h = &self.settings.hotkeys;
        let (state, parts) = if self.error.is_some() && !on { (tray::State::Error, [text::t("status.error"), String::new()]) }
            else if recording { (tray::State::Recording, [text::t("status.recording"), key(&h.record, "toast.recordHint")]) }
            else if !self.settings.replay.enabled { (tray::State::Paused, [text::t("status.off"), String::new()]) }
            else if self.paused { (tray::State::Paused, [text::t("status.paused"), key(&h.toggle_buffer, "tray.tipResume")]) }
            else if self.waits_for_game() { (tray::State::Waiting, [text::t("status.waiting"), String::new()]) }
            else if on { (tray::State::Active, [text::tf("tray.tipOn", &[&text::duration(self.settings.replay.seconds as u64)]), key(&h.save, "tray.tipSave")]) }
            else { (tray::State::Waiting, [text::t("status.starting"), String::new()]) };
        let words: Vec<String> = parts.into_iter().filter(|p| !p.is_empty()).collect();
        let tip = text::tf("tray.tip", &[&words.join(" · ")]);
        let tip = if text::rtl() { format!("\u{202B}{tip}\u{202C}") } else { tip };
        self.tray.set(if self.flash { tray::State::Saved } else { state }, tip);
    }
    fn menu(&mut self) -> Vec<Item> {
        let h = &self.settings.hotkeys;
        let item = |id, words: String, key: &str| Item { id, text: words, key: key.into(), accent: false };
        let line = Item::default;
        let (recording, rec_paused) = match self.record { Record::On { paused, .. } => (true, paused), _ => (false, false) };
        let mut v = vec![];
        if let Some(u) = tips::update() { v.extend([Item { accent: true, ..item("update", text::tf("tray.update", &[&text::ltr(&u)]), "") }, line()]); }
        v.push(item("save", text::t("tray.save"), &h.save));
        if self.settings.replay.quick_enabled { v.push(item("quick", text::tf("tray.quick", &[&text::duration(self.settings.replay.quick_seconds as u64)]), &h.quick)); }
        v.push(item("screenshot", text::t("tray.screenshot"), &h.screenshot));
        if recording { v.push(item("pauseRecord", text::t(if rec_paused { "tray.resumeRecord" } else { "tray.pauseRecord" }), &h.effective_pause())); }
        else { v.push(item("toggle", text::t(if self.paused { "tray.resume" } else { "tray.pause" }), &h.toggle_buffer)); }
        v.push(item("record", text::t(if recording { "tray.recordStop" } else { "tray.recordStart" }), &h.record));
        v.push(line());
        v.push(item("folder", text::t("tray.openFolder"), ""));
        self.undo = self.undo.take().filter(|p| p.exists());
        let picture = |p: &PathBuf| library::kind_of(p) == Some(Kind::Picture);
        if let Some(p) = self.last() { v.push(item("share", text::t(if picture(&p) { "tray.shareLastShot" } else { "tray.share" }), "")); }
        if let Some(p) = &self.undo { v.push(item("deleteLast", text::t(if picture(p) { "tray.deleteLastShot" } else { "tray.deleteLast" }), "")); }
        v.push(item("open", text::t("tray.settings"), ""));
        v.push(line());
        v.push(item("exit", text::t("tray.exit"), ""));
        v
    }
    /// The last thing saved, still there.
    fn last(&self) -> Option<PathBuf> { self.undo.clone().or_else(|| self.last_clip.clone()).or_else(|| self.last_shot.clone()).filter(|p| p.exists()) }
    fn chosen(&mut self, id: &str) {
        match id {
            "folder" => { let f = self.clips_folder(); let _ = std::fs::create_dir_all(&f); rune_win::open(f); }
            "share" => if let Some(p) = self.last() { open_window(&["--share", &p.to_string_lossy()]); },
            "open" => open_window(&[]),
            "update" => open_window(&["--page", "status"]),
            id => self.action(id, false),
        }
    }
}
#[derive(Clone, Copy)]
enum Which { All, Quick, Last(u32) }

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) { if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(f) { warn!("no thread for {name}: {e}"); } }
/// Has Explorer make a file's picture, which it keeps.
fn thumbnail(file: &Path) {
    unsafe {
        let wide = rune_win::wide(file);
        let made = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(windows::core::PCWSTR(wide.as_ptr()), None).and_then(|f| f.GetImage(SIZE { cx: 256, cy: 256 }, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK));
        match made { Ok(b) => { let _ = windows::Win32::Graphics::Gdi::DeleteObject(b.into()); } Err(e) => info!("no picture of the clip for Explorer: {e}") }
    }
}
/// Small file work that must be done before Rune ends.
fn in_time(f: impl FnOnce() + Send + 'static) {
    struct Done;
    impl Drop for Done { fn drop(&mut self) { UNDER_WAY.fetch_sub(1, Relaxed); } }
    UNDER_WAY.fetch_add(1, Relaxed);
    let done = Done;
    behind(move || { let _done = done; f(); });
}
static UNDER_WAY: AtomicUsize = AtomicUsize::new(0);
/// Small file work, behind everything else.
fn behind(f: impl FnOnce() + Send + 'static) { spawn("Files", move || { perf::background_thread(); rune_win::com(false); f(); }); }
/// Clips can be written there; else whether Windows refused it.
fn usable(folder: &Path) -> Result<(), bool> {
    if folder.as_os_str().is_empty() { return Err(false); }
    let probe = folder.join(format!(".rune-{}", std::process::id()));
    let r = std::fs::create_dir_all(folder).and_then(|_| std::fs::write(&probe, b""));
    let _ = std::fs::remove_file(probe);
    r.map_err(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
}
/// Under the user's own folders, or everyone's: what security programs guard.
fn guarded(folder: &Path) -> bool { ["USERPROFILE", "PUBLIC"].iter().filter_map(std::env::var_os).chain(rune_win::videos_folder().map(Into::into)).any(|root| folder.starts_with(root)) }
/// What a failed write is to the user.
fn reason(e: &std::io::Error) -> &'static str { if matches!(e.raw_os_error(), Some(112 | 39)) || e.kind() == std::io::ErrorKind::StorageFull { "toast.notSaved.disk" } else { "toast.notSaved.write" } }
/// The run value. A run with a data folder of its own never touches the installed one's.
fn autostart(on: bool) {
    if rune_core::paths::own_data() { return; }
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    let value = rune_core::info::RUN_VALUE;
    let has = rune_win::reg::read_string(windows::Win32::System::Registry::HKEY_CURRENT_USER, KEY, value);
    let Ok(exe) = std::env::current_exe() else { return };
    let command = format!("\"{}\" --background", exe.display());
    if on && has.as_deref() != Some(&command) { rune_win::reg::write_string(KEY, value, &command); }
    // Another program's of that name (the original Kairos) stays.
    if !on && has.is_some_and(|h| h.to_lowercase().contains(&exe.to_string_lossy().to_lowercase())) { rune_win::reg::delete_value(KEY, value); }
}
