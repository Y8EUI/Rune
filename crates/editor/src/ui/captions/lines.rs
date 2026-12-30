//! The captions as a list beside the picture: read, corrected, cut and joined, found and replaced, coloured by voice, written to a file.
use super::*;
use crate::ui::inspector::{self, parts};
use crate::ui::{names, text_edit};
use rune_core::captions::{srt, vtt};
use rune_core::edit::Text as Line;
use rune_uikit::Text;

#[derive(Default)]
pub struct State {
    find: String, with: String, replacing: bool,
    /// The line that is typed in, the words, and whether the field had the keyboard.
    typing: Option<(Id, String, bool)>,
    /// The line the list was last brought to.
    at: Option<Id>,
    colours: bool,
    writing: Option<Job<Result<PathBuf, String>>>,
}

pub fn pane(ui: &mut Ui, st: &mut EditorState) {
    let p = st.p();
    let mut all: Vec<Arc<Item>> = p.items.iter().filter(|i| is_caption(i)).cloned().collect();
    all.sort_by(|a, b| a.start.total_cmp(&b.start));
    if all.is_empty() {
        return ui.scroll(lay().grow().pads(0.0, 4.0, 0.0, 12.0), |ui| {
            if made(&p) { panel(ui, st); return; }
            ui.col(lay().gap(10.0), |ui| { ui.text(Text::new(t("editor.intro.where")).size(12.0).muted().wrap()); panel(ui, st); });
        });
    }
    written(st);
    ui.row(lay().gap(6.0), |ui| {
        ui.row(lay().grow(), |ui| if parts::wide_button(ui, "closed-captioning", &if busy(st) { words_of(st.captions.run.as_ref().expect("it runs")) } else { t("editor.captions.voices") }, false).clicked { open(st); });
        let r = ui.icon_toggle("palette", &t("editor.captions.byVoice"), 34.0, st.captions.list.colours);
        if r.clicked { st.captions.list.colours = !st.captions.list.colours; }
        let id = Name::new("captions-file");
        let mut menu = *ui.state::<bool>(id);
        let e = ui.icon_toggle("export", &t("editor.captions.export"), 34.0, menu);
        if e.clicked { menu = !menu; }
        ui.menu(&e, &mut menu, Side::Below, |m| {
            if m.item("file-text", "SubRip (.srt)") { write(st, &all, false); }
            if m.item("file-text", "WebVTT (.vtt)") { write(st, &all, true); }
        });
        *ui.state::<bool>(id) = menu;
    });
    if st.captions.list.colours { voices_colours(ui, st, &all); }
    let find = finding(ui, st, &all);
    let shown: Vec<usize> = (0..all.len()).filter(|i| find.is_empty() || all[*i].text().is_some_and(|x| x.text.to_lowercase().contains(&find))).collect();

    // The line under the playhead is in sight while it plays or moves, unless one is being typed in.
    let source = st.source();
    let now = shown.iter().position(|i| all[*i].start <= source && source < all[*i].end);
    let id = Name::new("captions-list");
    if let Some(n) = now && st.captions.list.at != Some(all[shown[n]].id) && st.captions.list.typing.is_none() {
        st.captions.list.at = Some(all[shown[n]].id);
        let (top, view) = (n as f32 * (ROW + 4.0), ui.rect_of(id).map_or(300.0, |r| r.h));
        let here = ui.scroll_offset(id);
        if top < here || top + ROW > here + view { ui.scroll_top(id, (top - view * 0.3).max(0.0), true); }
    }
    ui.scroll_id(id, lay().grow().pads(0.0, 0.0, 0.0, 12.0), |ui| {
        if shown.is_empty() { ui.text(Text::new(t("picker.noResults")).size(12.0).muted().center()); }
        ui.rows(shown.len(), ROW, 4.0, |ui, n| {
            let i = shown[n];
            ui.key(all[i].id, |ui| row(ui, st, &p, &all[i], all.get(i + 1), now == Some(n)));
        });
    });
}

