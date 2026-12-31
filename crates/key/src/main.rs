//! RuneKey.exe, for the project's owner alone and in no setup: makes the keys updates are signed with, and signs a release.
//! `RuneKey new <public.txt>` · `RuneKey sign <Rune-Setup.exe> <notes.json> <folder for what it writes> <version>`. It exits with 0 when it is done.
#![windows_subsystem = "windows"]
mod keys;
use rune_uikit::*;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static DONE: AtomicBool = AtomicBool::new(false);
enum Job { New { public: PathBuf }, Sign { setup: PathBuf, notes: PathBuf, out: PathBuf } }
struct Key { job: Job, version: String, a: String, b: String, said: Option<String>, work: Option<Receiver<Result<(), String>>>, done: bool }

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (job, version) = match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["new", public] => (Job::New { public: public.into() }, String::new()),
        // The setup's version is said by whoever signs: this tool may be older than what it signs.
        ["sign", setup, notes, out, version] => (Job::Sign { setup: setup.into(), notes: notes.into(), out: out.into() }, version.to_string()),
        _ => std::process::exit(2),
    };
    rune_core::text::set_language("ar");
    let o = WindowOptions { title: "Rune Key".into(), size: (560.0, 480.0), min_size: (520.0, 440.0), theme: Theme::own(), icon: 1, ..Default::default() };
    let r = run_with(o, move |_| Key { job, version, a: String::new(), b: String::new(), said: None, work: None, done: false });
    std::process::exit(if r.is_ok() && DONE.load(Relaxed) { 0 } else { 1 });
}

/// The words for what went wrong; a wrong password is by far the likeliest.
fn words(e: &std::io::Error, new: bool) -> String {
    match e.kind() {
        std::io::ErrorKind::AlreadyExists => "المفاتيح موجودة من قبل، وما أكتب فوقها.".into(),
        std::io::ErrorKind::NotFound => "ملف المفتاح أو المثبّت مو موجود.".into(),
        _ if new => format!("ما ضبط: {e}"),
        _ => "كلمة المرور غلط، أو ملف المفتاح خربان.".into(),
    }
}

