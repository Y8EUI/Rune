//! Every widget, as Rune's own pages would use them. `gallery` opens a window; `gallery --shots <folder>` draws the
//! pictures the toolkit is judged by (Arabic and English, dark and light).
use rune_uikit::*;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Page { Status, Library, Controls, Fields, Layers, Icons }
struct Gallery {
    ar: bool, page: Page, theme: u32, filter: u32, folder: u32,
    on: [bool; 6], radio: u8, seg: u32, tab: u8, vol: f32, gain: f32, num: f64, size: u32,
    name: String, find: String, notes: String, path: String, pass: String, key: String, codec: u32, mic: u32,
    color: Color, menu: bool, modal: bool, ask: bool, chosen: Vec<bool>, split: f32, order: Vec<usize>, dropped: Vec<PathBuf>, cap: u8,
}
impl Gallery {
    fn new(ar: bool) -> Gallery {
        Gallery { ar, page: Page::Status, theme: 0, filter: 0, folder: 0, on: [true, false, true, false, true, false], radio: 1, seg: 60, tab: 0, vol: 0.72, gain: -20.0, num: 12.5, size: 24,
            name: String::new(), find: String::new(), notes: String::new(), path: r"C:\Users\Abdullah\Videos\Rune".into(), pass: "secret".into(), key: "Alt+F8".into(), codec: 1, mic: 3,
            color: Color::rgb(0xF48BA4), menu: false, modal: false, ask: false, chosen: vec![false; 240], split: 220.0, order: (0..5).collect(), dropped: vec![], cap: 0 }
    }
    fn w<'a>(&self, ar: &'a str, en: &'a str) -> &'a str { if self.ar { ar } else { en } }
}
fn tr<'a>(ar: bool, a: &'a str, e: &'a str) -> &'a str { if ar { a } else { e } }
/// A made-up game picture, so nothing real is shipped.
fn scene(n: u32) -> Pixels {
    let (w, h) = (480u32, 270u32);
    let hue = (n * 47 % 360) as f32;
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h { for x in 0..w {
        let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
        let hill = 0.55 + 0.12 * ((fx * 7.0 + n as f32).sin() + 0.5 * (fx * 17.0).sin());
        let near = 0.78 + 0.07 * (fx * 5.0 + n as f32 * 2.0).cos();
        let sun = (-(((fx - 0.7).powi(2) + (fy - 0.3).powi(2)) * 60.0)).exp();
        let c = if fy > near { Color::from_hsv(hue, 0.55, 0.12) } else if fy > hill { Color::from_hsv(hue + 12.0, 0.6, 0.28 + 0.1 * (fy - hill)) } else { Color::from_hsv(hue + 40.0 * fy, 0.62 - 0.4 * sun, 0.42 + 0.35 * fy + 0.4 * sun) };
        px.extend([c.b(), c.g(), c.r(), 255]);
    } }
    Pixels { w, h, bgra: px }
}

impl App for Gallery {
    fn frame(&mut self, ui: &mut Ui) {
        let nav = lay().w(196.0).bg(ui.theme.surface).radius(22.0).pads(10.0, 14.0, 10.0, 12.0).gap(10.0);
        ui.row(lay().fill().pad(12.0).gap(16.0).align(Align::Stretch), |ui| {
            ui.col(nav, |ui| {
                ui.row(lay().h(36.0).pad_xy(12.0, 0.0).gap(9.0).drag_window(), |ui| {
                    let c = ui.theme.accent_text;
                    ui.icon("record", 22.0, c);
                    ui.wordmark(24.0);
                });
                let items = [(Page::Status, "gauge", self.w("الحالة", "Status")), (Page::Library, "film-strip", self.w("المكتبة", "Library")), (Page::Controls, "gear-six", self.w("عناصر التحكم", "Controls")),
                    (Page::Fields, "keyboard", self.w("الحقول", "Fields")), (Page::Layers, "stack", self.w("القوائم والنوافذ", "Layers")), (Page::Icons, "hd", self.w("الأيقونات", "Icons"))];
                ui.nav(&mut self.page, &items);
                ui.spacer();
                if ui.segmented_wide(&mut self.theme, &[(0, "moon", ""), (1, "sparkle", ""), (2, "circle-half", "")]).changed { ui.theme = theme(self.theme); }
            });
            ui.col(lay().grow().gap(10.0), |ui| {
                ui.row(lay().h(34.0).drag_window(), |ui| { ui.spacer(); ui.caption_buttons(); });
                match self.page { Page::Status => self.status(ui), Page::Library => self.library(ui), Page::Controls => self.controls(ui), Page::Fields => self.fields(ui), Page::Layers => self.layers(ui), Page::Icons => self.icons(ui) }
            });
        });
    }
}
fn theme(n: u32) -> Theme {
    match n { 1 => Theme::custom(Color::rgb(0x2B3A8C), Some(Color::rgb(0x8C2B6E))), 2 => Theme::custom(Color::rgb(0xF7D6DE), Some(Color::rgb(0xD6E8F7))), _ => Theme::own() }
}

