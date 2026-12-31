//! The settings file. The same words and sections as the original Kairos (its file is read as it is), so nothing chosen
//! there is lost; what this version does not know is kept in `more`.
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned};
use std::path::{Path, PathBuf};

/// Enums are written as their camelCase names and read in any case; an unknown one is the default.
macro_rules! choice {
    ($(#[$m:meta])* $n:ident { $first:ident = $fs:literal $(, $v:ident = $s:literal)* $(,)? } default $d:ident) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $n { $first $(, $v)* }
        impl $n {
            pub const ALL: &'static [$n] = &[$n::$first $(, $n::$v)*];
            pub fn id(self) -> &'static str { match self { $n::$first => $fs $(, $n::$v => $s)* } }
        }
        impl Default for $n { fn default() -> Self { $n::$d } }
        impl Serialize for $n { fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> { s.serialize_str(self.id()) } }
        impl<'de> Deserialize<'de> for $n {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let v = serde_json::Value::deserialize(d)?;
                Ok(match v {
                    serde_json::Value::String(s) => $n::ALL.iter().copied().find(|x| x.id().eq_ignore_ascii_case(&s)).unwrap_or_default(),
                    serde_json::Value::Number(n) => n.as_u64().and_then(|i| $n::ALL.get(i as usize).copied()).unwrap_or_default(),
                    _ => $n::default(),
                })
            }
        }
    };
}

choice!(/// Screen: games and the screen; Window: the chosen apps, the one in front.
    CaptureMode { Screen = "screen", Window = "window", Game = "game" } default Screen);
choice!(VideoCodec { Av1 = "av1", Hevc = "hevc", H264 = "h264" } default H264);
choice!(QualityPreset { Ultra = "ultra", High = "high", Balanced = "balanced", Light = "light", Custom = "custom" } default High);
choice!(OutputResolution { Native = "native", P2160 = "p2160", P1440 = "p1440", P1080 = "p1080", P720 = "p720" } default P1440);
choice!(VoiceSensitivity { Strict = "strict", Normal = "normal", Easy = "easy" } default Normal);
choice!(/// Every source on its own row and track, or all the PC's sound together (plus the microphone).
    AudioLayout { Together = "together", Separate = "separate" } default Separate);
choice!(AudioSourceKind { Game = "game", Discord = "discord", Microphone = "microphone", OtherSounds = "otherSounds", App = "app", Input = "input", Output = "output" } default App);
choice!(CameraLayout { Corner = "corner", Vertical = "vertical" } default Corner);
choice!(CameraShape { Square = "square", Round = "round" } default Square);
choice!(CameraKey { Green = "green", Blue = "blue", Magenta = "magenta" } default Green);
choice!(SharePlatform { Copy = "copy", X = "x", TikTok = "tikTok", Instagram = "instagram", All = "all", Streamable = "streamable", YouTube = "youTube" } default Copy);

/// A section that is missing, null or broken becomes its default instead of losing the whole file.
fn soft<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(d)?).unwrap_or_default())
}

