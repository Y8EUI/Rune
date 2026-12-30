//! One small log file per program, kept to two files of 1 MB. Cheap: nothing is formatted unless it is written.
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

struct Sink { file: File, size: u64, path: std::path::PathBuf }
static SINK: Mutex<Option<Sink>> = Mutex::new(None);
const MAX: u64 = 1 << 20;

/// Opens `<logs>\<name>.log`; without it, logging goes nowhere (stderr in debug builds).
pub fn init(name: &str) {
    let dir = crate::paths::logs();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("{name}.log"));
    if let Ok(file) = OpenOptions::new().create(true).append(true).open(&path) {
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        *SINK.lock().unwrap() = Some(Sink { file, size, path });
    }
    std::panic::set_hook(Box::new(|p| write("PANIC", &p.to_string())));
}

pub fn write(level: &str, message: &str) {
    if cfg!(debug_assertions) { eprintln!("{level} {message}"); }
    let mut guard = match SINK.lock() { Ok(g) => g, Err(e) => e.into_inner() };
    let Some(sink) = guard.as_mut() else { return };
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) as u64;
    let line = format!("{} {level} {message}\n", stamp(ms));
    if sink.size + line.len() as u64 > MAX {
        let old = sink.path.with_extension("old.log");
        let _ = std::fs::remove_file(&old);
        let _ = std::fs::rename(&sink.path, &old);
        if let Ok(f) = OpenOptions::new().create(true).append(true).open(&sink.path) { sink.file = f; sink.size = 0; }
    }
    if sink.file.write_all(line.as_bytes()).is_ok() { sink.size += line.len() as u64; }
}

/// "2026-12-29 17:35:02.123" (UTC).
pub fn stamp(ms: u64) -> String {
    let (y, m, d) = civil((ms / 86_400_000) as i64);
    let s = ms / 1000 % 86_400;
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}.{:03}", s / 3600, s / 60 % 60, s % 60, ms % 1000)
}

/// Year, month, day of a day number since 1970-01-01.
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

#[macro_export]
macro_rules! info { ($($a:tt)*) => { $crate::log::write("INFO", &format!($($a)*)) } }
#[macro_export]
macro_rules! warn { ($($a:tt)*) => { $crate::log::write("WARN", &format!($($a)*)) } }