impl Gallery {
    fn status(&mut self, ui: &mut Ui) {
        let (img, _) = ui.thumb("hero", || Some(scene(1)));
        let (title, live, ready) = (self.w("الحالة", "Status"), self.w("الإعادة الفورية تعمل", "Instant replay is on"), self.w("جاهز للحفظ", "ready to save"));
        let hero = ui.theme.hero;
        ui.stack(lay().grow().clip().radius(22.0).bg(hero), |ui| {
            ui.under(|p| {
                let r = p.rect();
                if let Some(i) = &img { p.covered(i, r, 22.0, 1.0); }
                let (c, k) = (p.theme().hero, 0.85);
                p.fill(rect(0.0, r.h - 110.0, r.w, 110.0), 0.0, Fill::down(c.fade(0.0), c.fade(k)));
            });
            ui.row(lay().pad(24.0).align(Align::Start).me(Align::Start).wide(), |ui| {
                let c = ui.theme.on_video;
                ui.text(Text::new(title).size(30.0).bold().color(c));
                ui.spacer();
                ui.ltr(|ui| ui.row(lay().fit().h(30.0).pad_xy(12.0, 0.0).gap(8.0).radius(15.0).bg(ui.theme.seek_tip), |ui| { ui.text(Text::new("1440p60").semi().color(c)); ui.text(Text::new("AV1 • NVIDIA NVENC").color(c.fade(0.75))); }));
            });
            ui.row(lay().pad(24.0).gap(10.0).wide().me(Align::End), |ui| {
                let (c, g) = (ui.theme.on_video, ui.theme.success);
                ui.canvas(lay().size(9.0, 9.0), Sense::NONE, |p, _| { let c = p.rect().center(); p.circle(c, 4.5, g); });
                ui.text(Text::new(live).size(17.0).semi().color(c));
                ui.text(Text::new(ready).color(c.fade(0.75)));
                ui.text(Text::new("5:00 / 5:00").mono().ltr().color(c.fade(0.75)));
            });
        });
        ui.row(lay().gap(12.0), |ui| {
            if Button::new(self.w("حفظ مقطع", "Save clip")).primary().large().grow().keys("Alt+F8").show(ui).clicked { ui.toast(Toast::good(self.w("حُفظ المقطع", "Clip saved")).action(self.w("مشاركة", "Share"), 1)); }
            Button::new(self.w("بدء التسجيل", "Start recording")).icon("record").large().grow().show(ui);
            Button::new(self.w("التقاط لقطة", "Take a screenshot")).icon("camera").large().grow().show(ui);
            Button::new(self.w("إيقاف مؤقت", "Pause")).icon("pause").large().grow().show(ui);
        });
        ui.card_in(lay().bg(ui.theme.panel).stroke(ui.theme.stroke, 1.0), |ui| ui.row(lay().justify(Justify::Between), |ui| {
            for (l, v) in [(self.w("المعالج", "CPU"), "0.4%"), (self.w("مرمّز الفيديو", "Video encoder"), "18%"), (self.w("الذاكرة", "Memory"), "38 MB"), (self.w("معدل الإطارات", "Frame rate"), "60")] { ui.stat(l, v); }
        }));
    }