macro_rules! section {
    ($(#[$m:meta])* $n:ident { $($(#[$fm:meta])* $f:ident : $t:ty = $d:expr),* $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        pub struct $n {
            $($(#[$fm])* #[serde(deserialize_with = "soft_or")] pub $f: $t,)*
            #[serde(flatten)] pub more: serde_json::Map<String, serde_json::Value>,
        }
        impl Default for $n { fn default() -> Self { $n { $($f: $d,)* more: Default::default() } } }
    };
}
// `soft_or` keeps the type's own default for a broken value; `normalize` then puts a sensible one in its place.
use soft as soft_or;

section!(Settings {
    version: u32 = 7,
    capture: Capture = Capture::default(),
    video: Video = Video::default(),
    replay: Replay = Replay::default(),
    audio: Audio = Audio::default(),
    hotkeys: Hotkeys = Hotkeys::default(),
    output: Output = Output::default(),
    general: General = General::default(),
    voice: Voice = Voice::default(),
    share: Share = Share::default(),
    camera: Camera = Camera::default(),
    colours: Colours = Colours::default(),
    trophies: Trophies = Trophies::default(),
    appearance: Appearance = Appearance::default(),
});
section!(Capture {
    mode: CaptureMode = CaptureMode::Screen,
    /// The monitor's device path (`ipc::Monitor::id`); empty: the game's screen, else the primary one.
    monitor_id: String = String::new(),
    /// Every screen is recorded, each into a folder of its own name.
    every_screen: bool = false,
    /// Those that are left out of it, by their ids: a new screen is recorded until it is turned off.
    screens_off: Vec<String> = vec![],
    /// Window mode's apps, "title:class:exe", five at most: the one in front is recorded.
    apps: Vec<String> = vec![],
    capture_cursor: bool = true,
});
section!(Video {
    codec: VideoCodec = VideoCodec::H264,
    hdr: bool = false,
    fps: u32 = 60,
    resolution: OutputResolution = OutputResolution::P1440,
    quality: QualityPreset = QualityPreset::High,
    custom_cq: u32 = 22,
    custom_mbps: u32 = 40,
    preset: String = "p5".into(),
    /// The user chose it for a card that cannot record: nothing falls back to it by itself.
    on_cpu: bool = false,
    /// Under pressure recording goes easier on the game for as long as it lasts (`lag::Ease`).
    ease: bool = true,
});
section!(Replay {
    enabled: bool = true,
    seconds: u32 = 300,
    quick_enabled: bool = false,
    quick_seconds: u32 = 30,
    fresh_after_save: bool = false,
    on_disk: bool = true,
    /// "D:"; none: the clips folder's drive.
    disk_drive: Option<String> = None,
});
section!(Audio {
    system: bool = true,
    system_device: String = "default".into(),
    system_volume: f64 = 1.0,
    mic: bool = true,
    mic_device: String = "default".into(),
    mic_volume: f64 = 1.0,
    separate_tracks: bool = true,
    source_audio_only: bool = false,
    bitrate_kbps: u32 = 192,
    layout: AudioLayout = AudioLayout::Separate,
    sources: Vec<AudioSource> = vec![],
    /// Apps (exe names, no ".exe") that "other sounds" does not record.
    other_left_out: Vec<String> = vec![],
    other_kept_in: Vec<String> = vec![],
    noise_suppression: bool = false,
    /// Sound mixers that Rune was set up for, or was told to leave alone.
    mixers_set_up: Vec<String> = vec![],
});
section!(AudioSource {
    id: String = String::new(),
    kind: AudioSourceKind = AudioSourceKind::App,
    /// An added app's exe name (no ".exe"), or an added device's id.
    target: String = String::new(),
    label: String = String::new(),
    volume: f64 = 1.0,
    muted: bool = false,
    name: String = String::new(),
    /// 0 automatic, 1 only in the full mix, 2 to 6 that track.
    track: u32 = 0,
    noise_suppression: bool = false,
    noise_gate: bool = false,
    /// -950 to 2000.
    offset_ms: i32 = 0,
});
section!(Hotkeys {
    save: String = "Alt+F8".into(),
    quick: String = String::new(),
    toggle_buffer: String = "Alt+F6".into(),
    record: String = "Alt+F7".into(),
    /// None: the recording's keys plus Shift.
    pause_record: Option<String> = None,
    screenshot: String = "Alt+F12".into(),
    mark: String = String::new(),
    lengths: Vec<SaveLength> = vec![],
});
section!(SaveLength { seconds: u32 = 60, key: String = String::new() });
section!(Camera {
    enabled: bool = false,
    device: String = String::new(),
    layout: CameraLayout = CameraLayout::Corner,
    shape: CameraShape = CameraShape::Square,
    /// The box's place as a share of the free space (0..1) and its width as a share of the picture's.
    x: f64 = 1.0, y: f64 = 1.0, size: f64 = 0.24,
    separate_file: bool = false,
    green_screen: bool = false,
    key_color: CameraKey = CameraKey::Green,
});
section!(Output {
    folder: String = String::new(),
    per_app_folders: bool = true,
    /// 0: old clips are never cleaned up.
    max_folder_gb: u32 = 0,
    free_local_copies: bool = true,
});
section!(General {
    start_with_windows: bool = true,
    sound_on_save: bool = true,
    toast_on_save: bool = true,
    only_when_gaming: bool = true,
    language: String = "ar".into(),
    check_updates: bool = true,
});
section!(Voice { enabled: bool = false, sensitivity: VoiceSensitivity = VoiceSensitivity::Normal });
section!(/// Game colours: 50 is the screen's own, 100 the driver's most.
    Colours { games: Vec<GameColour> = vec![], on_recording: bool = false });
section!(GameColour { exe: String = String::new(), label: String = String::new(), level: u32 = 75 });
section!(Trophies { on: bool = false, save_clip: bool = false });
section!(Appearance {
    /// "kairos" or "custom" (the colours below).
    theme: String = "kairos".into(),
    first: String = "#F48BA4".into(),
    second: Option<String> = None,
});
section!(Share {
    x_premium: Option<bool> = None,
    vertical_for: Vec<SharePlatform> = vec![SharePlatform::TikTok, SharePlatform::Instagram],
    crop_position: f64 = 0.5,
    vertical_background: bool = true,
    tags: String = "#gaming".into(),
    preview_volume: f64 = 1.0,
    preview_muted: bool = false,
    copy_mb: u32 = 0,
});

pub const FPS: [u32; 6] = [30, 60, 90, 120, 144, 240];
pub const MAX_APPS: usize = 5;
pub const MAX_LENGTHS: usize = 3;
/// Six tracks at most: the full mix, then five of the rows' own.
pub const OWN_TRACKS: usize = 5;

fn finite(v: f64, lo: f64, hi: f64, or: f64) -> f64 { if v.is_finite() { v.clamp(lo, hi) } else { or } }

impl Audio {
    /// The built-in rows, in their order: each on its own track.
    pub fn built_in() -> Vec<AudioSource> {
        [("mic", AudioSourceKind::Microphone), ("game", AudioSourceKind::Game), ("discord", AudioSourceKind::Discord), ("other", AudioSourceKind::OtherSounds)]
            .map(|(id, kind)| AudioSource { id: id.into(), kind, ..Default::default() }).into()
    }
    /// A row's place: the microphone, the game, Discord, the added ones, other sounds last.
    pub fn place(kind: AudioSourceKind) -> u8 {
        match kind { AudioSourceKind::Microphone => 0, AudioSourceKind::Game => 1, AudioSourceKind::Discord => 2, AudioSourceKind::OtherSounds => 4, _ => 3 }
    }
}
impl Hotkeys {
    /// Each action's key by the engine's action names ("" for none).
    pub fn by_action(&self, replay: &Replay) -> Vec<(String, String)> {
        let mut v = vec![
            ("save".into(), self.save.clone()),
            ("quick".into(), if replay.quick_enabled { self.quick.clone() } else { String::new() }),
            ("toggle".into(), self.toggle_buffer.clone()), ("record".into(), self.record.clone()),
            ("pauseRecord".into(), self.effective_pause()), ("screenshot".into(), self.screenshot.clone()), ("mark".into(), self.mark.clone()),
        ];
        v.extend(self.lengths.iter().enumerate().map(|(i, l)| (format!("length{}", i + 1), l.key.clone())));
        v
    }
    pub fn effective_pause(&self) -> String {
        match &self.pause_record {
            Some(k) => k.clone(),
            None if self.record.is_empty() || self.record.starts_with("Pad") || self.record.contains("Shift+") => String::new(),
            None => match self.record.rsplit_once('+') { Some((mods, key)) => format!("{mods}+Shift+{key}"), None => format!("Shift+{}", self.record) },
        }
    }
}
impl Voice {
    /// How sure it must be that the phrase was said (0: as near to it as to other words).
    pub fn threshold(&self) -> f64 {
        match self.sensitivity { VoiceSensitivity::Strict => 0.5, VoiceSensitivity::Normal => -0.5, VoiceSensitivity::Easy => -1.5 }
    }
    /// So much lower is the line for what is said again right after it came near.
    pub const SECOND_TRY: f64 = 1.0;
}

impl Capture {
    /// `every_screen` takes this one in.
    pub fn takes(&self, screen: &str) -> bool { !self.screens_off.iter().any(|s| s.eq_ignore_ascii_case(screen)) }
}
impl Settings {
    /// A new install's: Windows's language (`locale`) and the default clips folder.
    pub fn new_install(locale: &str) -> Settings {
        let mut s = Settings::default();
        s.general.language = crate::text::for_locale(locale).into();
        s.normalize();
        s
    }

    /// What an older file of the original meant (its versions 1 to 4).
    fn upgrade(&mut self) {
        if self.version < 3 {
            // The pause key was written down though it only followed the recording's.
            let follows = Hotkeys { pause_record: None, ..self.hotkeys.clone() }.effective_pause();
            if self.hotkeys.pause_record.as_ref().is_some_and(|p| !p.is_empty() && (*p == follows || (p == "Alt+Shift+F9" && self.hotkeys.record != "Alt+F9"))) { self.hotkeys.pause_record = None; }
            if self.capture.mode == CaptureMode::Screen { self.audio.source_audio_only = false; }
        }
        // The three steps mean something else since a phrase is told apart in another way.
        if self.version < 7 { self.voice.sensitivity = VoiceSensitivity::Normal; }
        if self.version < 5 && self.audio.noise_suppression && let Some(mic) = self.audio.sources.iter_mut().find(|r| r.kind == AudioSourceKind::Microphone) { mic.noise_suppression = true; }
    }

    /// Clamps every value into its range and fills what is missing.
    pub fn normalize(&mut self) {
        self.upgrade();
        if self.capture.mode == CaptureMode::Game {
            // The original's games mode: "show the screen when no game runs" off is "only while gaming" on.
            if let Some(serde_json::Value::Bool(b)) = self.capture.more.get("gameFallbackToScreen") { self.general.only_when_gaming = !b; }
            self.capture.mode = CaptureMode::Screen;
        }
        self.capture.apps.retain(|a| !a.trim().is_empty());
        self.capture.apps.dedup();
        self.capture.apps.truncate(MAX_APPS);
        let v = &mut self.video;
        v.fps = if v.fps == 0 { 60 } else { v.fps.clamp(10, 240) };
        v.custom_cq = if v.custom_cq == 0 { 22 } else { v.custom_cq.clamp(1, 63) };
        v.custom_mbps = if v.custom_mbps == 0 { 40 } else { v.custom_mbps.clamp(2, 300) };
        let level = v.preset.trim_start_matches(['p', 'P']).parse::<u32>().unwrap_or(5).clamp(1, 5);
        v.preset = format!("p{level}");
        self.replay.seconds = if self.replay.seconds == 0 { 300 } else { self.replay.seconds.clamp(15, 1200) };
        self.replay.quick_seconds = if self.replay.quick_seconds == 0 { 30 } else { self.replay.quick_seconds.clamp(5, 120) };
        let a = &mut self.audio;
        a.system_volume = finite(a.system_volume, 0.0, 2.0, 1.0);
        a.mic_volume = finite(a.mic_volume, 0.0, 2.0, 1.0);
        a.bitrate_kbps = if a.bitrate_kbps == 0 { 192 } else { a.bitrate_kbps.clamp(96, 192) };
        for d in [&mut a.system_device, &mut a.mic_device] { if d.trim().is_empty() { *d = "default".into(); } }
        let mut seen = std::collections::HashSet::new();
        a.sources.retain(|r| !r.id.trim().is_empty() && seen.insert(r.id.clone()));
        if a.sources.is_empty() {
            a.sources = Audio::built_in();
            a.sources[0].noise_suppression = a.noise_suppression;
        }
        for r in &mut a.sources {
            r.volume = finite(r.volume, 0.0, 2.0, 1.0);
            r.offset_ms = r.offset_ms.clamp(-950, 2000);
            if r.track > OWN_TRACKS as u32 + 1 { r.track = 0; }
            r.name = r.name.trim().into();
            if r.kind == AudioSourceKind::Game { r.target.clear(); }
            if r.kind == AudioSourceKind::App && r.target.is_empty() && let Some(exe) = r.id.strip_prefix("app:") { r.target = exe.into(); }
        }
        a.sources.sort_by_key(|r| Audio::place(r.kind));
        self.hotkeys.lengths.truncate(MAX_LENGTHS);
        for l in &mut self.hotkeys.lengths { l.seconds = l.seconds.clamp(15, 1200); }
        let c = &mut self.camera;
        (c.x, c.y, c.size) = (finite(c.x, 0.0, 1.0, 1.0), finite(c.y, 0.0, 1.0, 1.0), if c.size == 0.0 { 0.24 } else { finite(c.size, 0.1, 0.5, 0.24) });
        self.output.max_folder_gb = self.output.max_folder_gb.min(100_000);
        if !is_full(&self.output.folder) { self.output.folder = default_clips().to_string_lossy().into_owned(); }
        if crate::text::find(&self.general.language).is_none() { self.general.language = "en".into(); }
        self.colours.games.retain(|g| !g.exe.trim().is_empty());
        for g in &mut self.colours.games { g.level = g.level.clamp(50, 100); }
        self.share.crop_position = finite(self.share.crop_position, 0.0, 1.0, 0.5);
        self.share.preview_volume = finite(self.share.preview_volume, 0.0, 1.0, 1.0);
        // Discord's free limit was 10 MB once.
        if self.share.copy_mb == 10 { self.share.copy_mb = 20; }
        if ![0, 20, 50, 500].contains(&self.share.copy_mb) { self.share.copy_mb = 0; }
        self.version = self.version.max(7);
    }

    /// A settings file's text; None when it is no settings file.
    pub fn parse(json: &str) -> Option<Settings> {
        let value: serde_json::Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).ok()?;
        if !value.is_object() { return None; }
        let mut s: Settings = serde_json::from_value(value).ok()?;
        s.normalize();
        Some(s)
    }

    /// The saved settings; a broken file gives its last good copy; none at all, the original Kairos's, else a new install's.
    /// The second value: there was no file yet (a first run).
    pub fn load(locale: &str) -> (Settings, bool) {
        let path = crate::paths::settings_file();
        let read = |p: &Path| std::fs::read_to_string(p).ok().and_then(|t| Settings::parse(&t));
        for _ in 0..10 {
            if path.exists() || !path.with_extension("json.bak").exists() { break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if let Some(s) = read(&path).or_else(|| read(&path.with_extension("json.bak"))) { return (s, false); }
        let imported = crate::paths::original_settings_file().and_then(|p| read(&p)).map(|mut s| {
            // What the original put into a game's folder stays the original's.
            s.more.remove("filters");
            s.output.folder = own_folder(&s.output.folder);
            if let Some(from) = crate::paths::original_settings_file().and_then(|p| p.parent().map(PathBuf::from)) { take_over(&from, &crate::paths::roaming()); }
            s
        });
        (imported.unwrap_or_else(|| Settings::new_install(locale)), true)
    }

    /// Written beside and swapped in, the file before kept as ".bak".
    pub fn save(&self) -> std::io::Result<()> {
        let path = crate::paths::settings_file();
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
        let (new, bak) = (path.with_extension("json.new"), path.with_extension("json.bak"));
        std::fs::write(&new, serde_json::to_string_pretty(self).map_err(std::io::Error::other)?)?;
        if path.exists() { let _ = std::fs::remove_file(&bak); std::fs::rename(&path, &bak)?; }
        std::fs::rename(&new, &path)
    }

    pub fn clips(&self) -> PathBuf { PathBuf::from(&self.output.folder) }
}

/// What the original kept beside its settings, copied once: its clips' lists (starred, marked) and the save sound.
fn take_over(from: &Path, to: &Path) {
    let copy = |name: &str| if from.join(name).is_file() && !to.join(name).exists() { if let Some(d) = to.join(name).parent() { let _ = std::fs::create_dir_all(d); } let _ = std::fs::copy(from.join(name), to.join(name)); };
    for f in ["clips.txt", "kept.txt", "marks.txt", "save-sound.wav"] { copy(f); }
}

fn is_full(p: &str) -> bool {
    let b = p.as_bytes();
    p.starts_with(r"\\") || (b.len() > 2 && b[1] == b':' && matches!(b[2], b'\\' | b'/')) || p.starts_with('/')
}
/// The original's folder of its own name stays its own: Rune's clips go to Rune's. One the user chose is taken over.
fn own_folder(original: &str) -> String {
    let last = original.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or_default();
    if last.to_lowercase().starts_with("kairos") { default_clips().to_string_lossy().into_owned() } else { original.into() }
}
/// Videos\Rune. (Windows's real Videos folder: `rune_win::videos_folder`,
/// set at start through KNOWN_VIDEOS.)
pub static KNOWN_VIDEOS: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
/// Where clips go when neither the chosen folder nor Videos can be written: outside what security programs guard.
pub fn last_clips() -> PathBuf { PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_else(|| "/".into())).join("Rune") }
pub fn default_clips() -> PathBuf {
    KNOWN_VIDEOS.get().cloned().unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_else(|| "/".into())).join("Videos")).join("Rune")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_an_original_file_and_survives_nonsense() {
        let s = Settings::parse(r#"{"version":5,"video":{"codec":"Hevc","fps":999,"quality":"nope"},"replay":{"seconds":null},"audio":null,"future":{"a":1},"capture":{"mode":"Game"}}"#).unwrap();
        assert_eq!(s.video.codec, VideoCodec::Hevc);
        assert_eq!(s.video.fps, 240);
        assert_eq!(s.replay.seconds, 300);
        assert_eq!(s.audio.sources.len(), 4);
        assert_eq!(s.capture.mode, CaptureMode::Screen);
        assert!(s.more.contains_key("future") && s.general.only_when_gaming);
        let old = Settings::parse(r#"{"version":2,"capture":{"mode":"game","gameFallbackToScreen":true},"hotkeys":{"record":"Alt+F7","pauseRecord":"Alt+Shift+F9"},"share":{"copyMb":10},
            "audio":{"noiseSuppression":true,"sources":[{"id":"mic","kind":"microphone"},{"id":"app:spotify","kind":"app"}]}}"#).unwrap();
        assert_eq!((old.general.only_when_gaming, old.hotkeys.pause_record, old.share.copy_mb, old.version), (false, None, 20, 7));
        assert_eq!((old.audio.sources[0].noise_suppression, old.audio.sources[1].target.as_str()), (true, "spotify"));
        let again = Settings::parse(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(s, again);
        assert!(Settings::parse("[]").is_none());
    }
    #[test]
    fn the_originals_lists_come_along_once() {
        let d = std::env::temp_dir().join(format!("rune-over-{}", std::process::id()));
        let (a, b) = (d.join("a"), d.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        for f in ["kept.txt", "marks.txt"] { std::fs::write(a.join(f), "old").unwrap(); }
        std::fs::write(b.join("marks.txt"), "new").unwrap();
        take_over(&a, &b);
        let read = |f: &str| std::fs::read_to_string(b.join(f)).ok();
        assert_eq!((read("kept.txt").as_deref(), read("marks.txt").as_deref(), read("clips.txt")), (Some("old"), Some("new"), None));
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn clips_go_to_runes_own_folder() {
        assert!(default_clips().ends_with("Rune") && last_clips().ends_with("Rune"));
        for old in [r"C:\Users\a\Videos\KAIROS", r"D:\Kairos\", r"C:\Users\a\Videos\KairosRust"] { assert_eq!(PathBuf::from(own_folder(old)), default_clips(), "{old}"); }
        assert_eq!(own_folder(r"D:\My clips"), r"D:\My clips");
        assert_eq!(PathBuf::from(Settings::new_install("ar-KW").output.folder), default_clips());
    }
    #[test]
    fn pause_follows_record() {
        let mut h = Hotkeys::default();
        assert_eq!(h.effective_pause(), "Alt+Shift+F7");
        h.pause_record = Some(String::new());
        assert_eq!(h.effective_pause(), "");
    }
}
