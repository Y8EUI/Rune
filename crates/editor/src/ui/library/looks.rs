//! Colour looks, effects and transitions, each shown on the clip's own picture. Pictures are made when the playhead rests, for the
//! tiles in sight; what moves is only drawn while the pointer is on its tile.
use super::*;
use crate::ui::{inspector, names};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Default)]
pub struct State {
    /// The edit second the tiles show, the one the playhead stands at, and when that has rested.
    moment: Option<f64>, asked: f64, due: f64,
    bench: Option<((u64, u64), Bench)>,
    /// What each tile showed last: it stays until the next picture is there.
    last: HashMap<u64, Image>,
    /// A stretch played to show an effect or a transition: its end, and where the playhead was.
    pub once: Option<(f64, f64)>,
}
impl State {
    /// Follows the playhead once it stands still for a moment.
    pub fn rest(&mut self, ui: &mut Ui, playing: bool, playhead: f64) {
        let Some(m) = self.moment else { (self.moment, self.asked) = (Some(playhead), playhead); return };
        if playing || self.once.is_some() { return; }
        if (playhead - self.asked).abs() > 1e-4 { self.asked = playhead; self.due = ui.time() + 0.35; }
        if (self.asked - m).abs() > 1e-4 {
            let left = self.due - ui.time();
            if left > 0. { ui.repaint_after((left * 1000.) as u32 + 5); } else { self.moment = Some(self.asked); }
        }
    }
}

/// The clip's picture at the playhead without what is laid over it: what looks and effects are tried on.
#[derive(Clone)]
pub struct Bench { project: Arc<Project>, at: f64, key: u64, size: (u32, u32), clip: bool }
impl Bench {
    fn of(st: &mut EditorState) -> Bench {
        let moment = st.library.looks.moment.unwrap_or(st.playhead);
        let tag = (st.history.version, moment.to_bits());
        if let Some((k, b)) = &st.library.looks.bench && *k == tag { return b.clone(); }
        let p = st.p();
        let source = p.to_source(lim(moment, 0., p.output())).unwrap_or(0.);
        let (n, from) = p.file_at(source).unwrap_or((0, 0.));
        let seconds = p.sources.get(n).map_or(0., |s| s.seconds);
        let mut q = Project { sources: p.sources.clone(), turn: p.turn, crop: p.crop, frame: p.frame.clone(), adjust: p.adjust, ..Project::default() };
        q.parts = if seconds > 0. { vec![Part::of(from, from + seconds)] } else { p.parts.iter().take(1).map(|k| Part::of(k.start, k.end)).collect() };
        let at = lim(source - from, 0., (seconds - 0.05).max(0.));
        let key = Name::new((format!("{:?}{:?}{:?}{:?}", q.turn, q.crop, q.frame, q.adjust), &p.sources.get(n).map(|s| &s.file), (at * 1000.) as i64)).0;
        // A tile's own shape at twice its size; a tall picture as wide as the tile.
        let a = q.aspect();
        let even = |v: f64| (v / 2.).round() as u32 * 2;
        let size = if a > 1.6 { (even(90. * a), 90) } else { (144, even(144. / a).min(320)) };
        let b = Bench { project: Arc::new(q), at, key, size, clip: seconds > 0. };
        st.library.looks.bench = Some((tag, b.clone()));
        b
    }
    fn looked(&self, st: &mut EditorState, look: Look) -> Option<Image> {
        let me = self.clone();
        let i = st.pictures.still(("look", self.key, look), self.size, move || (if look == Look::None { me.project.clone() } else { Arc::new(me.project.with_look(look)) }, me.at));
        self.kept(st, ("look", look), i)
    }
    /// Another moment of the clip, a third of it away.
    fn other(&self, st: &mut EditorState) -> Option<Image> {
        let me = self.clone();
        let i = st.pictures.still(("other", self.key), self.size, move || { let all = me.project.output(); let at = if all > 0. { (me.at + all / 3.) % all } else { 0. }; (me.project.clone(), at) });
        self.kept(st, "other", i)
    }
    /// The clip under an effect, `after` seconds into it.
    fn under(&self, st: &mut EditorState, kind: EffectKind, after: f64) -> Option<Image> {
        let me = self.clone();
        let i = st.pictures.still(("fx", self.key, kind, (after * 100.) as i64), self.size, move || {
            let from = me.project.parts.first().map_or(0., |k| k.start);
            let start = me.at.min((me.project.output() - SHOWN - 0.1).max(0.));
            let e = Item::new(from + start, from + start + SHOWN, What::Effect(Effect { kind, strength: 1., speed: 1. }));
            (Arc::new(me.project.with(e)), start + after)
        });
        self.kept(st, ("fx", kind), i)
    }
    fn kept(&self, st: &mut EditorState, name: impl std::hash::Hash, i: Option<Image>) -> Option<Image> {
        let name = Name::new(name).0;
        match i { Some(i) => { st.library.looks.last.insert(name, i.clone()); Some(i) } None => st.library.looks.last.get(&name).cloned() }
    }
}
/// How long an effect is on in its tile.
const SHOWN: f64 = 1.5;