impl App for Key {
    fn frame(&mut self, ui: &mut Ui) {
        if let Some(r) = self.work.as_ref().and_then(|w| w.try_recv().ok()) {
            self.work = None;
            match r {
                Ok(()) => { self.done = true; DONE.store(true, Relaxed); self.a.clear(); self.b.clear(); if matches!(self.job, Job::Sign { .. }) { ui.command(Cmd::Close); } }
                Err(e) => self.said = Some(e),
            }
        }
        let new = matches!(self.job, Job::New { .. });
        let bg = ui.theme.window_fill();
        ui.col(lay().fill().bg(bg), |ui| {
            ui.row(lay().h(44.0).justify(Justify::End).drag_window(), |ui| ui.caption_buttons());
            ui.col(lay().grow().pads(36.0, 4.0, 36.0, 28.0).gap(14.0), |ui| {
                ui.text(Text::new(if self.done { "تم، مفاتيحك جاهزة".into() } else if new { "مفاتيح تحديثات رون".to_string() } else { format!("توقيع رون {}", rune_core::text::ltr(&self.version)) }).size(24.0).bold());
                if self.done { self.after(ui); } else { self.ask(ui, new); }
            });
        });
    }
}
impl Key {
    fn ask(&mut self, ui: &mut Ui, new: bool) {
        ui.text(Text::new(if new { "اختر كلمة مرور من 10 خانات أو أكثر. تكتبها كل ما تنشر إصدار، وما أحد يقدر يرجعها لك إذا نسيتها." } else { "اكتب كلمة مرور المفتاح. بدونها ما ينقبل هالإصدار كتحديث." }).muted().wrap().line_height(22.0));
        let busy = self.work.is_some();
        let one = ui.key("a", |ui| TextField::new(&mut self.a).secret().ltr().name("check").hint("كلمة المرور").enabled(!busy).show(ui));
        let mut go = one.entered && !new;
        if new { go |= ui.key("b", |ui| TextField::new(&mut self.b).secret().ltr().name("again").hint("اكتبها مرة ثانية").enabled(!busy).show(ui)).entered; }
        if one.changed { self.said = None; }
        if let Some(s) = &self.said { let c = ui.theme.warning; ui.row(lay().gap(8.0), |ui| { ui.icon("warning", 18.0, c); ui.text_in(Text::new(s.as_str()).color(c).wrap(), lay().grow()); }); }
        ui.space(4.0);
        go |= Button::new(if new { "سوّ المفاتيح" } else { "وقّع" }).primary().large().busy(busy).show(ui).clicked;
        if !go || busy { return; }
        if new && self.a.chars().count() < keys::SHORTEST { self.said = Some("قصيرة: لازم 10 خانات أو أكثر.".into()); return; }
        if new && self.a != self.b { self.said = Some("الكلمتين مو نفس بعض.".into()); return; }
        self.start(ui);
    }
    fn start(&mut self, ui: &mut Ui) {
        self.said = None;
        let (tx, rx) = channel();
        let (password, waker) = (self.a.clone(), ui.waker());
        let work: Box<dyn FnOnce() -> std::io::Result<()> + Send> = match &self.job {
            Job::New { public } => { let p = public.clone(); Box::new(move || keys::make(&keys::folder(), &p, &password)) }
            Job::Sign { setup, notes, out } => {
                let (setup, notes, out, version) = (setup.clone(), notes.clone(), out.clone(), self.version.clone());
                Box::new(move || {
                    let manifest = rune_share::update::manifest(&setup, &version, &std::fs::read_to_string(notes)?)?;
                    let file = [keys::MAIN, keys::BACKUP].map(|n| keys::folder().join(n)).into_iter().find(|f| f.exists()).ok_or(std::io::ErrorKind::NotFound)?;
                    let s = keys::sign(&file, &password, manifest.as_bytes())?;
                    // Rune itself must take it: a key that is not in this version would shut everyone out.
                    if !rune_share::update::ours(manifest.as_bytes(), &s) { return Err(std::io::Error::other("key")); }
                    std::fs::create_dir_all(&out)?;
                    std::fs::write(out.join(rune_share::update::MANIFEST), &manifest)?;
                    std::fs::write(out.join(rune_share::update::SIGNATURE), s)
                })
            }
        };
        let new = matches!(self.job, Job::New { .. });
        std::thread::spawn(move || { let _ = tx.send(work().map_err(|e| words(&e, new))); waker.wake(); });
        self.work = Some(rx);
    }
    fn after(&mut self, ui: &mut Ui) {
        for (icon, s) in [
            ("hard-drive", format!("انقل الملف {} إلى فلاش وخله بعيد عن الجهاز. هذا الاحتياطي لو ضاع الأول.", rune_core::text::ltr(keys::BACKUP))),
            ("warning", format!("الملف {} يبقى على جهازك. لا ترسله لأحد، ولا ترفعه على GitHub.", rune_core::text::ltr(keys::MAIN))),
            ("check", "احفظ كلمة المرور في مكان آمن. إذا ضاعت ما تقدر ترسل تحديثات.".to_string()),
        ] {
            let c = ui.theme.accent_text;
            ui.key(icon, |ui| ui.row(lay().gap(12.0).align(Align::Start), |ui| { ui.icon(icon, 22.0, c); ui.text_in(Text::new(s).wrap().line_height(22.0), lay().grow()); }));
        }
        ui.space(6.0);
        ui.row(lay().gap(10.0), |ui| {
            if Button::new("افتح مجلد المفاتيح").primary().icon("folder").show(ui).clicked { rune_win::open(keys::folder()); }
            if ui.button("تم").clicked { ui.command(Cmd::Close); }
        });
    }
}
