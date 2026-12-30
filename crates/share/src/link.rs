//! A temporary link to paste in Discord: the clip goes to Streamable as a guest's (no account; kept two days, 10 minutes and 250 MB
//! at most), and the links made from this PC, so that a clip's live one is offered again.
use crate::job::{Job, Result, ShareError};
use crate::sites::{self, Post, accounts};
use rune_core::paths;
use rune_core::settings::SharePlatform::Streamable;
use rune_win::http::{self, Body};
use rune_win::hash;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long a guest's link works, in seconds.
pub const LIFE: u64 = 2 * 24 * 3600;
const KEPT: usize = 200;

/// Uploads a file (already within Streamable's limits: `prepare`) and gives its link. Progress is the upload's.
///
/// The site's own upload is spoken to directly; when it does not answer as expected, the same is done through its page (`sites`), which
/// needs the WebView2 runtime.
pub fn upload(file: &Path) -> Job<String> {
    let file = file.to_path_buf();
    Job::start("link", move |job| {
        job.say("share.pub.uploading");
        match direct(job, &file) {
            Err(e) if !e.is_cancelled() && e.key != "share.err.offline" && e.key != "share.err.gone" => {
                rune_core::info!("link: through the page instead: {e}");
                job.at(0.0);
                page(job, file)
            }
            r => r,
        }
    })
}

/// The bytes go to Streamable's storage with the form it hands out, then its own public status says whether they arrived.
fn direct(job: &Job<String>, file: &Path) -> Result<String> {
    let odd = |what: &str| ShareError::new("share.phone.linkFailed", what);
    let size = std::fs::metadata(file)?.len();
    let cancel = job.switch();
    let start = http::get(&format!("https://api-f.streamable.com/api/v1/uploads/shortcode?size={size}&version=unknown")).cancel(cancel).send()?.ok()?.json(1 << 20)?;
    let up = Upload::read(&start).ok_or_else(|| odd("another kind of answer"))?;
    let mut form = Body::form();
    for (n, v) in &up.fields { form = form.field(n, v); }
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let body = form.file_field("file", file, &name, "video/mp4")?.done();
    http::post(&up.url, body).cancel(cancel).timeout(Duration::from_secs(90)).on_sent(|sent, all| job.at(sent as f64 / all.max(1) as f64 * 0.98)).send()?.ok()?;
    http::post(&format!("https://api-f.streamable.com/api/v1/transcode/{}", up.code), Body::json(&up.options)).cancel(cancel).send()?.ok()?;
    // The documented status of any video: 0 uploading, 1 processing, 2 ready, 3 failed. A link counts only from 1 on.
    for _ in 0..20 {
        let answer = http::get(&format!("https://api.streamable.com/videos/{}", up.code)).cancel(cancel).send()?;
        if answer.status == 200 { match answer.json(1 << 20)?["status"].as_i64() { Some(1 | 2) => return Ok(format!("https://streamable.com/{}", up.code)), Some(3) => return Err(odd("it could not read the clip")), _ => {} } }
        if !cancel.sleep(Duration::from_secs(1)) { return Err(ShareError::cancelled()); }
    }
    Err(odd("the upload did not arrive"))
}
struct Upload { code: String, url: String, fields: Vec<(String, String)>, options: Value }
impl Upload {
    fn read(v: &Value) -> Option<Upload> {
        let code = v["shortcode"].as_str().filter(|c| (4..=16).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphanumeric()))?.to_string();
        // The clip goes to Streamable or its storage at Amazon only.
        let url = v["url"].as_str().filter(|u| accounts::https_parts(u).is_some_and(|(h, _)| h.ends_with(".amazonaws.com") || h == "streamable.com" || h.ends_with(".streamable.com")))?.to_string();
        let fields = v["fields"].as_object()?.iter().filter_map(|(n, v)| Some((n.clone(), v.as_str().map(String::from).or_else(|| v.as_i64().map(|n| n.to_string()))?))).collect::<Vec<_>>();
        let options = v.get("transcoder_options").filter(|o| o.is_object())?.clone();
        (!fields.is_empty()).then_some(Upload { code, url, fields, options })
    }
}

fn page(job: &Job<String>, file: PathBuf) -> Result<String> {
    let post = sites::publish(Post { site: Streamable, file, caption: String::new() });
    let p = post.clone();
    let _stop = job.switch().on_cancel(move || p.cancel());
    let out = post.wait()?;
    match out.address {
        Some(a) if out.posted => Ok(a),
        _ => { sites::close(Streamable); Err(ShareError::new("share.phone.linkFailed", out.step.unwrap_or("no link"))) }
    }
}

// ---------------------------------------------------------------- the links made before

