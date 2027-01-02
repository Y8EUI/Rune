//! `--render <page> <lang> <rune|two|light> <w> <h> <out.png> [what]`: a page as a picture, with made-up clips and a
//! made-up recorder. Only in debug builds. Pictures for the clips come from RUNE_DEMO (a folder of jpg or png files).
use crate::engine_link::Load;
use crate::shell::{Args, Ctx, PageId, Shell};
use rune_core::ipc::*;
use rune_core::library::{Item, Kind};
use rune_core::settings::Settings;
use rune_uikit::*;
use std::path::PathBuf;

pub fn render(a: &[String]) -> i32 {
    let [page, lang, theme, w, h, out, more @ ..] = a else { eprintln!("--render <page> <lang> <rune|two|light> <w> <h> <out.png> [state]"); return 2 };
    match draw(page, lang, theme, w.parse().unwrap_or(1120.0), h.parse().unwrap_or(740.0), out, more.first().map_or("", |s| s)) { Ok(()) => 0, Err(e) => { eprintln!("{e}"); 1 } }
}
fn draw(page: &str, lang: &str, theme: &str, w: f32, h: f32, out: &str, what: &str) -> windows::core::Result<()> {
    rune_core::text::set_language(lang);
    let (mut s, mut shell) = stand(page, lang, theme, w, h, what)?;
    if what.ends_with("dead") { return dead(page, lang, theme, w, h, what); }
    s.settle(&mut shell);
    for step in what.split(',') { act(&mut s, &mut shell, step); }
    let cut = s.cut_words();
    if !cut.is_empty() { println!("{out}: cut {cut:?}"); }
    s.png(out)
}
/// The page, opened.
fn stand(page: &str, lang: &str, theme: &str, w: f32, h: f32, what: &str) -> windows::core::Result<(Stage, Shell)> {
    let mut settings = Settings::new_install(lang);
    settings.general.language = lang.into();
    settings.output.folder = r"C:\Users\Player\Videos\Rune".into();
    if theme != "rune" { settings.appearance.theme = "custom".into(); (settings.appearance.first, settings.appearance.second) = if theme == "light" { ("#F7D6DE".into(), None) } else { ("#102A54".into(), Some("#5A1746".into())) }; }
    let mut s = Stage::new(w, h, 1.0, Theme::from(&settings.appearance))?;
    let mut ctx = Ctx::new(settings, page == "welcome", s.ui.waker(), true);
    let what = what.split(',').next().unwrap_or("");
    if what != "empty" { ctx.clips.pretend(clips()); }
    pretend(&mut ctx, what);
    let args = Args { play: match page { "player" => Some(clips()[1].path.clone()), "picture" => Some(clips()[0].path.clone()), _ => None }, ..Default::default() };
    let shell = Shell::new(&mut s.ui, ctx, args, PageId::parse(page).unwrap_or(PageId::Status));
    Ok((s, shell))
}
/// Presses everything on the page once, each time on a page just opened: "dead" is what changed nothing that can be seen.
fn dead(page: &str, lang: &str, theme: &str, w: f32, h: f32, what: &str) -> windows::core::Result<()> {
    let steps: Vec<&str> = what.split(',').filter(|s| *s != "dead").collect();
    let open = || -> windows::core::Result<(Stage, Shell)> {
        let (mut s, mut p) = stand(page, lang, theme, w, h, what)?;
        s.settle(&mut p);
        for step in &steps { act(&mut s, &mut p, step); }
        Ok((s, p))
    };
    let (s, _) = open()?;
    let all = s.presses();
    println!("{} to press", all.len());
    for (id, name, seen) in all {
        let (mut s, mut p) = open()?;
        let at = seen.center();
        s.point(&mut p, at);
        s.wait(&mut p, 700.0);
        let (was, set) = ((s.outline(), s.pixels()?.2), format!("{:?}", p.ctx.settings));
        eprintln!("press {name:?}");
        s.click(&mut p, at);
        s.wait(&mut p, 300.0);
        if s.outline() == was.0 && format!("{:?}", p.ctx.settings) == set && s.pixels()?.2 == was.1 { println!("DEAD {name:?} {} at {:.0},{:.0}", s.rect_of(id).is_some(), at.x, at.y); }
    }
    Ok(())
}
/// "click:Words", "hover:Words", "key:Delete", "at:x:y", "scroll:-5", "wait:900".
fn act(s: &mut Stage, app: &mut Shell, step: &str) {
    let mut p = step.split(':');
    let (what, a, b) = (p.next().unwrap_or(""), p.next().unwrap_or(""), p.next().unwrap_or(""));
    match what {
        "click" | "hover" | "right" => match s.find(a) {
            Some(r) => match what { "click" => s.click(app, r.center()), "right" => s.right_click(app, r.center()), _ => { s.point(app, r.center()); s.wait(app, 700.0); s.wait(app, 100.0); } },
            None => println!("no {a}"),
        },
        "at" => { s.point(app, vec2(a.parse().unwrap_or(0.0), b.parse().unwrap_or(0.0))); s.wait(app, 700.0); }
        "tap" => s.tap(app, vec2(a.parse().unwrap_or(0.0), b.parse().unwrap_or(0.0))),
        // Held there and moved that far, not let go.
        "hold" => {
            let (x, y, by): (f32, f32, f32) = (a.parse().unwrap_or(0.0), b.parse().unwrap_or(0.0), p.next().and_then(|v| v.parse().ok()).unwrap_or(0.0));
            s.point(app, vec2(x, y));
            s.press(app);
            for i in 1..=10 { s.point(app, vec2(x + by * i as f32 / 10.0, y)); }
        }
        "press" => s.click(app, vec2(a.parse().unwrap_or(0.0), b.parse().unwrap_or(0.0))),
        "scroll" => { s.point(app, vec2(500.0, 500.0)); s.wheel(app, a.parse().unwrap_or(-5.0)); }
        // Every button held down a moment: "lost" are those that go away under the finger.
        "lost" => for l in s.lost_presses(app) { println!("LOST {l}"); },
        "all" => s.key(app, b'A' as u16, Mods::CTRL),
        "enter" => { app.entrance = Some(crate::entrance::Entrance::at(a.parse().unwrap_or(1.0))); for _ in 0..90 { s.frame(app, 16.0); } }
        // So many frames of 16 ms: in the middle of a movement.
        "frames" => for _ in 0..a.parse().unwrap_or(10) { s.frame(app, 16.0); },
        "wait" => s.wait(app, a.parse().unwrap_or(500.0)),
        _ => {}
    }
}