    fn library(&mut self, ui: &mut Ui) {
        let n = self.chosen.len();
        ui.row(lay().gap(14.0), |ui| {
            ui.title(self.w("المكتبة", "Library"));
            let (a, b, c) = (self.w("الكل (240)", "All (240)"), self.w("المقاطع (196)", "Clips (196)"), self.w("لقطات الشاشة (44)", "Screenshots (44)"));
            ui.segmented(&mut self.filter, &[(0, a), (1, b), (2, c)]);
            ui.spacer();
            let folders = [(0, self.w("جميع المجلدات (8)", "All folders (8)")), (1, "VALORANT (5)"), (2, "Rocket League (3)")];
            Dropdown::new(&mut self.folder, &folders).width(190.0).show(ui);
        });
        let today = self.w("اليوم", "Today");
        ui.scroll_id(Id::new("library"), lay().grow().gap(8.0), |ui| {
            ui.section(today);
            ui.cells(n, 220.0, 14.0, |w| (w - 12.0) * 9.0 / 16.0 + 62.0, |ui, i| self.clip(ui, i));
        });
    }
    fn clip(&mut self, ui: &mut Ui, i: usize) {
        let on = self.chosen[i];
        let (bg, over, line) = (ui.theme.surface, ui.theme.card_hover, ui.theme.accent);
        let mut l = lay().tall().pad(6.0).radius(18.0);
        if on { l = l.stroke(line, 2.0); }
        let r = ui.sensed_col(l, Sense::CLICK | Sense::DRAG | Sense::FOCUS, |ui, r| {
            let h = ui.fade(r.id.with("h"), r.hovered);
            ui.under(|p| { let q = p.rect(); p.fill(q, 18.0, bg.mix(over, h)); });
            ui.stack(lay(), |ui| {
                Thumb::new(("clip", i)).radius(13.0).icon("film-strip").zoom(1.0 + 0.04 * h).show(ui, move || Some(scene(i as u32)));
                ui.chip(if i % 5 == 2 { "camera" } else { "" }, if i % 5 == 2 { "" } else { "1:15" }, lay().float(Align::Start, Align::End).shift(8.0, -8.0));
                if i == 0 { let c = ui.theme.warning; ui.row(lay().float(Align::End, Align::Start).shift(-8.0, 8.0), |ui| { ui.icon("star", 18.0, c); }); }
            });
            ui.col(lay().pads(8.0, 8.0, 8.0, 0.0), |ui| {
                ui.text(Text::new(if i % 3 == 0 { "VALORANT" } else { "Rocket League" }).semi());
                ui.text(Text::new(format!("{}:{:02} • {} MB", 12 + i % 10, i * 7 % 60, 8 + i * 13 % 90)).size(12.0).muted().ltr());
            });
        });
        if r.clicked { self.chosen[i] = !on; }
        if r.drag_started { ui.drag_files_out(vec![rune_core::paths::asset("app.ico")]); }
        let (open, del) = (self.w("فتح المجلد", "Show in folder"), self.w("حذف", "Delete"));
        ui.context_menu(&r, |m| { m.item("play", self.w("تشغيل", "Play")); m.item("scissors", self.w("تعديل", "Edit")); m.item_keys("copy", self.w("نسخ", "Copy"), "Ctrl+C", true); m.item("folder", open); m.line(); m.danger("trash", del); });
    }

