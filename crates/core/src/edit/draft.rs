//! Drafts: an edit kept by itself while it is made, so closing Rune (or a crash) does not lose it. One small JSON file a
//! clip, named by a hash of the clip's path, length and time of change.
use super::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The items one by one: one of a kind this Rune does not know (a draft from a newer one) is left out, the rest are read.
pub(super) mod items {
    use super::*;
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(all: &[Arc<Item>], s: S) -> Result<S::Ok, S::Error> { s.collect_seq(all.iter().map(|i| &**i)) }
    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<Vec<Arc<Item>>, D::Error> {
        let all = Vec::<serde_json::Value>::deserialize(d)?;
        Ok(all.into_iter().filter_map(|v| serde_json::from_value(v).ok().map(Arc::new)).collect())
    }
}

#[derive(serde::Serialize)]
struct Written<'a> { v: u32, project: &'a Project, #[serde(skip_serializing_if = "Option::is_none")] made: Option<&'a str> }
#[derive(serde::Deserialize)]
struct Read { v: u32, project: Project, #[serde(default)] made: Option<String> }
/// One of the edits that are kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub clip: PathBuf,
    /// When it was last changed, in milliseconds since 1970.
    pub time: i64,
    pub did: Vec<(Did, u32)>,
    /// The finished file it was last saved as; None: not since it was changed.
    pub made: Option<PathBuf>,
}

pub struct Drafts { pub folder: PathBuf }
impl Drafts {
    const VERSION: u32 = 1;
    /// How many are kept, the newest.
    const KEPT: usize = 200;
    const ASIDE: &str = "aside";
    pub fn new(folder: impl Into<PathBuf>) -> Drafts { Drafts { folder: folder.into() } }
    /// %LocalAppData%\RuneRecorder\Drafts.
    pub fn standard() -> Drafts { Drafts::new(crate::paths::local().join("Drafts")) }

    fn path(&self, clip: &Path) -> Option<PathBuf> { self.path_as(clip, clip) }
    /// The draft of a clip called `clip`, its length and time of change read from `file`.
    fn path_as(&self, clip: &Path, file: &Path) -> Option<PathBuf> {
        let m = std::fs::metadata(file).ok()?;
        let changed = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
        let key = format!("{}|{}|{changed}", clip.to_string_lossy().to_lowercase(), m.len());
        // FNV-1a, twice from different starts: a name, not a secret.
        let hash = |mut h: u64| { for b in key.bytes() { h = (h ^ b as u64).wrapping_mul(0x100000001b3); } h };
        Some(self.folder.join(format!("{:016x}{:016x}.json", hash(0xcbf29ce484222325), hash(0x9e3779b97f4a7c15))))
    }
    /// Where the voice-over takes recorded for a clip's draft are kept; they go when the draft goes.
    pub fn takes(&self, clip: &Path) -> Option<PathBuf> { self.path(clip).map(|p| Self::takes_of(&p)) }
    fn takes_of(draft: &Path) -> PathBuf { draft.parent().unwrap_or(Path::new("")).join("Voice").join(draft.file_stem().unwrap_or_default()) }

