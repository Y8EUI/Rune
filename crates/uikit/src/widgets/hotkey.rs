use crate::input::vk;
use crate::layout::*;
use crate::text::Text;
use crate::ui::{Response, Ui};
use rune_core::text::t;

/// What a hotkey box caught.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hotkey {
    Keys { vk: u16, ctrl: bool, alt: bool, shift: bool, win: bool },
    /// A pad's buttons held together: XInput's bits, and the triggers as 0x10000 (left) and 0x20000 (right).
    Pad(u32),
}
const PAD: [(&str, u32); 16] = [("View", 0x20), ("Menu", 0x10), ("LB", 0x100), ("RB", 0x200), ("LT", 0x1_0000), ("RT", 0x2_0000), ("LS", 0x40), ("RS", 0x80), ("Up", 1), ("Down", 2), ("Left", 4), ("Right", 8), ("A", 0x1000), ("B", 0x2000), ("X", 0x4000), ("Y", 0x8000)];
/// As the settings file writes it: "Alt+F8", "Ctrl+Shift+S", "Pad+LB+RB", "Mouse4".
impl std::fmt::Display for Hotkey {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match *self {
            Hotkey::Pad(b) => { f.write_str("Pad")?; for (n, bit) in PAD { if b & bit != 0 { write!(f, "+{n}")?; } } Ok(()) }
            Hotkey::Keys { vk, ctrl, alt, shift, win } => {
                for (on, n) in [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+"), (win, "Win+")] { if on { f.write_str(n)?; } }
                f.write_str(&key_name(vk).unwrap_or_default())
            }
        }
    }
}
/// The original's names (.NET's `Keys`), so both programs read the same settings.
fn key_name(vk: u16) -> Option<String> {
    Some(match vk {
        0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
        0x60..=0x69 => format!("NumPad{}", vk - 0x60),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => match vk {
            0x04 => "MouseMiddle", 0x05 => "Mouse4", 0x06 => "Mouse5", 0x08 => "Back", 0x09 => "Tab", 0x0D => "Return", 0x13 => "Pause", 0x14 => "Capital", 0x1B => "Escape", 0x20 => "Space", 0x21 => "PageUp", 0x22 => "Next",
            0x23 => "End", 0x24 => "Home", 0x25 => "Left", 0x26 => "Up", 0x27 => "Right", 0x28 => "Down", 0x2C => "PrintScreen", 0x2D => "Insert", 0x2E => "Delete", 0x5D => "Apps",
            0x6A => "Multiply", 0x6B => "Add", 0x6C => "Separator", 0x6D => "Subtract", 0x6E => "Decimal", 0x6F => "Divide", 0x90 => "NumLock", 0x91 => "Scroll",
            0xAD => "VolumeMute", 0xAE => "VolumeDown", 0xAF => "VolumeUp", 0xB0 => "MediaNextTrack", 0xB1 => "MediaPreviousTrack", 0xB2 => "MediaStop", 0xB3 => "MediaPlayPause",
            0xBA => "Oem1", 0xBB => "Oemplus", 0xBC => "Oemcomma", 0xBD => "OemMinus", 0xBE => "OemPeriod", 0xBF => "Oem2", 0xC0 => "Oem3", 0xDB => "Oem4", 0xDC => "Oem5", 0xDD => "Oem6", 0xDE => "Oem7", 0xDF => "Oem8", 0xE2 => "Oem102",
            _ => return None,
        }.into(),
    })
}

