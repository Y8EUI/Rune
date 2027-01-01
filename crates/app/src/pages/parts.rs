//! What the settings pages share: work on other threads, Windows's file pickers, an app's own icon, the recorded screen.
use crate::shell::{Ctx, Task};
use rune_core::ipc::{Caps, Monitor, Request, Status};
use rune_core::settings::*;
use rune_core::text::{ltr, t};
use rune_uikit::*;
use rune_win::wide;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::core::PCWSTR;

pub fn status(ctx: &Ctx) -> Option<&Status> { ctx.engine.status() }
pub fn caps(ctx: &Ctx) -> Option<&Caps> { ctx.engine.caps() }
pub fn send(ctx: &Ctx, r: Request) { ctx.engine.send(r); }

/// Windows's own picker. On a thread of its own, so the window goes on drawing; it is the picker's owner and waits for it.
pub enum Pick { Folder, File { name: String, types: &'static str } }
pub fn pick(ui: &Ui, what: Pick, from: Option<PathBuf>) -> Task<Option<PathBuf>> {
    let hwnd = ui.window().hwnd;
    // The picker wants an apartment of its own, which a task's thread has not.
    Task::run(&ui.waker(), move || std::thread::spawn(move || { rune_win::com(false); show_picker(hwnd, what, from).ok() }).join().ok().flatten())
}
fn show_picker(owner: isize, what: Pick, from: Option<PathBuf>) -> windows::core::Result<PathBuf> {
    // SAFETY: plain COM calls on this apartment; every string outlives the call that reads it.
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let mut o = d.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR;
        if let Pick::File { name, types } = &what {
            let (n, y) = (wide(name), wide(types));
            d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(y.as_ptr()) }])?;
            o |= FOS_FILEMUSTEXIST;
        } else { o |= FOS_PICKFOLDERS; }
        d.SetOptions(o)?;
        if let Some(f) = from.filter(|f| f.is_dir()) && let Ok(i) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide(&f).as_ptr()), None) { let _ = d.SetFolder(&i); }
        d.Show((owner != 0).then_some(HWND(owner as *mut _)))?;
        let p = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = p.to_string().map(PathBuf::from);
        CoTaskMemFree(Some(p.0 as _));
        path.map_err(|_| windows::Win32::Foundation::E_FAIL.into())
    }
}

/// A program's own icon. Any thread but the window's (a sleeping drive takes its time).
pub fn icon_of(path: &Path) -> Option<Pixels> {
    rune_win::com(true);
    // SAFETY: the bitmap is ours until it is deleted; the buffer has room for all its rows.
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(wide(path).as_ptr()), None).ok()?;
        let b = item.GetImage(windows::Win32::Foundation::SIZE { cx: 48, cy: 48 }, SIIGBF_ICONONLY).ok()?;
        let mut m = BITMAP::default();
        let ok = GetObjectW(b.into(), size_of::<BITMAP>() as i32, Some(&mut m as *mut _ as *mut _)) != 0 && m.bmWidth > 0 && m.bmHeight != 0;
        let (w, h) = (m.bmWidth as u32, m.bmHeight.unsigned_abs());
        let mut bgra = vec![0u8; if ok { w as usize * h as usize * 4 } else { 0 }];
        let mut i = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w as i32, biHeight: -(h as i32), biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let dc = GetDC(None);
        let rows = if ok { GetDIBits(dc, b, 0, h, Some(bgra.as_mut_ptr() as _), &mut i, DIB_RGB_COLORS) } else { 0 };
        ReleaseDC(None, dc);
        let _ = DeleteObject(b.into());
        if rows == 0 { return None; }
        // An old icon without transparency has none written: then it is all there.
        if bgra.chunks_exact(4).all(|p| p[3] == 0) { bgra.chunks_exact_mut(4).for_each(|p| p[3] = 255); }
        for p in bgra.chunks_exact_mut(4) { let a = p[3]; for c in &mut p[..3] { *c = (*c).min(a); } }
        Some(Pixels { w, h, bgra })
    }
}
/// The icon of a program that runs now, by its name without ".exe".
pub fn running_icon(exe: &str) -> Option<Pixels> {
    let pid = rune_win::fore::processes().into_iter().filter(|p| p.2.eq_ignore_ascii_case(exe)).find_map(|p| rune_win::fore::path_of(p.0))?;
    icon_of(&pid)
}
/// An app's icon in a square of `size`, or `icon` while (or when) there is none.
pub fn app_mark(ui: &mut Ui, exe: &str, icon: &str, size: f32) {
    let name = exe.to_string();
    let i = if exe.is_empty() { None } else { ui.thumb(("app icon", exe), move || running_icon(&name)).0 };
    let c = ui.theme.text2;
    ui.canvas(lay().size(size, size), Sense::NONE, |p, _| { let r = p.rect(); match &i { Some(i) => p.image(i, r, 0.0, 1.0), None => p.icon(icon, r, c) } });
}
/// A game's picture (Steam's header shape), or a controller.
pub fn game_picture(ui: &mut Ui, picture: Option<&Path>, w: f32) {
    let l = lay().size(w, (w * 43.0 / 92.0).round());
    match picture {
        Some(p) => { let p = p.to_path_buf(); Thumb::new(("game picture", &p)).lay(l).radius(8.0).icon("game-controller").show(ui, move || decode(&p, 230).ok()); }
        None => { let (bg, c) = (ui.theme.hover_fill, ui.theme.text2); ui.canvas(l, Sense::NONE, |p, _| { let r = p.rect(); p.fill(r, 8.0, bg); p.icon("game-controller", Rect::around(r.center(), 20.0, 20.0), c); }); }
    }
}

