//! One game's achievements as the installed Steam itself knows them: its own client library loaded in this process and connected
//! as the game. It only reads: nothing is unlocked, locked or stored. Nothing is shipped and the game is never touched. One app per process.
use super::{ACTIVE, KEY};
use rune_win::{reg, wide};
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::core::{PCSTR, PCWSTR, s};

/// What the helper reads (a fake in the tests). Nothing here changes anything at Steam.
pub trait Source {
    /// Asks Steam for the user's stats; `callbacks` says when they came.
    fn request_stats(&self);
    /// Asks Steam for every achievement's share of players.
    fn request_shares(&self) -> u64;
    fn done(&self, call: u64) -> bool;
    /// Empties Steam's queue for this process; true when the user's stats came.
    fn callbacks(&self) -> bool;
    fn names(&self) -> Vec<String>;
    /// None: Steam does not know yet; else its unlock time (0: not said) when it is unlocked.
    fn achieved(&self, api: &str) -> Option<Option<u32>>;
    fn percent(&self, api: &str) -> Option<f32>;
    /// Width, height and RGBA pixels; None while Steam fetches it.
    fn icon(&self, api: &str) -> Option<(u32, u32, Vec<u8>)>;
}

/// Places in STEAMUSERSTATS_INTERFACE_VERSION013's table ; only those that read.
mod at {
    pub const UNLOCK_TIME: usize = 8;
    pub const ICON: usize = 10;
    pub const COUNT: usize = 13;
    pub const NAME: usize = 14;
    pub const REQUEST_USER: usize = 15;
    pub const REQUEST_GLOBAL: usize = 33;
    pub const PERCENT: usize = 36;
}

type Object = *mut c_void;
/// Calls an object's method by its place in the table.
macro_rules! call { ($o:expr, $i:expr, ($($t:ty),*) -> $r:ty $(, $a:expr)*) => {{
    let o: Object = $o;
    let f: unsafe extern "system" fn(Object $(, $t)*) -> $r = std::mem::transmute(*(*(o as *const *const *const c_void)).add($i));
    f(o $(, $a)*)
}} }

#[repr(C)]
struct Message { user: i32, id: i32, param: *const u8, size: i32 }
const STATS_RECEIVED: i32 = 1101;

pub struct Client {
    client: Object, stats: Object, utils: Object, pipe: i32, user: i32, id: u64,
    next: unsafe extern "system" fn(i32, *mut Message, *mut i32) -> u8,
    free: unsafe extern "system" fn(i32) -> u8,
}

fn text(p: *const c_char) -> String { if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() } }
fn c(s: &str) -> CString { CString::new(s).unwrap_or_default() }