    fn controls(&mut self, ui: &mut Ui) {
        let ar = self.ar;
        ui.title(self.w("عناصر التحكم", "Controls"));
        ui.scroll(lay().grow().gap(12.0), |ui| {
            ui.card(|ui| {
                ui.heading(self.w("الأزرار", "Buttons"));
                ui.space(10.0);
                ui.wrap(lay().gap(10.0), |ui| {
                    ui.primary(self.w("حفظ", "Save"));
                    Button::new(self.w("تصدير", "Export")).icon("export").show(ui);
                    Button::new(self.w("المزيد", "Learn more")).kind(Kind::Accent).show(ui);
                    ui.ghost(self.w("لاحقًا", "Later"));
                    Button::new(self.w("مجلد", "Folder")).kind(Kind::Outline).icon("folder").show(ui);
                    ui.danger(self.w("حذف", "Delete"));
                    Button::new(self.w("جارٍ التصدير", "Exporting")).busy(true).show(ui);
                    Button::new(self.w("غير متاح", "Disabled")).enabled(false).show(ui);
                    ui.icon_button("star", self.w("مفضلة", "Favourite"));
                    ui.icon_toggle("magnet", self.w("التقاط", "Snap"), 36.0, true);
                    ui.link(self.w("كيف يعمل هذا؟", "How does this work?"));
                    let (a, b) = (ui.theme.success, ui.theme.warning);
                    ui.badge(self.w("جديد", "New"), a);
                    ui.badge("Beta", b);
                    ui.key_caps("Ctrl+Shift+S", None);
                });
            });
            ui.card(|ui| {
                let (a, b, c, d) = (self.w("التقاط لعبة واحدة فقط", "Record only while gaming"), self.w("يبدأ التسجيل عندما تفتح لعبة، ويتوقف عندما تغلقها. لا يستهلك شيئًا بينهما.", "Recording starts when a game opens and stops when it closes. Nothing runs in between."), self.w("صوت عند الحفظ", "Sound on save"), "");
                ui.setting_toggle(a, b, &mut self.on[0]);
                ui.divider();
                ui.setting_toggle(c, d, &mut self.on[1]);
                ui.divider();
                let (t, s) = (self.w("مستوى الصوت", "Volume"), self.w("نقرتان تعيدانه إلى 100%", "Double-click for 100%"));
                ui.setting_icon("speaker-high", t, s, |ui| Slider::new(&mut self.vol, 0.0..=2.0).width(240.0).ticks(5).default(1.0).show_as(&|v| format!("{:.0}%", v * 100.0)).show(ui));
                ui.divider();
                let t = self.w("الكسب", "Gain");
                ui.setting(t, "", |ui| Slider::new(&mut self.gain, -60.0..=60.0).width(240.0).from_zero().show(ui));
                ui.divider();
                let t = self.w("معدل الإطارات", "Frame rate");
                ui.setting(t, "", |ui| ui.segmented(&mut self.seg, &[(30, "30"), (60, "60"), (120, "120"), (144, "144")]));
            });
            ui.grid(2, lay().gap(12.0), |ui| {
                ui.card(|ui| {
                    ui.checkbox(&mut self.on[2], tr(ar, "تسجيل المؤشر", "Record the cursor"));
                    ui.checkbox(&mut self.on[3], tr(ar, "إشعار عند الحفظ", "Notify on save"));
                    ui.radio(&mut self.radio, 0, tr(ar, "على القرص", "On disk"));
                    ui.radio(&mut self.radio, 1, tr(ar, "في الذاكرة", "In memory"));
                    ui.enabled(false, |ui| ui.checkbox(&mut true, self.w("غير متاح", "Not available")));
                });
                ui.card_in(lay().gap(14.0), |ui| {
                    ui.progress(0.62);
                    ui.ltr(|ui| ui.meter(0.7, 0.86));
                    ui.row(lay().gap(16.0), |ui| { ui.progress_ring(0.62, 56.0); let c = ui.theme.accent; ui.spinner(24.0, c); ui.toggle(&mut self.on[4]); ui.toggle(&mut self.on[5]); });
                });
            });
            ui.row(lay().gap(12.0).align(Align::Stretch), |ui| for (n, i, t) in [(0, "corners-out", self.w("الشاشة كاملة", "Whole screen")), (1, "app-window", self.w("نافذة", "A window")), (2, "video-camera", self.w("الكاميرا", "Camera"))] {
                if ui.key(n, |ui| ui.choice_card(self.cap == n, lay().grow().gap(6.0), |ui| { let c = if self.cap == n { ui.theme.accent_text } else { ui.theme.text2 }; ui.canvas(lay().size(24.0, 24.0), Sense::NONE, |p, _| { let r = p.rect(); p.icon_as(i, r, c, true); }); ui.text(Text::new(t).semi()); })).clicked { self.cap = n; }
            });
            ui.notice(ToastKind::Warning, self.w("هذه اللعبة تستخدم حماية ضد الغش. لا تستعمل المرشحات فيها.", "This game has an anti-cheat. Do not use filters in it."));
        });
    }

