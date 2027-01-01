//! What an edit did to its clip, in the editor's own words for it: the page of edits says so without opening one.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Did { Cut, Speed, Text, Captions, Zoom, Frame, Crop, Colours, Blur, Draw, Shapes, Sound, Transitions, Files, Effects }
impl Did {
    /// Its name's key.
    pub fn name(self) -> &'static str {
        match self {
            Did::Cut => "editor.tile.trim", Did::Speed => "editor.tile.speed", Did::Text => "editor.tile.text", Did::Captions => "editor.tile.captions", Did::Zoom => "editor.tile.zoom",
            Did::Frame => "editor.tile.frame", Did::Crop => "editor.tile.crop", Did::Colours => "editor.tile.colors", Did::Blur => "editor.tile.blur", Did::Draw => "editor.tile.draw",
            Did::Shapes => "editor.tile.shapes", Did::Sound => "editor.tile.sound", Did::Transitions => "editor.tile.transitions", Did::Files => "editor.lib.media", Did::Effects => "editor.lib.effects",
        }
    }
}
impl Project {
    /// Everything that was done to the clip and how often, in the order of the editor's tools.
    pub fn did(&self) -> Vec<(Did, u32)> {
        let items = |f: &dyn Fn(&Item) -> bool| self.items.iter().filter(|i| f(i)).count() as u32;
        let parts = |f: &dyn Fn(&Part) -> bool| self.parts.iter().filter(|p| f(p)).count() as u32;
        let whole: f64 = self.sources.iter().map(|s| s.seconds).sum();
        let ends = self.parts.iter().fold((f64::MAX, 0f64), |e, p| (e.0.min(p.start), e.1.max(p.end)));
        let joined = self.sources.len().saturating_sub(1);
        let cuts = if self.parts.is_empty() { 0 } else { (self.parts.len() - 1).saturating_sub(joined) + (ends.0 > 0.01) as usize + (ends.1 < whole - 0.01) as usize };
        let own = |p: &Part| p.look.is_some();
        [
            (Did::Cut, cuts as u32), (Did::Speed, parts(&|p| p.speed != 1. || p.hold > 0. || p.reversed)), (Did::Text, items(&|i| i.text().is_some_and(|t| t.group.is_none()))),
            // However many lines they are, they were made in one go.
            (Did::Captions, items(&|i| i.text().is_some_and(|t| t.group.is_some())).min(1)),
            (Did::Zoom, parts(&|p| p.zoom.is_some())), (Did::Frame, self.frame.is_some() as u32), (Did::Crop, (self.crop.is_some() || !self.turn.is_plain()) as u32),
            (Did::Colours, (self.look != Look::None) as u32 + !self.adjust.is_plain() as u32 + parts(&own)), (Did::Blur, items(&|i| matches!(i.what, What::Blur(_)))),
            (Did::Draw, items(&|i| matches!(i.what, What::Stroke(_)))), (Did::Shapes, items(&|i| matches!(i.what, What::Shape(_)))),
            (Did::Sound, items(&|i| i.sound().is_some_and(|s| s.kind != SoundKind::Clip)) + (self.sound != ClipSound::default() || self.parts.iter().any(|p| !p.levels.is_plain()) || !self.track_cuts.is_empty()) as u32),
            (Did::Transitions, parts(&|p| p.transition != Transition::None)), (Did::Files, joined as u32 + items(&|i| matches!(i.what, What::Image(_) | What::Video(_)))), (Did::Effects, items(&|i| matches!(i.what, What::Effect(_)))),
        ].into_iter().filter(|d| d.1 > 0).collect()
    }
}
