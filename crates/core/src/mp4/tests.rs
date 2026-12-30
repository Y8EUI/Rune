use super::*;
use crate::bits;
use crate::packet::{Codec, Packet, TrackInfo, TrackKind};
use std::io::{Cursor, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("rune-mp4-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        Folder(p)
    }
    fn file(&self, name: &str) -> PathBuf { self.0.join(name) }
}
impl Drop for Folder { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

/// ffmpeg's or ffprobe's (output, what it complained of); None where it is not installed.
fn tool(name: &str, args: &[&str]) -> Option<(String, String)> {
    let o = Command::new(name).args(args).output().ok()?;
    Some((String::from_utf8_lossy(&o.stdout).trim().into(), String::from_utf8_lossy(&o.stderr).trim().into()))
}
/// Two seconds and more of moving picture and two sounds by ffmpeg.
fn sample(f: &Folder, name: &str, video: &[&str], container: &[&str]) -> Option<PathBuf> {
    let out = f.file(name);
    let mut a = vec!["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=60:d=4", "-f", "lavfi", "-i", "sine=440:r=48000:d=4", "-f", "lavfi", "-i", "sine=880:r=48000:d=4",
        "-map", "0", "-map", "1", "-map", "2", "-c:a", "aac", "-ac", "2"];
    a.extend(video);
    a.extend(container);
    let path = out.to_string_lossy().into_owned();
    a.push(&path);
    let (_, e) = tool("ffmpeg", &a)?;
    let quiet = e.lines().all(|l| l.starts_with("Svt") || l.starts_with("x265") || l.is_empty());
    assert!(quiet, "{e}");
    Some(out)
}
fn decodes(p: &Path) -> String { tool("ffmpeg", &["-v", "error", "-xerror", "-i", &p.to_string_lossy(), "-map", "0", "-f", "null", "-"]).unwrap().1 }
fn ask(p: &Path, what: &str, stream: &str) -> String {
    tool("ffprobe", &["-v", "error", "-select_streams", stream, "-count_packets", "-show_entries", what, "-of", "csv=p=0", &p.to_string_lossy()]).unwrap().0
}
fn all(d: &mut Demuxer<impl Read + Seek>) -> Vec<Packet> {
    let mut v = vec![];
    for t in 0..d.tracks().len() { for i in 0..d.samples(t).len() { v.push(d.read(t, i).unwrap_or_else(|e| panic!("{e} {t} {i} of {} {:?} len {}", d.samples(t).len(), d.samples(t)[i], d.size()))); } }
    v.sort_by_key(|p| p.dts);
    v
}
fn open(p: &Path) -> Demuxer<std::fs::File> { Demuxer::open(std::fs::File::open(p).unwrap()).unwrap() }
const H264: &[&str] = &["-c:v", "libx264", "-preset", "veryfast", "-g", "60", "-bf", "2", "-pix_fmt", "yuv420p"];
/// What the encoders give: a clock that started long ago, sound a little before the picture.
fn session(d: &mut Demuxer<impl Read + Seek>) -> (Vec<TrackInfo>, Vec<Packet>) {
    let mut p = all(d);
    for p in &mut p {
        let shift = 987_654_321_000 + if p.track > 0 { -123_456 } else { 0 };
        p.pts += shift;
        p.dts += shift;
    }
    let mut t = d.tracks().to_vec();
    t[1].name = "كل الأصوات".into();
    t[2].name = "Microphone".into();
    (t, p)
}
fn meta() -> FileMeta { FileMeta { title: "ELDEN RING 2026-12-29".into(), game: "ELDEN RING".into(), created_unix: 1_798_500_000, marks: vec![15_000_000, 25_000_000] } }

#[test]
fn every_codec_through_both_kinds_of_file() {
    let f = Folder::new("codecs");
    let hevc: &[&str] = &["-c:v", "libx265", "-preset", "ultrafast", "-x265-params", "log-level=none:keyint=60:bframes=3", "-pix_fmt", "yuv420p10le", "-tag:v", "hvc1"];
    let av1: &[&str] = &["-c:v", "libsvtav1", "-preset", "12", "-g", "60", "-svtav1-params", "keyint=60"];
    for (name, codec, video) in [("h264", Codec::H264, H264), ("hevc", Codec::Hevc, hevc), ("av1", Codec::Av1, av1)] {
        let Some(source) = sample(&f, &format!("{name}.mp4"), video, &[]) else { return };
        let mut d = open(&source);
        assert_eq!(d.tracks().len(), 3);
        assert_eq!(d.tracks()[0].codec, codec);
        assert_eq!(d.tracks()[0].kind, TrackKind::Video { width: 320, height: 180, fps: (60, 1), hdr: false });
        assert_eq!(d.tracks()[1].kind, TrackKind::Audio { rate: 48000, channels: 2 });
        assert_eq!(d.samples(0).len(), 240);
        assert_eq!(d.keyframes(), [0, 1, 2, 3].map(|s| s * SECOND), "{name}");
        let (mut tracks, packets) = session(&mut d);
        for hybrid in [true, false] {
            let TrackKind::Video { hdr, .. } = &mut tracks[0].kind else { panic!() };
            *hdr = !hybrid;
            let out = f.file(&format!("{name}-{hybrid}.mp4"));
            let w = std::fs::File::create(&out).unwrap();
            let mut m = if hybrid { Muxer::new(w, tracks.clone(), meta()) } else { Muxer::new_plain(w, tracks.clone(), meta()) }.unwrap();
            for p in &packets { m.write(p).unwrap(); }
            assert!((m.seconds() - 4.0).abs() < 0.001);
            m.finish().unwrap();
            assert_eq!(decodes(&out), "", "{name} {hybrid}");
            assert_eq!(ask(&out, "stream=nb_read_packets,r_frame_rate,avg_frame_rate", "v"), "60/1,60/1,240", "{name} {hybrid}");
            assert_eq!(ask(&out, "stream=start_time", "v"), "0.000000");
            let colour = ask(&out, "stream=color_range,color_space,color_transfer,color_primaries", "v");
            // (ffprobe asks HEVC's and AV1's own headers, and these encoders leave them open.)
            if codec == Codec::H264 { assert_eq!(colour, if !hybrid { "tv,bt2020nc,smpte2084,bt2020" } else { "tv,bt709,bt709,bt709" }); }
            assert_eq!(ask(&out, "stream_disposition=default", "a").split_whitespace().collect::<Vec<_>>(), ["1", "0"]);
            let tags = ask(&out, "stream_tags=handler_name,name,title", "a");
            assert!(tags.contains("كل الأصوات") && tags.contains("Microphone"), "{tags}");
            let format = tool("ffprobe", &["-v", "error", "-show_format", "-show_chapters", &out.to_string_lossy()]).unwrap().0;
            assert!(format.contains("TAG:title=ELDEN RING 2026-12-29") && format.contains("TAG:game=ELDEN RING") && format.contains("start_time=1.500000"), "{format}");
            assert!((ask(&out, "format=duration", "v").lines().last().unwrap().parse::<f64>().unwrap() - 4.0).abs() < 0.03);

            // Ours reads back every picture, byte for byte and on time.
            let mut r = open(&out);
            assert_eq!(r.meta(), &meta());
            assert_eq!(r.tracks()[2].name, "Microphone");
            assert_eq!(r.tracks()[0].config, tracks[0].config);
            assert_eq!(r.tracks()[0].kind, tracks[0].kind);
            assert!((r.duration() - 4 * SECOND).abs() < SECOND / 40, "{}", r.duration());
            let before: Vec<_> = packets.iter().filter(|p| p.track == 0).collect();
            for (i, p) in before.iter().enumerate() {
                let q = r.read(0, i).unwrap();
                assert_eq!((&q.data, q.key), (&p.data, p.key));
                assert!((q.pts - (p.pts - 987_654_321_000)).abs() <= 60, "{i}: {} {}", q.pts, p.pts);
            }
            // The sound that began 12.3 ms before the picture: its first frame is there, its start hidden.
            assert!((-213_334..=0).contains(&r.pts(1, 0)), "{}", r.pts(1, 0));
            let same = packets.iter().filter(|p| p.track == 1).find(|p| p.data == r.read(1, 0).unwrap().data).unwrap();
            assert!((r.pts(1, 0) - (same.pts - 987_654_321_000)).abs() < 200);
            assert_eq!(probe(&out), Some(Probe { seconds: r.duration() as f64 / 1e7, fragmented: false }));
        }
    }
}

#[test]
fn a_killed_recording_plays_to_its_last_second() {
    let f = Folder::new("killed");
    let Some(source) = sample(&f, "s.mp4", H264, &[]) else { return };
    let (tracks, packets) = session(&mut open(&source));
    let out = f.file("k.mp4");
    let mut m = Muxer::new(std::fs::File::create(&out).unwrap(), tracks.clone(), meta()).unwrap();
    for p in &packets { m.write(p).unwrap(); }
    drop(m);
    // As the kill left it: whole fragments of three of its four seconds.
    assert_eq!(decodes(&out), "");
    assert_eq!(ask(&out, "stream=nb_read_packets", "v"), "180");
    assert_eq!(ask(&out, "stream=start_time", "v"), "0.000000");
    let start: f64 = ask(&out, "stream=start_time", "a").lines().next().unwrap().parse().unwrap();
    assert!(start.abs() < 0.0221, "{start}");
    let mut d = open(&out);
    assert_eq!((d.samples(0).len(), d.tracks()[0].kind), (180, tracks[0].kind));
    assert!((d.duration() - 3 * SECOND).abs() < SECOND / 20);
    assert_eq!(d.tracks()[1].name, "كل الأصوات");
    let quick = probe(&out).unwrap();
    assert!(quick.fragmented && (quick.seconds - 3.0).abs() < 0.05, "{quick:?}");
    assert_eq!(all(&mut d).iter().filter(|p| p.key && p.track == 0).count(), 3);
    // Cut off anywhere at all, it opens to what is whole and never fails on the rest.
    let bytes = std::fs::read(&out).unwrap();
    let mut last = 0;
    for n in (0..bytes.len()).step_by(bytes.len() / 200) {
        let Ok(mut d) = Demuxer::open(Cursor::new(&bytes[..n])) else { assert_eq!(last, 0); continue };
        let count = d.samples(0).len();
        assert!(count >= last);
        last = count;
        assert!(all(&mut d).len() >= count);
    }
    assert!(last > 170);
    // The repair of such a file: the same packets in a normal one.
    let mut d = open(&out);
    let before = all(&mut d);
    let fixed = cut(std::fs::File::open(&out).unwrap(), Cursor::new(vec![]), 0, d.duration()).unwrap().into_inner();
    std::fs::write(&out, fixed).unwrap();
    assert_eq!(decodes(&out), "");
    assert_eq!(all(&mut open(&out)).iter().filter(|p| p.track == 0).count(), before.iter().filter(|p| p.track == 0).count());
}

#[test]
fn reads_what_others_write() {
    let f = Folder::new("others");
    let kinds: [&[&str]; 6] = [
        &[], &["-movflags", "+faststart"], &["-movflags", "frag_keyframe+empty_moov"], &["-movflags", "frag_keyframe+empty_moov+default_base_moof"],
        &["-movflags", "frag_keyframe+delay_moov+separate_moof"], &["-f", "mov"],
    ];
    let mut first: Option<Vec<Packet>> = None;
    for (i, k) in kinds.iter().enumerate() {
        let Some(p) = sample(&f, &format!("{i}.mp4"), H264, k) else { return };
        let mut d = open(&p);
        let got = all(&mut d);
        assert!((d.duration() - 4 * SECOND).abs() < SECOND / 10, "{k:?} {}", d.duration());
        assert_eq!((d.samples(0).len(), d.keyframes().len()), (240, 4), "{k:?}");
        assert!((d.tracks()[0].kind == TrackKind::Video { width: 320, height: 180, fps: (60, 1), hdr: false }), "{k:?} {:?}", d.tracks()[0]);
        if let Some(q) = probe(&p) { assert!((q.seconds - 4.0).abs() < 0.1, "{k:?} {q:?}"); } else { panic!("{k:?}") }
        match &first {
            None => first = Some(got),
            Some(f) => for t in 0..3 {
                let (a, b): (Vec<_>, Vec<_>) = (f.iter().filter(|p| p.track == t).collect(), got.iter().filter(|p| p.track == t).collect());
                assert_eq!(a.len(), b.len(), "{k:?}");
                let (x, y) = (a[0].pts, b[0].pts); // an index written before the first picture cannot say it starts late
                for (a, b) in a.iter().zip(&b) { assert!(a.data == b.data && (t > 0 || ((a.pts - x) - (b.pts - y)).abs() < 1000), "{k:?} {t} {} {}", a.pts, b.pts); }
            },
        }
    }
}

#[test]
fn cuts_without_encoding() {
    let f = Folder::new("cut");
    let Some(source) = sample(&f, "s.mp4", H264, &[]) else { return };
    let (tracks, packets) = session(&mut open(&source));
    let mut m = Muxer::new_plain(Cursor::new(vec![]), tracks, meta()).unwrap();
    for p in &packets { m.write(p).unwrap(); }
    let whole = m.finish().unwrap().into_inner();
    let out = f.file("c.mp4");
    let (from, to) = (13 * SECOND / 10, 29 * SECOND / 10);
    std::fs::write(&out, cut(Cursor::new(&whole), Cursor::new(vec![]), from, to).unwrap().into_inner()).unwrap();
    assert_eq!(decodes(&out), "");
    let mut d = open(&out);
    assert!((d.duration() - (to - from)).abs() < SECOND / 40, "{}", d.duration());
    assert_eq!(d.keyframes(), [-3_000_000, 7_000_000]);
    assert_eq!(d.meta().marks, [2_000_000, 12_000_000]);
    assert_eq!(d.meta().game, "ELDEN RING");
    assert!((d.pts(1, 0) + 3_000_000).abs() < 220_000, "the sound comes from the same key picture: {}", d.pts(1, 0));
    // The pictures a player shows: those between the two ends, and the same ones.
    let count = |p: &Path| tool("ffmpeg", &["-v", "error", "-i", &p.to_string_lossy(), "-map", "0:v", "-f", "framemd5", "-"]).unwrap().0;
    std::fs::write(f.file("w.mp4"), &whole).unwrap();
    let sums = |s: String| s.lines().filter(|l| !l.starts_with('#')).map(|l| l.rsplit(',').next().unwrap().trim().to_string()).collect::<Vec<_>>();
    let (part, full) = (sums(count(&out)), sums(count(&f.file("w.mp4"))));
    assert_eq!(part, full[78..174]);
    assert!(cut(Cursor::new(&whole), Cursor::new(vec![]), 9 * SECOND, 10 * SECOND).is_err());
    assert!(cut(Cursor::new(&whole), Cursor::new(vec![]), 2 * SECOND, SECOND).is_err());
    let _ = all(&mut d);
}

#[test]
fn headers_come_from_the_first_picture() {
    let f = Folder::new("headers");
    let raw: [(&str, Codec, &[&str]); 3] = [
        ("h264", Codec::H264, &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-x264-params", "aud=1:keyint=30"]),
        ("hevc", Codec::Hevc, &["-c:v", "libx265", "-pix_fmt", "yuv420p10le", "-x265-params", "aud=1:log-level=none:keyint=30"]),
        ("obu", Codec::Av1, &["-c:v", "libsvtav1", "-preset", "12"]),
    ];
    for (kind, codec, args) in raw {
        let (stream, file) = (f.file(&format!("raw.{kind}")), f.file(&format!("{kind}.mp4")));
        let mut a = vec!["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=318x182:r=30:d=1"];
        a.extend(args);
        let path = stream.to_string_lossy().into_owned();
        if tool("ffmpeg", &[&a[..], &[&path]].concat()).is_none() { return; }
        tool("ffmpeg", &["-v", "error", "-y", "-i", &path, "-c", "copy", &file.to_string_lossy()]).unwrap();
        let d = std::fs::read(&stream).unwrap();
        let record = bits::config(codec, &d).unwrap();
        let s = bits::sequence(codec, &record).unwrap();
        assert_eq!((s.width, s.height, s.chroma, s.depth), (318, 182, 1, if codec == Codec::Hevc { 10 } else { 8 }), "{kind}");
        assert_eq!(bits::sequence(codec, &d), Some(s));
        let theirs = open(&file).tracks()[0].config.clone();
        if codec == Codec::Hevc { assert_eq!((&record[..13], record[16..21].to_vec()), (&theirs[..13], theirs[16..21].to_vec())); } else { assert_eq!(record, theirs, "{kind}"); }

        // As an encoder without headers of its own gives them: Annex B or bare OBUs, a delimiter before each picture.
        let mut pictures: Vec<Vec<u8>> = vec![];
        if codec == Codec::Av1 {
            for (k, whole, _) in bits::obus(&d) { if k == 2 { pictures.push(vec![]); } pictures.last_mut().unwrap().extend_from_slice(whole); }
        } else {
            for n in bits::annexb(&d) {
                if n[0] == 9 || n[0] == 0x46 { pictures.push(vec![]); }
                pictures.last_mut().unwrap().extend_from_slice(&[&[0, 0, 0, 1], n].concat());
            }
        }
        assert_eq!(pictures.len(), 30);
        let info = TrackInfo { codec, name: String::new(), kind: TrackKind::Video { width: 0, height: 0, fps: (30, 1), hdr: false }, bitrate: 0, config: vec![] };
        let mut m = Muxer::new(Cursor::new(vec![]), vec![info], FileMeta::default()).unwrap();
        for (i, p) in pictures.iter().enumerate() {
            let data = bits::to_sample(codec, p);
            let at = i as i64 * SECOND / 30;
            assert_eq!(bits::is_key(codec, &data), i == 0, "{kind} {i}");
            m.write(&Packet { track: 0, pts: at, dts: at, duration: SECOND / 30, key: i == 0, data: data.into() }).unwrap();
        }
        let out = f.file(&format!("{kind}-ours.mp4"));
        std::fs::write(&out, m.finish().unwrap().into_inner()).unwrap();
        assert_eq!(ask(&out, "stream=width,height,nb_read_packets", "v"), "318,182,30");
        // Times are the decoding order's here, so only the bits are judged.
        let e = decodes(&out);
        assert!(e.lines().all(|l| l.contains("non monotonically") || l.contains("DTS")), "{kind}: {e}");
    }
}

fn plain_info() -> Vec<TrackInfo> {
    let video = TrackInfo { codec: Codec::H264, name: "".into(), kind: TrackKind::Video { width: 64, height: 64, fps: (60, 1), hdr: false }, bitrate: 1000, config: vec![1, 100, 0, 30, 255, 224, 0] };
    let sound = TrackInfo { codec: Codec::Aac, name: "Game".into(), kind: TrackKind::Audio { rate: 48000, channels: 2 }, bitrate: 192_000, config: vec![0x11, 0x90] };
    vec![video, sound.clone(), sound]
}
fn packet(track: u16, i: i64, size: usize) -> Packet {
    let length = if track == 0 { SECOND / 60 } else { 213_333 };
    let at = if track == 0 { i * SECOND / 60 } else { i * 1024 * SECOND / 48000 };
    Packet { track, pts: at, dts: at, duration: length, key: track > 0 || i % 60 == 0, data: vec![i as u8; size].into() }
}

/// Remembers small writes and only the size of big ones.
#[derive(Default)]
struct Sparse { small: std::collections::BTreeMap<u64, Vec<u8>>, at: u64, len: u64 }
impl Write for Sparse {
    fn write(&mut self, d: &[u8]) -> io::Result<usize> {
        if d.len() < 1 << 20 {
            match self.small.get_mut(&self.at) { Some(old) if old.len() > d.len() => old[..d.len()].copy_from_slice(d), _ => { self.small.insert(self.at, d.to_vec()); } }
        }
        self.at += d.len() as u64;
        self.len = self.len.max(self.at);
        Ok(d.len())
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}
impl Read for Sparse {
    fn read(&mut self, d: &mut [u8]) -> io::Result<usize> {
        let n = d.len().min((self.len - self.at) as usize);
        d[..n].fill(0);
        for (&at, w) in self.small.range(self.at.saturating_sub(1 << 20)..self.at + n as u64) {
            for (i, &b) in w.iter().enumerate() {
                let p = at + i as u64;
                if (self.at..self.at + n as u64).contains(&p) { d[(p - self.at) as usize] = b; }
            }
        }
        self.at += n as u64;
        Ok(n)
    }
}
impl Seek for Sparse {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.at = match to { SeekFrom::Start(n) => n, SeekFrom::End(n) => self.len.saturating_add_signed(n), SeekFrom::Current(n) => self.at.saturating_add_signed(n) };
        Ok(self.at)
    }
}
#[test]
fn files_over_4_gb() {
    for hybrid in [true, false] {
        let mut m = if hybrid { Muxer::new(Sparse::default(), plain_info(), meta()) } else { Muxer::new_plain(Sparse::default(), plain_info(), meta()) }.unwrap();
        let big: Arc<[u8]> = vec![7; 40 << 20].into();
        for i in 0..150 {
            m.write(&Packet { data: big.clone(), ..packet(0, i, 1) }).unwrap();
            if i < 100 { m.write(&packet(1, i, 200)).unwrap(); }
        }
        assert!(m.bytes() > 5 << 30);
        let mut d = Demuxer::open(m.finish().unwrap()).unwrap();
        assert_eq!((d.samples(0).len(), d.samples(1).len(), d.tracks().len()), (150, 100, 2), "a track without a packet is left out");
        assert!(d.samples(0)[149].offset > 5 << 30);
        assert_eq!(d.read(1, 99).unwrap().data[..], [99; 200]);
        assert_eq!(d.duration(), 150 * SECOND / 60);
    }
}

/// A disk that is full from some byte on.
struct Full { inner: Cursor<Vec<u8>>, room: u64 }
impl Write for Full {
    fn write(&mut self, d: &[u8]) -> io::Result<usize> {
        let left = self.room.saturating_sub(self.inner.position()) as usize;
        if left == 0 { return Err(io::ErrorKind::StorageFull.into()); }
        self.inner.write(&d[..d.len().min(left)])
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}
impl Seek for Full { fn seek(&mut self, to: SeekFrom) -> io::Result<u64> { self.inner.seek(to) } }
#[test]
fn a_full_disk_keeps_what_was_written() {
    let mut m = Muxer::new(Full { inner: Cursor::new(vec![]), room: 1_000_000 }, plain_info(), meta()).unwrap();
    let mut failed = false;
    for i in 0..600 {
        failed |= m.write(&packet(0, i, 5000)).is_err() | m.write(&packet(1, i, 100)).is_err();
    }
    assert!(failed);
    let d = Demuxer::open(Cursor::new(m.finish().unwrap().inner.into_inner())).unwrap();
    assert_eq!(d.samples(0).len(), 180, "three whole seconds, the index over the piece that did not fit");
}

#[test]
fn packets_of_every_size_stay_in_order() {
    for hybrid in [true, false] {
        let mut m = if hybrid { Muxer::new(Cursor::new(vec![]), plain_info(), meta()) } else { Muxer::new_plain(Cursor::new(vec![]), plain_info(), meta()) }.unwrap();
        // Long enough for tables larger than the write buffer, with sizes on both sides of it.
        let size = |t: u16, i: i64| if t == 0 { [9, 70_000, 200, 140_000, 64 << 10, 3][(i * 7 % 6) as usize] / if i > 600 { 500 } else { 1 } + 1 } else { 30 };
        for i in 0..20_000 { for t in 0..3 { m.write(&packet(t, i, size(t, i))).unwrap(); } }
        let mut d = Demuxer::open(m.finish().unwrap()).unwrap();
        assert_eq!(d.tracks().len(), 3);
        for t in 0..3 {
            assert_eq!(d.samples(t).len(), 20_000);
            for i in (0..20_000).step_by(if t == 0 { 1 } else { 9 }) {
                let p = d.read(t, i).unwrap();
                assert!(p.data.len() == size(t as u16, i as i64) && p.data.iter().all(|&b| b == i as u8), "{hybrid} {t} {i}");
            }
        }
    }
}

#[test]
fn odd_times() {
    // No dts of its own, a dts after its pts, a pause, a sound that starts late and one that never does.
    let mut m = Muxer::new(Cursor::new(vec![]), plain_info(), FileMeta::default()).unwrap();
    for i in 0..240 {
        let mut p = packet(0, i, 50);
        p.pts += if i >= 120 { 5 * SECOND } else { 0 };
        p.dts = p.pts + 1_000_000;
        m.write(&p).unwrap();
        if i >= 90 { m.write(&packet(1, i, 20)).unwrap(); }
    }
    let bytes = m.finish().unwrap().into_inner();
    let mut d = Demuxer::open(Cursor::new(bytes)).unwrap();
    assert_eq!(d.duration(), 9 * SECOND);
    assert_eq!((d.pts(0, 0), d.pts(0, 119), d.pts(0, 120)), (0, 119 * SECOND / 60 , 7 * SECOND));
    assert!((d.pts(1, 0) - 90 * 1024 * SECOND / 48000).abs() < 300, "{}", d.pts(1, 0));
    assert_eq!((d.seek(0, 0), d.seek(0, 15 * SECOND / 10), d.seek(0, 100 * SECOND)), (0, 60, 180));
    assert_eq!(all(&mut d).len(), 240 + 150);
    assert!(Muxer::new(Cursor::new(vec![]), plain_info(), FileMeta::default()).unwrap().finish().is_err());
    // Sound alone is a file too.
    let mut m = Muxer::new_plain(Cursor::new(vec![]), vec![plain_info().remove(1)], FileMeta::default()).unwrap();
    for i in 0..100 { m.write(&Packet { track: 0, ..packet(1, i, 20) }).unwrap(); }
    assert_eq!(Demuxer::open(m.finish().unwrap()).unwrap().samples(0).len(), 100);
}

#[test]
fn hostile_files_never_panic() {
    let mut files = vec![];
    for hybrid in [true, false] {
        let mut m = if hybrid { Muxer::new(Cursor::new(vec![]), plain_info(), meta()) } else { Muxer::new_plain(Cursor::new(vec![]), plain_info(), meta()) }.unwrap();
        for i in 0..150 {
            let mut p = packet(0, i, 9);
            p.pts += (i % 3) * 10_000;
            m.write(&p).unwrap();
            m.write(&packet(1, i, 5)).unwrap();
        }
        if hybrid { files.push(m.out_bytes()); }
        files.push(m.finish().unwrap().into_inner());
    }
    let mut x = 88172645463325252u64;
    let mut random = move || { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x };
    let edges = [0u32, 1, 2, 7, 8, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff, 0xffff_fff0, 0x100];
    let started = std::time::Instant::now();
    for round in 0..9000 {
        let mut d = files[round % files.len()].clone();
        for _ in 0..1 + random() % 4 {
            let at = random() as usize % (d.len() - 4);
            match random() % 4 {
                0 => d[at] = random() as u8,
                1 => d[at..at + 4].copy_from_slice(&edges[random() as usize % edges.len()].to_be_bytes()),
                2 => { d.truncate(at + 4); break; }
                _ => { let n = (random() as usize % 64).min(d.len() - at); let from = random() as usize % (d.len() - n); d.copy_within(from..from + n, at); }
            }
            if d.len() < 16 { break; }
        }
        let _ = probe_bytes(&d);
        let Ok(mut m) = Demuxer::open(Cursor::new(&d)) else { continue };
        let _ = (m.keyframes(), m.duration());
        for t in 0..m.tracks().len() {
            let _ = (m.range(t), m.seek(t, SECOND));
            for i in 0..m.samples(t).len().min(300) { let _ = m.read(t, i); }
        }
        let _ = cut(Cursor::new(&d), Cursor::new(vec![]), SECOND, 2 * SECOND);
    }
    eprintln!("fuzz: {:?}", started.elapsed());
}
fn probe_bytes(d: &[u8]) -> bool { super::demux::probe_in(&mut Cursor::new(d)).is_ok() }
