//! Every clip and screenshot, the newest first: found, looked at under the pointer, chosen, dragged into another program.
//! The newest day's last ones stand on an arc, the sun's path, over the rest.
use crate::clips::{self, MOMENTS, Trouble};
use crate::pages::status::reveal;
use crate::shell::{Ctx, Page, PageId, size_words};
use rune_core::library::{self, Item, Kind};
use rune_core::text::{self, count, ltr, t, tf};
use rune_uikit::{Kind as Look, *};
use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Show { #[default] All, Videos, Pictures }
#[derive(Default)]
struct Here {
    show: Show,
    /// Empty: every folder.
    game: String,
    starred: bool,
    find: String,
    // What the filters leave, worked out when one of them or the list changes.
    key: Option<(u64, Show, String, bool, String, &'static str)>,
    list: Arc<Vec<Item>>,
    /// Another filter was chosen: back to the top.
    up: bool,
    days: Vec<(String, Range<usize>)>,
    /// What the newest day has: "5 clips · 3 games".
    newest: String,
    games: Vec<(String, String)>,
    counts: [usize; 3],
    bytes: u64,
    chosen: HashSet<PathBuf>,
    /// Where a Shift choice starts.
    from: Option<PathBuf>,
    /// The card under the pointer and since when.
    over: Option<(PathBuf, f64)>,
    /// The one on the arc the sun goes to; None: the newest.
    lit: Option<PathBuf>,
    /// How high the arc is, also while it folds.
    tall: f32,
    rename: Option<(PathBuf, String)>,
    renaming: bool,
    /// What was deleted last, while it can be taken back: its number, the words, until when.
    undo: Option<(u64, String, f64)>,
    forever: Vec<PathBuf>,
    sure: bool,
}
pub fn page() -> Box<dyn Page> { Box::<Here>::default() }

enum Act { Open(PathBuf), Choose(PathBuf), Range(PathBuf), Edit(PathBuf), Share(Vec<PathBuf>), Copy(Vec<PathBuf>), Reveal(PathBuf), Star(Vec<PathBuf>, bool), Rename(PathBuf), Delete(Vec<PathBuf>), Camera(PathBuf), Drag(PathBuf) }

impl Page for Here {
    fn opened(&mut self, ctx: &mut Ctx) { ctx.clips.look(); }
    fn closed(&mut self, ctx: &mut Ctx) { self.chosen.clear(); self.over = None; ctx.choosing = false; }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let folder = ctx.settings.clips();
        ctx.clips.watch(&folder);
        self.work_out(ctx);
        let mut acts = vec![];
        if !ctx.clips.ready() { self.head(ui, ctx, false, false); let c = ui.theme.text2; ui.col(lay().grow().center(), |ui| { ui.spinner(28.0, c); }); }
        else if self.counts[0] == 0 { self.head(ui, ctx, false, false); self.nothing(ui, ctx); }
        else { self.clips(ui, ctx, &mut acts); }
        if ctx.front { self.keys(ui, &mut acts); }
        for a in acts { self.act(ui, ctx, a); }
        self.dialogs(ui, ctx);
        self.undo_bar(ui, ctx);
        match ctx.clips.trouble() { Some(Trouble::Rename) => ui.toast(Toast::bad(t("clips.renameFailed"))), Some(Trouble::Delete) => ui.toast(Toast::bad(t("clips.deleteFailed"))), None => {} }
    }
}

impl Here {
    fn work_out(&mut self, ctx: &Ctx) {
        let key = (ctx.clips.stamp(), self.show, self.game.clone(), self.starred, self.find.trim().to_lowercase(), text::language());
        if self.key.as_ref() == Some(&key) { return; }
        // Other clips are looked at from the first one on.
        self.up |= self.key.as_ref().is_some_and(|k| (k.1, &k.2, k.3, &k.4) != (key.1, &key.2, key.3, &key.4));
        let all = ctx.clips.items();
        let find = &key.4;
        // The kinds' numbers count what the other filters leave.
        let fits = |i: &&Item| (self.game.is_empty() || i.game.eq_ignore_ascii_case(&self.game)) && (!self.starred || i.starred) && (find.is_empty() || i.title.to_lowercase().contains(find) || i.game.to_lowercase().contains(find) || i.screen.as_ref().is_some_and(|s| s.to_lowercase().contains(find)));
        let there: Vec<&Item> = all.iter().filter(fits).collect();
        let videos = there.iter().filter(|i| i.kind == Kind::Video).count();
        self.counts = [all.len(), videos, there.len() - videos];
        let list: Vec<Item> = there.into_iter().filter(|i| match self.show { Show::All => true, Show::Videos => i.kind == Kind::Video, Show::Pictures => i.kind == Kind::Picture }).cloned().collect();
        self.bytes = list.iter().map(|i| i.size).sum();
        self.days = library::by_day(&list, &|s| clips::local(s * 1000)).into_iter().map(|(d, r)| (day_words(d), r)).collect();
        let day = &list[self.days.first().map_or(0..0, |d| d.1.clone())];
        let shots = day.iter().filter(|i| i.kind == Kind::Picture).count();
        let games = day.iter().map(|i| i.game.to_lowercase()).collect::<HashSet<_>>().len();
        self.newest = [("count.clips", day.len() - shots, 1), ("count.shots", shots, 1), ("count.games", games, 2)].iter().filter(|c| c.1 >= c.2).map(|c| count(c.0, c.1 as u64)).collect::<Vec<_>>().join(" · ");
        self.games = [(String::new(), format!("{} ({})", t("clips.all"), all.len()))].into_iter().chain(library::games(all).into_iter().map(|(g, n)| (g.clone(), format!("{g} ({n})")))).collect();
        if !self.game.is_empty() && !self.games.iter().any(|g| g.0.eq_ignore_ascii_case(&self.game)) { self.game.clear(); self.key = None; return self.work_out(ctx); }
        if !self.chosen.is_empty() { let there: HashSet<&PathBuf> = list.iter().map(|i| &i.path).collect(); self.chosen.retain(|p| there.contains(p)); }
        self.list = Arc::new(list);
        self.key = Some(key);
    }

    /// The page's name, or the newest day's when it stands on the arc under it.
    fn head(&self, ui: &mut Ui, ctx: &Ctx, day: bool, scrolls: bool) {
        ui.row(lay().h(HEAD).gap(14.0).pads(if scrolls { 0.0 } else { SIDE }, 4.0, if scrolls { 0.0 } else { 12.0 }, 0.0), |ui| {
            ui.text(Text::new(if ctx.choosing { t("edits.another") } else if day { self.days[0].0.clone() } else { t("nav.clips") }).size(28.0).bold());
            if self.counts[0] == 0 { return; }
            if day { ui.text_in(Text::new(&self.newest).size(14.0).muted(), lay().shift(0.0, 4.0)); }
            ui.spacer();
            ui.text_in(Text::new(format!("{} · {}", count("count.items", self.list.len() as u64), ltr(&size_words(self.bytes)))).muted(), lay().shift(0.0, 4.0));
            ui.row(lay().fit().shift(0.0, 4.0), |ui| if ui.icon_button("folder-open", &t("status.openFolder")).clicked { rune_win::open(ctx.settings.clips()); });
        });
    }

    /// The filters in one line. `afloat`: how much it lies over the pictures (0..1), on a ground of its own then, that hangs from the
    /// page's upper edge.
    fn filters(&mut self, ui: &mut Ui, l: Lay, afloat: f32) {
        let room = ui.size().x - 56.0 - SIDE;
        let (bg, line) = (ui.theme.flyout_raised, ui.theme.flyout_stroke);
        ui.row(l.h(BAR).gap(8.0).pad_xy(8.0 * afloat, 0.0), |ui| {
            if afloat > 0.0 {
                ui.sensed_row(lay().over().fade(afloat), Sense::BLOCK, |_, _| {});
                ui.under(|p| { let r = p.rect(); let r = rect(r.x, -24.0, r.w, r.h + 24.0); p.shadow(r, 24.0, 20.0, 0.35 * afloat); p.fill(r, 24.0, bg.fade(afloat)); p.stroke(r, 24.0, 1.0, line.fade(afloat)); });
            }
            let [_, v, p] = self.counts;
            let kinds = [(Show::All, "squares-four", tf("clips.kind.all", &[&(v + p).to_string()])), (Show::Videos, "film-strip", tf("clips.kind.videos", &[&v.to_string()])), (Show::Pictures, "camera", tf("clips.kind.pictures", &[&p.to_string()]))];
            let starred = t("clips.starred");
            let find = if room > 900.0 { 230.0 } else { 160.0 };
            // As wide as its words, so the folder's name is whole.
            let folder = if self.games.len() > 2 { let name = self.games.iter().find(|g| g.0 == self.game).map_or("", |g| &g.1); (ui.measure(Text::new(name)).x + 76.0).min(room - find - 204.0).min(300.0) } else { 0.0 };
            // In words when there is room for them.
            let left = room - find - folder - 16.0;
            let wide = kinds.iter().map(|k| ui.measure(Text::new(&k.2).medium()).x + 38.0).sum::<f32>();
            let words = wide + 44.0 <= left;
            let star_words = words && wide + ui.measure(Text::new(&starred).medium()).x + 66.0 <= left;
            let kind = kinds.each_ref().map(|(show, icon, name)| (*show, if words { chip(ui, "", name, name, self.show == *show) } else { chip(ui, icon, "", name, self.show == *show) }));
            for k in &kind { ui.mark(k.1.id, "#kinds"); }
            if let Some(c) = kind.iter().find(|k| k.1.clicked) { self.show = c.0; }
            if let Some(n) = kind.iter().position(|k| k.1.focused) {
                // The arrows go from one to the next.
                let (on, back) = if ui.rtl() { (vk::LEFT, vk::RIGHT) } else { (vk::RIGHT, vk::LEFT) };
                let to = (n + ui.take_key(on, Mods::NONE) as usize).min(2).saturating_sub(ui.take_key(back, Mods::NONE) as usize);
                if to != n { self.show = kind[to].0; ui.focus(kind[to].1.id); }
            }
            let star = chip(ui, "star", if star_words { &starred } else { "" }, &starred, self.starred);
            ui.mark(star.id, "#kinds");
            if star.clicked { self.starred = !self.starred; }
            if folder > 0.0 { Dropdown::new(&mut self.game, &self.games).icon("folder").width(folder).search().show(ui); }
            ui.spacer();
            let f = TextField::new(&mut self.find).search().hint(&t("picker.search")).width(find).show(ui);
            ui.mark(f.id, "#find");
            if ui.take_key(b'F' as u16, Mods::CTRL) { ui.focus(f.id); }
        });
    }

    fn nothing(&mut self, ui: &mut Ui, ctx: &Ctx) {
        let k = &ctx.settings.hotkeys;
        let words = if k.save.is_empty() { t("clips.emptyNoKey") } else { tf("clips.empty", &[&ltr(&k.save)]) };
        let more = if k.screenshot.is_empty() { String::new() } else { tf("clips.emptyShots", &[&ltr(&k.screenshot)]) };
        ui.empty("film-strip", &words, &more, |ui| if ui.button(&t("status.openFolder")).clicked { let f = ctx.settings.clips(); let _ = std::fs::create_dir_all(&f); rune_win::open(f); });
    }

    /// The page while it has clips: all of it scrolls, and the filters stay at its top.
    fn clips(&mut self, ui: &mut Ui, ctx: &Ctx, acts: &mut Vec<Act>) {
        let page = Id::new("library");
        if std::mem::take(&mut self.up) { ui.scroll_top(page, 0.0, false); }
        let list = self.list.clone();
        let all = self.show == Show::All && self.game.is_empty() && !self.starred && self.find.trim().is_empty();
        let arc = if all { Arch::of(ui.size(), self.days.first().map_or(0, |d| d.1.len())) } else { None };
        if let Some(a) = &arc { self.tall = a.tall; }
        let open = ui.anim(Id::new("arc"), arc.is_some() as u8 as f32, 220.0);
        let tall = self.tall * open;
        // What stands on the arc is not shown twice.
        let first = arc.as_ref().map_or(0, |a| a.at.len());
        let (mut over, mut lit, mut show_all) = (None, None, false);
        ui.stack(lay().grow(), |ui| {
            ui.scroll_id(page, lay().fill().pads(SIDE, 0.0, 12.0, if self.chosen.is_empty() { 24.0 } else { 90.0 }), |ui| {
                self.head(ui, ctx, first > 0, true);
                if tall > 0.0 {
                    let l = lay().h(tall).fade(open);
                    ui.stack(if open < 1.0 { l.clip() } else { l }, |ui| if let Some(a) = &arc && ui.scroll_offset(page) < HEAD + tall { self.arc(ui, a, &list[..first], acts, &mut over, &mut lit); });
                }
                ui.space(BAR + 10.0);
                if list.is_empty() {
                    ui.col(lay().h((ui.size().y - crate::shell::TOP - HEAD - BAR - 40.0).max(200.0)), |ui| ui.empty("magnifying-glass", &t("clips.nothingFound"), "", |ui| show_all = ui.button(&t("clips.showAll")).clicked));
                }
                ui.cells(list.len() - first, 220.0, 18.0, |w| w * 9.0 / 16.0 + 48.0, |ui, n| {
                    let n = n + first;
                    let day = self.days.partition_point(|d| d.1.end <= n);
                    ui.key(&list[n].path, |ui| if self.card(ui, &list[n], &self.days[day].0, acts) { over = Some(list[n].path.clone()); });
                });
                // Inside what scrolls, so the wheel turns over them too; last, so they lie over the pictures.
                let (at, own) = (ui.scroll_offset(page), HEAD + tall);
                ui.row(lay().pads(SIDE, 0.0, 12.0, 0.0).float(Align::Stretch, Align::Start).shift(0.0, own.max(at)), |ui| self.filters(ui, lay().grow(), ((at - own) / 16.0).clamp(0.0, 1.0)));
            });
            if !self.chosen.is_empty() { self.chosen_bar(ui, acts); }
        });
        if show_all { (self.show, self.starred) = (Show::All, false); self.game.clear(); self.find.clear(); }
        if self.over.as_ref().map(|o| &o.0) != over.as_ref() { self.over = over.map(|p| (p, ui.time())); }
        if self.lit != lit { self.lit = lit; ui.repaint(); }
    }

    /// The newest day's last clips on the sun's path, the oldest at the start. The sun stands under the one the pointer or the
    /// keyboard is on, else under the newest, and that one is bigger.
    fn arc(&self, ui: &mut Ui, a: &Arch, items: &[Item], acts: &mut Vec<Act>, over: &mut Option<PathBuf>, lit: &mut Option<PathBuf>) {
        let last = a.at.len() - 1;
        // The list has the newest first.
        let bright = self.lit.as_ref().and_then(|p| items.iter().position(|i| i.path == *p)).map_or(last, |n| last - n);
        let sun = ui.anim(Id::new("sun"), a.at[bright], 220.0);
        let (line, dot, light) = (ui.theme.stroke_strong.mix(ui.theme.accent_text, 0.35), ui.theme.accent_text, ui.theme.light);
        ui.canvas(lay().over(), Sense::NONE, |p, _| {
            let (w, e) = (p.size().x, a.y(0.0));
            if let Some(path) = p.svg(&format!("M0,{e}Q{},{} {w},{e}", w / 2.0, 2.0 * a.top - e)) { p.path_stroke(&path, Vec2::ZERO, 1.0, 1.5, line); }
            for &x in &a.at { let c = vec2(p.flip_x(x), a.y(x)); p.circle(c, 4.5, dot); }
            let c = vec2(p.flip_x(sun), a.y(sun));
            // White on a light ground is no light.
            if light { p.circle(c, 11.0, dot); }
            p.flare(c, 22.0);
        });
        for (n, i) in items.iter().rev().enumerate() {
            let (x, steep) = (a.at[n], a.steep(a.at[n]));
            let (high, wide) = (a.big * 9.0 / 16.0, a.step.min(a.big + 12.0));
            let gap = |w: f32| (steep * w / 2.0 + 7.0).max(20.0);
            let (above, below) = (high + gap(a.big), WORDS + steep * 65.0);
            ui.key(&i.path, |ui| {
                let r = ui.sensed_col(lay().size(wide, above + below + 38.0).radius(14.0).float(Align::Start, Align::Start).shift(x - wide / 2.0, a.y(x) - above), Sense::CLICK | Sense::DRAG | Sense::FOCUS, |ui, r| {
                    let big = ui.anim(r.id.with("big"), (n == bright) as u8 as f32, 200.0);
                    let w = a.small + (a.big - a.small) * big;
                    let h = w * 9.0 / 16.0;
                    let edge = ui.theme.accent_text.fade(big);
                    self.face(ui, i, r, lay().size(w, h).float(Align::Center, Align::Start).shift(0.0, above - gap(w) - h), edge, acts);
                    ui.col(lay().float(Align::Stretch, Align::End).h(38.0).align(Align::Center), |ui| {
                        ui.text(Text::new(&i.title).semi().center());
                        ui.text(Text::new(clock(i)).size(12.0).ltr().muted());
                    });
                });
                if n == last { ui.mark(r.id, "#clip"); }
                if r.over { *over = Some(i.path.clone()); }
                if r.over || (r.focused && lit.is_none()) { *lit = Some(i.path.clone()); }
                self.answer(ui, i, r, acts);
            });
        }
    }

    /// One clip of the grid. True: the pointer is on it.
    fn card(&self, ui: &mut Ui, i: &Item, day: &str, acts: &mut Vec<Act>) -> bool {
        let r = ui.sensed_col(lay().fill().radius(14.0), Sense::CLICK | Sense::DRAG | Sense::FOCUS, |ui, r| {
            self.face(ui, i, r, lay().wide().aspect(16.0 / 9.0), Color::CLEAR, acts);
            ui.space(6.0);
            ui.text(Text::new(&i.title).semi());
            ui.text(Text::new(format!("{day} {} · {}", ltr(&clock(i)), ltr(&size_words(i.size)))).size(12.0).muted());
        });
        ui.mark(r.id, "#clip");
        self.answer(ui, i, r, acts);
        r.over
    }
    /// What a press, a drag and the right button do with a clip.
    fn answer(&self, ui: &mut Ui, i: &Item, r: Response, acts: &mut Vec<Act>) {
        ui.name(r.id, &i.title, Role::Button);
        if r.drag_started { acts.push(Act::Drag(i.path.clone())); }
        if r.clicked { let m = ui.mods(); acts.push(if m.shift { Act::Range(i.path.clone()) } else if m.ctrl || !self.chosen.is_empty() { Act::Choose(i.path.clone()) } else { Act::Open(i.path.clone()) }); }
        ui.context_menu(&r, |m| self.menu(m, i, acts));
    }

    /// A clip's picture with what stands on it. `edge`: its outline at rest.
    fn face(&self, ui: &mut Ui, i: &Item, r: &Response, l: Lay, edge: Color, acts: &mut Vec<Act>) {
        let chosen = self.chosen.contains(&i.path);
        let ink = ui.theme.on_video;
        let h = ui.fade(r.id.with("h"), r.over || r.focused);
        let on = ui.fade(r.id.with("on"), chosen);
        ui.stack(l, |ui| {
            self.picture(ui, i, r.over, h);
            let edge = edge.mix(ink.fade(0.4), if edge.0 >> 24 == 0 { h } else { 0.0 }).mix(ui.theme.accent, on);
            ui.canvas(lay().over(), Sense::NONE, |p, _| if edge.0 >> 24 > 0 { p.stroke(p.rect(), 14.0, 2.0, edge); });
            let time = lay().float(Align::End, Align::End).shift(-8.0, -8.0);
            match (i.kind, i.seconds) { (Kind::Picture, _) => ui.chip("camera", "", time), (_, Some(s)) if s > 0.0 => ui.chip("", &text::duration(s.round() as u64), time), _ => {} }
            ui.row(lay().fit().gap(6.0).float(Align::Start, Align::End).shift(8.0, -8.0), |ui| {
                if !i.marks.is_empty() { ui.chip("flag", &i.marks.len().to_string(), lay()); }
                if !i.local { ui.chip("cloud", "", lay()); }
            });
            // Choosing: a ring at the corner once the pointer is near or something is chosen.
            let show = h.max(on).max(if self.chosen.is_empty() { 0.0 } else { 1.0 });
            if show > 0.01 {
                let (acc, on_acc, veil) = (ui.theme.accent, ui.theme.on_accent, ui.theme.seek_tip);
                let c = ui.canvas(lay().size(38.0, 38.0).float(Align::Start, Align::Start).fade(show), Sense::CLICK, |p, _| {
                    let c = p.rect().center();
                    p.circle(c, 12.0, veil.mix(acc, on));
                    if on < 1.0 { p.ring(c, 11.0, 1.5, ink.fade(0.85 * (1.0 - on))); }
                    if on > 0.0 { p.icon("check", Rect::around(c, 14.0, 14.0), on_acc.fade(on)); }
                });
                ui.name(c.id, &t("clips.selected").replace("{0}", "1"), Role::Toggle);
                if c.clicked { acts.push(if ui.mods().shift { Act::Range(i.path.clone()) } else { Act::Choose(i.path.clone()) }); }
            }
            if i.starred || h > 0.01 {
                ui.row(lay().fit().float(Align::End, Align::Start).shift(-3.0, 3.0), |ui| {
                    if h > 0.01 {
                        if spot(ui, "share-fat", &t("clips.share"), h, false).tip(ui, t("clips.share")).clicked { acts.push(Act::Share(vec![i.path.clone()])); }
                        if spot(ui, "pencil-simple", &t("viewer.edit"), h, false).tip(ui, t("viewer.edit")).clicked { acts.push(Act::Edit(i.path.clone())); }
                    }
                    if spot(ui, "star", &t("clips.keep"), if i.starred { 1.0 } else { h }, i.starred).tip(ui, t("clips.keepTip")).clicked { acts.push(Act::Star(vec![i.path.clone()], !i.starred)); }
                });
            }
        });
    }

    fn picture(&self, ui: &mut Ui, i: &Item, over: bool, h: f32) {
        let item = i.clone();
        let icon = if i.kind == Kind::Video { "film-strip" } else { "image" };
        Thumb::new(("thumb", &i.path, i.time, i.size)).lay(lay().over()).icon(icon).zoom(1.0 + 0.03 * h * (i.kind == Kind::Picture) as u8 as f32).show(ui, move || clips::thumb(&item));
        // A rest on a clip plays some of its moments, and only then are they read.
        let Some((_, since)) = self.over.as_ref().filter(|o| over && i.kind == Kind::Video && i.local && o.0 == i.path) else { return };
        let past = ui.time() - since - 0.35;
        if past < 0.0 { ui.repaint_after((-past * 1000.0) as u32 + 10); return; }
        let path = i.path.clone();
        let (Some(all), _) = ui.thumb(("moments", &i.path, i.time), move || clips::moments(&path)) else { return };
        const EACH: f64 = 0.65;
        let n = (past / EACH) as u32 % MOMENTS;
        ui.repaint_after(((EACH - past % EACH) * 1000.0) as u32 + 5);
        let s = all.size();
        let tall = s.y / MOMENTS as f32;
        let (track, fill) = (ui.theme.on_video.fade(0.3), ui.theme.on_video_accent);
        ui.canvas(lay().over(), Sense::NONE, |p, _| {
            let r = p.rect();
            let part = rect(0.0, n as f32 * tall, s.x, tall).fit(r.w / r.h.max(1.0), false);
            p.image_part(&all, part, r, 14.0, 1.0);
            let w = (r.w - 24.0 - 3.0 * (MOMENTS - 1) as f32) / MOMENTS as f32;
            for k in 0..MOMENTS { let q = p.flip(rect(12.0 + k as f32 * (w + 3.0), r.h - 5.0, w, 2.0)); p.fill(q, 1.0, if k <= n { fill } else { track }); }
        });
    }

    fn menu(&self, m: &mut Menu, i: &Item, acts: &mut Vec<Act>) {
        let p = &i.path;
        // On one of several chosen it is about them all.
        let these: Vec<PathBuf> = if self.chosen.contains(p) { self.list.iter().filter(|i| self.chosen.contains(&i.path)).map(|i| i.path.clone()).collect() } else { vec![p.clone()] };
        if these.len() == 1 {
            if m.item(if i.kind == Kind::Video { "play" } else { "image" }, &t(if i.kind == Kind::Video { "clips.play" } else { "clips.view" })) { acts.push(Act::Open(p.clone())); }
            if m.item("pencil-simple", &t("viewer.edit")) { acts.push(Act::Edit(p.clone())); }
        } else { m.heading(&count("count.selected", these.len() as u64)); }
        if m.item("share-fat", &t("clips.share")) { acts.push(Act::Share(these.clone())); }
        if m.item("copy", &t("share.copyFile")) { acts.push(Act::Copy(these.clone())); }
        if m.item("star", &t(if i.starred { "clips.unkeep" } else { "clips.keep" })) { acts.push(Act::Star(these.clone(), !i.starred)); }
        if these.len() == 1 {
            m.line();
            if m.item("text-t", &t("clips.rename")) { acts.push(Act::Rename(p.clone())); }
            if m.item("folder-open", &t("clips.show")) { acts.push(Act::Reveal(p.clone())); }
            if let Some(c) = &i.camera && m.item("video-camera", &t("clips.openCamera")) { acts.push(Act::Camera(c.clone())); }
        }
        m.line();
        if m.danger("trash", &t(if clips::has_bin(p) { "clips.recycle" } else { "clips.deleteForever" })) { acts.push(Act::Delete(these)); }
    }

    fn chosen_bar(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let these: Vec<&Item> = self.list.iter().filter(|i| self.chosen.contains(&i.path)).collect();
        let paths = || these.iter().map(|i| i.path.clone()).collect::<Vec<_>>();
        let bytes: u64 = these.iter().map(|i| i.size).sum();
        let (bg, line) = (ui.theme.flyout_raised, ui.theme.flyout_stroke);
        let all_starred = these.iter().all(|i| i.starred);
        let (mut clear, mut all) = (false, false);
        ui.row(lay().fit().h(56.0).pads(20.0, 0.0, 10.0, 0.0).gap(8.0).radius(28.0).bg(bg).stroke(line, 1.0).shadow(26.0).float(Align::Center, Align::End).shift(0.0, -18.0), |ui| {
            ui.sensed_row(lay().fit().gap(8.0), Sense::BLOCK, |ui, _| {
                ui.text(Text::new(count("count.selected", these.len() as u64)).semi());
                ui.text(Text::new(ltr(&size_words(bytes))).muted());
                ui.space(6.0);
                if Button::new(&t("clips.share")).icon("share-fat").primary().show(ui).clicked { acts.push(Act::Share(paths())); }
                if ui.icon_button("copy", &t("share.copyFile")).clicked { acts.push(Act::Copy(paths())); }
                if ui.icon_toggle("star", &t("clips.keep"), 36.0, all_starred).clicked { acts.push(Act::Star(paths(), !all_starred)); }
                if ui.icon_button("trash", &t("clips.recycle")).clicked { acts.push(Act::Delete(paths())); }
                if these.len() < self.list.len() { all = ui.icon_button("check-square", &t("clips.selectAll")).clicked; }
                clear = ui.icon_button("x", &t("clips.clearSelection")).clicked;
            });
        });
        if all { self.chosen = self.list.iter().map(|i| i.path.clone()).collect(); }
        if clear { self.chosen.clear(); }
    }

    fn keys(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if self.renaming || self.sure || ui.typing() { return; }
        if ui.shortcut(b'A' as u16, Mods::CTRL) { self.chosen = self.list.iter().map(|i| i.path.clone()).collect(); }
        if self.chosen.is_empty() { return; }
        let these: Vec<PathBuf> = self.list.iter().filter(|i| self.chosen.contains(&i.path)).map(|i| i.path.clone()).collect();
        if ui.shortcut(vk::ESCAPE, Mods::NONE) { self.chosen.clear(); }
        if ui.shortcut(vk::DELETE, Mods::NONE) { acts.push(Act::Delete(these)); } else if ui.shortcut(b'C' as u16, Mods::CTRL) { acts.push(Act::Copy(these)); }
        else if ui.shortcut(vk::F1 + 1, Mods::NONE) && let [one] = &these[..] { acts.push(Act::Rename(one.clone())); }
    }

    fn act(&mut self, ui: &mut Ui, ctx: &mut Ctx, a: Act) {
        match a {
            // Chosen for the editor: what comes back after it is the page of edits.
            Act::Open(p) if ctx.choosing => { ctx.under(PageId::Edits); ctx.open_editor(p); }
            Act::Open(p) => ctx.open_player(p),
            Act::Choose(p) => { if !self.chosen.remove(&p) { self.chosen.insert(p.clone()); } self.from = Some(p); }
            Act::Range(p) => {
                let at = |p: &PathBuf| self.list.iter().position(|i| i.path == *p);
                if let Some(b) = at(&p) { let a = self.from.as_ref().and_then(at).unwrap_or(b); self.chosen.extend(self.list[a.min(b)..=a.max(b)].iter().map(|i| i.path.clone())); }
            }
            Act::Edit(p) => ctx.open_editor(p),
            Act::Share(p) => ctx.open_share(p),
            Act::Copy(p) => if rune_share::files::copy_files(&p) { ui.toast(Toast::good(t("viewer.copied"))); },
            Act::Reveal(p) => reveal(&p),
            Act::Star(p, on) => ctx.clips.star(p, on),
            Act::Rename(p) => { let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned(); let name = self.list.iter().find(|i| i.path == p).map_or(name, |i| i.title.clone()); self.rename = Some((p, name)); self.renaming = true; }
            Act::Delete(p) => { if p.iter().all(|f| clips::has_bin(f)) { self.delete(ui, ctx, p); } else { self.forever = p; self.sure = true; } }
            Act::Camera(p) => ctx.open_player(p),
            Act::Drag(p) => { let these = if self.chosen.contains(&p) { self.list.iter().filter(|i| self.chosen.contains(&i.path)).map(|i| i.path.clone()).collect() } else { vec![p] }; ui.drag_files_out(these); }
        }
    }
    fn delete(&mut self, ui: &mut Ui, ctx: &mut Ctx, p: Vec<PathBuf>) {
        let words = tf("clips.recycled", &[&count("count.items", p.len() as u64)]);
        for f in &p { self.chosen.remove(f); }
        let n = ctx.clips.delete(p);
        // A little before the thread does it, so a late press is never too late.
        self.undo = Some((n, words, ui.time() + (clips::UNDO_MS - 600) as f64 / 1000.0));
        ui.repaint();
    }
    /// What was just deleted, and the way back: a press or Ctrl+Z.
    fn undo_bar(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let Some((n, words, until)) = &self.undo else { return };
        let (n, left) = (*n, until - ui.time());
        if left <= 0.0 { self.undo = None; return; }
        ui.repaint_after((left * 1000.0) as u32 + 10);
        let (bg, line, ink) = (ui.theme.flyout_raised, ui.theme.flyout_stroke, ui.theme.text2);
        let mut back = ctx.front && ui.shortcut(b'Z' as u16, Mods::CTRL);
        let up = if self.chosen.is_empty() { -20.0 } else { -86.0 };
        ui.row(lay().fit().h(48.0).pads(16.0, 0.0, 7.0, 0.0).gap(10.0).radius(24.0).bg(bg).stroke(line, 1.0).shadow(22.0).float(Align::Center, Align::End).shift(0.0, up), |ui| {
            ui.icon("trash", 19.0, ink);
            ui.text(Text::new(words).medium());
            back |= Button::new(&t("editor.undo")).icon("arrow-counter-clockwise").kind(Look::Accent).show(ui).clicked;
        });
        if back { ctx.clips.undo(n); self.undo = None; }
    }
    fn dialogs(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let mut open = self.renaming;
        let mut done = None;
        if let Some((path, name)) = &mut self.rename {
            ui.modal(&mut open, ModalOptions::default(), |ui| {
                ui.text(Text::new(t("clips.rename")).size(17.0).semi());
                let f = TextField::new(name).max(60).ready().show(ui);
                let fine = rune_core::names::typed(name).is_some();
                ui.row(lay().gap(10.0).justify(Justify::End).pads(0.0, 6.0, 0.0, 0.0), |ui| {
                    if ui.button(&t("clips.cancel")).clicked { done = Some(None); }
                    if (Button::new(&t("clips.rename")).primary().enabled(fine).show(ui).clicked || f.entered) && fine { done = Some(Some((path.clone(), name.clone()))); }
                });
            });
        }
        if let Some(d) = done { open = false; if let Some((p, n)) = d { ctx.clips.rename(p, n); } }
        self.renaming = open;
        if !open { self.rename = None; }
        let words = tf("clips.confirmForever", &[&count("count.items", self.forever.len() as u64)]);
        if ui.ask(&mut self.sure, Question { title: &t("clips.deleteForever"), text: &words, yes: &t("clips.confirm"), no: &t("clips.cancel"), danger: true }) {
            let p = std::mem::take(&mut self.forever);
            for f in &p { self.chosen.remove(f); }
            ctx.clips.delete(p);
        }
    }
}

/// How high the first line is, and the line of the filters.
const HEAD: f32 = 56.0;
const BAR: f32 = 48.0;
/// Beside the clips, for the outline of the one the keyboard is on.
const SIDE: f32 = 4.0;
/// From a clip's dot on the arc to its words.
const WORDS: f32 = 12.0;
/// The sun's path in this window: how many clips stand on it, where, and how big.
struct Arch { /** Each one's place, from the start edge. */ at: Vec<f32>, step: f32, big: f32, small: f32, /** Its highest point. */ top: f32, rise: f32, half: f32, tall: f32 }
impl Arch {
    /// None: too low or narrow a window, or nothing to stand on it.
    fn of(window: Vec2, clips: usize) -> Option<Arch> {
        if window.x < 860.0 || window.y < 660.0 || clips == 0 { return None; }
        let wide = window.x - 56.0 - SIDE;
        let most = (window.y * 0.31).clamp(210.0, 340.0);
        // The widest the big one can be with so many: it never touches the small ones beside it.
        let big = |n: usize| { let gaps = n as f32 - 1.0; ((wide - 14.0 * gaps) / (1.0 + 0.84 * gaps)).min(most) };
        let n = (1..=clips.min(5)).rev().find(|&n| big(n) >= 210.0)?;
        let big = big(n);
        let step = if n > 1 { ((wide - big) / (n as f32 - 1.0)).min(big * 1.35) } else { wide };
        let at = (0..n).map(|i| wide / 2.0 + (i as f32 - (n as f32 - 1.0) / 2.0) * step).collect::<Vec<_>>();
        let mut a = Arch { step, big, small: big * 0.68, top: big * 9.0 / 16.0 + 24.0, rise: most * 0.38, half: wide / 2.0, tall: 0.0, at };
        let end = a.at[0];
        a.tall = a.y(0.0).max(a.y(end) + WORDS + a.steep(end) * 65.0 + 38.0) + 8.0;
        Some(a)
    }
    fn y(&self, x: f32) -> f32 { self.top + self.rise * ((x - self.half) / self.half).powi(2) }
    /// How much the line goes down there, in a DIP.
    fn steep(&self, x: f32) -> f32 { 2.0 * self.rise * (x - self.half).abs() / self.half.powi(2) }
}

/// One of the filters: words, an icon, or both; the chosen one filled.
fn chip(ui: &mut Ui, icon: &str, words: &str, name: &str, on: bool) -> Response {
    let r = ui.key((icon, name), |ui| ui.sensed_row(lay().fit().h(34.0).pad_xy(if words.is_empty() { 10.0 } else { 15.0 }, 0.0).gap(7.0).radius(17.0).center(), Sense::CLICK | Sense::FOCUS, |ui, r| {
        let (h, k) = (ui.fade(r.id.with("h"), r.hovered), ui.anim(r.id.with("on"), on as u8 as f32, 160.0));
        let th = &ui.theme;
        let (bg, line, ink) = (Color::CLEAR.mix(th.hover_fill, h).mix(th.accent, k), th.stroke_strong.mix(th.control_stroke, h).mix(th.accent, k), th.text2.mix(th.text, h).mix(th.on_accent, k));
        ui.under(|p| { let q = p.rect(); p.fill(q, 17.0, bg); p.stroke(q, 17.0, 1.0, line); });
        if !icon.is_empty() { ui.icon(icon, 16.0, ink); }
        if !words.is_empty() { ui.text(Text::new(words).medium().color(ink)); }
    }));
    ui.name(r.id, name, Role::Choice);
    if words.is_empty() { ui.tip(&r, name); }
    r
}
/// A small round button on a clip's picture; `lit`: the star of one that is kept.
fn spot(ui: &mut Ui, icon: &str, name: &str, show: f32, lit: bool) -> Response {
    let (veil, ink, gold) = (ui.theme.seek_tip, ui.theme.on_video, Theme::own().warning);
    let r = ui.key(icon, |ui| ui.canvas(lay().size(30.0, 32.0).radius(15.0).fade(show), Sense::CLICK | Sense::FOCUS, |p, r| {
        let c = p.rect().center();
        p.circle(c, 13.0, veil);
        if lit { star(p, c, 7.5, gold); } else { p.icon(icon, Rect::around(c, 15.0, 15.0), if r.hovered { ink } else { ink.fade(0.8) }); }
    }));
    ui.name(r.id, name, Role::Button);
    r
}
/// "21:05"
fn clock(i: &Item) -> String { let at = clips::local(i.time); format!("{}:{:02}", at.hour, at.minute) }

/// A full star.
fn star(p: &mut Painter, c: Vec2, r: f32, colour: Color) {
    let points: Vec<Vec2> = (0..10).map(|n| { let (s, k) = (n as f32 * std::f32::consts::PI / 5.0).sin_cos(); let r = if n % 2 == 0 { r } else { r * 0.46 }; c + vec2(s * r, -k * r) }).collect();
    if let Some(shape) = p.polygon(&points, true) { p.path(&shape, Vec2::ZERO, 1.0, colour); p.path_stroke(&shape, Vec2::ZERO, 1.0, 1.2, colour); }
}
/// "Today", "Yesterday", "12 March", "3 May 2025".
pub fn day_words(day: (i32, u8, u8)) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let today = clips::local(now);
    if day == today.date() { return t("clips.groupToday"); }
    if day == clips::local(now - 86_400_000).date() { return t("clips.groupYesterday"); }
    day_as(day, &t(if day.0 == today.year { "date.dayMonth" } else { "date.dayMonthYear" }))
}
/// The day in the language's own words, as Windows' `format` says ("dddd": its name).
pub fn day_as(day: (i32, u8, u8), format: &str) -> String {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::Globalization::{ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx};
    use windows::core::PCWSTR;
    let format = rune_win::wide(format);
    // Plain "ar" would count years by the Hijri calendar.
    let locale = rune_win::wide(text::windows_locale());
    let d = SYSTEMTIME { wYear: day.0.clamp(1601, 9999) as u16, wMonth: day.1 as u16, wDay: day.2 as u16, ..Default::default() };
    let mut b = [0u16; 80];
    let n = unsafe { GetDateFormatEx(PCWSTR(locale.as_ptr()), ENUM_DATE_FORMATS_FLAGS(0), Some(&d), PCWSTR(format.as_ptr()), Some(&mut b), PCWSTR::null()) };
    if n > 1 { rune_win::from_wide(&b) } else { format!("{}-{:02}-{:02}", day.0, day.1, day.2) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_arc_fits() {
        for (w, h) in [(860.0, 660.0), (1000.0, 740.0), (1120.0, 740.0), (1280.0, 800.0), (1920.0, 1040.0), (3440.0, 1400.0)] {
            for clips in [1usize, 2, 3, 5, 40] {
                let a = Arch::of(vec2(w, h), clips).unwrap();
                let (first, last) = (a.at[0], *a.at.last().unwrap());
                assert!(a.at.len() <= clips.min(5) && a.at.len() >= clips.min(3), "{w} {clips}: {}", a.at.len());
                assert!(first - a.big / 2.0 >= -0.1 && last + a.big / 2.0 <= a.half * 2.0 + 0.1, "{w} {clips}");
                assert!(a.at.len() == 1 || (a.big + a.small) / 2.0 < a.step, "{w} {clips}: they touch");
                assert!(a.tall < h * 0.45, "{w} {clips}: {}", a.tall);
            }
        }
        assert!(Arch::of(vec2(720.0, 520.0), 5).is_none() && Arch::of(vec2(1280.0, 800.0), 0).is_none());
    }
    /// Thousands of clips: only what is seen is written, the last one is reached, and the newest are not there twice.
    #[cfg(debug_assertions)]
    #[test]
    fn thousands_of_clips() {
        let mut s = Stage::new(1120.0, 740.0, 1.0, Theme::own()).unwrap();
        let mut ctx = Ctx::new(Default::default(), false, s.ui.waker(), true);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
        let item = |n: usize| Item { path: format!(r"C:\demo\{n}.mp4").into(), title: format!("clip {n}"), game: "Game".into(), screen: None, time: now - n as i64 * 1000, size: 1 << 20, kind: Kind::Video, seconds: Some(5.0), starred: false, marks: vec![], camera: None, local: true };
        ctx.clips.pretend((0..5000).map(item).collect());
        struct One(Ctx, Here);
        impl App for One { fn frame(&mut self, ui: &mut Ui) { let One(ctx, page) = self; ui.col(lay().fill(), |ui| page.show(ui, ctx)); } }
        let mut app = One(ctx, Here::default());
        s.settle(&mut app);
        let on_arc = s.find("clip 0").unwrap();
        assert!(s.find("clip 5").unwrap().y > on_arc.bottom() && s.find("clip 60").is_none());
        s.key(&mut app, vk::END, Mods::NONE);
        s.wait(&mut app, 1000.0);
        assert!(s.find("clip 4999").is_some_and(|r| r.bottom() <= 740.0) && s.find("clip 0").is_none() && s.find("clip 4900").is_none());
        // The search is typed in one go, whether something is found or not, and leaves no arc.
        s.key(&mut app, b'F' as u16, Mods::CTRL);
        for c in ["clip 123", "x", "y"] { s.type_text(&mut app, c); }
        assert_eq!(app.1.find, "clip 123xy");
        assert!(app.1.list.is_empty());
        for _ in 0..2 { s.key(&mut app, vk::BACK, Mods::NONE); }
        s.wait(&mut app, 500.0);
        assert_eq!((app.1.find.as_str(), app.1.list.len()), ("clip 123", 11));
        assert!(s.find("clip 1239").is_some() && s.find("clip 0").is_none());
    }
}
