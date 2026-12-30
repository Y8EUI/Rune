//! "Save a report": the logs, the settings and what the recorder says, in a zip on the Desktop. It is sent to others, so nothing in
//! it names the user: their folder and name, the clips folder, the PC, window titles and the devices' names are taken out.
use rune_core::ipc::{Caps, Status};
use rune_core::paths;
use rune_core::settings::Settings;
use serde_json::Value;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Words to take out, each with what stands in its place; the longest first.
pub struct Hide(Vec<(String, &'static str)>);
impl Hide {
    pub fn new(mut words: Vec<(String, &'static str)>) -> Hide {
        // Two letters are a whole name in Chinese.
        words.retain(|w| { let w = w.0.trim(); w.chars().count() > if w.is_ascii() { 2 } else { 1 } });
        words.sort_by_key(|w| std::cmp::Reverse(w.0.len()));
        words.dedup();
        Hide(words)
    }
    fn of(s: &Settings, caps: Option<&Caps>) -> Hide {
        let env = |n: &str| std::env::var(n).unwrap_or_default();
        let mut w = vec![(s.output.folder.trim_end_matches('\\').to_string(), "%CLIPS%"), (env("USERPROFILE"), "%USERPROFILE%"), (env("USERNAME"), "%USER%"), (env("COMPUTERNAME"), "%PC%")];
        if let Some(c) = caps {
            for d in c.mics.iter().chain(&c.speakers).chain(&c.cameras) { w.push((d.name.clone(), "<device>")); }
            for m in &c.monitors { w.push((m.name.clone(), "<screen>")); }
            for x in &c.windows { w.push((x.name.clone(), "<title>")); }
        }
        for a in &s.capture.apps { w.push((title(a), "<title>")); }
        for r in &s.audio.sources { if !matches!(r.kind, rune_core::settings::AudioSourceKind::App) { w.push((r.label.clone(), "<device>")); } w.push((r.name.clone(), "<name>")); }
        Hide::new(w)
    }
    /// In any case, and also with "/" for "\".
    pub fn clean(&self, text: &str) -> String {
        let mut out = text.to_string();
        for (word, by) in &self.0 {
            out = replace(&out, word, by);
            if word.contains('\\') { out = replace(&out, &word.replace('\\', "/"), by); out = replace(&out, &word.replace('\\', "\\\\"), by); }
        }
        out
    }
    fn json(&self, v: &mut Value) {
        match v {
            Value::String(s) => *s = self.clean(s),
            Value::Array(a) => a.iter_mut().for_each(|v| self.json(v)),
            Value::Object(o) => o.values_mut().for_each(|v| self.json(v)),
            _ => {}
        }
    }
}
fn title(app: &str) -> String { app.split(':').next().unwrap_or("").replace("#3A", ":") }
fn replace(text: &str, word: &str, by: &str) -> String {
    let (t, w): (Vec<char>, Vec<char>) = (text.chars().collect(), word.chars().collect());
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    // A name inside another word is not the name ("Sam" in "sample").
    let edge = |c: Option<&char>, inner: char| !inner.is_alphanumeric() || c.is_none_or(|c| !c.is_alphanumeric());
    let (mut out, mut i) = (String::with_capacity(text.len()), 0);
    while i < t.len() {
        let hit = !w.is_empty() && t.len() - i >= w.len() && w.iter().zip(&t[i..]).all(|(a, b)| same(*a, *b)) && edge(i.checked_sub(1).and_then(|b| t.get(b)), w[0]) && edge(t.get(i + w.len()), w[w.len() - 1]);
        if hit { out.push_str(by); i += w.len(); } else { out.push(t[i]); i += 1; }
    }
    out
}

/// Makes the zip; its path. Reads and writes files: off the window's thread.
pub fn save(s: &Settings, status: Option<Status>, caps: Option<Caps>) -> io::Result<PathBuf> {
    let desktop = rune_win::desktop_folder().ok_or(io::ErrorKind::NotFound)?;
    let now = rune_core::log::stamp(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0));
    save_in(&desktop, &paths::logs(), &now, s, status, caps)
}
fn save_in(to: &Path, logs: &Path, now: &str, s: &Settings, status: Option<Status>, caps: Option<Caps>) -> io::Result<PathBuf> {
    let hide = Hide::of(s, caps.as_ref());
    let path = to.join(format!("Rune report {}.zip", now.split('.').next().unwrap_or(now).replace(':', "-")));
    let mut zip = Zip::new(std::fs::File::create(&path)?);
    let mut files: Vec<PathBuf> = std::fs::read_dir(logs).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "log")).collect();
    files.sort();
    for f in files.iter().take(24) {
        let Ok(b) = std::fs::read(f) else { continue };
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        zip.add(&format!("logs/{name}"), hide.clean(&String::from_utf8_lossy(&b)).as_bytes())?;
    }
    let mut own = serde_json::to_value(s).unwrap_or_default();
    // Their ids name the devices, and an app's holds its window's title.
    if let Some(apps) = own["capture"]["apps"].as_array_mut() { for a in apps { if let Some(e) = a.as_str().map(|a| a.rsplit(':').next().unwrap_or("").to_string()) { *a = e.into(); } } }
    // The tags of the user's posts carry their channel's name.
    if let Some(share) = own["share"].as_object_mut() { share.remove("tags"); }
    hide.json(&mut own);
    zip.add("settings.json", serde_json::to_string_pretty(&own)?.as_bytes())?;
    let mut said = serde_json::json!({ "status": status, "caps": caps.map(|mut c| { c.windows.clear(); c }) });
    hide.json(&mut said);
    zip.add("status.json", serde_json::to_string_pretty(&said)?.as_bytes())?;
    zip.finish()?;
    Ok(path)
}