    pub fn save(&self, clip: &Path, p: &Project) -> std::io::Result<()> { self.save_made(clip, p, None) }
    /// Writes the draft, whole or not at all, and lets the oldest go. `made`: the finished file that holds all of it.
    pub fn save_made(&self, clip: &Path, p: &Project, made: Option<&Path>) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.folder)?;
        let path = self.path(clip).ok_or(std::io::ErrorKind::NotFound)?;
        let new = path.with_extension("new");
        std::fs::write(&new, serde_json::to_vec(&Written { v: Self::VERSION, project: p, made: made.and_then(|m| m.to_str()) })?)?;
        std::fs::rename(&new, &path)?;
        let mut all: Vec<_> = std::fs::read_dir(&self.folder)?.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
        if all.len() > Self::KEPT {
            all.sort_by(|a, b| b.0.cmp(&a.0));
            for (_, old) in all.drain(Self::KEPT..).filter(|o| o.1 != path) { Self::remove(&old); }
        }
        Ok(())
    }
    /// The clip's draft; one that is damaged, of another version or for a clip of another length is removed.
    pub fn load(&self, clip: &Path, seconds: f64) -> Option<Project> {
        let path = self.path(clip)?;
        let text = std::fs::read(&path).ok()?; // held a moment by another program: kept for the next time
        let read = serde_json::from_slice::<Read>(&text).ok().filter(|d| d.v == Self::VERSION).and_then(|d| d.project.checked());
        let fits = |p: &Project| p.sources.first().is_some_and(|s| (s.seconds - seconds).abs() <= 0.05);
        let Some(mut p) = read.filter(fits) else { Self::remove(&path); return None };
        // A clip renamed keeps its draft; the draft follows the name.
        p.sources[0].file = clip.to_string_lossy().into_owned();
        Some(p)
    }
    /// Every edit whose clip is there as it was, the newest first.
    pub fn all(&self) -> Vec<Kept> {
        let Ok(files) = std::fs::read_dir(&self.folder) else { return vec![] };
        let mut all: Vec<Kept> = files.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).filter_map(|path| {
            let time = std::fs::metadata(&path).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
            let d = serde_json::from_slice::<Read>(&std::fs::read(&path).ok()?).ok().filter(|d| d.v == Self::VERSION)?;
            let p = d.project.checked()?;
            let clip = PathBuf::from(&p.sources.first()?.file);
            // Named by what its clip was: another file there by now is another clip.
            (self.path(&clip)? == path).then(|| Kept { clip, time, did: p.did(), made: d.made.map(PathBuf::from) })
        }).collect();
        all.sort_by_key(|k| std::cmp::Reverse(k.time));
        all
    }
    pub fn delete(&self, clip: &Path) { if let Some(p) = self.path(clip) { Self::remove(&p); } }
    /// Takes an edit out of the list; the clip itself is not touched. It can come back (`back`) until `clear`.
    pub fn put_aside(&self, clip: &Path) -> std::io::Result<PathBuf> {
        let path = self.path(clip).ok_or(std::io::ErrorKind::NotFound)?;
        let aside = path.with_extension(Self::ASIDE);
        std::fs::rename(&path, &aside)?;
        Ok(aside)
    }
    /// The edit that was put aside is there again, as it was; not when its clip was edited anew meanwhile.
    pub fn back(aside: &Path) -> bool { let path = aside.with_extension("json"); !path.exists() && std::fs::rename(aside, path).is_ok() }
    /// What was put aside goes for good, its voice-over with it, but for `but`.
    pub fn clear(&self, but: Option<&Path>) {
        for f in std::fs::read_dir(&self.folder).into_iter().flatten().flatten().map(|e| e.path()) {
            if f.extension().is_none_or(|x| x != Self::ASIDE) || Some(f.as_path()) == but { continue; }
            // A newer edit of the same clip keeps its takes in the same place.
            if f.with_extension("json").exists() { let _ = std::fs::remove_file(&f); } else { Self::remove(&f); }
        }
    }
    /// The draft's own file as the clip is now: to `remove` it once the clip was replaced and leads to another.
    pub fn file(&self, clip: &Path) -> Option<PathBuf> { self.path(clip) }
    pub fn remove(path: &Path) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_dir_all(Self::takes_of(path));
    }
    /// The clip was renamed: its draft and takes follow it, the draft's takes pointing at their new place.
    pub fn renamed(&self, from: &Path, to: &Path) {
        let (Some(was), Some(now)) = (self.path_as(from, to), self.path(to)) else { return };
        if was == now { return; }
        let (old, new) = (Self::takes_of(&was), Self::takes_of(&now));
        let _ = std::fs::rename(&old, &new);
        let Some(mut d) = std::fs::read(&was).ok().and_then(|t| serde_json::from_slice::<Read>(&t).ok()) else { return };
        let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
        for s in d.project.sources.iter_mut().filter(|s| s.file.eq_ignore_ascii_case(&from)) { s.file = to.to_string(); }
        for item in &mut d.project.items {
            let Some(s) = item.sound() else { continue };
            let file = if s.kind == SoundKind::Voice && Path::new(&s.file).parent() == Some(&old) { new.join(Path::new(&s.file).file_name().unwrap_or_default()).to_string_lossy().into_owned() }
                else if s.file.eq_ignore_ascii_case(&from) { to.to_string() } else { continue };
            if let What::Sound(s) = &mut Arc::make_mut(item).what { s.file = file; }
        }
        if serde_json::to_vec(&Written { v: d.v, project: &d.project, made: d.made.as_deref() }).is_ok_and(|t| std::fs::write(&now, t).is_ok()) { let _ = std::fs::remove_file(&was); }
    }
}
