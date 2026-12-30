//! What is chosen in the sharing panel, and what follows from it: the cut, the shape, the size, the limits, the words.
use super::send::{Now, Order, Row, Source};
use crate::shell::Task;
use rune_core::library::{self, Kind};
use rune_core::mp4::Demuxer;
use rune_core::packet::{Codec, TrackKind};
use rune_core::settings::{Share as Prefs, SharePlatform as Site};
use rune_core::share_plan::{self as rules, Clip, Plan, Shape, Spec};
use rune_core::text::{duration, t, tf};
use rune_share::prepare::{Make, To};
use rune_share::sites::accounts::SignedIn;
use rune_share::{ShareError, cloud, link, prepare, sites};
use rune_uikit::Waker;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Tracks a clip opens with: the full mix.
const MIX: [usize; 1] = [0];

/// What a look at the file found.
pub struct Looked { what: Result<(Option<Clip>, Vec<String>), ShareError>, link: Option<link::Link>, signed: SignedIn, windows: bool }

pub struct Share {
    pub path: PathBuf,
    pub picture: bool,
    /// The game's name, for its hashtag.
    pub game: String,
    look: Task<Looked>,
    /// It is kept online only: Windows brings it down before it can be read.
    away: Arc<AtomicBool>,
    pub clip: Option<Clip>,
    pub names: Vec<String>,
    /// It cannot be read: why.
    pub broken: Option<&'static str>,
    pub site: Option<Site>,
    pub start: f64,
    pub end: f64,
    /// The user chose the cut: another site only makes it fit.
    pub moved: bool,
    pub prefs: Prefs,
    pub caption: String,
    /// Sound tracks to keep; `[0]`: the full mix.
    pub sound: Vec<usize>,
    pub link: Option<link::Link>,
    pub signed: SignedIn,
    pub windows: bool,
    /// Which sites a post everywhere goes to, as `rules::EVERYWHERE` has them.
    pub picks: [bool; 3],
    pub rows: Vec<Row>,
}

fn look(path: &Path, picture: bool, away: &AtomicBool, waker: &Waker) -> Looked {
    if !cloud::is_local(path) { away.store(true, Relaxed); waker.wake(); }
    let what = if picture { std::fs::metadata(path).map(|_| (None, vec![])).map_err(ShareError::from) } else {
        prepare::look(path).map(|c| {
            let names = std::fs::File::open(path).ok().and_then(|f| Demuxer::open(std::io::BufReader::new(f)).ok())
                .map(|d| d.tracks().iter().filter(|t| matches!(t.kind, TrackKind::Audio { .. })).map(|t| t.name.trim().to_string()).collect()).unwrap_or_default();
            (Some(c), names)
        })
    };
    let away_now = away.swap(false, Relaxed);
    if away_now { waker.wake(); }
    Looked { what, link: if picture { None } else { link::of(path) }, signed: sites::last_known(), windows: sites::available() }
}