    fn fields(&mut self, ui: &mut Ui) {
        ui.title(self.w("الحقول", "Fields"));
        ui.scroll(lay().grow().gap(12.0), |ui| {
            ui.card_in(lay().gap(10.0), |ui| {
                let h = self.w("اسم المقطع", "Clip name");
                TextField::new(&mut self.name).hint(h).show(ui);
                TextField::new(&mut self.find).search().hint(if self.ar { "ابحث في الألعاب" } else { "Search games" }).show(ui);
                TextField::new(&mut self.path).ltr().icon("folder").show(ui);
                TextField::new(&mut self.pass).secret().show(ui);
                let h = if self.ar { "اكتب وصفًا للمنشور…" } else { "Write a caption…" };
                TextField::new(&mut self.notes).rows(3, 8).hint(h).show(ui);
            });
            ui.card(|ui| {
                let t = self.w("المرمّز", "Encoder");
                ui.setting(t, "", |ui| Dropdown::detailed(&mut self.codec, &[(0, "H.264", "NVIDIA NVENC"), (1, "HEVC", "NVIDIA NVENC"), (2, "AV1", "NVIDIA NVENC")]).width(230.0).show(ui));
                ui.divider();
                let (t, h) = (self.w("الميكروفون", "Microphone"), self.w("اختر جهازًا", "Choose a device"));
                let mics: Vec<(u32, String)> = (0..60).map(|i| (i, format!("Microphone {} (USB Audio)", i + 1))).collect();
                ui.setting(t, "", |ui| Dropdown::new(&mut self.mic, &mics).search().hint(h).width(230.0).show(ui));
                ui.divider();
                let t = self.w("حفظ مقطع", "Save a clip");
                ui.setting(t, "", |ui| HotkeyBox::new(&mut self.key).show(ui));
                ui.divider();
                let t = self.w("الموضع والحجم", "Place and size");
                ui.setting(t, "", |ui| ui.row(lay().gap(8.0), |ui| { NumberField::new(&mut self.num, -100.0..=100.0).label("X").decimals(1).step(0.5).show(ui); NumberField::new(&mut self.size, 8..=200).unit(" px").default(24).show(ui); }));
            });
            ui.card(|ui| { let sw = [0xF48BA4, 0xFFB020, 0x2ED47A, 0x5AA9FF, 0xB18CFF, 0xFFFFFF, 0x171211].map(Color::rgb); ColorPicker::new(&mut self.color).swatches(&sw).show(ui); });
        });
    }

    fn layers(&mut self, ui: &mut Ui) {
        ui.title(self.w("القوائم والنوافذ", "Layers"));
        ui.wrap(lay().gap(10.0), |ui| {
            let b = Button::new(self.w("قائمة", "Menu")).end_icon("caret-down").show(ui);
            if b.clicked { self.menu = !self.menu; }
            let mut open = self.menu;
            ui.menu(&b, &mut open, Side::Below, |m| {
                m.heading(self.w("المقطع", "Clip"));
                m.item("scissors", self.w("قص", "Trim"));
                m.item_keys("copy", self.w("نسخ", "Copy"), "Ctrl+C", true);
                m.item_keys("arrow-clockwise", self.w("إعادة", "Redo"), "Ctrl+Y", false);
                m.check(self.w("التقاط الحواف", "Snap to edges"), true);
                m.line();
                m.danger("trash", self.w("حذف", "Delete"));
            });
            self.menu = open;
            if ui.button(self.w("نافذة", "Dialog")).clicked { self.modal = true; }
            if ui.danger(self.w("حذف 3 مقاطع", "Delete 3 clips")).clicked { self.ask = true; }
            if ui.button(self.w("إشعار", "Toast")).clicked { ui.toast(Toast::good(self.w("نُسخ إلى الحافظة", "Copied to the clipboard"))); }
        });
        let mut open = self.modal;
        ui.modal(&mut open, ModalOptions::default(), |ui| {
            ui.heading(self.w("مشاركة المقطع", "Share the clip"));
            let h = self.w("اكتب شيئًا…", "Say something…");
            TextField::new(&mut self.notes).rows(3, 5).hint(h).show(ui);
            ui.toggle(&mut self.on[3]);
            ui.row(lay().gap(10.0).justify(Justify::End), |ui| { if ui.ghost(self.w("إلغاء", "Cancel")).clicked { self.modal = false; } ui.primary(self.w("نشر", "Post")); });
        });
        self.modal = open && self.modal;
        let q = Question { title: self.w("حذف 3 مقاطع؟", "Delete 3 clips?"), text: self.w("تنتقل إلى سلة المحذوفات، ويمكنك استعادتها منها.", "They go to the recycle bin, from where you can bring them back."), yes: self.w("حذف", "Delete"), no: self.w("إلغاء", "Cancel"), danger: true };
        let mut ask = self.ask;
        if ui.ask(&mut ask, q) { ui.toast(Toast::bad(self.w("حُذفت 3 مقاطع", "3 clips deleted")).action(self.w("تراجع", "Undo"), 2)); }
        self.ask = ask;
        ui.row(lay().grow().gap(4.0).align(Align::Stretch), |ui| {
            let (w, t) = (self.split, self.w("اسحب لإعادة الترتيب", "Drag to reorder"));
            ui.card_in(lay().w(w).gap(6.0), |ui| {
                ui.heading(t);
                let mut mv = None;
                for (at, &n) in self.order.iter().enumerate() {
                    ui.key(n, |ui| {
                        let names = ["VALORANT", "Rocket League", "Elden Ring", "Hades II", "Minecraft"];
                        let (bg, line) = (ui.theme.box_fill, ui.theme.accent);
                        let r = ui.sensed_row(lay().h(40.0).pad_xy(12.0, 0.0).gap(10.0).radius(12.0).bg(bg), Sense::DRAG | Sense::DROP, |ui, r| {
                            if ui.drag_over::<usize>(r) { ui.under(|p| { let q = p.rect(); p.stroke(q, 12.0, 1.5, line); }); }
                            let c = ui.theme.text2;
                            ui.icon("list", 16.0, c);
                            ui.text(names[n]);
                        });
                        ui.drag(&r, names[n], || at);
                        if let Some(from) = ui.dropped::<usize>(&r) { mv = Some((from, at)); }
                    });
                }
                if let Some((a, b)) = mv { let v = self.order.remove(a); self.order.insert(b, v); }
            });
            ui.splitter(&mut self.split, 160.0, 420.0, false);
            let (t, a, b) = (self.w("أفلت الملفات هنا", "Drop files here"), self.w("مقاطع أو صور من أي مجلد.", "Clips or pictures from any folder."), self.w("اختيار ملفات", "Choose files"));
            let r = ui.sensed_col(lay().grow().bg(ui.theme.surface).radius(22.0), Sense::FILES, |ui, r| {
                if ui.files_over(r) { let c = ui.theme.accent; ui.under(|p| { let q = p.rect(); p.stroke(q, 22.0, 2.0, c); }); }
                if self.dropped.is_empty() { ui.empty("download-simple", t, a, |ui| ui.button(b)); } else { ui.col(lay().pad(20.0).gap(4.0), |ui| for f in &self.dropped { ui.text(Text::new(f.display().to_string()).ltr()); }); }
            });
            if let Some(f) = ui.files_dropped(&r) { self.dropped = f; }
        });
    }

