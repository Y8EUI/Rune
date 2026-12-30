//! Tracks: bars of one family that do not overlap in time. Their order is the order on the picture, the first on top.
use super::*;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Family { Effects, Text, Captions, Over, Blur, Sound }
impl Family {
    /// What order means something for (a sound is heard, a blur box is part of the picture).
    fn stacks(self) -> bool { !matches!(self, Family::Sound | Family::Blur) }
    /// A track above matters to one under it: drawn covers drawn, an effect comes after an effect; the two never meet.
    fn over(self, under: Family) -> bool { self.stacks() && under.stacks() && (self == Family::Effects) == (under == Family::Effects) }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: Id,
    pub family: Family,
    /// Given by hand; none: the family's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its bars are neither drawn nor saved.
    #[serde(default)]
    pub hidden: bool,
    /// Its bars cannot be chosen, moved or removed.
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub muted: bool,
}

impl Item {
    pub fn family(&self) -> Family {
        match &self.what {
            What::Text(t) => if t.group.is_some() { Family::Captions } else { Family::Text },
            What::Blur(_) => Family::Blur,
            What::Sound(_) => Family::Sound,
            What::Effect(_) => Family::Effects,
            What::Stroke(_) | What::Shape(_) | What::Image(_) | What::Video(_) => Family::Over,
        }
    }
    pub fn overlaps(&self, o: &Item) -> bool { self.start < o.end - 1e-9 && o.start < self.end - 1e-9 }
}

impl Project {
    pub fn item(&self, id: Id) -> Option<&Arc<Item>> { self.items.iter().find(|i| i.id == id) }
    pub fn track(&self, id: Id) -> Option<&Track> { self.tracks.iter().find(|t| t.id == id) }
    fn free(&self, track: &Track, item: &Item) -> bool {
        !track.locked && !self.items.iter().any(|i| i.track == track.id && i.id != item.id && i.overlaps(item))
    }
    pub fn is_shown(&self, item: &Item) -> bool { !self.track(item.track).is_some_and(|t| t.hidden) }
    pub fn is_locked(&self, item: &Item) -> bool { self.track(item.track).is_some_and(|t| t.locked) }
    pub fn is_heard(&self, item: &Item) -> bool { !self.track(item.track).is_some_and(|t| t.muted) }

    /// The item on the track it wishes for when it may go there; else on its family's top track when that is free and nothing
    /// over it covers it; else on a new track (what is drawn: on top of all; a sound: under the rest).
    pub(super) fn place(&self, mut item: Item, wished: Id) -> Project {
        let family = item.family();
        let covered = |top: usize| self.tracks[..top].iter().any(|t| t.family.over(family) && self.items.iter().any(|i| i.track == t.id && i.id != item.id && i.overlaps(&item)));
        let to = self.track(wished).filter(|t| t.family == family && self.free(t, &item)).or_else(|| {
            let top = self.tracks.iter().position(|t| t.family == family)?;
            (self.free(&self.tracks[top], &item) && !covered(top)).then(|| &self.tracks[top])
        }).map(|t| t.id);
        let mut p = self.clone();
        item.track = to.unwrap_or_else(|| {
            let track = Track { id: new_id(), family, name: None, hidden: false, locked: false, muted: false };
            let id = track.id;
            if family.stacks() { p.tracks.insert(0, track) } else { p.tracks.push(track) }
            id
        });
        p.items.retain(|i| i.id != item.id);
        p.items.push(Arc::new(item));
        p
    }
    /// Adds the item, or replaces the one with its id (it stays on that one's track).
    pub fn with(&self, mut item: Item) -> Project {
        let Some(n) = self.items.iter().position(|i| i.id == item.id) else { let wished = item.track; return self.place(item, wished) };
        if self.track(item.track).is_none() { item.track = self.items[n].track; }
        let mut p = self.clone();
        p.items[n] = Arc::new(item);
        p
    }
    /// Each of these that now lies over another on its track (it was moved or made longer) goes where a new one would.
    pub fn settled(&self, ids: &[Id]) -> Project {
        let mut p = self.clone();
        for id in ids {
            let Some(bar) = p.item(*id).cloned() else { continue };
            if p.items.iter().any(|i| i.track == bar.track && i.id != bar.id && i.overlaps(&bar)) { p = p.place((*bar).clone(), 0); }
        }
        p.tidy()
    }
    pub fn without(&self, ids: &[Id]) -> Project {
        let mut p = self.clone();
        p.items.retain(|i| !ids.contains(&i.id));
        p.tidy()
    }
    /// Without the tracks that hold nothing any more.
    fn tidy(mut self) -> Project {
        let items = &self.items;
        self.tracks.retain(|t| items.iter().any(|i| i.track == t.id));
        self
    }
    /// Every item on a track of its family (a draft may hold strays).
    pub(super) fn packed(self) -> Project {
        let fits = |p: &Project, i: &Item| p.track(i.track).is_some_and(|t| t.family == i.family());
        if self.items.iter().all(|i| fits(&self, i)) { return self.tidy(); }
        let (kept, loose): (Vec<_>, Vec<_>) = self.items.iter().cloned().partition(|i| fits(&self, i));
        let mut p = Project { items: kept, ..self };
        for item in loose { p = p.place((*item).clone(), 0); }
        p.tidy()
    }