impl Share {
    pub fn open(path: PathBuf, prefs: &Prefs, waker: &Waker) -> Share {
        let mut s = Share::empty(path, prefs);
        s.look_again(waker);
        s
    }
    fn empty(path: PathBuf, prefs: &Prefs) -> Share {
        let game = rules::game_of_file(&path);
        Share {
            picture: library::kind_of(&path) == Some(Kind::Picture), look: Task::default(), away: Default::default(), clip: None, names: vec![], broken: None, site: None, start: 0.0, end: 0.0, moved: false,
            caption: rules::caption(&game, &prefs.tags), game, prefs: prefs.clone(), sound: MIX.to_vec(), link: None, signed: SignedIn::default(), windows: true, picks: [true; 3], rows: vec![], path,
        }
    }
    /// Without a file or threads.
    #[cfg(any(test, debug_assertions))]
    pub fn of(path: &str, clip: Option<Clip>, prefs: &Prefs) -> Share {
        let mut s = Share::empty(path.into(), prefs);
        s.take(Looked { what: Ok((clip, vec![])), link: None, signed: SignedIn::default(), windows: true });
        s
    }
    /// Reads the file (again: the editor changed it).
    pub fn look_again(&mut self, waker: &Waker) {
        let (path, picture, away, w) = (self.path.clone(), self.picture, self.away.clone(), waker.clone());
        self.broken = None;
        self.look = Task::run(waker, move || look(&path, picture, &away, &w));
    }
    /// The look's answer when it is there; true: something is new.
    pub fn poll(&mut self) -> bool {
        let was = self.look.busy();
        match self.look.take() {
            Some(l) => { self.take(l); true }
            // The thread did not come back.
            None if was && !self.look.busy() => { self.broken = Some("share.err.clip"); true }
            None => false,
        }
    }
    fn take(&mut self, l: Looked) {
        match l.what {
            Ok((clip, names)) => {
                let new = clip.as_ref().map(|c| c.seconds) != self.clip.as_ref().map(|c| c.seconds);
                (self.clip, self.names) = (clip, names);
                if new { self.moved = false; (self.start, self.end) = (0.0, self.seconds()); }
                self.sound = if self.clip.as_ref().is_some_and(|c| c.tracks > 0) { MIX.to_vec() } else { vec![] };
                self.fit();
            }
            Err(e) => {
                rune_core::info!("share: {e}");
                self.broken = Some(if self.picture { "share.pictureUnreadable" } else if e.key == "share.err.gone" { e.key } else { "share.err.clip" });
            }
        }
        (self.link, self.signed, self.windows) = (l.link, l.signed, l.windows);
        // Everywhere: where the user has an account, or all three when he signed in nowhere yet.
        let known = rules::EVERYWHERE.map(|p| self.signed.has(p));
        self.picks = if known.iter().any(|&k| k) { known } else { [true; 3] };
    }
    pub fn ready(&self) -> bool { self.broken.is_none() && !self.look.busy() && (self.picture || self.clip.is_some()) }
    pub fn away(&self) -> bool { self.away.load(Relaxed) }

    // ---- the cut ----

    pub fn seconds(&self) -> f64 { self.clip.as_ref().map_or(0.0, |c| c.seconds) }
    pub fn length(&self) -> f64 { self.end - self.start }
    pub fn whole(&self) -> bool { self.start <= 0.05 && self.end >= self.seconds() - 0.05 }
    pub fn set_start(&mut self, v: f64) { self.cut(v.min(self.end - rules::MIN_TRIM), self.end); }
    pub fn set_end(&mut self, v: f64) { self.cut(self.start, v.max(self.start + rules::MIN_TRIM)); }
    /// The whole cut elsewhere, as long as it is.
    pub fn move_to(&mut self, start: f64) {
        let long = self.length();
        let start = start.clamp(0.0, (self.seconds() - long).max(0.0));
        self.cut(start, start + long);
    }
    fn cut(&mut self, start: f64, end: f64) {
        // In tenths, as it is shown; the clip's own end stays what it is.
        let round = |v: f64| if v >= self.seconds() - 0.05 { v } else { (v * 10.0).round() / 10.0 };
        let (start, end) = (round(start), round(end));
        // A start dragged out past what the site takes stops there; so does an end.
        let most = self.spec().seconds;
        let (start, end) = if end - start > most && end != round(self.end) { (start, start + most) } else { (start, end) };
        self.moved = true;
        (self.start, self.end) = rules::clamp_trim(start, end, self.seconds(), most);
        self.edited();
    }
    /// Shorter, keeping its end: that is where the moment is.
    pub fn trim_to(&mut self, seconds: f64) { let end = self.end; self.cut(end - seconds.floor().max(rules::MIN_TRIM), end); }
    /// As much as the site takes; a cut the user chose is only made to fit.
    pub fn fit(&mut self) {
        if self.clip.is_none() { return; }
        let most = self.spec().seconds;
        (self.start, self.end) = if self.moved { rules::clamp_trim(self.start, self.end, self.seconds(), most) } else { rules::default_trim(self.seconds(), most) };
    }

    // ---- where and how ----

