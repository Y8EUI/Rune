//! Every name Rune registers with Windows, in one place.
pub const NAME: &str = "Rune";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The engine's one-at-a-time lock (a named mutex) and the window's.
pub const ENGINE_MUTEX: &str = r"Local\RuneRecorder.Engine";
pub const UI_MUTEX: &str = r"Local\RuneRecorder.Ui";
/// Recorders on the same keys: the original Kairos, and this program under its first name.
pub const FORERUNNERS: [&str; 2] = [r"Local\Kairos.Engine", r"Local\KairosRust.Engine"];
/// The run value in HKCU\...\Run.
pub const RUN_VALUE: &str = "Rune";
/// Programs, side by side in the install folder.
pub const ENGINE_EXE: &str = "RuneRecorder.exe";
pub const UI_EXE: &str = "RuneStudio.exe";
/// Where updates come from (owner/name on GitHub).
pub const UPDATE_REPO: &str = "Y8EUI/Rune";
/// Where people help each other, and where they can thank us.
pub const DISCORD_URL: &str = "https://discord.gg/ELE";
pub const SUPPORT_URL: &str = "https://creators.sa/rir0";
pub const ACCOUNTS_URL: &str = "https://linktr.ee/serverELE";
pub const PROJECT_URL: &str = "https://github.com/Y8EUI/Rune";

/// The engine's pipe in this Windows session (RUNE_PIPE: a test run's own).
pub fn pipe_name(session: u32) -> String {
    match std::env::var("RUNE_PIPE") {
        Ok(p) if !p.is_empty() => format!(r"\\.\pipe\{p}"),
        _ => format!(r"\\.\pipe\RuneRecorder.{session}"),
    }
}

/// Is `a` a later version than `b`? "v2.10.0" after "2.9"; a pre-release ("2.1.0-beta") before its own release.
pub fn newer(a: &str, b: &str) -> bool {
    fn parts(v: &str) -> Option<([u64; 4], bool)> {
        let v = v.trim().trim_start_matches(['v', 'V']).split('+').next()?;
        let (nums, pre) = v.split_once('-').map_or((v, false), |x| (x.0, true));
        let mut out = [0; 4];
        for (i, n) in nums.split('.').enumerate() { *out.get_mut(i)? = n.parse().ok()?; }
        Some((out, !pre))
    }
    matches!((parts(a), parts(b)), (Some(a), Some(b)) if a > b)
}