/// A hit is short, a look on the picture stays a while.
pub fn effect_seconds(k: EffectKind) -> f64 { match k { EffectKind::Flash => 0.5, EffectKind::ZoomPunch => 0.8, EffectKind::Shake | EffectKind::Glitch => 1., _ => NEW_ITEM_SECONDS } }
/// Nothing of it shows on a picture that stands still.
pub fn moves(k: EffectKind) -> bool { matches!(k, EffectKind::Shake | EffectKind::ZoomPunch | EffectKind::Glitch | EffectKind::MotionBlur | EffectKind::Flash) }

/// The looks, three in a row; the one pressed.
#[track_caller]
pub fn look_tiles(ui: &mut Ui, st: &mut EditorState, now: Option<Look>) -> Option<Look> {
    let id = ui.id();
    let b = Bench::of(st);
    let mut picked = None;
    ui.key(id, |ui| ui.grid(3, lay().gaps(8.0, 8.0), |ui| for l in Look::ALL {
        let name = names::look(l);
        let i = b.looked(st, l);
        let r = ui.key(l, |ui| tile(ui, &name, 46.0, now == Some(l), |ui, r| {
            let h = ui.fade(r.id.with("zoom"), r.hovered);
            picture(ui, i.as_ref(), h, if l == Look::None { "x" } else { "palette" });
        }));
        ui.drag(&r, &name, || Drag::Look(l));
        if r.clicked { picked = Some(l); }
    }));
    picked
}
/// A tile's picture, or its icon while there is none.
fn picture(ui: &mut Ui, i: Option<&Image>, near: f32, icon: &str) {
    let quiet = ui.theme.text2;
    ui.canvas(lay().fill(), Sense::NONE, |p, _| {
        let b = p.rect();
        match i { Some(i) => p.zoom(1.0 + 0.06 * near, b.center(), |p| p.covered(i, b, 0.0, 1.0)), None => p.icon(icon, Rect::around(b.center(), 20.0, 20.0), quiet) }
    });
}

pub fn colours(ui: &mut Ui, st: &mut EditorState) {
    ui.scroll(lay().grow().pads(0.0, 2.0, 0.0, 12.0).gap(6.0), |ui| inspector::colour_group(ui, st));
}

pub fn effects(ui: &mut Ui, st: &mut EditorState) {
    let find = search(ui, st, Tab::Effects);
    let words = [t("editor.lib.all"), t("editor.tab.motion"), t("editor.fx.group.light"), t("editor.fx.glitch"), t("editor.fx.group.retro")];
    let chip = chips(ui, st, Tab::Effects, &words);
    let group = |k: EffectKind| match k {
        EffectKind::Shake | EffectKind::ZoomPunch | EffectKind::MotionBlur => 1, EffectKind::Flash | EffectKind::Glow | EffectKind::Vignette => 2,
        EffectKind::Glitch | EffectKind::RgbSplit => 3, EffectKind::OldFilm | EffectKind::Vhs => 4,
    };
    let b = Bench::of(st);
    let fits = |g: usize, name: &str| (chip == 0 || chip == g) && name.to_lowercase().contains(&find);
    let mut any = false;
    ui.scroll(lay().grow().pads(0.0, 2.0, 0.0, 12.0), |ui| {
        ui.grid(3, lay().gaps(8.0, 8.0), |ui| {
            for k in EffectKind::ALL {
                let name = names::effect(k);
                if !fits(group(k), &name) { continue; }
                any = true;
                let r = ui.key(k, |ui| tile(ui, &name, 46.0, false, |ui, r| effect(ui, st, &b, k, r)));
                acts(ui, st, &r, &name, || Drag::Effect(k));
            }
            for (icon, key) in [("snowflake", "editor.part.freeze"), ("gauge", "editor.fx.slowmo")] {
                let name = t(key);
                if !fits(1, &name) { continue; }
                any = true;
                if ui.key(key, |ui| icon_tile(ui, icon, &name, false)).clicked {
                    if icon == "snowflake" { st.freeze(); } else { st.choose_playing(); st.change_parts("speed", |k| k.speed = 0.5); st.settle(); }
                }
            }
        });
        if !any { none(ui, &t("editor.lib.none")); }
    });
}
fn effect(ui: &mut Ui, st: &mut EditorState, b: &Bench, k: EffectKind, r: &Response) {
    // A dozen pictures a second, only while the pointer is on it.
    if r.hovered && b.clip {
        let n = (ui.time() * 12.) as u64 % (SHOWN * 12.) as u64;
        ui.repaint_after(84);
        let i = b.under(st, k, n as f64 / 12.);
        return picture(ui, i.as_ref(), 0., "sparkle");
    }
    match k {
        // At rest these are what they do to the eye: a doubled picture, a smeared one.
        EffectKind::Shake | EffectKind::MotionBlur => {
            let i = b.looked(st, Look::None);
            let steps: &[f32] = if k == EffectKind::Shake { &[5.0] } else { &[2.0, 4.0, 6.0, 8.0] };
            ui.canvas(lay().fill(), Sense::NONE, |p, _| if let Some(i) = &i {
                let q = p.rect();
                p.covered(i, q, 0.0, 1.0);
                for (n, x) in steps.iter().enumerate() { p.moved(vec2(*x, if k == EffectKind::Shake { 2.0 } else { 0.0 }), |p| p.covered(i, q, 0.0, 1.0 / (n + 2) as f32)); }
            });
            if i.is_none() { picture(ui, None, 0., "sparkle"); }
        }
        k => {
            let at = match k {
                EffectKind::Flash => 0.45, EffectKind::ZoomPunch => 0.3,
                EffectKind::Glitch => { let e = Item::new(0., SHOWN, What::Effect(Effect { kind: k, strength: 1., speed: 1. })); (0..17).map(|n| (n as f64 + 0.5) / 12.).find(|t| { let mut s = vec![]; e.effect_steps(*t, &mut s); !s.is_empty() }).unwrap_or(0.5) }
                _ => 0.5,
            };
            let i = b.under(st, k, at);
            picture(ui, i.as_ref(), 0., "sparkle");
        }
    }
}

