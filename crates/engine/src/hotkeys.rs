//! The hotkeys, on the main thread. Windows tells of most itself, at no cost. A key games use too (F9 alone) is left to the
//! game and only watched as it is typed; a mouse button is looked at thirty times a second, as Windows tells of a mouse
//! only with every move. The same for a key another app took. Nothing of a kind that is not set is watched.
use crate::pads::Pads;
use rune_core::keys::*;
use rune_core::{info, warn};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The timer of the looks at the mouse's buttons.
pub const TIMER: usize = 20;

pub struct Hotkeys {
    window: HWND, actions: Vec<(String, Combo)>, registered: Vec<usize>, watched: Matcher, typed: bool, looks: bool, pads: Option<Pads>,
    /// Keys another app holds.
    pub taken: Vec<String>,
    post: std::sync::Arc<dyn Fn(String) + Send + Sync>,
}
impl Hotkeys {
    /// `post` hands an action to the main thread from any other.
    pub fn new(window: HWND, post: impl Fn(String) + Send + Sync + 'static) -> Hotkeys {
        Hotkeys { window, actions: vec![], registered: vec![], watched: Matcher::default(), typed: false, looks: false, pads: None, taken: vec![], post: std::sync::Arc::new(post) }
    }
    /// Watches these keys instead of the last ones; none: nothing.
    pub fn set(&mut self, keys: &[(String, String)]) {
        self.clear();
        self.actions = keys.iter().filter_map(|(a, k)| Some((a.clone(), Combo::parse(k)?))).collect();
        self.taken.clear();
        let mut watch = vec![];
        for (i, (action, c)) in self.actions.iter().enumerate() {
            if c.is_pad() { continue; }
            if c.for_windows() {
                let mods = [(CTRL, MOD_CONTROL), (ALT, MOD_ALT), (SHIFT, MOD_SHIFT), (WIN, MOD_WIN)].iter().filter(|m| c.mods & m.0 != 0).fold(MOD_NOREPEAT, |a, m| a | m.1);
                match unsafe { RegisterHotKey(Some(self.window), i as i32 + 1, mods, c.vk as u32) } {
                    Ok(()) => { self.registered.push(i); continue; }
                    Err(e) => { warn!("hotkey: {c} for {action} is another app's ({e}): watched as it is typed"); self.taken.push(c.to_string()); }
                }
            }
            watch.push((i, *c));
        }
        self.looks = watch.iter().any(|w| is_mouse(w.1.vk));
        self.typed = watch.iter().any(|w| !is_mouse(w.1.vk));
        self.watched = Matcher::new(watch);
        self.watched.prime(&states(self.watched.watched()));
        if self.typed { self.raw(true); }
        if self.looks { unsafe { SetTimer(Some(self.window), TIMER, 33, None); } }
        let pads: Vec<(usize, Combo)> = self.actions.iter().enumerate().filter(|a| a.1.1.is_pad()).map(|(i, a)| (i, a.1)).collect();
        if !pads.is_empty() {
            let (names, post) = (self.actions.iter().map(|a| a.0.clone()).collect::<Vec<_>>(), self.post.clone());
            self.pads = Pads::start(pads, move |i| if let Some(a) = names.get(i) { post(a.clone()); });
        }
        info!("hotkeys: {}", self.actions.iter().map(|(a, c)| format!("{a} {c}")).collect::<Vec<_>>().join(", "));
    }
    pub fn clear(&mut self) {
        for i in self.registered.drain(..) { unsafe { let _ = UnregisterHotKey(Some(self.window), i as i32 + 1); } }
        if std::mem::take(&mut self.typed) { self.raw(false); }
        if std::mem::take(&mut self.looks) { unsafe { let _ = KillTimer(Some(self.window), TIMER); } }
        self.pads = None;
        self.watched = Matcher::default();
        self.actions.clear();
    }
    fn raw(&self, on: bool) {
        let d = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE }, hwndTarget: if on { self.window } else { HWND::default() } };
        if let Err(e) = unsafe { RegisterRawInputDevices(&[d], size_of::<RAWINPUTDEVICE>() as u32) } && on { warn!("hotkeys: keys cannot be watched: {e}"); }
    }
    /// WM_HOTKEY.
    pub fn told(&self, id: usize) -> Option<String> { self.actions.get(id.wrapping_sub(1)).map(|a| a.0.clone()) }
    /// WM_INPUT, or the looks' timer: the actions whose keys just went down.
    pub fn look(&mut self) -> Vec<String> {
        let mut fired = vec![];
        self.watched.look(&states(self.watched.watched()), |i| fired.push(i));
        fired.into_iter().filter_map(|i| self.actions.get(i).map(|a| a.0.clone())).collect()
    }
    /// WM_DEVICECHANGE.
    pub fn devices_changed(&self) { if let Some(p) = &self.pads { p.changed(); } }
}
impl Drop for Hotkeys { fn drop(&mut self) { self.clear(); } }

fn states(watched: &[u8]) -> [u8; 256] {
    let mut s = [0; 256];
    for &vk in watched.iter().chain(&MODIFIERS) {
        let v = unsafe { GetAsyncKeyState(vk as i32) } as u16;
        s[vk as usize] = if v & 0x8000 != 0 { DOWN } else { 0 } | if v & 1 != 0 { TAPPED } else { 0 };
    }
    s
}