/// A link made for a cut of a clip. The clip by a key: its path is never kept (a folder can carry a name).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    clip: String,
    pub start: f64,
    pub end: f64,
    pub url: String,
    /// When it stops working (seconds since 1970).
    pub expires: u64,
}
fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }
fn file() -> PathBuf { paths::local().join("share-links.json") }
fn key(clip: &Path) -> String {
    let full = std::path::absolute(clip).unwrap_or_else(|_| clip.into());
    hash::sha256(full.to_string_lossy().to_uppercase().as_bytes()).map(|h| hash::hex(&h)).unwrap_or_default()
}
fn parse(json: &str, now: u64) -> Vec<Link> {
    let all: Vec<Value> = serde_json::from_str(json).unwrap_or_default();
    all.into_iter().filter_map(|v| serde_json::from_value::<Link>(v).ok())
        .filter(|l| l.clip.len() == 64 && l.expires > now && accounts::post_address(Streamable, &l.url).is_some()).collect()
}
fn add(mut all: Vec<Link>, link: Link) -> Vec<Link> {
    all.retain(|l| !(l.clip == link.clip && (l.start - link.start).abs() < 0.05 && (l.end - link.end).abs() < 0.05));
    all.insert(0, link);
    all.truncate(KEPT);
    all
}
fn latest(all: Vec<Link>, clip: &str) -> Option<Link> { all.into_iter().filter(|l| l.clip == clip).max_by_key(|l| l.expires) }

/// The clip's newest link that still works.
pub fn of(clip: &Path) -> Option<Link> { latest(parse(&std::fs::read_to_string(file()).ok()?, now()), &key(clip)) }
/// Keeps the link made for a cut of the clip.
pub fn remember(clip: &Path, start: f64, end: f64, url: &str) -> Link {
    let link = Link { clip: key(clip), start, end, url: url.into(), expires: now() + LIFE };
    let all = add(parse(&std::fs::read_to_string(file()).unwrap_or_default(), now()), link.clone());
    let _ = std::fs::create_dir_all(paths::local());
    if let Ok(t) = serde_json::to_string(&all) { let _ = std::fs::write(file(), t); }
    link
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const CLIP: &str = r"D:\Sam\Clips\ELDEN RING 2026-10-12 21-04-55.mp4";
    fn link(clip: &str, start: f64, url: &str, left: u64) -> Link { Link { clip: key(Path::new(clip)), start, end: start + 30.0, url: format!("https://streamable.com/{url}"), expires: 1000 + left } }

    #[test]
    fn links_are_kept_without_the_clips_path() {
        let l = link(CLIP, 270.0, "abc123", 60);
        let t = serde_json::to_string(&[&l]).unwrap();
        assert!(!["Sam", "Clips", "ELDEN"].iter().any(|w| t.contains(w)));
        assert_eq!(parse(&t, 1000), std::slice::from_ref(&l));
        assert_eq!(l.clip, key(Path::new(&CLIP.to_lowercase())), "any case is the same clip");
        assert!(parse(&t, 2000).is_empty(), "expired");
        let mut evil = l.clone();
        evil.url = "https://evil.com/streamable.com/x".into();
        assert!(parse(&serde_json::to_string(&[evil]).unwrap(), 1000).is_empty());
        assert!(parse("{ not json", 0).is_empty() && parse("null", 0).is_empty());
        assert_eq!(parse(&format!("[3,{}]", &t[1..t.len() - 1]), 1000).len(), 1, "one broken entry loses only itself");
    }
    #[test]
    fn the_newest_is_offered_and_the_list_stays_short() {
        let all = vec![link(CLIP, 0.0, "old1", 10), link(CLIP, 60.0, "new2", 40), link(r"D:\o.mp4", 0.0, "oth3", 47)];
        assert_eq!(latest(all.clone(), &key(Path::new(CLIP))).unwrap().url, "https://streamable.com/new2");
        let all = add(all, link(CLIP, 0.0, "again4", 48));
        assert_eq!(all.iter().map(|l| &l.url[23..]).collect::<Vec<_>>(), ["again4", "new2", "oth3"]);
        let many = (0..250).fold(vec![], |v, i| add(v, link(CLIP, i as f64 * 30.0, "x123", 9)));
        assert_eq!((many.len(), many[0].start), (KEPT, 249.0 * 30.0));
    }
    #[test]
    fn an_upload_goes_only_where_it_should() {
        let v = json!({ "shortcode": "abc123", "url": "https://streamables-upload.s3.amazonaws.com/", "fields": { "key": "upload/abc123", "n": 201 }, "transcoder_options": { "url": "x" } });
        let u = Upload::read(&v).unwrap();
        assert_eq!((u.code.as_str(), u.fields.len()), ("abc123", 2));
        for (field, bad) in [("url", json!("https://evil.com/")), ("url", json!("https://amazonaws.com.evil.com/")), ("shortcode", json!("../x")), ("fields", json!(3)), ("transcoder_options", Value::Null)] {
            let mut w = v.clone();
            w[field] = bad;
            assert!(Upload::read(&w).is_none(), "{field}");
        }
        assert!(Upload::read(&Value::Null).is_none());
    }
}