    pub fn choose(&mut self, site: Site) { self.site = Some(site); self.fit(); self.edited(); }
    /// A change after a share starts the next one.
    pub fn edited(&mut self) { if !self.busy() { self.rows.clear(); } }
    pub fn busy(&self) -> bool { self.rows.iter().any(Row::busy) }
    pub fn premium(&self) -> bool { self.prefs.x_premium == Some(true) }
    pub fn vertical(&self) -> bool { !self.picture && self.site.is_some_and(|s| self.prefs.vertical_for.contains(&s)) }
    pub fn set_vertical(&mut self, on: bool) {
        let Some(s) = self.site else { return };
        self.prefs.vertical_for.retain(|x| *x != s);
        if on { self.prefs.vertical_for.push(s); }
        self.fit();
        self.edited();
    }
    fn shape(&self) -> Shape { if !self.vertical() { Shape::Whole } else if self.prefs.vertical_background { Shape::Blurred } else { Shape::Crop(self.prefs.crop_position) } }
    /// The sites the chosen place stands for.
    pub fn targets(&self) -> Vec<Site> {
        match self.site { None => vec![], Some(Site::All) => rules::EVERYWHERE.into_iter().zip(self.picks).filter(|x| x.1).map(|x| x.0).collect(), Some(s) => vec![s] }
    }
    fn spec_of(&self, site: Site) -> Spec {
        let s = rules::spec(site, self.premium());
        // A 9:16 video on YouTube is a Short.
        if site == Site::YouTube && self.vertical() { Spec { seconds: rules::SHORTS_SECONDS, ..s } } else { s }
    }
    /// What the chosen place takes; everywhere: the shortest of them.
    pub fn spec(&self) -> Spec {
        self.targets().into_iter().map(|s| self.spec_of(s)).reduce(|a, b| Spec { bytes: a.bytes.min(b.bytes), seconds: a.seconds.min(b.seconds), short_side: a.short_side.min(b.short_side), fps: a.fps.min(b.fps) })
            .unwrap_or(rules::copy_spec(0))
    }
    fn plan_for(&self, site: Site) -> Option<Plan> {
        let c = self.clip.as_ref()?;
        let (spec, shape) = (self.spec_of(site), self.shape());
        Some(rules::plan(&spec, self.start, self.length(), c, shape, rules::default_size(&spec, self.length(), c, shape).side))
    }
    /// The one shown as "what comes out": the biggest of the files.
    pub fn plan(&self) -> Option<(Plan, u64)> {
        self.targets().into_iter().filter_map(|s| { let p = self.plan_for(s)?; let b = self.bytes_of(&p, self.spec_of(s).bytes); Some((p, b)) }).max_by_key(|x| x.1)
    }
    fn bytes_of(&self, p: &Plan, most: u64) -> u64 {
        let Some(c) = &self.clip else { return 0 };
        let as_is = rules::copies_as_it_is(p, c, most) && self.sound.len() <= 1;
        let bytes = if as_is { p.seconds / c.seconds * c.bytes as f64 } else { (p.video_bps + if self.sound.is_empty() { 0 } else if p.audio_bps > 0 { p.audio_bps } else { c.sound_bps() }) as f64 * p.seconds / 8.0 };
        (bytes as u64).min(most)
    }

    // ---- the words ----

    pub fn has_caption(&self) -> bool { self.site.is_some_and(|s| !matches!(s, Site::Copy | Site::Streamable)) }
    pub fn caption_fit(&self) -> Option<(Site, rules::CaptionFit)> {
        // The tightest of the places chosen.
        self.targets().into_iter().filter_map(|s| Some((s, rules::caption_fit(s, self.premium(), self.caption.trim())?))).min_by_key(|(_, f)| (f.fits(), f.most.saturating_sub(f.used)))
    }
    /// Why it cannot go yet, for the user.
    pub fn trouble(&self) -> Option<String> {
        let (site, fit) = self.caption_fit()?;
        // YouTube's is cut to its title's length by itself.
        if fit.fits() || site == Site::YouTube { return None; }
        let n = name(site);
        Some(if fit.used > fit.most { tf("share.limit.caption", &[&n, &fit.used.to_string(), &fit.most.to_string()]) } else { tf("share.limit.tags", &[&n, &fit.most_tags.to_string()]) })
    }
    /// "X takes up to 2:20 and 512 MB".
    pub fn limits(&self) -> Option<String> {
        let site = self.site?;
        if self.picture || site == Site::Copy { return None; }
        let s = self.spec();
        // Everywhere: the one that sets the limit.
        let name = name(self.targets().into_iter().min_by(|a, b| self.spec_of(*a).seconds.total_cmp(&self.spec_of(*b).seconds))?);
        let time = rune_core::text::ltr(&duration(s.seconds as u64));
        Some(if self.seconds() > s.seconds + 0.05 && !self.moved { tf("share.limit.cut", &[&name, &time]) }
            else if s.bytes == u64::MAX { tf("share.limit.time", &[&name, &time]) }
            else { tf("share.limit.both", &[&name, &time, &size(s.bytes)]) })
    }
    pub fn go_label(&self) -> String {
        match self.site { None => t("share.choose"), Some(Site::All) if self.targets().len() == 3 => t("share.postAll"), Some(Site::Streamable) => t("share.link.go"),
            Some(_) => { let all: Vec<String> = self.targets().into_iter().map(name).collect(); tf("share.publishTo", &[&all.join(" · ")]) } }
    }
    pub fn can_go(&self) -> bool { self.ready() && !self.targets().is_empty() && self.rows.is_empty() && self.trouble().is_none() }

