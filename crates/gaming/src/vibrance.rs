//! Earlier versions raised a screen's colours while a game was in front, and noted the screen's own level until it was back. Rune
//! does so no more: a note a crash left is still put right, once.
mod amd;
mod nvidia;

use rune_core::{info, paths};
use std::path::{Path, PathBuf};

/// A screen's most, as its driver gives it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level { pub most: i32 }
/// The drivers' colour setting of each screen, by its device ("\\.\DISPLAY1").
trait Screens {
    /// None: the screen has none.
    fn read(&mut self, device: &str) -> Option<Level>;
    fn write(&mut self, device: &str, level: i32) -> bool;
}
struct Drivers(Option<nvidia::Nvidia>, Option<amd::Amd>);
impl Screens for Drivers {
    fn read(&mut self, device: &str) -> Option<Level> { self.0.as_mut().and_then(|n| n.read(device)).or_else(|| self.1.as_mut()?.read(device)) }
    fn write(&mut self, device: &str, level: i32) -> bool { self.0.as_mut().is_some_and(|n| n.write(device, level)) || self.1.as_mut().is_some_and(|a| a.write(device, level)) }
}

fn note() -> PathBuf { paths::local().join("colours-restore.txt") }
/// Whether an earlier version left a screen in a game's colours.
pub fn left() -> bool { note().exists() }
/// Gives each such screen its own level back. The drivers' libraries are loaded only here.
pub fn restore() { if left() { put_back(&note(), &mut Drivers(nvidia::Nvidia::load(), amd::Amd::load())); } }
/// One "device|level" a line.
fn put_back(note: &Path, screens: &mut impl Screens) {
    let Ok(text) = std::fs::read_to_string(note) else { return };
    for (device, level) in text.lines().filter_map(|l| l.split_once('|')).filter_map(|(d, l)| Some((d, l.trim().parse::<i32>().ok()?))) {
        let back = screens.read(device).is_some_and(|l| level <= l.most) && screens.write(device, level);
        info!("game colours: {device} given its own level back: {back}");
    }
    let _ = std::fs::remove_file(note);
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake(Vec<(String, i32)>);
    impl Screens for Fake {
        fn read(&mut self, device: &str) -> Option<Level> { self.0.iter().any(|s| s.0 == device).then_some(Level { most: 63 }) }
        fn write(&mut self, device: &str, level: i32) -> bool { self.0.iter_mut().find(|s| s.0 == device).map(|s| s.1 = level).is_some() }
    }
    #[test]
    fn a_note_gives_each_screen_its_own_level_back_once() {
        let note = crate::util::temp("colours").join("note.txt");
        std::fs::write(&note, "A|10\r\nB|99\r\ngone|1\r\nnonsense\r\n").unwrap();
        let mut s = Fake(vec![("A".into(), 63), ("B".into(), 50)]);
        put_back(&note, &mut s);
        assert_eq!((s.0[0].1, s.0[1].1, note.exists()), (10, 50, false), "a level the driver does not have is never written");
        s.0[0].1 = 40;
        put_back(&note, &mut s);
        assert_eq!(s.0[0].1, 40);
    }
}