/// The screen the settings record: the chosen one, else the primary (as the engine, until a game is on another).
pub fn screen(ctx: &Ctx) -> Option<Monitor> {
    let c = caps(ctx)?;
    pick_screen(&c.monitors, &ctx.settings.capture).cloned()
}
pub fn pick_screen<'a>(all: &'a [Monitor], s: &Capture) -> Option<&'a Monitor> {
    let chosen = if s.mode == CaptureMode::Screen && !s.every_screen { all.iter().find(|m| m.id == s.monitor_id) } else { None };
    let taken = |m: &&Monitor| s.mode == CaptureMode::Screen && s.every_screen && s.takes(&m.id);
    chosen.or_else(|| all.iter().find(|m| m.primary && taken(m))).or_else(|| all.iter().find(taken)).or_else(|| all.iter().find(|m| m.primary)).or_else(|| all.first())
}
pub fn size_words(w: u32, h: u32) -> String { ltr(&format!("{w}×{h}")) }

/// "812 MB", "4.6 GB".
pub fn bytes(n: u64) -> String {
    let (gb, mb) = (n as f64 / (1u64 << 30) as f64, n as f64 / (1 << 20) as f64);
    ltr(&if gb >= 100.0 { format!("{gb:.0} {}", t("unit.gb")) } else if mb >= 1000.0 { format!("{gb:.1} {}", t("unit.gb")) } else { format!("{:.0} {}", mb.max(1.0), t("unit.mb")) })
}
/// The lengths a clip is offered in, in seconds.
pub const LENGTHS: [u32; 12] = [15, 30, 60, 90, 120, 180, 240, 300, 420, 600, 900, 1200];
/// A list of values, the one in the settings among them wherever it stands.
pub fn with_own(all: &[u32], own: u32) -> Vec<u32> { let mut v = all.to_vec(); if !v.contains(&own) { v.push(own); v.sort_unstable(); } v }

/// Said on top of a page whose changes wait for a recording's end.
pub fn waits(ui: &mut Ui, ctx: &Ctx) { if status(ctx).is_some_and(|s| s.settings_wait) { ui.notice(ToastKind::Info, &t("bar.appliesAfterRecording")); } }
/// A line of warning under a setting.
#[track_caller]
pub fn warn_line(ui: &mut Ui, words: &str) {
    let c = ui.theme.warning;
    let id = ui.id();
    ui.key(id.0, |ui| ui.row(lay().gap(8.0).align(Align::Start).pads(0.0, 2.0, 0.0, 6.0), |ui| { ui.icon("warning", 16.0, c); ui.text_in(Text::new(words).size(12.0).color(c).wrap(), lay().grow()); }));
}
/// Settings that belong together: their name ("" for none) over a line, then their rows; the caller parts these with `ui.divider()`.
#[track_caller]
pub fn group<R>(ui: &mut Ui, title: &str, f: impl FnOnce(&mut Ui) -> R) -> R {
    let id = ui.id();
    ui.key(id.0, |ui| ui.col(lay(), |ui| {
        ui.mark_here(title);
        if !title.is_empty() { ui.text_in(Text::new(title).size(16.0).semi().wrap(), lay().pads(0.0, 4.0, 0.0, 10.0)); }
        ui.divider();
        f(ui)
    }))
}
/// A group that a switch beside its name turns on; its rows are there while it is on.
#[track_caller]
pub fn group_toggle(ui: &mut Ui, icon: &str, title: &str, on: &mut bool, f: impl FnOnce(&mut Ui)) -> Response {
    let id = ui.id();
    ui.key(id.0, |ui| ui.col(lay(), |ui| {
        let r = ui.row(lay().gap(12.0).pads(0.0, 2.0, 0.0, if *on { 10.0 } else { 0.0 }), |ui| {
            ui.mark_here(title);
            let c = ui.theme.text2;
            if !icon.is_empty() { ui.icon(icon, 20.0, c); }
            ui.text_in(Text::new(title).size(16.0).semi().wrap(), lay().grow());
            let r = ui.toggle(on);
            ui.name(r.id, title, Role::Toggle);
            r
        });
        if *on { ui.divider(); f(ui); }
        r
    }))
}
/// A choice from a list at the end of its setting's line.
pub fn choose<T: PartialEq + Clone>(ui: &mut Ui, title: &str, about: &str, v: &mut T, items: &[(T, String)], width: f32) -> bool {
    ui.key(title, |ui| ui.setting(title, about, |ui| Dropdown::new(v, items).width(width).show(ui).changed))
}
pub fn percent(v: f64) -> String { ltr(&format!("{:.0}%", v)) }