const ROW: f32 = 58.0;
fn row(ui: &mut Ui, st: &mut EditorState, p: &Project, i: &Arc<Item>, next: Option<&Arc<Item>>, now: bool) {
    let Some(x) = i.text() else { return };
    let chosen = st.chosen.items.contains(&i.id);
    let typing = st.captions.list.typing.as_ref().is_some_and(|k| k.0 == i.id);
    let (fill, over, lit, accent) = (ui.theme.choice_fill, ui.theme.ghost_hover, ui.theme.accent_chosen, ui.theme.accent_text);
    let (quiet, ink) = (ui.theme.text2, ui.theme.text);
    let voice = x.source.as_deref().map(|k| name_of(p, k));
    let own = Color::parse(&x.color).filter(|_| x.source.is_some());
    let locked = p.is_locked(i);
    let mut act = None;
    let r = ui.sensed_col(lay().tall().radius(11.0).pads(12.0, 6.0, 6.0, 6.0).gap(1.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
        let h = ui.fade(r.id.with("h"), r.hovered);
        ui.under(|p| {
            let b = p.rect();
            p.fill(b, 11.0, if chosen { lit } else { fill.mix(over, h) });
            let bar = p.flip(rect(4.0, 12.0, 3.0, b.h - 24.0));
            if now { p.fill(bar, 1.5, accent); } else if let Some(c) = own { p.fill(bar, 1.5, c.fade(0.8)); }
        });
        ui.row(lay().h(22.0).gap(6.0), |ui| {
            ui.text(Text::new(names::clock(p.to_output(i.start), true)).size(10.5).mono().ltr().color(if now { accent } else { quiet }));
            if let Some((name, icon)) = &voice { ui.icon(icon, 12.0, quiet); ui.text_in(Text::new(name.as_str()).size(10.5).muted(), lay().grow().min_w(0.0)); } else { ui.spacer(); }
            // What can be done with the line, only on the one in hand.
            if (r.over || chosen) && !locked {
                for (icon, key) in [("scissors", "editor.captions.split"), ("link", "editor.captions.join"), ("trash", "editor.delete")] {
                    if key == "editor.captions.join" && next.is_none() { continue; }
                    if ui.key(key, |ui| ui.icon_toggle(icon, &t(key), 22.0, false)).clicked { act = Some(key); }
                }
            }
        });
        if typing {
            let mut s = st.captions.list.typing.as_ref().map(|k| k.1.clone()).unwrap_or_default();
            let f = TextField::new(&mut s).bare().size(12.5).show(ui);
            let had = st.captions.list.typing.as_ref().is_some_and(|k| k.2);
            if !had && !f.focused { ui.focus(f.id); ui.repaint(); }
            if f.changed { let words = s.clone(); if st.chosen.items != [i.id] { st.choose(i.id, false); } inspector::restyle(st, "words", |x| x.text = words.clone()); }
            st.captions.list.typing = if had && !f.focused || f.entered { st.settle(); None } else { Some((i.id, s, f.focused)) };
        } else { ui.text(Text::new(x.text.replace('\n', " ")).size(12.5).color(if chosen || now { ink } else { ink.fade(0.9) })); }
    });
    ui.name(r.id, &x.text, Kind::Button);
    let start = i.start;
    if r.clicked {
        let m = ui.mods();
        // The first press goes to the line, one more types in it.
        if m.shift { st.choose_range(i.id); } else if m.ctrl { st.choose(i.id, true); } else if chosen && st.chosen.items.len() == 1 && !locked { st.captions.list.typing = Some((i.id, x.text.clone(), false)); } else {
            st.choose(i.id, false);
            st.captions.list.at = Some(i.id);
            let to = p.to_output(start) + 0.02;
            st.seek(to);
        }
    }
    match act { Some("editor.delete") => { let id = i.id; st.edit(|p| p.without(&[id])); } Some("editor.captions.split") => split(st, i), Some(_) => if let Some(n) = next { join(st, i, n) }, None => {} }
}