fn clips() -> Vec<Item> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let games = ["Northwind", "Ashfall", "Neon Harbor", "Pixel Cove", "Skyline Rush", "Red Mesa"];
    (0..64usize).map(|n| {
        let picture = n % 5 == 0;
        let ago = match n { 0..=6 => n as i64 * 47, 7..=13 => 1500 + n as i64 * 31, _ => 1440 * (n as i64 / 6) + 90 * (n as i64 % 6) };
        let game = games[(n * 7 / 3) % games.len()];
        Item {
            screen: None,
            path: PathBuf::from(format!(r"C:\demo\{n}.{}", if picture { "png" } else { "mp4" })), title: if n == 3 { "Last round, two seconds left".into() } else { game.into() }, game: game.into(), time: now - ago * 60_000,
            size: if picture { 1_900_000 + n as u64 * 90_000 } else { (20 + n as u64 * 13 % 190) << 20 }, kind: if picture { Kind::Picture } else { Kind::Video }, seconds: (!picture).then_some([75.0, 45.0, 30.0, 300.0, 18.0][n % 5]),
            starred: n % 7 == 1, marks: if n % 4 == 1 { vec![9.0, 21.0, 33.0] } else { vec![] }, camera: None, local: n != 11,
        }
    }).collect()
}
/// Made-up edits of some of the clips, over a few days.
pub fn edits(ctx: &Ctx) -> Vec<(Item, rune_core::edit::Kept)> {
    use rune_core::edit::Did::*;
    if std::env::var_os("RUNE_EMPTY").is_some() { return vec![]; }
    let hour = 3_600_000;
    let all: Vec<Item> = ctx.clips.items().iter().filter(|i| i.kind == Kind::Video).cloned().collect();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let made: [(i64, &[(rune_core::edit::Did, u32)], bool); 7] = [
        (0, &[(Cut, 2), (Text, 2), (Colours, 1), (Sound, 2)], false), (2, &[(Cut, 2), (Speed, 1)], true), (74, &[(Cut, 1), (Text, 4), (Captions, 1), (Zoom, 3), (Colours, 1), (Sound, 2)], true),
        (77, &[(Cut, 2), (Effects, 2)], false), (126, &[(Frame, 1), (Cut, 1)], true), (290, &[(Transitions, 3), (Cut, 4)], false), (900, &[(Blur, 1)], true),
    ];
    all.into_iter().zip(made).map(|(i, (ago, did, made))| { let clip = i.path.clone(); (i, rune_core::edit::Kept { made: made.then(|| clip.clone()), clip, time: now - ago * hour, did: did.to_vec() }) }).collect()
}
/// The picture of a made-up clip.
pub fn picture(path: &std::path::Path, max: u32) -> Option<Pixels> {
    let n: usize = path.file_stem()?.to_str()?.parse().ok()?;
    let mut all: Vec<PathBuf> = std::fs::read_dir(std::env::var_os("RUNE_DEMO")?).ok()?.flatten().map(|e| e.path()).collect();
    all.sort();
    decode(all.get(n % all.len().max(1))?, max).ok()
}

