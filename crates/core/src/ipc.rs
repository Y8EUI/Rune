//! What the window and the engine say to each other: one line of JSON each way over a named pipe.
//! The window connects, writes one `Request` line, reads one `Reply` line, and may go on; the engine does nothing between.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum Request {
    /// Any hotkey action: save, quick, toggle, record, pauseRecord, screenshot, mark, length1..3.
    Action { id: String },
    Status,
    /// What is recorded now, as a picture; it runs for a few seconds after each ask.
    Preview,
    Caps,
    /// The settings file was saved: read it again and change only what differs.
    Apply,
    /// Volumes and mutes while a slider moves; nothing is saved.
    Live { rows: Vec<LiveRow> },
    /// Sound levels (0..1, by row id) for the Audio page, while it asks.
    Levels,
    /// A hotkey box has focus: keys typed there run nothing for a few seconds (asked again while it lasts).
    Typing { on: bool },
    Voice { op: VoiceOp },
    DeleteLast,
    Exit,
    Restart,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VoiceOp { Enroll, Test, Cancel, Delete, EnrollShot, DeleteShot }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LiveRow { pub id: String, pub volume: f64, pub muted: bool }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "kebab-case")]
pub enum Reply {
    Ok,
    Error { text: String },
    Status(Box<Status>),
    /// None: nothing is recorded, or it is not there yet.
    /// `screens`: every one of them, from the left, where each is recorded on its own (`Capture::every_screen`).
    Preview { picture: Option<Preview>, #[serde(default)] screens: Vec<Shown> },
    Caps(Box<Caps>),
    Levels { rows: Vec<(String, f32)> },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Status {
    pub version: String,
    pub pid: u32,
    /// The replay runs; `paused`: the user stopped it; `waiting_for_game`: "only while gaming" and no game.
    pub replay: bool,
    pub paused: bool,
    pub waiting_for_game: bool,
    pub replay_seconds: u32,
    pub replay_target: u32,
    pub replay_on_disk: bool,
    pub recording: bool,
    pub recording_paused: bool,
    pub recording_seconds: f64,
    pub recording_bytes: u64,
    /// The file being written: no clip yet.
    pub recording_file: Option<String>,
    /// Settings changed that wait for its end.
    pub settings_wait: bool,
    pub fps: f64,
    pub dropped: u64,
    pub encoder: String,
    pub gpu: String,
    pub width: u32,
    pub height: u32,
    pub game: String,
    pub last_clip: Option<String>,
    pub last_shot: Option<String>,
    /// The trouble now, in the user's language.
    pub error: Option<String>,
    /// Where it is put right: "capture", "quality", "folder" (choose another clips folder), "audio", "cpu" (offer
    /// to record on the CPU) or "".
    pub error_fix: String,
    pub clips_folder: String,
    pub camera_on: bool,
    pub quiet_rows: Vec<String>,
    /// Hotkeys another app holds ("Alt+F8"): Rune hears them only where Windows shows it what is typed.
    pub keys_taken: Vec<String>,
    pub voice: VoiceStatus,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct VoiceStatus {
    /// "", "listening", "enrolling", "testing", "no-mic", "error".
    pub state: String,
    pub samples: u32,
    pub needed: u32,
    pub has_phrase: bool,
    pub has_shot_phrase: bool,
    /// The last test: heard the phrase or not.
    pub heard: Option<bool>,
    /// 0..1, how near the last test came (0.6: just enough), and whether it was nearer the screenshot phrase.
    pub strength: Option<f64>,
    pub heard_shot: bool,
    /// The recording under way is of the screenshot phrase.
    pub for_shot: bool,
    /// A key of the language files: how the last recording went ("voice.enrolled", "voice.err.short"...).
    pub message: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Caps {
    pub monitors: Vec<Monitor>,
    pub windows: Vec<Named>,
    pub mics: Vec<Named>,
    pub speakers: Vec<Named>,
    pub cameras: Vec<Named>,
    /// What "Default" means now: the playback device, and the microphone that is opened; the Bluetooth headsets' call microphones.
    pub default_speaker: String,
    pub default_mic: String,
    pub hands_free: Vec<String>,
    /// Hardware encoders that start on this PC: "h264", "hevc", "av1".
    pub encoders: Vec<String>,
    pub gpu: String,
    /// Apps with sound now (exe without ".exe", shown name).
    pub audio_apps: Vec<Named>,
    /// Apps with a window.
    pub open_apps: Vec<Named>,
}

/// The keys of the live picture's lock: the recorder may draw the next one; a new one waits for the window. Neither ever waits for the other.
pub const PREVIEW_TAKEN: u64 = 0;
pub const PREVIEW_NEW: u64 = 1;
/// A BGRA texture shared on a graphics card, behind a keyed mutex. `card`: the card's LUID.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Preview { pub handle: u64, pub card: i64, pub width: u32, pub height: u32 }
/// One of several screens recorded at once; its picture is there a moment after it was asked for.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Shown { pub name: String, pub width: u32, pub height: u32, pub picture: Option<Preview> }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Named { pub id: String, pub name: String }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Monitor { pub id: String, pub name: String, pub width: u32, pub height: u32, pub hz: u32, pub primary: bool, pub hdr: bool }