/// Cut where the playhead stands in it, between two words; else in its middle.
fn split(st: &mut EditorState, i: &Arc<Item>) {
    let Some(x) = i.text() else { return };
    let (starts, ranges) = (x.word_starts(i.length()), x.word_ranges());
    if ranges.len() < 2 { return st.say(Toast::new(t("editor.captions.oneWord"))); }
    let at = st.source() - i.start;
    let n = if at > 0.05 && at < i.length() - 0.05 { (1..starts.len()).min_by(|a, b| (starts[*a] - at).abs().total_cmp(&(starts[*b] - at).abs())).unwrap_or(1) } else { ranges.len() / 2 };
    let cut = lim(starts[n], 0.05, i.length() - 0.05);
    let old = x.clone();
    let half = |st: &mut EditorState, text: &str, words: Vec<f64>| { let mut y = Line { text: text.trim().into(), words: Some(words), ..old.clone() }; let same = Line { text: String::new(), ..old.clone() }; text_edit::refit(st, &mut y, &same); y };
    let first = half(st, &x.text[..ranges[n].start], starts[..n].to_vec());
    let second = half(st, &x.text[ranges[n].start..], starts[n..].iter().map(|s| (s - cut).max(0.)).collect());
    let a = Item { end: i.start + cut, what: What::Text(first), ..(**i).clone() };
    let b = Item { id: new_id(), start: i.start + cut, what: What::Text(second), keys: vec![], ..(**i).clone() };
    let id = b.id;
    st.edit(|p| p.with(a).with(b));
    st.choose(id, false);
}
/// One line of two: the first's look, both their words and times.
fn join(st: &mut EditorState, i: &Arc<Item>, n: &Arc<Item>) {
    let (Some(x), Some(y)) = (i.text(), n.text()) else { return };
    let mut words = x.word_starts(i.length());
    words.extend(y.word_starts(n.length()).iter().map(|s| s + n.start - i.start));
    let mut z = Line { text: format!("{} {}", x.text.trim(), y.text.trim()), words: Some(words), ..x.clone() };
    text_edit::refit(st, &mut z, x);
    let whole = Item { end: n.end.max(i.end), what: What::Text(z), ..(**i).clone() };
    let (gone, id) = (n.id, i.id);
    st.edit(|p| p.without(&[gone]).with(whole).settled(&[id]));
    st.choose(id, false);
}