    fn icons(&mut self, ui: &mut Ui) {
        let ar = self.ar;
        ui.row(lay().gap(12.0), |ui| { ui.title(self.w("الأيقونات", "Icons")); });
        ui.tabs(&mut self.tab, &[(0, tr(ar, "عادية", "Regular")), (1, tr(ar, "بلونين", "Two-tone")), (2, tr(ar, "كبيرة", "Large"))]);
        let (duo, size) = (self.tab == 1, if self.tab == 2 { 40.0 } else { 24.0 });
        let names = icons::names();
        ui.scroll(lay().grow(), |ui| ui.cells(names.len(), 96.0, 6.0, |_| 72.0, |ui, i| {
            let c = ui.theme.text;
            ui.col(lay().tall().center().gap(4.0), |ui| {
                ui.canvas(lay().size(size, size), Sense::NONE, |p, _| { let r = p.rect(); p.icon_as(names[i], r, c, duo); });
                ui.text(Text::new(names[i]).size(9.5).muted().ltr().center());
            });
        }));
    }
}

fn shots(dir: &std::path::Path) -> windows::core::Result<()> {
    std::fs::create_dir_all(dir)?;
    let only = std::env::var("ONLY").unwrap_or_default();
    for (lang, ar) in [("ar", true), ("en", false)] { for (tn, t) in [("dark", 0), ("two", 1), ("light", 2)] {
        rune_core::text::set_language(lang);
        for (name, page) in [("status", Page::Status), ("library", Page::Library), ("controls", Page::Controls), ("fields", Page::Fields), ("layers", Page::Layers), ("icons", Page::Icons)] {
            let file = format!("{name}-{lang}-{tn}.png");
            if !file.contains(&only) { continue; }
            let mut g = Gallery::new(ar);
            (g.page, g.theme) = (page, t);
            let mut s = Stage::new(1100.0, 720.0, 1.0, theme(t))?;
            s.settle(&mut g);
            let cut = s.cut_words();
            if !cut.is_empty() { println!("{file}: cut {cut:?}"); }
            s.png(dir.join(&file))?;
        }
    } }
    // What only shows once something is done.
    for (lang, ar) in [("ar", true), ("en", false)] {
        rune_core::text::set_language(lang);
        let t = 0;
        let scene = |name: &str, page: Page, act: &mut dyn FnMut(&mut Stage, &mut Gallery)| -> windows::core::Result<()> {
            let file = format!("do-{name}-{lang}.png");
            if !file.contains(&only) { return Ok(()); }
            let mut g = Gallery::new(ar);
            g.page = page;
            let mut s = Stage::new(1100.0, 720.0, 1.0, theme(t))?;
            s.settle(&mut g);
            act(&mut s, &mut g);
            s.png(dir.join(file))
        };
        let w = |a: &'static str, e: &'static str| if ar { a } else { e };
        scene("menu", Page::Layers, &mut |s, g| { let r = s.find(w("قائمة", "Menu")).unwrap(); s.click(g, r.center()); s.key(g, vk::DOWN, Mods::NONE); s.key(g, vk::DOWN, Mods::NONE); })?;
        scene("modal", Page::Layers, &mut |s, g| { let r = s.find(w("نافذة", "Dialog")).unwrap(); s.click(g, r.center()); s.key(g, vk::TAB, Mods::NONE); s.type_text(g, w("لقطة رائعة في VALORANT الجولة 12!", "What a round in VALORANT — لقطة رائعة")); })?;
        scene("ask", Page::Layers, &mut |s, g| { let r = s.find(w("حذف 3 مقاطع", "Delete 3 clips")).unwrap(); s.click(g, r.center()); })?;
        scene("dropdown", Page::Fields, &mut |s, g| { let r = s.find("Microphone 4 (USB Audio)").unwrap(); s.click(g, r.center()); s.type_text(g, "1"); })?;
        scene("type", Page::Fields, &mut |s, g| {
            let r = s.find(w("اسم المقطع", "Clip name")).unwrap(); s.click(g, r.center()); s.type_text(g, "مقطع VALORANT رقم 12 جديد");
            let (word, ctrl) = (Mods { shift: true, ctrl: true, alt: false }, Mods { shift: false, ctrl: true, alt: false });
            s.key(g, vk::HOME, Mods::NONE); let on = vk::LEFT; s.key(g, on, ctrl); for _ in 0..2 { s.key(g, on, word); }
        })?;
        scene("ring", Page::Controls, &mut |s, g| { for _ in 0..3 { s.key(g, vk::TAB, Mods::NONE); } })?;
        scene("scroll", Page::Library, &mut |s, g| { s.point(g, vec2(500.0, 400.0)); s.wheel(g, -20.0); s.right_click(g, vec2(500.0, 400.0)); })?;
        scene("focus", Page::Controls, &mut |s, g| { for _ in 0..4 { s.key(g, vk::TAB, Mods::NONE); } let r = s.find(w("مستوى الصوت", "Volume")).unwrap(); let y = r.y + 10.0; let x = if ar { 100.0 } else { 1000.0 }; s.point(g, vec2(x, y)); s.press(g); for _ in 0..12 { s.frame(g, 16.0); } })?;
        scene("tip", Page::Controls, &mut |s, g| { let r = s.find(w("مفضلة", "Favourite")).unwrap(); s.point(g, r.center()); s.wait(g, 600.0); s.ui.toast(Toast::good(w("حُفظ المقطع", "Clip saved")).action(w("مشاركة", "Share"), 1)); s.settle(g); })?;
        scene("drag", Page::Layers, &mut |s, g| { let r = s.find("Elden Ring").unwrap(); s.point(g, r.center()); s.press(g); for i in 0..8 { s.ui_move(g, r.center() + vec2(0.0, -8.0 * i as f32)); } })?;
    }
    Ok(())
}

fn main() -> windows::core::Result<()> {
    rune_core::log::init("gallery");
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--shots") { return shots(std::path::Path::new(args.get(1).map_or("shots", |s| s))); }
    let ar = !args.iter().any(|a| a == "en");
    rune_core::text::set_language(if ar { "ar" } else { "en" });
    let mut g = Gallery::new(ar);
    if let Some(p) = args.iter().find_map(|a| a.strip_prefix("--page=")) { g.page = match p { "library" => Page::Library, "controls" => Page::Controls, "fields" => Page::Fields, "layers" => Page::Layers, "icons" => Page::Icons, _ => Page::Status }; }
    run(WindowOptions { title: "Rune".into(), ..Default::default() }, g)
}
