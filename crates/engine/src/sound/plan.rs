//! Which rows are heard and on which tracks of the file they go: track 0 is the full mix, 1 to 5 the rows' own.
use rune_core::settings::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// A microphone or line input; "default": Windows's own choice.
    Input(String),
    /// Everything a playback device plays.
    Output(String),
    /// Programs, found by `partition`.
    Programs,
}

/// A row as the sound thread runs it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub kind: AudioSourceKind,
    pub source: Source,
    pub gain: f32,
    /// Bit n: heard on track n.
    pub tracks: u8,
    pub offset_ms: i32,
    pub noise: bool,
    pub gate: bool,
    /// Smart Save listens to this one.
    pub voice: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan { pub tracks: Vec<String>, pub rows: Vec<Row> }

fn own_name(r: &AudioSource) -> String {
    if !r.name.trim().is_empty() { return r.name.clone(); }
    match r.kind {
        AudioSourceKind::Game => "Game", AudioSourceKind::Discord => "Discord", AudioSourceKind::Microphone => "Microphone", AudioSourceKind::OtherSounds => "Other sounds",
        _ if !r.label.is_empty() => &r.label,
        _ => &r.target,
    }.into()
}
fn gain(volume: f64, muted: bool) -> f32 { if muted { 0.0 } else { volume as f32 } }

/// `separate`: this Windows can record single programs. `game_only`: "game sound only" counts (the whole screen is recorded).
pub fn plan(a: &Audio, separate: bool, game_only: bool, voice: bool) -> Plan {
    if a.layout == AudioLayout::Separate && separate { apart(a, voice) } else { together(a, separate && game_only && a.source_audio_only, voice) }
}

fn together(a: &Audio, game_only: bool, voice: bool) -> Plan {
    let (mut tracks, mut rows) = (vec!["Mix".to_string()], vec![]);
    let mut own = |name: &str| if a.separate_tracks { tracks.push(name.into()); 1 | 1 << (tracks.len() - 1) } else { 1u8 };
    if a.system || a.source_audio_only {
        rows.push(Row {
            id: "system".into(), kind: if game_only { AudioSourceKind::Game } else { AudioSourceKind::Output },
            source: if game_only { Source::Programs } else { Source::Output(a.system_device.clone()) },
            gain: gain(a.system_volume, false), tracks: own("System"), offset_ms: 0, noise: false, gate: false, voice: false,
        });
    }
    if a.mic || voice {
        rows.push(Row {
            id: "mic".into(), kind: AudioSourceKind::Microphone, source: Source::Input(a.mic_device.clone()), gain: gain(a.mic_volume, false),
            tracks: if a.mic { own("Microphone") } else { 0 }, offset_ms: 0, noise: a.noise_suppression, gate: false, voice,
        });
    }
    Plan { tracks, rows }
}

fn apart(a: &Audio, voice: bool) -> Plan {
    let mut held: Vec<u32> = a.sources.iter().map(|r| r.track).filter(|t| (2..=OWN_TRACKS as u32 + 1).contains(t)).collect();
    let track: Vec<u32> = a.sources.iter().map(|r| match r.track {
        0 => (2..=OWN_TRACKS as u32 + 1).find(|t| !held.contains(t)).inspect(|&t| held.push(t)).unwrap_or(1),
        t => t,
    }).collect();
    let mut names: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for (r, &t) in a.sources.iter().zip(&track) { if t > 1 { names.entry(t).or_default().push(own_name(r)); } }
    let last = names.keys().last().copied().unwrap_or(1);
    // A chosen "track N" is track N of the file: an unused one below it is there, silent.
    let tracks = std::iter::once("Mix".to_string()).chain((2..=last).map(|t| names.get(&t).map_or_else(|| format!("Track {t}"), |n| n.join(" + ")))).collect();
    let mut rows: Vec<Row> = a.sources.iter().zip(&track).map(|(r, &t)| {
        let mic = matches!(r.kind, AudioSourceKind::Microphone | AudioSourceKind::Input);
        Row {
            id: r.id.clone(), kind: r.kind,
            source: match r.kind {
                AudioSourceKind::Microphone => Source::Input(if r.target.is_empty() { a.mic_device.clone() } else { r.target.clone() }),
                AudioSourceKind::Input => Source::Input(r.target.clone()),
                AudioSourceKind::Output => Source::Output(r.target.clone()),
                _ => Source::Programs,
            },
            gain: gain(r.volume, r.muted), tracks: 1 | if t > 1 { 1 << (t - 1) } else { 0 }, offset_ms: r.offset_ms,
            noise: mic && r.noise_suppression, gate: mic && r.noise_gate, voice: false,
        }
    }).collect();
    if voice {
        match rows.iter_mut().find(|r| r.kind == AudioSourceKind::Microphone) {
            Some(r) => r.voice = true,
            None => rows.push(Row { id: String::new(), kind: AudioSourceKind::Microphone, source: Source::Input(a.mic_device.clone()), gain: 0.0, tracks: 0, offset_ms: 0, noise: false, gate: false, voice: true }),
        }
    }
    Plan { tracks, rows }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(id: &str, kind: AudioSourceKind, track: u32) -> AudioSource { AudioSource { id: id.into(), kind, target: id.into(), track, ..Default::default() } }
    #[test]
    fn rows_get_their_tracks() {
        let p = plan(&Audio { sources: Audio::built_in(), ..Default::default() }, true, true, false);
        assert_eq!(p.tracks, ["Mix", "Microphone", "Game", "Discord", "Other sounds"]);
        assert_eq!(p.rows[1].tracks, 0b101);
        let a = Audio { sources: vec![row("a", AudioSourceKind::App, 5), row("b", AudioSourceKind::App, 0), row("c", AudioSourceKind::App, 1)], ..Default::default() };
        let p = plan(&a, true, true, true);
        assert_eq!(p.tracks, ["Mix", "b", "Track 3", "Track 4", "a"]);
        assert_eq!(p.rows.iter().map(|r| r.tracks).collect::<Vec<_>>(), [0b10001, 0b11, 1, 0]);
        assert!(p.rows[3].voice);
    }
    #[test]
    fn together_has_three() {
        let a = Audio { layout: AudioLayout::Together, ..Default::default() };
        let p = plan(&a, true, false, false);
        assert_eq!(p.tracks, ["Mix", "System", "Microphone"]);
        assert_eq!(p.rows[1].tracks, 0b101);
        assert_eq!(plan(&Audio { mic: false, separate_tracks: false, ..a }, true, false, true).rows[1].tracks, 0);
    }
}