/// One line of a list that opens from a button: a program's own icon (by its name) or an icon of ours, and its words.
pub struct Line { pub exe: String, pub icon: &'static str, pub label: String, pub about: String, pub picture: Option<PathBuf>, pub on: bool }
impl Line {
    pub fn new(icon: &'static str, label: impl Into<String>) -> Line { Line { exe: String::new(), icon, label: label.into(), about: String::new(), picture: None, on: true } }
    pub fn app(exe: impl Into<String>, label: impl Into<String>) -> Line { Line { exe: exe.into(), ..Line::new("app-window", label) } }
}
/// Lines in groups under a button while `open`, a field over them once there are many; the one pressed, by its group and place.
/// `foot`: written under them; it says when the list is to close.
pub fn list_under(ui: &mut Ui, by: &Response, open: &mut bool, width: f32, find: &mut String, groups: &[(String, Vec<Line>)], none: &str, foot: impl FnOnce(&mut Ui) -> bool) -> Option<(usize, usize)> {
    let many = groups.iter().map(|g| g.1.len()).sum::<usize>() > 9;
    let mut hit = None;
    let shut = ui.popup(by, open, PopupOptions { pad: 8.0, ..Default::default() }, |ui| {
        ui.col(lay().w(width).gap(2.0), |ui| {
            if many { TextField::new(find).search().ready().hint(&t("picker.search")).show(ui); ui.space(4.0); }
            let want = find.trim().to_lowercase();
            let shown = |l: &Line| !many || want.is_empty() || l.label.to_lowercase().contains(&want) || l.exe.to_lowercase().contains(&want);
            let rows: usize = groups.iter().map(|g| g.1.iter().filter(|l| shown(l)).count()).sum();
            if rows == 0 { ui.row(lay().min_h(44.0).pad_xy(10.0, 6.0).center(), |ui| { ui.text(Text::new(if want.is_empty() { none.to_string() } else { t("picker.noResults") }).size(12.0).muted().wrap()); }); }
            let tall: f32 = groups.iter().map(|g| { let n = g.1.iter().filter(|l| shown(l)).count() as f32; let head = if n > 0.0 && !g.0.is_empty() { 26.0 } else { 0.0 }; head + g.1.iter().filter(|l| shown(l)).map(height).sum::<f32>() }).sum();
            ui.scroll(lay().h(tall.min(380.0)), |ui| for (g, (name, lines)) in groups.iter().enumerate() {
                if !name.is_empty() && lines.iter().any(&shown) { ui.row(lay().h(26.0).pads(10.0, 6.0, 10.0, 0.0), |ui| { ui.text(Text::new(name.as_str()).size(11.0).semi().muted()); }); }
                for (n, l) in lines.iter().enumerate().filter(|x| shown(x.1)) { if ui.key((g, n, &l.label), |ui| line(ui, l)) { hit = Some((g, n)); } }
            });
            foot(ui)
        })
    });
    if hit.is_some() || shut == Some(true) { *open = false; find.clear(); }
    hit
}
fn height(l: &Line) -> f32 { if l.about.is_empty() && l.picture.is_none() { 38.0 } else { 48.0 } }
fn line(ui: &mut Ui, l: &Line) -> bool {
    ui.enabled(l.on, |ui| {
        ui.sensed_row(lay().h(height(l)).pad_xy(10.0, 0.0).gap(11.0).radius(10.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
            let (h, over) = (ui.fade(r.id.with("h"), r.hovered || r.focused), ui.theme.ghost_hover);
            ui.under(|p| { let q = p.rect(); p.fill(q, 10.0, over.fade(h)); });
            if l.picture.is_some() { game_picture(ui, l.picture.as_deref(), 70.0); } else { app_mark(ui, &l.exe, l.icon, 20.0); }
            ui.col(lay().grow(), |ui| {
                ui.text(Text::new(l.label.as_str()));
                if !l.about.is_empty() { ui.text(Text::new(l.about.as_str()).size(11.5).muted()); }
            });
        }).clicked
    })
}
