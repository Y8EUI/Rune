//! Rune's updates: GitHub's latest release once a day at most, the installer downloaded and verified, and run only when asked for
//! and never during a recording. What a release says counts only with the project's own signature (`KEYS`): its secret half is on no
//! server, so whoever takes over the repository still cannot send anybody an update.
use crate::job::{Job, Result, ShareError};
use rune_core::{info, ipc, paths, text};
use rune_win::http::{self, Download};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const INSTALLER: &str = "Rune-Setup.exe";
/// In the source under a release's tag, not beside the installer: what it is, and the signature of that.
pub const MANIFEST: &str = "Rune-Update.json";
pub const SIGNATURE: &str = "Rune-Update.json.minisig";
/// The public halves of the keys that may sign: the one in use, and the one kept aside for when that is lost or stolen.
const KEYS: &str = include_str!("keys.txt");
/// What this version brings, as its own manifest says it to the versions before.
const OWN: &str = include_str!("../../../release/notes.json");
const DAY: u64 = 24 * 3600;

/// Any of these keys (minisign's base64) made this signature of these bytes.
pub fn signed_by(keys: &[&str], bytes: &[u8], signature: &str) -> bool {
    let Ok(s) = minisign_verify::Signature::decode(signature) else { return false };
    keys.iter().filter_map(|k| minisign_verify::PublicKey::from_base64(k).ok()).any(|k| k.verify(bytes, &s, false).is_ok())
}
fn keys() -> Vec<&'static str> {
    // A test run's own, in development only.
    #[cfg(debug_assertions)]
    if let Ok(k) = std::env::var("RUNE_UPDATE_KEYS") { return Box::leak(k.into_boxed_str()).split(',').collect(); }
    KEYS.lines().map(str::trim).filter(|l| !l.is_empty()).collect()
}
/// Signed with one of the project's own keys.
pub fn ours(bytes: &[u8], signature: &str) -> bool { signed_by(&keys(), bytes, signature) }

/// One heading of "What's new" and its lines.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part { pub title: String, pub icon: String, pub lines: Vec<String> }
/// By language; English for one that has none.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Notes(std::collections::BTreeMap<String, Vec<Part>>);
impl Notes {
    pub fn parts(&self) -> &[Part] { self.0.get(text::language()).or_else(|| self.0.get("en")).map_or(&[], |p| p) }
    /// What this version brings.
    pub fn own() -> Notes { serde_json::from_str(OWN).unwrap_or_default() }
}

/// What a release says of itself. Everything the user is shown and everything that is checked comes from here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Manifest { product: String, version: String, size: u64, sha256: String, notes: Notes }
impl Manifest {
    /// Only one that is signed, is Rune's, makes sense and is newer than `current`.
    fn read(text: &str, signature: &str, current: &str) -> Option<Manifest> {
        if !ours(text.as_bytes(), signature) { return None; }
        let m: Manifest = serde_json::from_str(text).ok()?;
        (m.product == info::NAME && is_sha(&m.sha256) && m.size > 0 && newer(&m.version, current)).then_some(m)
    }
}
/// The manifest of an installer of this version, to be signed (the owner's `RuneKey`, which may itself be older).
pub fn manifest(setup: &Path, version: &str, notes: &str) -> std::io::Result<String> {
    let mut f = std::fs::File::open(setup)?;
    let m = Manifest { product: info::NAME.into(), version: version.into(), size: f.metadata()?.len(), sha256: digest(&mut f)?, notes: serde_json::from_str(notes)? };
    Ok(serde_json::to_string_pretty(&m)?)
}