/// A zip of whole, unpacked files: all a few log files need.
struct Zip<W: Write> { w: W, at: u32, list: Vec<u8>, count: u16 }
impl<W: Write> Zip<W> {
    fn new(w: W) -> Zip<W> { Zip { w, at: 0, list: vec![], count: 0 } }
    fn add(&mut self, name: &str, data: &[u8]) -> io::Result<()> {
        let size = u32::try_from(data.len()).map_err(|_| io::ErrorKind::InvalidInput)?;
        // Version 2.0, names in UTF-8, stored, 1 January 2026.
        let mut same = vec![20, 0, 0, 8, 0, 0, 0, 0, 0x21, 0x5C];
        for n in [crc32(data), size, size] { same.extend(n.to_le_bytes()); }
        same.extend((name.len() as u16).to_le_bytes());
        same.extend([0, 0]);
        self.list.extend(b"PK\x01\x02\x14\x00");
        self.list.extend(&same);
        self.list.extend([0; 10]);
        self.list.extend(self.at.to_le_bytes());
        self.list.extend(name.as_bytes());
        self.w.write_all(b"PK\x03\x04")?;
        self.w.write_all(&same)?;
        self.w.write_all(name.as_bytes())?;
        self.w.write_all(data)?;
        self.at += 4 + same.len() as u32 + name.len() as u32 + size;
        self.count += 1;
        Ok(())
    }
    fn finish(mut self) -> io::Result<W> {
        self.w.write_all(&self.list)?;
        self.w.write_all(b"PK\x05\x06\0\0\0\0")?;
        for n in [self.count, self.count] { self.w.write_all(&n.to_le_bytes())?; }
        for n in [self.list.len() as u32, self.at] { self.w.write_all(&n.to_le_bytes())?; }
        self.w.write_all(&[0, 0])?;
        self.w.flush()?;
        Ok(self.w)
    }
}
fn crc32(data: &[u8]) -> u32 { !data.iter().fold(!0u32, |c, b| (0..8).fold(c ^ *b as u32, |c, _| if c & 1 != 0 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 })) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_are_taken_out() {
        let h = Hide::new(vec![(r"C:\Users\Sam".into(), "%USERPROFILE%"), ("Sam".into(), "%USER%"), (r"C:\Users\Sam\Videos\Rune".into(), "%CLIPS%"), ("Sam's AirPods".into(), "<device>"), ("PC".into(), "%PC%")]);
        assert_eq!(h.clean(r"saved c:\users\sam\videos\rune\a.mp4, mic SAM's AirPods, sample, C:/Users/Sam/x, by Sam on PC"), r"saved %CLIPS%\a.mp4, mic <device>, sample, %USERPROFILE%/x, by %USER% on PC");
        assert_eq!(Hide::new(vec![("王伟".into(), "%USER%")]).clean("by 王伟."), "by %USER%.");
        let mut v = serde_json::json!({ "a": [r"C:\Users\Sam\b"] });
        h.json(&mut v);
        assert_eq!(v["a"][0], r"%USERPROFILE%\b");
    }
    #[test]
    fn a_zip_is_whole() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let mut z = Zip::new(vec![]);
        z.add("logs/a.log", b"hello").unwrap();
        z.add("b.json", b"{}").unwrap();
        let b = z.finish().unwrap();
        let end = b.len() - 22;
        assert_eq!(&b[end..end + 4], b"PK\x05\x06");
        let n = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        let (size, at) = (n(end + 12), n(end + 16));
        assert_eq!((&b[at..at + 4], at + size), (&b"PK\x01\x02"[..], end));
        assert_eq!((n(at + 42), &b[at + 46..at + 56]), (0, &b"logs/a.log"[..]));
        let second = at + 46 + 10;
        assert_eq!(&b[n(second + 42)..][..4], b"PK\x03\x04");
        assert_eq!(&b[n(second + 42) + 30..][..8], b"b.json{}");
    }
}