fn pretend(ctx: &mut Ctx, what: &str) {
    let mut s = Status {
        version: rune_core::info::VERSION.into(), pid: 1, replay: true, replay_seconds: 214, replay_target: 300, replay_on_disk: true, fps: 60.0, encoder: "AV1".into(), gpu: "NVIDIA GeForce RTX 4070 Ti SUPER".into(), width: 2560, height: 1440,
        game: "Northwind".into(), clips_folder: ctx.settings.output.folder.clone(), ..Default::default()
    };
    match what.split(',').next().unwrap_or("") {
        "recording" => { s.recording = true; s.recording_seconds = 754.0; s.recording_bytes = 1_340_000_000; s.replay_seconds = 300; }
        "paused" => { s.replay = false; s.paused = true; }
        "waiting" => { s.replay = false; s.waiting_for_game = true; s.encoder.clear(); }
        "trouble" => { (s.error, s.error_fix) = (Some(rune_core::text::t("status.behind")), "quality".into()); s.keys_taken = vec!["Alt+F8".into()]; }
        "cpu" => { s.replay = false; s.encoder.clear(); (s.error, s.error_fix) = (Some(rune_core::text::tf("status.encoderCant", &["H.264", "2560×1440, 60 FPS"])), "cpu".into()); }
        "error" => { s.replay = false; s.error = Some(rune_core::text::t("status.error")); }
        _ => {}
    }
    let sonar = what.starts_with("sonar");
    if sonar { ctx.settings.audio.layout = rune_core::settings::AudioLayout::Together; }
    let caps = Caps { open_apps: ["Google Chrome", "Obsidian", "Steam"].map(|n| Named { id: n.into(), name: n.into() }).into(), default_speaker: "s".into(), default_mic: "m".into(), hands_free: if sonar { vec!["m".into()] } else { vec![] },
        monitors: vec![Monitor { id: "a".into(), name: "ASUS VG27AQ".into(), width: 2560, height: 1440, hz: 240, primary: true, hdr: true }, Monitor { id: "b".into(), name: "DELL U2415".into(), width: 1920, height: 1200, hz: 60, primary: false, hdr: false }],
        windows: vec![Named { id: "Northwind:UnrealWindow:Northwind-Win64-Shipping.exe".into(), name: "Northwind".into() }],
        mics: vec![Named { id: "m".into(), name: "Microphone (HyperX QuadCast)".into() }], speakers: if sonar { vec![Named { id: "s".into(), name: "SteelSeries Sonar - Gaming (SteelSeries Sonar Virtual Audio Device)".into() }, Named { id: "h".into(), name: "Headphones (Arctis Nova 5)".into() }] } else { vec![Named { id: "s".into(), name: "Headphones (Realtek Audio)".into() }] }, cameras: vec![Named { id: "c".into(), name: "Logitech StreamCam".into() }],
        encoders: vec!["h264".into(), "hevc".into(), "av1".into()], gpu: "NVIDIA GeForce RTX 4070 Ti SUPER".into(), audio_apps: vec![Named { id: "Spotify".into(), name: "Spotify".into() }],
    };
    if what == "offline" { ctx.engine.pretend(None, None, None); } else { ctx.engine.pretend(Some(s), Some(caps), Some(Load { cpu: 0.4, memory: 34 << 20, encoder: Some(18.0) })); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::PAGES;
    /// What shows only under the pointer must still be there when the press on it ends: the buttons on the last clip once were not.
    #[test]
    fn no_button_goes_away_under_a_press() {
        rune_core::text::set_language("en");
        for (_, page, ..) in PAGES {
            for state in ["ok", "trouble"] {
                let (mut s, mut p) = stand(page, "en", "rune", 1120.0, 740.0, state).unwrap();
                s.settle(&mut p);
                assert_eq!(s.lost_presses(&mut p), Vec::<String>::new(), "{} {state}", page);
            }
        }
    }
    #[test]
    fn an_edit_is_deleted_and_comes_back() {
        rune_core::text::set_language("en");
        let (mut s, mut p) = stand("edits", "en", "rune", 1120.0, 1400.0, "ok").unwrap();
        s.settle(&mut p);
        let all = |s: &Stage| s.presses().iter().filter(|b| b.1 == "Delete").count();
        let n = all(&s);
        assert_eq!(n, 7);
        // From the list, from the big one, and by the key.
        let at = s.presses().into_iter().find(|b| b.1 == "Delete").unwrap().2.center();
        s.click(&mut p, at);
        assert_eq!(all(&s), n - 1);
        let at = s.find("Undo").unwrap().center();
        s.click(&mut p, at);
        assert_eq!(all(&s), n);
        let at = s.find("Pixel Cove").unwrap().center();
        s.click(&mut p, at);
        assert!(s.find("Go on editing").is_some());
        s.key(&mut p, vk::DELETE, Mods::NONE);
        s.wait(&mut p, 900.0);
        assert!(s.find("Go on editing").is_none() && s.find("Pixel Cove").is_none());
        assert_eq!(all(&s), n - 1);
    }
    #[test]
    fn the_last_clip_is_shared_from_home() {
        rune_core::text::set_language("en");
        let (mut s, mut p) = stand("status", "en", "rune", 1120.0, 740.0, "ok").unwrap();
        s.settle(&mut p);
        let tile = s.presses().into_iter().find(|b| b.1 == "Last screenshot").unwrap().2.center();
        s.point(&mut p, tile);
        let share = s.find("Share").unwrap().center();
        s.click(&mut p, share);
        s.wait(&mut p, 900.0);
        assert!(s.find("Your phone").is_some(), "the share window is open");
        s.key(&mut p, vk::ESCAPE, Mods::NONE);
        s.wait(&mut p, 900.0);
        assert!(s.find("Your phone").is_none());
    }
    #[test]
    fn the_bar_stays_and_leads_away_from_anything() {
        rune_core::text::set_language("en");
        for page in ["player", "picture"] {
            for share in [false, true] {
                let (mut s, mut p) = stand(page, "en", "rune", 1120.0, 740.0, "ok").unwrap();
                s.settle(&mut p);
                if share { let at = s.find("Share").unwrap().center(); s.click(&mut p, at); s.wait(&mut p, 900.0); assert!(s.find("Your phone").is_some()); }
                let at = s.find("Settings").expect("the bar is there").center();
                s.click(&mut p, at);
                s.wait(&mut p, 900.0);
                assert!(s.find("Your phone").is_none() && s.find("Smart Save").is_some(), "{page} {share}");
                let at = s.find("Home").unwrap().center();
                s.click(&mut p, at);
                s.wait(&mut p, 900.0);
                assert!(s.find("Clip length").is_some(), "nothing of it is left");
            }
        }
    }
    /// What comes in softly comes to rest: a page that only stands there is not drawn again.
    #[test]
    fn a_page_that_came_in_rests() {
        rune_core::text::set_language("en");
        let (mut s, mut p) = stand("library", "en", "rune", 1120.0, 740.0, "ok").unwrap();
        s.settle(&mut p);
        let at = s.find("Settings").unwrap().center();
        s.ui_move(&mut p, at);
        s.press(&mut p);
        s.release(&mut p);
        s.wait(&mut p, 600.0);
        s.frame(&mut p, 16.0);
        assert!(!s.moves(), "still moving");
    }
}
