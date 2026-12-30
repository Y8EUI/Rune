//! Keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods { pub ctrl: bool, pub shift: bool, pub alt: bool }
impl Mods {
    pub const NONE: Mods = Mods { ctrl: false, shift: false, alt: false };
    pub const CTRL: Mods = Mods { ctrl: true, ..Mods::NONE };
    pub const SHIFT: Mods = Mods { shift: true, ..Mods::NONE };
    pub const ALT: Mods = Mods { alt: true, ..Mods::NONE };
    pub const CTRL_SHIFT: Mods = Mods { ctrl: true, shift: true, alt: false };
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key { pub vk: u16, pub mods: Mods, pub repeat: bool }

/// Virtual key codes, as Windows has them. A letter's or digit's is its capital's own code: `b'S' as u16`.
pub mod vk {
    pub const BACK: u16 = 0x08; pub const TAB: u16 = 0x09; pub const RETURN: u16 = 0x0D; pub const SHIFT: u16 = 0x10; pub const CONTROL: u16 = 0x11; pub const MENU: u16 = 0x12;
    pub const ESCAPE: u16 = 0x1B; pub const SPACE: u16 = 0x20; pub const PRIOR: u16 = 0x21; pub const NEXT: u16 = 0x22; pub const END: u16 = 0x23; pub const HOME: u16 = 0x24;
    pub const LEFT: u16 = 0x25; pub const UP: u16 = 0x26; pub const RIGHT: u16 = 0x27; pub const DOWN: u16 = 0x28; pub const INSERT: u16 = 0x2D; pub const DELETE: u16 = 0x2E;
    pub const LWIN: u16 = 0x5B; pub const RWIN: u16 = 0x5C; pub const APPS: u16 = 0x5D; pub const F1: u16 = 0x70;
    pub const OEM_COMMA: u16 = 0xBC; pub const OEM_PERIOD: u16 = 0xBE; pub const OEM_PLUS: u16 = 0xBB; pub const OEM_MINUS: u16 = 0xBD;
}