impl Client {
    /// Connects to the running Steam as `app`; the error says why not, for the log.
    pub fn open(app: u32) -> Result<Client, String> {
        let dll = reg::read_string(HKEY_CURRENT_USER, ACTIVE, "SteamClientDll64").filter(|d| !d.is_empty()).map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(reg::read_string(HKEY_CURRENT_USER, KEY, "SteamPath")?.replace('/', r"\")).join("steamclient64.dll")))
            .filter(|d| d.is_file()).ok_or("Steam is not installed")?;
        let folder = dll.parent().unwrap_or(&dll);
        // SAFETY: the interfaces' layouts are Steam's own, fixed by the version names asked for; the helper has one thread here.
        unsafe {
            std::env::set_var("SteamAppId", app.to_string());
            let _ = SetDllDirectoryW(PCWSTR(wide(format!("{};{}", folder.display(), folder.join("bin").display())).as_ptr()));
            let no = "Steam's client library did not load";
            let lib = LoadLibraryExW(PCWSTR(wide(&dll).as_ptr()), None, LOAD_WITH_ALTERED_SEARCH_PATH).map_err(|_| no)?;
            let find = |name: PCSTR| GetProcAddress(lib, name).ok_or(no);
            let create: unsafe extern "system" fn(*const c_char, *mut i32) -> Object = std::mem::transmute(find(s!("CreateInterface"))?);
            let next = std::mem::transmute::<_, unsafe extern "system" fn(i32, *mut Message, *mut i32) -> u8>(find(s!("Steam_BGetCallback"))?);
            let free = std::mem::transmute::<_, unsafe extern "system" fn(i32) -> u8>(find(s!("Steam_FreeLastCallback"))?);
            let client = create(c"SteamClient018".as_ptr(), std::ptr::null_mut());
            if client.is_null() { return Err("Steam's client interface is missing".into()); }
            let pipe = call!(client, 0, () -> i32);
            if pipe == 0 { return Err("Steam is not running".into()); }
            let user = call!(client, 2, (i32) -> i32, pipe);
            let mut me = Client { client, stats: std::ptr::null_mut(), utils: std::ptr::null_mut(), pipe, user, id: 0, next, free };
            if user != 0 {
                me.utils = call!(client, 9, (i32, *const c_char) -> Object, pipe, c"SteamUtils005".as_ptr());
                me.stats = call!(client, 13, (i32, i32, *const c_char) -> Object, user, pipe, c"STEAMUSERSTATS_INTERFACE_VERSION013".as_ptr());
            }
            let account = super::active_account();
            if user == 0 || me.utils.is_null() || me.stats.is_null() || account == 0 { return Err("Steam has no signed-in user".into()); }
            me.id = 76_561_197_960_265_728 + account as u64;
            let taken = call!(me.utils, 9, () -> u32);
            if taken != app { return Err(format!("Steam took this as app {taken}, not {app}")); }
            Ok(me)
        }
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        unsafe {
            if self.user != 0 { call!(self.client, 4, (i32, i32) -> (), self.pipe, self.user); }
            call!(self.client, 1, (i32) -> u8, self.pipe);
        }
    }
}

// SAFETY (each call below): the objects live as long as `self`, every text ends with a zero, every out-pointer is a local.
impl Source for Client {
    fn request_stats(&self) { unsafe { call!(self.stats, at::REQUEST_USER, (u64) -> u64, self.id); } }
    fn request_shares(&self) -> u64 { unsafe { call!(self.stats, at::REQUEST_GLOBAL, () -> u64) } }
    fn done(&self, call: u64) -> bool {
        let mut failed = 0u8;
        unsafe { call!(self.utils, 11, (u64, *mut u8) -> u8, call, &mut failed) != 0 && failed == 0 }
    }
    fn callbacks(&self) -> bool {
        let mut came = false;
        for _ in 0..256 {
            let (mut m, mut call) = (Message { user: 0, id: 0, param: std::ptr::null(), size: 0 }, 0);
            unsafe {
                if (self.next)(self.pipe, &mut m, &mut call) == 0 { break; }
                came |= m.id == STATS_RECEIVED;
                (self.free)(self.pipe);
            }
        }
        came
    }
    fn names(&self) -> Vec<String> {
        unsafe {
            let n = call!(self.stats, at::COUNT, () -> u32);
            (0..n).map(|i| text(call!(self.stats, at::NAME, (u32) -> *const c_char, i))).filter(|n| !n.is_empty()).collect()
        }
    }
    fn achieved(&self, api: &str) -> Option<Option<u32>> {
        let (n, mut has, mut time) = (c(api), 0u8, 0u32);
        let known = unsafe { call!(self.stats, at::UNLOCK_TIME, (*const c_char, *mut u8, *mut u32) -> u8, n.as_ptr(), &mut has, &mut time) != 0 };
        known.then(|| (has != 0).then_some(time))
    }
    fn percent(&self, api: &str) -> Option<f32> {
        let (n, mut p) = (c(api), 0f32);
        unsafe { call!(self.stats, at::PERCENT, (*const c_char, *mut f32) -> u8, n.as_ptr(), &mut p) != 0 }.then_some(p)
    }
    fn icon(&self, api: &str) -> Option<(u32, u32, Vec<u8>)> {
        let (n, mut w, mut h) = (c(api), 0u32, 0u32);
        unsafe {
            let image = call!(self.stats, at::ICON, (*const c_char) -> i32, n.as_ptr());
            if image == 0 || call!(self.utils, 5, (i32, *mut u32, *mut u32) -> u8, image, &mut w, &mut h) == 0 || !(1..=1024).contains(&w) || !(1..=1024).contains(&h) { return None; }
            let mut rgba = vec![0u8; (w * h * 4) as usize];
            (call!(self.utils, 6, (i32, *mut u8, i32) -> u8, image, rgba.as_mut_ptr(), rgba.len() as i32) != 0).then_some((w, h, rgba))
        }
    }
}