/// A newer Rune, by its signed word.
#[derive(Clone, Debug, PartialEq)]
pub struct Update { pub version: String, pub notes: Notes, url: String, size: u64, sha256: String }
impl Update {
    #[cfg(debug_assertions)]
    pub fn pretend() -> Update { Update { version: "2.1.0".into(), notes: Notes::own(), url: String::new(), size: 1, sha256: "00".repeat(32) } }
    /// The card's lines: the first of each heading, three at most.
    pub fn summary(&self) -> Vec<String> { self.notes.parts().iter().filter_map(|p| p.lines.first().cloned()).take(3).collect() }
    /// Its card was closed: shown again only when the user looks for an update.
    pub fn dismissed(&self) -> bool { Kept::read().dismissed == self.version }
    pub fn dismiss(&self) { dismiss(&self.version); }
}

/// This version is not offered again unless the user looks for one.
pub fn dismiss(version: &str) { let mut k = Kept::read(); k.dismissed = version.into(); k.write(); }

/// What is kept between runs.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Kept { looked: u64, etag: String, dismissed: String, found: Option<Found> }
/// A release's manifest as it came: verified anew each time it is read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Found { /** For the recorder, which only tells that there is one. */ version: String, manifest: String, signature: String }
impl Found {
    fn update(&self, current: &str) -> Option<Update> {
        let m = Manifest::read(&self.manifest, &self.signature, current)?;
        let name: String = m.version.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')).collect();
        Some(Update { url: format!("{}v{name}/{INSTALLER}", releases()), version: m.version, notes: m.notes, size: m.size, sha256: m.sha256.to_ascii_lowercase() })
    }
}
/// Only this project's own release files.
fn releases() -> String { format!("{}/{}/releases/download/", site(), info::UPDATE_REPO) }
fn site() -> String {
    #[cfg(debug_assertions)]
    if let Ok(s) = std::env::var("RUNE_UPDATE_SITE") { return s; }
    "https://github.com".into()
}
/// Where a tag's own files are read.
fn signed(tag: &str) -> Option<[String; 2]> {
    if tag.is_empty() || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')) || tag.contains("..") { return None; }
    #[allow(unused_mut)]
    let mut site = String::from("https://raw.githubusercontent.com");
    #[cfg(debug_assertions)]
    if let Ok(s) = std::env::var("RUNE_UPDATE_SITE") { site = s; }
    Some([MANIFEST, SIGNATURE].map(|n| format!("{site}/{}/{tag}/release/out/{n}", info::UPDATE_REPO)))
}
fn api() -> String {
    #[cfg(debug_assertions)]
    if let Ok(s) = std::env::var("RUNE_UPDATE_SITE") { return s; }
    "https://api.github.com".into()
}
impl Kept {
    fn file() -> PathBuf { paths::local().join("update.json") }
    fn read() -> Kept { std::fs::read(Kept::file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    fn write(&self) {
        let _ = std::fs::create_dir_all(paths::local());
        if let Ok(t) = serde_json::to_vec(self) { let _ = std::fs::write(Kept::file(), t); }
    }
}
fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

/// Time for the daily look (the setting is the caller's: `general.checkUpdates`). A clock set back never stops the looks.
pub fn due() -> bool { let (last, now) = (Kept::read().looked, now()); now < last || now - last >= DAY }
/// What the last look found, if it is still newer than this Rune.
pub fn known() -> Option<Update> { Kept::read().found?.update(info::VERSION) }

pub use rune_core::info::newer;

/// The addresses of a newer release's manifest and signature; None: not newer, or a release without its installer.
fn read_release(v: &Value, current: &str) -> Option<[String; 2]> {
    let version = v["tag_name"].as_str()?;
    if v["draft"] == true || v["prerelease"] == true || !newer(version, current) { return None; }
    let assets = v["assets"].as_array()?;
    let setup = assets.iter().find(|a| a["name"].as_str() == Some(INSTALLER))?;
    setup["browser_download_url"].as_str().filter(|u| { let r = releases(); u.get(..r.len()).is_some_and(|b| b.eq_ignore_ascii_case(&r)) && !u.contains("..") })?;
    signed(version)
}
fn is_sha(s: &str) -> bool { s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) }

/// Looks now ("Check now", or the daily look when `due`). None: this is the newest.
pub fn check() -> Job<Option<Update>> {
    Job::start("update look", |job| {
        let mut kept = Kept::read();
        let ask = http::get(&format!("{}/repos/{}/releases/latest", api(), info::UPDATE_REPO)).cancel(job.switch())
            .header("Accept", "application/vnd.github+json").header("X-GitHub-Api-Version", "2022-11-28");
        let answer = if kept.etag.is_empty() { ask } else { ask.header("If-None-Match", &kept.etag) }.send()?;
        match answer.status {
            304 => {}
            // No release yet.
            404 => (kept.found, kept.etag) = (None, String::new()),
            _ => {
                let answer = answer.ok()?;
                let etag = answer.header("etag").unwrap_or("").to_string();
                kept.found = match read_release(&answer.json(4 << 20)?, info::VERSION) {
                    None => None,
                    Some([manifest, signature]) => {
                        let get = |u: &str| -> Result<String> { Ok(http::get(u).cancel(job.switch()).send()?.ok()?.text(1 << 20)?) };
                        let mut f = Found { version: String::new(), manifest: get(&manifest)?, signature: get(&signature)? };
                        // Not from this project, whatever the page says: it is not shown at all.
                        match f.update(info::VERSION) {
                            Some(u) => { f.version = u.version; Some(f) }
                            None => { rune_core::warn!("update: a release without the project's signature is left alone"); None }
                        }
                    }
                };
                kept.etag = etag;
            }
        }
        kept.looked = now();
        // What the user closed meanwhile stays closed.
        let since = Kept::read();
        kept.dismissed = since.dismissed;
        kept.write();
        Ok(kept.found.and_then(|f| f.update(info::VERSION)))
    })
}

/// A verified installer on this PC.
#[derive(Clone, Debug, PartialEq)]
pub struct Ready { pub version: String, path: PathBuf, sha256: String }

fn folder() -> PathBuf { paths::local().join("updates") }
/// Downloads the installer and checks its size and SHA-256; one already there and right is used as it is.
pub fn download(update: &Update) -> Job<Ready> {
    let u = update.clone();
    Job::start("update download", move |job| {
        let sha256 = u.sha256.clone();
        let dir = folder();
        let path = installer(&u.version);
        // Installers of versions gone by.
        if let Ok(all) = std::fs::read_dir(&dir) { for f in all.flatten() { if !f.path().to_string_lossy().starts_with(&*path.to_string_lossy()) { let _ = std::fs::remove_file(f.path()); } } }
        if !matches(&path, &sha256) {
            let mut d = Download::new(&u.url, &path);
            (d.size, d.sha256, d.most, d.cancel) = (Some(u.size), Some(sha256.clone()), 1 << 30, job.switch().clone());
            d.run(|here, all| job.at(here as f64 / all.unwrap_or(u.size).max(1) as f64)).map_err(|e| if e.is_cancelled() { ShareError::cancelled() } else { ShareError::new("update.failed", e) })?;
        }
        Ok(Ready { version: u.version, path, sha256 })
    })
}
/// The daily look without a window.
pub fn look() { if due() && let Err(e) = check().wait() { rune_core::warn!("update: {e:?}"); } }
fn installer(version: &str) -> PathBuf {
    let name: String = version.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')).collect();
    folder().join(format!("Rune-Setup-{name}.exe"))
}
fn digest(from: &mut impl std::io::Read) -> std::io::Result<String> {
    let mut sum = rune_win::hash::Sha256::new().map_err(std::io::Error::other)?;
    let mut b = vec![0; 1 << 16];
    loop { match from.read(&mut b)? { 0 => break, n => sum.update(&b[..n]) } }
    sum.finish().map(|d| rune_win::hash::hex(&d)).map_err(std::io::Error::other)
}
fn matches(path: &Path, sha256: &str) -> bool { std::fs::File::open(path).and_then(|mut f| digest(&mut f)).is_ok_and(|d| d == sha256) }

/// Why an update waits, as its text key; None: it can go in now.
pub fn waits(engine: Option<&ipc::Status>, window_busy: bool) -> Option<&'static str> {
    if engine.is_some_and(|s| s.recording) { Some("update.waiting") } else if window_busy { Some("update.waitingWindow") } else { None }
}
/// Runs the installer silently: the user asked for it. It asks the engine itself and refuses during a recording ("update.waiting"). The
/// file is verified once more and held so that nothing can change it before it starts. Then close the program: the installer
/// replaces both and starts Rune again.
pub fn install(ready: &Ready, window_busy: bool) -> Result<()> {
    let engine = match rune_win::pipe::ask(&ipc::Request::Status) { Some(ipc::Reply::Status(s)) => Some(*s), _ => None };
    // A recorder that runs but does not say what it does may be recording.
    if engine.is_none() && rune_win::is_held(info::ENGINE_MUTEX) { return Err(ShareError::new("update.waiting", "the recorder does not answer")); }
    if let Some(why) = waits(engine.as_ref(), window_busy) { return Err(ShareError::new(why, "")); }
    use std::os::windows::fs::OpenOptionsExt;
    // Others may read it (FILE_SHARE_READ), not write or replace it.
    let mut held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&ready.path).map_err(|e| ShareError::new("update.failed", e))?;
    if digest(&mut held).map_err(|e| ShareError::new("update.failed", e))? != ready.sha256 {
        drop(held);
        let _ = std::fs::remove_file(&ready.path);
        return Err(ShareError::new("update.failed", "the installer changed"));
    }
    rune_core::info!("update: installing {}", ready.version);
    std::process::Command::new(&ready.path).args(["/S", "/OPEN"]).current_dir(folder()).spawn().map(|_| ()).map_err(|e| ShareError::new("update.failed", e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn versions() {
        assert!(newer("v2.10.0", "2.9.1") && newer("2.0.1", "2.0") && newer("2.1.0", "2.1.0-beta"));
        assert!(!newer("2.0.0", "2.0.0") && !newer("2.0", "2.0.0") && !newer("junk", "1.0") && !newer("1.2.3.4.5", "1.0") && !newer("2.1.0-beta", "2.1.0"));
    }
    #[test]
    fn a_manifest_is_of_the_version_it_is_told() {
        let f = std::env::temp_dir().join(format!("rune-manifest-{}", std::process::id()));
        std::fs::write(&f, b"setup").unwrap();
        let m: Value = serde_json::from_str(&manifest(&f, "9.8.7", include_str!("../../../release/notes.json")).unwrap()).unwrap();
        let _ = std::fs::remove_file(&f);
        assert!(m["version"] == "9.8.7" && m["product"] == info::NAME && m["size"] == 5);
    }
    #[test]
    fn a_release_is_read() {
        let base = format!("https://github.com/{}/releases/download/v9.0.0/", info::UPDATE_REPO);
        let assets = |base: &str| -> Vec<Value> { vec![json!({ "name": INSTALLER, "browser_download_url": format!("{base}{INSTALLER}") })] };
        let make = |base: &str| json!({ "tag_name": "v9.0.0", "assets": assets(base) });
        assert_eq!(read_release(&make(&base), "2.0.0").unwrap(), [MANIFEST, SIGNATURE].map(|n| format!("https://raw.githubusercontent.com/{}/v9.0.0/release/out/{n}", info::UPDATE_REPO)));
        // As GitHub writes the owner's name today: capitals are its own affair.
        assert!(read_release(&make(&base.replace(info::UPDATE_REPO, "y8eui/Rune")), "2.0.0").is_some());
        assert!(read_release(&make(&base), "9.0.0").is_none() && read_release(&make("https://evil.com/"), "2.0.0").is_none(), "another place's file");
        for bad in [Value::Null, json!([]), json!({ "tag_name": 3 }), json!({ "tag_name": "v9.0.0", "assets": [{ "name": "Rune-Setup.exe" }] }), json!({ "tag_name": "v9.0.0/../../x", "assets": assets(&base) })] { assert!(read_release(&bad, "2.0.0").is_none()); }
    }
    #[test]
    fn only_a_signed_word_counts() {
        let (key, thief) = (minisign::KeyPair::generate_unencrypted_keypair().unwrap(), minisign::KeyPair::generate_unencrypted_keypair().unwrap());
        // SAFETY: the one test here that reads or sets it.
        unsafe { std::env::set_var("RUNE_UPDATE_KEYS", key.pk.to_base64()); }
        let sign = |k: &minisign::KeyPair, m: &str| minisign::sign(None, &k.sk, m.as_bytes(), None, None).unwrap().to_string();
        let word = |product: &str, version: &str| json!({ "product": product, "version": version, "size": 10, "sha256": "ab".repeat(32), "notes": { "en": [{ "title": "New", "icon": "sparkle", "lines": ["One", "Two"] }] } }).to_string();
        let good = word("Rune", "9.0.0");
        let of = |m: &str, s: String| Found { version: String::new(), manifest: m.into(), signature: s }.update("2.0.0");
        let u = of(&good, sign(&key, &good)).unwrap();
        assert_eq!((u.version.as_str(), u.url.clone(), u.summary()), ("9.0.0", format!("https://github.com/{}/releases/download/v9.0.0/{INSTALLER}", info::UPDATE_REPO), vec!["One".to_string()]));
        assert!(of(&good, sign(&thief, &good)).is_none(), "another's key");
        assert!(of(&good.replace("abab", "cdcd"), sign(&key, &good)).is_none(), "changed after it was signed");
        assert!(of(&good, String::new()).is_none() && of(&good, "junk".into()).is_none(), "not signed");
        for (p, v) in [("Rune", "1.9.0"), ("Rune", "2.0.0"), ("Other", "9.0.0")] { let m = word(p, v); assert!(of(&m, sign(&key, &m)).is_none(), "{p} {v}"); }
    }
    #[test]
    fn this_versions_own_notes_are_whole() {
        for l in ["ar", "en"] { let n = Notes::own(); let p = &n.0[l]; assert!(!p.is_empty() && p.iter().all(|p| !p.title.is_empty() && !p.icon.is_empty() && !p.lines.is_empty()), "{l}"); }
        assert_eq!(KEYS.lines().filter(|k| minisign_verify::PublicKey::from_base64(k).is_ok()).count(), 2, "the one in use and the one kept aside");
    }
    #[test]
    fn never_during_a_recording() {
        let s = ipc::Status { recording: true, ..Default::default() };
        assert_eq!(waits(Some(&s), false), Some("update.waiting"));
        assert_eq!(waits(None, true), Some("update.waitingWindow"));
        assert_eq!(waits(Some(&Default::default()), false), None);
    }
    #[test]
    fn a_changed_installer_never_runs() {
        let p = std::env::temp_dir().join("rune-fake-setup.exe");
        std::fs::write(&p, b"other").unwrap();
        let r = install(&Ready { version: "9".into(), path: p.clone(), sha256: "00".repeat(32) }, false);
        assert_eq!(r.unwrap_err().key, "update.failed");
        assert!(!p.exists());
        // A recorder that runs but does not answer may be recording: nothing is even looked at.
        std::fs::write(&p, b"other").unwrap();
        let engine = rune_win::OnlyOne::take(info::ENGINE_MUTEX).unwrap();
        let r = install(&Ready { version: "9".into(), path: p.clone(), sha256: "00".repeat(32) }, false);
        assert!(r.unwrap_err().key == "update.waiting" && p.exists());
        drop(engine);
        std::fs::remove_file(p).unwrap();
    }
}