    /// What is drawn first comes first: blur boxes, then track by track from the bottom, each track's bars in time.
    pub fn draw_order(&self) -> Vec<&Arc<Item>> {
        let mut all: Vec<_> = self.items.iter().filter(|i| !i.is_sound() && self.is_shown(i)).collect();
        let n = self.tracks.len();
        all.sort_by(|a, b| {
            let rank = |i: &Item| if i.family() == Family::Blur { 0 } else { 1 + n - self.tracks.iter().position(|t| t.id == i.track).unwrap_or(0) };
            rank(a).cmp(&rank(b)).then(a.start.total_cmp(&b.start))
        });
        all
    }

    /// The bar on another track; none where it may not go (another family, a bar there, a lock on either).
    pub fn moved_to(&self, item: Id, track: Id) -> Option<Project> {
        let (bar, to) = (self.item(item)?, self.track(track)?);
        if bar.track == track || to.family != bar.family() || self.is_locked(bar) || !self.free(to, bar) { return None; }
        Some(self.changed(item, |i| i.track = track).tidy())
    }
    /// The bar on a new track over (or under) its family's; none when it is alone on that end already, or locked.
    pub fn moved_to_new(&self, item: Id, above: bool) -> Option<Project> {
        let bar = self.item(item)?;
        if self.is_locked(bar) { return None; }
        let family = bar.family();
        let end = if above { self.tracks.iter().position(|t| t.family == family) } else { self.tracks.iter().rposition(|t| t.family == family) }?;
        if self.tracks[end].id == bar.track && !self.items.iter().any(|i| i.track == bar.track && i.id != item) { return None; }
        let made = Track { id: new_id(), family, name: None, hidden: false, locked: false, muted: false };
        let id = made.id;
        let mut p = self.changed(item, |i| i.track = id);
        p.tracks.insert(if above { end } else { end + 1 }, made);
        Some(p.tidy())
    }
    /// The track (its name, eye, lock, mute) changed.
    pub fn with_track(&self, id: Id, change: impl FnOnce(&mut Track)) -> Project {
        let mut p = self.clone();
        if let Some(t) = p.tracks.iter_mut().find(|t| t.id == id) { change(t); t.id = id; }
        p
    }
    /// The track at place `to` (0: the top).
    pub fn reordered(&self, track: Id, to: usize) -> Project {
        let mut p = self.clone();
        if let Some(from) = p.tracks.iter().position(|t| t.id == track) {
            let t = p.tracks.remove(from);
            p.tracks.insert(to.min(p.tracks.len()), t);
        }
        p
    }
    /// One item changed in place.
    pub fn changed(&self, id: Id, change: impl FnOnce(&mut Item)) -> Project {
        let mut p = self.clone();
        if let Some(i) = p.items.iter_mut().find(|i| i.id == id) { change(Arc::make_mut(i)); }
        p
    }
}