/// The search field, and the one for what comes in its place. What is searched for, small.
fn finding(ui: &mut Ui, st: &mut EditorState, all: &[Arc<Item>]) -> String {
    let me = &mut st.captions.list;
    ui.row(lay().gap(6.0), |ui| {
        ui.row(lay().grow(), |ui| TextField::new(&mut me.find).search().hint(&t("editor.captions.find")).show(ui));
        if ui.icon_toggle("arrows-clockwise", &t("editor.captions.replace"), 34.0, me.replacing).clicked { me.replacing = !me.replacing; }
    });
    let find = me.find.trim().to_lowercase();
    if !me.replacing { return find; }
    let mut go = false;
    ui.row(lay().gap(6.0), |ui| {
        ui.row(lay().grow(), |ui| go |= TextField::new(&mut me.with).icon("pencil-simple").hint(&t("editor.captions.replaceWith")).show(ui).entered);
        go |= Button::new(&t("editor.captions.replaceAll")).small().enabled(!find.is_empty()).show(ui).clicked;
    });
    if go && !find.is_empty() {
        let (with, mut n, mut next) = (me.with.clone(), 0, (*st.p()).clone());
        for i in all {
            let Some(old) = i.text().filter(|_| !next.is_locked(i)) else { continue };
            let Some(text) = replaced(&old.text, &find, &with) else { continue };
            let mut new = Line { text, ..old.clone() };
            text_edit::refit(st, &mut new, old);
            n += 1;
            next = if new.text.trim().is_empty() { next.without(&[i.id]) } else { next.changed(i.id, |i| i.what = What::Text(new)) };
        }
        if n > 0 { st.edit(|_| next); }
        st.say(Toast::new(tf("editor.captions.replaced", &[&n.to_string()])));
    }
    find
}
/// Every place of `find` (small letters) in the text, whatever its case, changed; none: it is not in it.
fn replaced(text: &str, find: &str, with: &str) -> Option<String> {
    let (mut out, mut at, mut hit) = (String::new(), 0, false);
    while at < text.len() {
        // As many letters as become the words that are looked for: a letter's small form may be longer than it.
        let (mut small, mut end) = (String::new(), None);
        for (i, c) in text[at..].char_indices() {
            small.extend(c.to_lowercase());
            if small == find { end = Some(at + i + c.len_utf8()); }
            if small.len() >= find.len() { break; }
        }
        match end { Some(e) => { out += with; at = e; hit = true; } None => { let c = text[at..].chars().next()?; out.push(c); at += c.len_utf8(); } }
    }
    hit.then(|| out.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "))
}

/// A colour for each voice's lines.
fn voices_colours(ui: &mut Ui, st: &mut EditorState, all: &[Arc<Item>]) {
    let p = st.p();
    let mut keys: Vec<String> = vec![];
    for i in all { if let Some(k) = key_of(i) && !keys.iter().any(|x| x == k) { keys.push(k.into()); } }
    let bg = ui.theme.box_fill;
    ui.col(lay().bg(bg).radius(14.0).pad_xy(12.0, 8.0).gap(4.0), |ui| {
        if keys.is_empty() { ui.text(Text::new(t("editor.captions.noVoices")).size(12.0).muted().wrap()); }
        for k in &keys {
            let (name, icon) = name_of(&p, k);
            let lines: Vec<&Arc<Item>> = all.iter().filter(|i| key_of(i) == Some(k)).collect();
            let now = lines[0].text().map(|x| x.color.clone()).unwrap_or_default();
            let late = st.memory.recent_colors.clone();
            ui.key(k, |ui| {
                let quiet = ui.theme.text2;
                ui.row(lay().h(20.0).gap(6.0), |ui| { ui.icon(icon, 13.0, quiet); ui.text_in(Text::new(name).size(12.0).medium(), lay().grow()); });
                if let Some((hex, done)) = parts::colours(ui, &now, &late) {
                    let ids: Vec<Id> = lines.iter().map(|i| i.id).collect();
                    st.amend(&format!("voice:{k}"), |p| ids.iter().fold(p.clone(), |p, id| p.changed(*id, |i| if let What::Text(x) = &mut i.what { x.color = hex.clone() })));
                    if done { st.used_color(&hex); st.settle(); }
                }
            });
        }
    });
}

/// A subtitle file beside the clip, in the edit's own time: only what still plays.
fn write(st: &mut EditorState, all: &[Arc<Item>], web: bool) {
    if st.demo || st.captions.list.writing.is_some() { return; }
    let p = st.p();
    let cues: Vec<(f64, f64, String)> = all.iter().filter_map(|i| { let (a, b) = p.bar(i)?; Some((a, b, i.text()?.text.clone())) }).collect();
    let words = { let c = cues.iter().map(|c| (c.0, c.1, c.2.as_str())); if web { vtt(c) } else { srt(c) } };
    let clip = st.clip.clone();
    st.captions.list.writing = Some(Job::run(&st.waker, move || {
        // Never over a file that is there.
        let (stem, ext) = (clip.file_stem().unwrap_or_default().to_string_lossy().into_owned(), if web { "vtt" } else { "srt" });
        let to = (1..).map(|n| clip.with_file_name(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") })).find(|f| !f.exists()).ok_or_else(String::new)?;
        std::fs::write(&to, words).map_err(|e| e.to_string())?;
        Ok(to)
    }));
}
fn written(st: &mut EditorState) {
    let Some(j) = &mut st.captions.list.writing else { return };
    match j.take() {
        Some(Ok(f)) => st.say(Toast::good(tf("editor.captions.written", &[&format!("\u{2068}{}\u{2069}", f.file_name().unwrap_or_default().to_string_lossy())]))),
        Some(Err(e)) => { rune_core::warn!("the subtitles were not written: {e}"); st.say(Toast::bad(t("editor.captions.notWritten"))); }
        None if !j.over() => return,
        None => {}
    }
    st.captions.list.writing = None;
}

#[cfg(test)]
mod tests {
    use super::replaced;
    #[test]
    fn words_are_replaced_whatever_their_case() {
        assert_eq!(replaced("GG well played, gg", "gg", "Good game").as_deref(), Some("Good game well played, Good game"));
        assert_eq!(replaced("ادفعوا يسار", "يسار", "يمين").as_deref(), Some("ادفعوا يمين"));
        assert_eq!(replaced("one two", "two", "").as_deref(), Some("one"));
        assert_eq!(replaced("nothing", "zz", "a"), None);
    }
}