    // ---- going ----

    pub fn order(&self, site: Site) -> Option<Order> {
        let caption = if site == Site::YouTube { rules::youtube_title(&self.caption, self.vertical()) } else { self.caption.trim().to_string() };
        let from = if self.picture { Source::Picture(self.path.clone()) } else {
            Source::Clip(Make { clip: self.path.clone(), plan: self.plan_for(site)?, most: self.spec_of(site).bytes, sound: self.sound.clone(), to: To::Site(site) })
        };
        Some(Order { site, from, caption, windows: self.windows })
    }
    pub fn go(&mut self, waker: &Waker) {
        if !self.can_go() { return; }
        self.prefs.tags = rules::remember_tags(&self.caption, &self.game);
        self.rows = self.targets().into_iter().filter_map(|s| self.order(s)).map(|o| Row::start(o, waker)).collect();
    }
    /// A site that failed, once more; its file is still there.
    pub fn retry(&mut self, n: usize, waker: &Waker) {
        if let Some(r) = self.rows.get_mut(n) { let o = r.order.clone(); *r = Row::start(o, waker); }
    }

    // ---- copies ----

    pub fn full_mix(&self) -> bool { self.sound == MIX || self.clip.as_ref().is_some_and(|c| c.tracks == 0) }
    /// The cut fits this size without being made smaller.
    fn fits_as_it_is(&self, mb: u32) -> bool {
        self.clip.as_ref().is_some_and(|c| self.length() / c.seconds.max(0.001) * c.bytes as f64 <= rules::copy_spec(mb).bytes as f64 * rules::SIZE_MARGIN)
    }
    /// The longest cut any picture fits in this size, when this one is longer.
    pub fn too_long(&self, mb: u32) -> Option<f64> {
        let c = self.clip.as_ref()?;
        let most = rules::seconds_that_fit(&rules::copy_spec(mb), c.width, c.height, false);
        (!self.fits_as_it_is(mb) && self.length() > most).then_some(most)
    }
    /// The clip can be handed over as it is.
    pub fn is_the_copy(&self, mb: u32) -> bool { self.whole() && self.full_mix() && self.fits_as_it_is(mb) && self.clip.as_ref().is_some_and(rules::plays_on_phones) }
    /// ...or dragged into a program on this PC.
    pub fn drags_as_it_is(&self) -> bool { self.picture || self.full_mix() && self.clip.as_ref().is_some_and(rules::plays_everywhere) }
    pub fn copy(&self, mb: u32, to: To) -> Option<Make> {
        let c = self.clip.as_ref()?;
        let mut plan = rules::copy_plan(mb, c, self.start, self.length());
        if self.fits_as_it_is(mb) {
            // Nothing to make smaller: the part is cut out without encoding, and where it must be encoded it stays as good as it is.
            (plan.width, plan.height, plan.audio_bps) = (c.width & !1, c.height & !1, 0);
            plan.video_bps = plan.video_bps.max((c.bytes as f64 * 8.0 / c.seconds.max(0.001)) as u64);
            if c.video == Some(Codec::H264) && c.fps > 0.0 { plan.fps = c.fps; }
        }
        Some(Make { clip: self.path.clone(), plan, most: rules::copy_spec(mb).bytes, sound: self.sound.clone(), to })
    }
    /// For a link instead of the phone's code.
    pub fn link_make(&self) -> Option<Make> {
        let c = self.clip.as_ref()?;
        let s = rules::spec(Site::Streamable, false);
        if self.length() > s.seconds { return None; }
        let plan = rules::plan(&s, self.start, self.length(), c, Shape::Whole, rules::default_size(&s, self.length(), c, Shape::Whole).side);
        Some(Make { clip: self.path.clone(), plan, most: s.bytes, sound: self.sound.clone(), to: To::Site(Site::Streamable) })
    }

