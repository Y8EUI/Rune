//! What things are called and which icon and colour they have, the same on the timeline and in the properties.
use rune_core::edit::*;
use rune_core::text::t;
use rune_uikit::{Color, Theme};
use std::path::Path;

/// Each stands under the word of the one it took the place of, which edits of 1.0 may still have.
pub fn effect(kind: EffectKind) -> String {
    use EffectKind::*;
    t(match kind {
        Quake | Shake => "editor.fx.shake", Beat | ZoomPunch => "editor.fx.zoompunch", Lightning | Flash => "editor.fx.flash", Prism | RgbSplit => "editor.fx.rgbsplit", Static | Glitch => "editor.fx.glitch",
        Veil | Vignette => "editor.fx.vignette", Trace | MotionBlur => "editor.fx.motionblur", Reel | OldFilm => "editor.fx.oldfilm", Halo | Glow => "editor.fx.glow", Tape | Vhs => "editor.fx.vhs",
    })
}
pub fn look(l: Look) -> String {
    use Look::*;
    t(match l {
        None => "editor.look.none", Dune | Warm => "editor.look.warm", Dusk | Golden => "editor.look.golden", Epic | Cinematic => "editor.look.cinematic", Oasis | Teal => "editor.look.teal", Moon | Night => "editor.look.night",
        Frost | Cool => "editor.look.cool", Bright | Vivid => "editor.look.vivid", Ink | Mono => "editor.look.mono", Film | Retro => "editor.look.retro", Dust | Grain => "editor.look.grain", Edge | Sharp => "editor.look.sharp", Pop => "editor.look.pop",
    })
}
pub fn transition(k: Transition) -> String { t(match k { Transition::None => "editor.transition.none", Transition::Fade => "editor.transition.fade", Transition::FadeBlack => "editor.transition.black", Transition::Wipe => "editor.transition.wipe", Transition::Slide => "editor.transition.slide" }) }
pub fn shape(k: ShapeKind) -> String { t(match k { ShapeKind::Arrow => "editor.layer.arrow", ShapeKind::Ellipse => "editor.layer.circle", ShapeKind::Rectangle => "editor.layer.box" }) }

fn stem(f: &str) -> String { Path::new(f).file_stem().unwrap_or_default().to_string_lossy().into_owned() }
/// A file's name, or a sound effect's own.
pub fn file(f: &str) -> String {
    if let Some(s) = f.strip_prefix("kairos:sound/") { return t(&format!("editor.sfx.{s}")); }
    if f.starts_with("kairos:") { return t("editor.page.image"); }
    stem(f)
}
pub fn item(i: &Item) -> String {
    match &i.what {
        What::Text(x) if x.text.trim().is_empty() => t("editor.page.text"),
        What::Text(x) => x.text.split_whitespace().collect::<Vec<_>>().join(" "),
        What::Stroke(_) => t("editor.layer.drawing"),
        What::Shape(s) => shape(s.kind),
        What::Blur(_) => t("editor.page.blur"),
        What::Image(x) => file(&x.file),
        What::Video(x) => stem(&x.file),
        What::Effect(e) => effect(e.kind),
        What::Sound(s) if s.kind == SoundKind::Voice => format!("{} {}", t("editor.voice.track"), stem(&s.file)),
        What::Sound(s) if s.kind == SoundKind::Clip => t("editor.partSound"),
        What::Sound(s) => file(&s.file),
    }
}
pub fn icon(i: &Item) -> &'static str {
    match &i.what {
        What::Text(x) if x.group.is_some() => "closed-captioning",
        What::Text(_) => "text-t",
        What::Stroke(_) => "scribble",
        What::Shape(s) => match s.kind { ShapeKind::Arrow => "arrow-up-right", ShapeKind::Ellipse => "circle", ShapeKind::Rectangle => "square" },
        What::Blur(_) => "drop-half",
        What::Image(_) => "image",
        What::Video(_) => "video",
        What::Effect(_) => "sparkle",
        What::Sound(s) => if s.kind == SoundKind::Voice { "microphone" } else { "music-notes" },
    }
}
pub fn family_icon(f: Family) -> &'static str { match f { Family::Effects => "sparkle", Family::Text => "text-t", Family::Captions => "closed-captioning", Family::Over => "image", Family::Blur => "drop-half", Family::Sound => "music-notes" } }
/// A track's name: the one it was given, else its family's, numbered from the second on.
pub fn track(p: &Project, track: &Track) -> String {
    if let Some(n) = track.name.as_deref().filter(|n| !n.is_empty()) { return n.into(); }
    let same: Vec<Id> = p.tracks.iter().filter(|t| t.family == track.family).map(|t| t.id).collect();
    let at = same.iter().position(|i| *i == track.id).unwrap_or(0);
    let nth = if track.family == Family::Sound { at + 1 } else { same.len() - at };
    let name = t(match track.family { Family::Effects => "editor.lib.effects", Family::Text => "editor.tile.text", Family::Captions => "editor.layer.captions", Family::Over => "editor.track.over", Family::Blur => "editor.page.blur", Family::Sound => "editor.tile.sound" });
    if nth > 1 { format!("{name} {nth}") } else { name }
}
/// One of the clip's own sound tracks, by the name the recorder gave it: what is shown, and its icon.
pub fn own_track(p: &Project, n: usize) -> (String, &'static str) {
    let Some(s) = p.sources.first() else { return (t("editor.allSound"), "speaker-high") };
    let name = s.tracks.get(s.own_tracks().start + n).map_or("", String::as_str);
    let named = |k: &str, icon| (t(k), icon);
    match name {
        "Game" => named("audio.game", "game-controller"),
        "Microphone" => named("audio.mic", "microphone"),
        "Other sounds" | "System" => named("audio.otherSounds", "speaker-high"),
        "Discord" => (name.into(), "chats-circle"),
        "" if s.own_tracks().len() < 2 => named("editor.allSound", "speaker-high"),
        "" => (rune_core::text::tf("audio.trackN", &[&(n + 1).to_string()]), "waveform"),
        _ => (name.into(), "waveform"),
    }
}

// Apart from each other also for eyes that miss red or green, and none near the accent: that is for what is chosen.
pub const VIDEO: Color = Color::rgb(0x7AB8F3);
pub const SOUND: Color = Color::rgb(0x64B685);
pub fn family_color(f: Family) -> Color {
    match f { Family::Text => Color::rgb(0xF291B4), Family::Captions => Color::rgb(0xB286E0), Family::Effects => Color::rgb(0xD3E27E), Family::Over => Color::rgb(0x7DE3DA), Family::Blur => Color::rgb(0x748A9F), Family::Sound => SOUND }
}
pub fn color(i: &Item) -> Color {
    match &i.what { What::Shape(_) => family_color(Family::Captions), What::Stroke(_) => family_color(Family::Effects), _ => family_color(i.family()) }
}
/// A bar's fill: its colour mixed into the panel.
pub fn fill(t: &Theme, c: Color) -> Color { if t.light { Color::WHITE.mix(c, 0.5) } else { t.hero.opaque().mix(c, 0.34) } }

/// "0:02.5", "1:02:03".
pub fn clock(seconds: f64, tenths: bool) -> String {
    let all = (seconds.max(0.) * 10. + 1e-6).floor() as u64;
    let s = all / 10;
    let mut o = if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
    if tenths { o += &format!(".{}", all % 10); }
    o
}