/// The ways from one part to the next, drawn from two moments of the clip; the one pressed.
#[track_caller]
pub fn transition_tiles(ui: &mut Ui, st: &mut EditorState, now: Option<Transition>) -> Option<Transition> {
    let id = ui.id();
    let b = Bench::of(st);
    let (one, two) = (b.looked(st, Look::None), b.other(st));
    let mut picked = None;
    ui.key(id, |ui| ui.grid(3, lay().gaps(8.0, 8.0), |ui| for k in [Transition::None, Transition::Fade, Transition::FadeBlack, Transition::Wipe, Transition::Slide] {
        let name = names::transition(k);
        let r = ui.key(k, |ui| tile(ui, &name, 46.0, now == Some(k), |ui, r| {
            // There and a rest, over and over, while the pointer is on it.
            let along = if r.hovered && k != Transition::None { ui.repaint(); smooth(((ui.time() % 1.5) / 1.) as f64) as f32 } else { 0.5 };
            let (bg, ink, quiet) = (ui.theme.box_fill, ui.theme.accent_text, ui.theme.text2);
            ui.canvas(lay().fill(), Sense::NONE, |p, _| {
                let q = p.rect();
                if k == Transition::None { return p.icon("x", Rect::around(q.center(), 18.0, 18.0), quiet); }
                let first = |p: &mut Painter, a: f32| match &one { Some(i) => p.covered(i, q, 0.0, a), None => p.fill(q, 0.0, bg.mix(quiet, 0.35).fade(a)) };
                let next = |p: &mut Painter, a: f32| match &two { Some(i) => p.covered(i, q, 0.0, a), None => p.fill(q, 0.0, ink.mix(bg, 0.25).fade(a)) };
                match k {
                    Transition::FadeBlack => { p.fill(q, 0.0, Color::BLACK); let u = if along == 0.5 { 0.24 } else { along }; if u < 0.5 { first(p, 1.0 - u * 2.0) } else { next(p, u * 2.0 - 1.0) } }
                    Transition::Wipe => { first(p, 1.0); let x = q.w * (1.0 - along); p.clip(rect(x, 0.0, q.w - x, q.h), 0.0, |p| next(p, 1.0)); }
                    Transition::Slide => { p.moved(vec2(-q.w * along, 0.0), |p| first(p, 1.0)); p.moved(vec2(q.w * (1.0 - along), 0.0), |p| next(p, 1.0)); }
                    _ => { first(p, 1.0); next(p, along); }
                }
            });
        }));
        ui.drag(&r, &name, || Drag::Transition(k));
        if r.clicked { picked = Some(k); }
    }));
    picked
}
/// The cut the tiles are about: the one chosen, else the nearest to the playhead.
pub fn cut_at(st: &EditorState) -> Option<Meeting> {
    let all = st.p().meetings();
    st.chosen.cut.and_then(|c| all.iter().find(|m| m.part == c).copied()).or_else(|| all.into_iter().min_by(|a, b| (a.at - st.playhead).abs().total_cmp(&(b.at - st.playhead).abs())))
}
pub fn transitions(ui: &mut Ui, st: &mut EditorState) { ui.scroll(lay().grow().pads(0.0, 2.0, 0.0, 12.0).gap(10.0), |ui| inspector::transition_group(ui, st)); }