    /// A track's name as Rune's own pages have it.
    pub fn track_name(&self, n: usize) -> String {
        let own = self.names.get(n).map_or("", |s| s.as_str());
        match own { _ if n == 0 => t("viewer.soundAll"), "Game" => t("audio.game"), "Microphone" => t("audio.mic"), "Other sounds" | "System" => t("audio.otherSounds"), "" => tf("audio.trackN", &[&(n + 1).to_string()]), s => s.into() }
    }
    /// A track pressed: the full mix alone, or any of the others together. None left: no sound.
    pub fn press_track(&mut self, n: usize) {
        if n == 0 { self.sound = if self.sound == MIX { vec![] } else { MIX.to_vec() }; }
        else if self.sound.contains(&n) { self.sound.retain(|&x| x != n); }
        else { self.sound.retain(|&x| x != 0); self.sound.push(n); self.sound.sort_unstable(); }
        self.edited();
    }

    /// The state of the whole share, for one line: the first that still goes on, else the first.
    pub fn front(&self) -> Option<(&Row, Now)> { self.rows.iter().map(|r| (r, r.now())).min_by_key(|x| matches!(x.1, Now::Ended(_))) }
}

pub fn name(s: Site) -> String {
    match s { Site::X => "X".into(), Site::TikTok => "TikTok".into(), Site::Instagram => "Instagram".into(), Site::YouTube => "YouTube".into(), Site::Streamable => "Streamable".into(), Site::Copy => t("share.copy"), Site::All => t("share.all") }
}
pub fn logo(s: Site) -> Option<&'static str> { Some(match s { Site::X => "brand/x.png", Site::TikTok => "brand/tiktok.png", Site::Instagram => "brand/instagram.png", Site::YouTube => "brand/youtube.png", _ => return None }) }
/// A site's limit or an estimate: "213 MB", "8.4 MB", "1.2 GB", counted as the sites do.
pub fn size(bytes: u64) -> String {
    let b = bytes as f64;
    rune_core::text::ltr(&if b >= 1e9 { let g = b / 1e9; if (g - g.round()).abs() < 0.05 { format!("{g:.0} {}", t("unit.gb")) } else { format!("{g:.1} {}", t("unit.gb")) } } else if b >= 1e7 { format!("{:.0} {}", b / 1e6, t("unit.mb")) } else { format!("{:.1} {}", b / 1e6, t("unit.mb")) })
}
/// "4:29.5": the trim moves in tenths of a second.
pub fn tenths(s: f64) -> String {
    let n = (s.max(0.0) * 10.0).round() as u64;
    if n >= 36_000 { format!("{}:{:02}:{:02}.{}", n / 36_000, n / 600 % 60, n / 10 % 60, n % 10) } else { format!("{}:{:02}.{}", n / 600, n / 10 % 60, n % 10) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn clip(seconds: f64) -> Clip { Clip { seconds, width: 2560, height: 1440, fps: 60.0, video: Some(Codec::H264), hdr: false, tracks: 3, aac: true, audio_bps: 192_000, bytes: (seconds * 5e6) as u64 } }
    fn open(seconds: f64) -> Share { Share::of(r"D:\Clips\ELDEN RING\ELDEN RING 2026-10-12 21-04-55.mp4", Some(clip(seconds)), &Prefs::default()) }

    #[test]
    fn a_site_shortens_an_untouched_cut_to_the_end_of_the_clip() {
        let mut s = open(300.0);
        assert_eq!((s.start, s.end), (0.0, 300.0));
        s.choose(Site::X);
        assert_eq!((s.start, s.end), (160.0, 300.0));
        s.choose(Site::TikTok);
        assert_eq!((s.start, s.end), (0.0, 300.0));
        s.set_start(100.0);
        s.set_end(280.0);
        s.choose(Site::X);
        assert_eq!((s.start, s.end), (140.0, 280.0), "a chosen cut keeps its end");
        s.set_end(299.0);
        assert_eq!((s.start, s.end), (140.0, 280.0), "no longer than the site takes");
        s.move_to(1000.0);
        assert_eq!((s.start, s.end), (160.0, 300.0));
        s.set_start(299.9);
        assert_eq!((s.start, s.end), (299.0, 300.0));
    }
    #[test]
    fn each_site_keeps_its_own_shape() {
        let mut s = open(300.0);
        assert!(!s.vertical());
        s.choose(Site::TikTok);
        assert!(s.vertical());
        assert_eq!(s.plan().unwrap().0.blurred, s.prefs.vertical_background);
        s.choose(Site::YouTube);
        assert!(!s.vertical() && s.length() == 300.0);
        s.set_vertical(true);
        assert_eq!(s.length(), rules::SHORTS_SECONDS);
        assert_eq!(s.order(Site::YouTube).unwrap().caption, "#EldenRing #gaming #Shorts");
        s.choose(Site::X);
        assert!(!s.vertical());
    }
    #[test]
    fn everywhere_goes_where_it_is_picked() {
        let mut s = open(300.0);
        s.choose(Site::All);
        assert_eq!((s.targets().len(), s.length()), (3, 140.0));
        s.picks[0] = false;
        s.fit();
        assert_eq!((s.targets().len(), s.length()), (2, 180.0));
        s.picks = [false; 3];
        assert!(!s.can_go());
    }
    #[test]
    fn the_text_is_measured_for_the_tightest_site() {
        let mut s = open(30.0);
        s.choose(Site::All);
        assert_eq!(s.caption_fit().unwrap().0, Site::X);
        s.caption = "a".repeat(281);
        assert!(s.trouble().is_some() && !s.can_go());
        s.prefs.x_premium = Some(true);
        assert!(s.trouble().is_none());
        s.caption = "#a #b #c #d #e #f".into();
        assert!(s.trouble().is_some());
        s.choose(Site::YouTube);
        assert!(s.trouble().is_none());
    }
    #[test]
    fn copies() {
        let mut s = open(300.0);
        assert!(s.is_the_copy(0) && !s.is_the_copy(20));
        assert!(s.too_long(20).is_some_and(|m| m < 300.0) && s.too_long(0).is_none());
        s.trim_to(30.0);
        assert_eq!((s.start, s.end), (270.0, 300.0));
        let m = s.copy(0, To::Phone).unwrap();
        assert!(rules::copies_as_it_is(&m.plan, s.clip.as_ref().unwrap(), m.most), "the part is cut out as it is");
        let m = s.copy(20, To::Phone).unwrap();
        assert!(m.plan.height <= 1080 && m.most == 20_000_000);
        let mut fast = open(30.0);
        fast.clip.as_mut().unwrap().fps = 120.0;
        assert_eq!(fast.copy(0, To::Phone).unwrap().plan.fps, 120.0);
    }
    #[test]
    fn tracks() {
        let mut s = open(30.0);
        assert_eq!(s.sound, [0]);
        s.press_track(2);
        s.press_track(1);
        assert_eq!(s.sound, [1, 2]);
        assert!(!s.is_the_copy(0) && !s.drags_as_it_is());
        s.press_track(0);
        assert_eq!(s.sound, [0]);
        s.press_track(0);
        assert!(s.sound.is_empty());
    }
    #[test]
    fn times_and_sizes() {
        assert_eq!((tenths(269.46).as_str(), tenths(0.0).as_str(), tenths(3725.0).as_str()), ("4:29.5", "0:00.0", "1:02:05.0"));
        rune_core::text::set_language("en");
        assert_eq!((size(512_000_000).as_str(), size(8_000_000_000).as_str(), size(8_400_000).as_str()), ("512 MB", "8 GB", "8.4 MB"));
    }
}
