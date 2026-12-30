//! The caption's emoji: popular ones for game clips first, then by kind. All are old enough for every phone; Windows's
//! own emoji font draws them.
use rune_core::text::t;
use rune_uikit::*;

const TABS: [(&str, &str, &str); 6] = [
    ("share.emoji.popular", "🔥", "🔥 😂 🤣 💀 😱 🤯 😎 🥶 😤 😭 🙏 👀 💯 👑 🏆 🎮 🕹️ 🎯 ⚡ 💥 💪 👏 🙌 🤝 ✨ 🚀 ❤️ 😈 👻 🎉 🍿 ⚔️ 🛡️ 🧠 🤡 😏 🥵 🎬 ✅ ⭐"),
    ("share.emoji.faces", "😀", "😀 😃 😄 😁 😆 😅 🤣 😂 🙂 🙃 😉 😊 😇 🥰 😍 🤩 😘 😋 😛 😜 🤪 😝 🤑 🤗 🤭 🤫 🤔 🤐 🤨 😐 😑 😶 😏 😒 🙄 😬 😌 😔 😪 🤤 😴 😷 🤒 🤕 🤢 🤮 🤧 🥵 🥶 🥴 😵 🤯 🤠 🥳 😎 🤓 🧐 😕 😟 🙁 ☹️ 😮 😯 😲 😳 🥺 😦 😧 😨 😰 😥 😢 😭 😱 😖 😣 😞 😓 😩 😫 😤 😡 😠 🤬 😈 👿 💀 ☠️ 💩 🤡 👹 👺 👻 👽 👾 🤖"),
    ("share.emoji.hands", "👍", "👋 🤚 🖐️ ✋ 🖖 👌 🤌 🤏 ✌️ 🤞 🤟 🤘 🤙 👈 👉 👆 👇 ☝️ 👍 👎 ✊ 👊 🤛 🤜 👏 🙌 👐 🤲 🤝 🙏 ✍️ 💅 🤳 💪 🦾 🦵 👀 👁️ 🧠 🫀"),
    ("share.emoji.games", "🎮", "🎮 🕹️ 🎯 🎲 🧩 ♟️ 🎳 🏆 🥇 🥈 🥉 🏅 🎖️ ⚽ 🏀 🏈 ⚾ 🎾 🏐 🏉 🥊 🥋 ⛳ 🏹 🎣 🛹 🏂 🏋️ 🤺 🏎️ 🏁 🎬 🎧 🎤 🎸 🎹 🥁 🎺 📸 🎥 ⚔️ 🛡️ 🗡️ 🔫 💣 🧨 🪓 🔪 💰 💎 🗺️ 🧭 🏰 🚀 🛸 🚁"),
    ("share.emoji.symbols", "❤️", "❤️ 🧡 💛 💚 💙 💜 🖤 🤍 🤎 💔 ❣️ 💕 💞 💓 💗 💖 💘 💝 💯 💢 💥 💫 💦 💨 💬 💭 💤 ✨ 🌟 ⭐ ⚡ 🔥 🌈 ☀️ ❄️ ✅ ❌ ⚠️ 🔔 🎉 🎊 🎁 🏳️ 🏴 🚩 🔴 🟠 🟡 🟢 🔵 🟣 ⚫ ⚪ 🆕 🆒 🆙 🔝 🔞 ⏰ ⌛"),
    ("share.emoji.nature", "🐶", "🐶 🐱 🐭 🐹 🐰 🦊 🐻 🐼 🐨 🐯 🦁 🐮 🐷 🐸 🐵 🙈 🙉 🙊 🐔 🐧 🐦 🦅 🦉 🐺 🐗 🐴 🦄 🐝 🦋 🐌 🐞 🐢 🐍 🦖 🦕 🐙 🦈 🐬 🐳 🐊 🍕 🍔 🍟 🌭 🌮 🍿 🍩 🍪 🎂 🍫 🍺 ☕ 🥤 🍉 🍓 🍒 🌹 🌵 🍀 🌙"),
];
const ACROSS: usize = 9;
const CELL: f32 = 36.0;

#[derive(Default)]
pub struct Emoji { pub open: bool, tab: usize }
impl Emoji {
    /// The list under `by` while it is open; the one pressed. It stays open for more.
    pub fn show(&mut self, ui: &mut Ui, by: &Response) -> Option<&'static str> {
        let (mut open, mut tab, mut hit) = (self.open, self.tab, None);
        ui.popup(by, &mut open, PopupOptions { side: Side::BelowEnd, pad: 10.0, ..Default::default() }, |ui| ui.ltr(|ui| ui.col(lay().w(ACROSS as f32 * CELL + 10.0).gap(8.0), |ui| {
            ui.row(lay().gap(4.0), |ui| for (n, (name, icon, _)) in TABS.iter().enumerate() {
                let on = n == tab;
                let r = ui.key(n, |ui| ui.canvas(lay().grow().h(38.0).radius(10.0), Sense::CLICK | Sense::FOCUS, |p, r| {
                    let b = p.rect();
                    let h = p.anim(r.id.with("h"), (r.hovered || on) as u8 as f32, 120.0);
                    let (bg, bar) = (p.theme().hover_fill, p.theme().accent_text);
                    p.fill(b, 10.0, bg.fade(h));
                    p.text(Rect::around(b.center() - vec2(0.0, 1.0), b.w, 26.0), Text::new(*icon).size(18.0).center());
                    if on { p.fill(rect(b.w / 2.0 - 10.0, b.h - 3.0, 20.0, 2.5), 1.25, bar); }
                }));
                let name = t(name);
                ui.name(r.id, &name, Role::Choice);
                if r.clicked { tab = n; }
                ui.tip(&r, name);
            });
            ui.divider();
            let all: Vec<&'static str> = TABS[tab].2.split(' ').collect();
            ui.key(tab, |ui| ui.scroll(lay().h(CELL * 5.0), |ui| ui.rows(all.len().div_ceil(ACROSS), CELL, 0.0, |ui, row| ui.row(lay(), |ui| {
                for (n, e) in all.iter().enumerate().skip(row * ACROSS).take(ACROSS) {
                    let r = ui.key(n, |ui| ui.canvas(lay().size(CELL, CELL).radius(9.0), Sense::CLICK | Sense::FOCUS, |p, r| {
                        let b = p.rect();
                        let h = p.anim(r.id.with("h"), r.hovered as u8 as f32, 90.0);
                        let bg = p.theme().ghost_hover;
                        p.fill(b, 9.0, bg.fade(h));
                        p.text(b, Text::new(*e).size(if r.down { 19.0 } else { 21.0 }).center());
                    }));
                    ui.name(r.id, e, Role::Button);
                    if r.clicked { hit = Some(*e); }
                }
            }))));
        })));
        (self.open, self.tab) = (open, tab);
        hit
    }
}

/// Types it where the caret of the window's field is, as Windows's own emoji panel does.
pub fn type_into(window: &WinState, e: &str) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CHAR};
    // SAFETY: plain messages to this program's own window.
    for u in e.encode_utf16() { unsafe { let _ = PostMessageW(Some(window.handle()), WM_CHAR, WPARAM(u as usize), LPARAM(1)); } }
}
