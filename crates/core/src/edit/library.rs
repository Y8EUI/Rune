//! What Rune brings for an edit: fonts and sound effects. A project keeps them by name ("kairos:sound/pop"),
//! never by path: the program's folder changes with every update.
use crate::paths::asset;
use std::path::PathBuf;

/// The 20 sound effects, in the order the library shows them; their words are `editor.sfx.<name>`.
pub const SOUNDS: [&str; 20] = ["whoosh", "whoosh-low", "pop", "click", "ding", "hit", "boom", "riser", "drop", "scratch",
    "camera", "swipe", "tick", "error", "success", "laser", "coin", "glitch", "rewind", "heartbeat"];

pub struct Font {
    pub key: &'static str,
    /// The family's name in the file (and as it is shown).
    pub family: &'static str,
    /// The file in assets/fonts; none: Windows's own.
    pub file: Option<&'static str>,
    pub weight: u16,
    /// Has no Arabic letters.
    pub latin: bool,
}
const fn font(key: &'static str, family: &'static str, file: &'static str, weight: u16, latin: bool) -> Font { Font { key, family, file: Some(file), weight, latin } }
pub const FONTS: [Font; 13] = [
    Font { key: "segoe", family: "Segoe UI", file: None, weight: 600, latin: false },
    font("almarai", "Almarai", "Almarai-ExtraBold.ttf", 800, false),
    font("lalezar", "Lalezar", "Lalezar-Regular.ttf", 400, false),
    font("rakkas", "Rakkas", "Rakkas-Regular.ttf", 400, false),
    font("ruqaa", "Aref Ruqaa", "ArefRuqaa-Bold.ttf", 700, false),
    font("cairo", "Cairo", "Cairo-Bold.ttf", 700, false),
    font("tajawal", "Tajawal", "Tajawal-Bold.ttf", 700, false),
    font("changa", "Changa", "Changa-SemiBold.ttf", 600, false),
    font("reemkufi", "Reem Kufi", "ReemKufi-Regular.ttf", 400, false),
    font("lemonada", "Lemonada", "Lemonada-SemiBold.ttf", 600, false),
    font("montserrat", "Montserrat", "Montserrat-ExtraBold.ttf", 800, true),
    font("oswald", "Oswald", "Oswald-Bold.ttf", 700, true),
    font("russo", "Russo One", "RussoOne-Regular.ttf", 400, true),
];
/// The font of a key (an unknown one: the default).
pub fn font_of(key: &str) -> &'static Font { FONTS.iter().find(|f| f.key == key).unwrap_or(&FONTS[0]) }
/// The fonts as a language wants them: Latin ones first but in Arabic.
pub fn fonts_for(language: &str) -> Vec<&'static Font> {
    let mut all: Vec<_> = FONTS.iter().collect();
    if language != "ar" { all[1..].sort_by_key(|f| !f.latin); }
    all
}
pub fn default_font(language: &str) -> &'static str { if matches!(language, "ar" | "zh-Hans") { "segoe" } else { "montserrat" } }

const SOUND: &str = "kairos:sound/";
/// What a project keeps for a sound effect.
pub fn sound_file(name: &str) -> String { format!("{SOUND}{name}") }

/// A name that can only be a file in its own folder.
fn plain(s: &str) -> bool { !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') }
/// The file to open for what a project keeps; a name that is not ours leads to no file.
pub fn resolve(file: &str) -> PathBuf {
    if let Some(name) = file.strip_prefix(SOUND) { return if plain(name) { asset(&format!("sounds/{name}.wav")) } else { PathBuf::new() }; }
    // An edit made with an earlier version may still name a picture Rune no longer brings: nothing shows there.
    if file.starts_with("kairos:") { return PathBuf::new(); }
    PathBuf::from(file)
}