/// A box that takes the next keys, mouse button (middle, side) or pad buttons pressed while it is chosen, written the
/// settings' way. Backspace empties it, Esc leaves it.
pub struct HotkeyBox<'a> { v: &'a mut String, w: f32, pad: bool, taken: bool }
#[derive(Default)]
struct State { on: bool, pads: Pads, most: u32, held_before: [u32; 4], which: Option<usize> }
impl<'a> HotkeyBox<'a> {
    pub fn new(v: &'a mut String) -> HotkeyBox<'a> { HotkeyBox { v, w: 190.0, pad: true, taken: false } }
    pub fn width(mut self, px: f32) -> Self { self.w = px; self }
    pub fn no_pad(mut self) -> Self { self.pad = false; self }
    /// Shown as a problem (another action has the same keys).
    pub fn taken(mut self, yes: bool) -> Self { self.taken = yes; self }
    /// `Response::focused` is true while it listens: the program's own hotkeys should rest then.
    #[track_caller]
    pub fn show(self, ui: &mut Ui) -> Response {
        let id = ui.id();
        let sense = Sense::CLICK | Sense::FOCUS | Sense::TEXT;
        let mut r = ui.respond(id, sense);
        if r.clicked { ui.focus(id); }
        let mut s: State = ui.take(id);
        let listens = r.focused;
        if listens {
            if !s.on { s = State { on: true, ..Default::default() }; s.held_before = s.pads.look(); }
            ui.win.keys_taken = true;
            ui.acts.text.clear();
            let mut got = None;
            for k in std::mem::take(&mut ui.acts.keys) {
                match k.vk {
                    vk::ESCAPE => { ui.unfocus(); }
                    vk::BACK | vk::DELETE if k.mods == crate::Mods::NONE => got = Some(String::new()),
                    vk::TAB | vk::SHIFT | vk::CONTROL | vk::MENU | vk::LWIN | vk::RWIN | 0xA0..=0xA5 => {}
                    vk => if key_name(vk).is_some() { got = Some(Hotkey::Keys { vk, ctrl: k.mods.ctrl, alt: k.mods.alt, shift: k.mods.shift, win: win_held() }.to_string()); }
                }
            }
            if self.pad {
                // The most buttons held together on one pad, once they are all let go; those held from before do not count.
                let now = s.pads.look();
                for (b, n) in s.held_before.iter_mut().zip(now) { *b &= n; }
                let fresh = |i: usize| now[i] & !s.held_before[i];
                if s.which.is_none() { s.which = (0..4).find(|&i| fresh(i) != 0); }
                if let Some(i) = s.which {
                    if fresh(i).count_ones() > s.most.count_ones() { s.most = fresh(i); }
                    if fresh(i) == 0 { got = Some(Hotkey::Pad(s.most).to_string()); }
                }
                ui.repaint_after(33);
            }
            if let Some(g) = got { r.changed = *self.v != g; *self.v = g; ui.unfocus(); }
        } else if s.on { s = State::default(); ui.win.keys_taken = false; }
        ui.keep(id, s);

        let h = ui.fade(id.with("h"), r.hovered);
        let f = ui.fade(id.with("f"), listens);
        let th = &ui.theme;
        let line = if self.taken { th.warning } else { th.stroke_strong.mix(th.control_stroke, h).mix(th.accent, f) };
        let bg = th.field.mix(th.field_hover, h);
        let words = if listens { t("hotkeys.press") } else if self.v.is_empty() { t("hotkeys.none") } else { String::new() };
        let quiet = if listens { th.accent_text } else { th.text2 };
        ui.boxed(id, Kind::Row, lay().size(self.w, 36.0).pad_xy(12.0, 0.0).center().radius(18.0).bg(bg).stroke(line, 1.0 + 0.5 * f), sense, |ui| {
            let m = ui.me();
            (m.cursor, m.role, m.name) = (Some(Cursor::Hand), Role::Field, Some(self.v.as_str().into()));
            if words.is_empty() { ui.key_caps(self.v, None); } else { ui.text(Text::new(words).size(12.0).color(quiet)); }
        });
        r
    }
}
fn win_held() -> bool { use windows::Win32::UI::Input::KeyboardAndMouse::*; unsafe { GetKeyState(VK_LWIN.0 as i32) < 0 || GetKeyState(VK_RWIN.0 as i32) < 0 } }

/// XInput, loaded only once a box listens.
#[derive(Default)]
struct Pads(Option<Read>);
type Read = unsafe extern "system" fn(u32, *mut windows::Win32::UI::Input::XboxController::XINPUT_STATE) -> u32;
impl Pads {
    fn look(&mut self) -> [u32; 4] {
        use windows::Win32::System::LibraryLoader::*;
        use windows::core::{s, w};
        if self.0.is_none() {
            // SAFETY: the function's own signature, from Windows's own library.
            self.0 = unsafe { LoadLibraryExW(w!("xinput1_4.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok().and_then(|m| GetProcAddress(m, s!("XInputGetState"))).map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, Read>(f)) };
        }
        let Some(read) = self.0 else { return [0; 4] };
        std::array::from_fn(|i| {
            let mut s = Default::default();
            if unsafe { read(i as u32, &mut s) } != 0 { return 0; }
            let g = s.Gamepad;
            g.wButtons.0 as u32 | (g.bLeftTrigger > 127) as u32 * 0x1_0000 | (g.bRightTrigger > 127) as u32 * 0x2_0000
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn written_as_the_settings_are() {
        let k = |vk, ctrl, alt, shift| Hotkey::Keys { vk, ctrl, alt, shift, win: false }.to_string();
        assert_eq!(k(0x77, false, true, false), "Alt+F8");
        assert_eq!(k(b'S' as u16, true, false, true), "Ctrl+Shift+S");
        assert_eq!(k(5, false, false, false), "Mouse4");
        assert_eq!(Hotkey::Pad(0x220).to_string(), "Pad+View+RB");
    }
}
