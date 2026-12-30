//! The few WebView2 calls Rune makes, by hand: the bindings crates bring a second copy of the `windows` crate. Each number is
//! the method's place in its interface (WebView2.h, SDK 1.0.3800), which never changes once an interface is published.
//! Everything here belongs to the thread that made it.
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::{CoTaskMemAlloc, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::*;
use windows::core::*;

macro_rules! com {
    ($($(#[$m:meta])* $n:ident $iid:literal { $($slot:literal $f:ident($($a:ident: $t:ty),*);)* })*) => { $(
        $(#[$m])* #[derive(Clone)]
        pub struct $n(IUnknown);
        impl $n {
            const IID: GUID = GUID::from_u128($iid);
            /// Takes over the count of a pointer a call gave.
            pub unsafe fn own(p: *mut c_void) -> Result<$n> { if p.is_null() { Err(E_POINTER.into()) } else { Ok($n(unsafe { IUnknown::from_raw(p) })) } }
            /// Its own count of a pointer lent to a callback.
            #[allow(dead_code)]
            pub unsafe fn lent(p: *mut c_void) -> Option<$n> { unsafe { IUnknown::from_raw_borrowed(&p) }.map(|u| $n(u.clone())) }
            #[allow(dead_code)]
            pub fn of(other: &IUnknown) -> Result<$n> {
                let mut p = std::ptr::null_mut();
                unsafe { other.query(&Self::IID, &mut p).ok()?; $n::own(p) }
            }
            #[allow(dead_code)]
            pub fn any(&self) -> &IUnknown { &self.0 }
            $(fn $f(&self, $($a: $t),*) -> Result<()> {
                unsafe {
                    let table = *(self.0.as_raw() as *const *const *const c_void);
                    let f: unsafe extern "system" fn(*mut c_void, $($t),*) -> HRESULT = std::mem::transmute(*table.add($slot));
                    f(self.0.as_raw(), $($a),*).ok()
                }
            })*
        }
    )* };
}
type Out = *mut *mut c_void;
type Text = *mut PWSTR;
type Raw = *mut c_void;

com! {
    Environment 0xb96d755e_0319_4e92_a296_23436f46a1fc { 3 create_controller_(parent: HWND, done: Raw); }
    Controller 0x4d00c0d1_9434_4eb6_8078_8697a560334f { 4 set_visible_(on: BOOL); 6 set_bounds_(r: RECT); 12 move_focus_(why: i32); 23 moved_(); 24 close_(); 25 core_(out: Out); }
    Core 0x76eceacb_0462_4d94_ac83_423a6793775e {
        3 settings_(out: Out); 4 source_(out: Text); 5 navigate_(url: PCWSTR); 11 add_source_changed_(h: Raw, t: *mut i64); 15 add_navigated_(h: Raw, t: *mut i64);
        21 add_dialog_(h: Raw, t: *mut i64); 23 add_permission_(h: Raw, t: *mut i64); 25 add_failed_(h: Raw, t: *mut i64); 29 execute_(js: PCWSTR, h: Raw); 36 protocol_(method: PCWSTR, json: PCWSTR, h: Raw);
        44 add_new_window_(h: Raw, t: *mut i64); 59 add_close_(h: Raw, t: *mut i64);
    }
    Core2 0x9e8f0cf8_e670_4b5e_b2bc_73e061e3184c { 66 cookies_(out: Out); 67 environment_(out: Out); }
    Core4 0x20d02d59_6df2_42dc_bd06_f98a694b1302 { 75 add_download_(h: Raw, t: *mut i64); }
    Core13 0xf75f09a8_667e_4983_88d6_c8773f315e84 { 105 profile_(out: Out); }
    Core18 0x7a626017_28be_49b2_b865_3ba2b3522d90 { 117 add_launching_(h: Raw, t: *mut i64); }
    Settings 0xe562e4f0_d7fa_43ac_8d71_c05150499f00 { 6 set_messages_(on: BOOL); 8 set_dialogs_(on: BOOL); 12 set_dev_tools_(on: BOOL); 16 set_host_objects_(on: BOOL); }
    Settings4 0xcb56846c_4168_4d53_b04f_03b6d6796ff2 { 26 set_passwords_(on: BOOL); 28 set_autofill_(on: BOOL); }
    Profile2 0xfa740d4b_5eae_4344_a8ad_74be31925397 { 10 clear_(kinds: i32, h: Raw); }
    Cookies 0x177cd9e7_b6f5_451a_94a0_5d7a3a4c4141 { 5 get_(url: PCWSTR, h: Raw); 7 delete_(cookie: Raw); }
    CookieList 0xf7f6f714_5d2a_43c6_9503_346ece02d186 { 3 count_(n: *mut u32); 4 at_(i: u32, out: Out); }
    CookieItem 0xad26d6be_1486_43e6_bf87_a2034006ca21 { 3 name_(out: Text); 4 value_(out: Text); 6 domain_(out: Text); }
    NewWindowArgs 0x34acb11c_fc37_4418_9132_f9c21d1eafb9 { 4 set_window_(core: Raw); 6 set_handled_(on: BOOL); 9 deferral_(out: Out); 10 features_(out: Out); }
    Deferral 0xc10e7f7b_b585_46f0_a623_8befbf3e4ee0 { 3 complete_(); }
    Features 0x5eaf559f_b46e_4397_8860_e422f287ff1e { 4 has_size_(on: *mut BOOL); 7 height_(n: *mut u32); 8 width_(n: *mut u32); }
    PermissionArgs 0x973ae2ef_ff18_4894_8fb2_3c758f046810 { 7 set_state_(state: i32); }
    DialogArgs 0x7390bb70_abe0_4843_9529_f143b31b03d6 { 4 kind_(kind: *mut i32); 6 accept_(); }
    DownloadArgs 0xe99bbe21_43e9_4544_a732_282764eafa60 { 5 set_cancel_(on: BOOL); }
    FailedArgs 0x8155a9a4_1474_4a86_8cae_151b0fa6b8ca { 3 kind_(kind: *mut i32); }
    LaunchArgs 0x07d1a6c3_7175_4ba1_9306_e593ca07e46c { 7 set_cancel_(on: BOOL); }
}

fn text(get: impl FnOnce(Text) -> Result<()>) -> Result<String> {
    let mut p = PWSTR::null();
    get(&mut p)?;
    if p.is_null() { return Ok(String::new()); }
    unsafe { let s = String::from_utf16_lossy(p.as_wide()); CoTaskMemFree(Some(p.0 as _)); Ok(s) }
}
fn object(get: impl FnOnce(Out) -> Result<()>) -> Result<*mut c_void> { let mut p = std::ptr::null_mut(); get(&mut p)?; Ok(p) }
fn w(s: &str) -> Vec<u16> { rune_win::wide(s) }

// ---------------------------------------------------------------- callbacks

/// Every WebView2 callback has one `Invoke` with two arguments of a register each (a result and an object, or the sender and its
/// arguments), or one: a single object serves them all. The unused argument is noise.
#[repr(C)]
struct Handler { table: *const HandlerTable, count: AtomicU32, iid: GUID, call: std::cell::RefCell<Box<dyn FnMut(usize, usize)>> }
#[repr(C)]
struct HandlerTable {
    query: unsafe extern "system" fn(*mut Handler, *const GUID, *mut *mut c_void) -> HRESULT,
    add: unsafe extern "system" fn(*mut Handler) -> u32,
    release: unsafe extern "system" fn(*mut Handler) -> u32,
    invoke: unsafe extern "system" fn(*mut Handler, usize, usize) -> HRESULT,
}
static HANDLER: HandlerTable = HandlerTable { query: h_query, add: h_add, release: h_release, invoke: h_invoke };
unsafe extern "system" fn h_query(this: *mut Handler, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() { return E_POINTER; }
    unsafe {
        if *iid == IUnknown::IID || *iid == (*this).iid { *out = this as _; h_add(this); S_OK } else { *out = std::ptr::null_mut(); E_NOINTERFACE }
    }
}
unsafe extern "system" fn h_add(this: *mut Handler) -> u32 { unsafe { (*this).count.fetch_add(1, Ordering::Relaxed) + 1 } }
unsafe extern "system" fn h_release(this: *mut Handler) -> u32 {
    let left = unsafe { (*this).count.fetch_sub(1, Ordering::AcqRel) } - 1;
    if left == 0 { drop(unsafe { Box::from_raw(this) }); }
    left
}
unsafe extern "system" fn h_invoke(this: *mut Handler, a: usize, b: usize) -> HRESULT {
    // An event inside its own event (a nested message loop) is let go rather than run twice at once.
    if let Ok(mut f) = unsafe { (*this).call.try_borrow_mut() } { f(a, b); }
    S_OK
}
fn handler(iid: u128, call: impl FnMut(usize, usize) + 'static) -> IUnknown {
    let h = Box::new(Handler { table: &HANDLER, count: AtomicU32::new(1), iid: GUID::from_u128(iid), call: std::cell::RefCell::new(Box::new(call)) });
    unsafe { IUnknown::from_raw(Box::into_raw(h) as _) }
}
/// A completion's result: its HRESULT and the object or text beside it.
fn ended(a: usize) -> Result<()> { HRESULT(a as i32).ok() }
unsafe fn borrowed_text(p: usize) -> String { let p = PCWSTR(p as *const u16); if p.is_null() { String::new() } else { unsafe { String::from_utf16_lossy(p.as_wide()) } } }

// ---------------------------------------------------------------- the browser's options

/// ICoreWebView2EnvironmentOptions: the pages are asked for in English (the steps read a few of their labels) and the disk
/// cache keeps under 64 MB. Every window's are the same, as one profile needs.
#[repr(C)]
struct Options { table: *const OptionsTable, count: AtomicU32 }
#[repr(C)]
struct OptionsTable {
    query: unsafe extern "system" fn(*mut Options, *const GUID, *mut *mut c_void) -> HRESULT,
    add: unsafe extern "system" fn(*mut Options) -> u32,
    release: unsafe extern "system" fn(*mut Options) -> u32,
    arguments: unsafe extern "system" fn(*mut Options, Text) -> HRESULT,
    set_arguments: unsafe extern "system" fn(*mut Options, PCWSTR) -> HRESULT,
    language: unsafe extern "system" fn(*mut Options, Text) -> HRESULT,
    set_language: unsafe extern "system" fn(*mut Options, PCWSTR) -> HRESULT,
    version: unsafe extern "system" fn(*mut Options, Text) -> HRESULT,
    set_version: unsafe extern "system" fn(*mut Options, PCWSTR) -> HRESULT,
    single_sign_on: unsafe extern "system" fn(*mut Options, *mut BOOL) -> HRESULT,
    set_single_sign_on: unsafe extern "system" fn(*mut Options, BOOL) -> HRESULT,
}
static OPTIONS: OptionsTable = OptionsTable {
    query: o_query, add: o_add, release: o_release, arguments: o_arguments, set_arguments: o_fixed, language: o_language, set_language: o_fixed,
    version: o_version, set_version: o_fixed, single_sign_on: o_sso, set_single_sign_on: o_set_sso,
};
const OPTIONS_IID: GUID = GUID::from_u128(0x2fde08a8_1e9a_4766_8c05_95a9ceb9d1c5);
unsafe extern "system" fn o_query(this: *mut Options, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() { return E_POINTER; }
    unsafe { if *iid == IUnknown::IID || *iid == OPTIONS_IID { *out = this as _; o_add(this); S_OK } else { *out = std::ptr::null_mut(); E_NOINTERFACE } }
}
unsafe extern "system" fn o_add(this: *mut Options) -> u32 { unsafe { (*this).count.fetch_add(1, Ordering::Relaxed) + 1 } }
unsafe extern "system" fn o_release(this: *mut Options) -> u32 {
    let left = unsafe { (*this).count.fetch_sub(1, Ordering::AcqRel) } - 1;
    if left == 0 { drop(unsafe { Box::from_raw(this) }); }
    left
}
unsafe fn give(out: Text, s: PCWSTR) -> HRESULT {
    if out.is_null() { return E_POINTER; }
    unsafe {
        let n = s.as_wide().len() + 1;
        let p = CoTaskMemAlloc(n * 2) as *mut u16;
        if p.is_null() { return E_OUTOFMEMORY; }
        std::ptr::copy_nonoverlapping(s.0, p, n);
        *out = PWSTR(p);
    }
    S_OK
}
unsafe extern "system" fn o_arguments(_: *mut Options, out: Text) -> HRESULT { unsafe { give(out, w!("--disk-cache-size=67108864")) } }
unsafe extern "system" fn o_language(_: *mut Options, out: Text) -> HRESULT { unsafe { give(out, w!("en-US")) } }
/// The oldest browser with every call used here (the refusal to open other apps came last, in 110).
unsafe extern "system" fn o_version(_: *mut Options, out: Text) -> HRESULT { unsafe { give(out, w!("110.0.1587.40")) } }
unsafe extern "system" fn o_sso(_: *mut Options, out: *mut BOOL) -> HRESULT { if out.is_null() { return E_POINTER; } unsafe { *out = false.into(); } S_OK }
unsafe extern "system" fn o_fixed(_: *mut Options, _: PCWSTR) -> HRESULT { E_NOTIMPL }
unsafe extern "system" fn o_set_sso(_: *mut Options, _: BOOL) -> HRESULT { E_NOTIMPL }

// ---------------------------------------------------------------- the loader

type CreateFn = unsafe extern "system" fn(PCWSTR, PCWSTR, *mut c_void, *mut c_void) -> HRESULT;
type VersionFn = unsafe extern "system" fn(PCWSTR, Text) -> HRESULT;
/// Microsoft's loader, shipped with Rune and taken from there only.
fn loader() -> Result<HMODULE> {
    let path = w(&rune_core::paths::asset("webview/WebView2Loader.dll").to_string_lossy());
    unsafe { LoadLibraryExW(PCWSTR(path.as_ptr()), None, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) }
}
/// The version of the Edge WebView2 runtime (part of Windows 11); None: not installed.
pub fn version() -> Option<String> {
    unsafe {
        let f = GetProcAddress(loader().ok()?, s!("GetAvailableCoreWebView2BrowserVersionString"))?;
        let f: VersionFn = std::mem::transmute(f);
        text(|out| f(PCWSTR::null(), out).ok()).ok().filter(|v| !v.is_empty())
    }
}
/// Starts the browser for `profile` (this thread's message loop must run for `done` to come).
pub fn create_environment(profile: &Path, mut done: impl FnMut(Result<Environment>) + 'static) -> Result<()> {
    unsafe {
        let f = GetProcAddress(loader()?, s!("CreateCoreWebView2EnvironmentWithOptions")).ok_or_else(Error::from_thread)?;
        let f: CreateFn = std::mem::transmute(f);
        let options = IUnknown::from_raw(Box::into_raw(Box::new(Options { table: &OPTIONS, count: AtomicU32::new(1) })) as _);
        let h = handler(0x4e8a3389_c9d8_4bd2_b6b5_124fee6cc14d, move |hr, env| done(ended(hr).and_then(|_| Environment::lent(env as _).ok_or(E_POINTER.into()))));
        f(PCWSTR::null(), PCWSTR(w(&profile.to_string_lossy()).as_ptr()), options.as_raw(), h.as_raw()).ok()
    }
}

// ---------------------------------------------------------------- the calls, in Rust's words

/// What an event is called with; the event lasts as long as its page.
macro_rules! event { ($f:ident $add:ident $iid:literal $args:ident) => {
    pub fn $f(&self, mut f: impl FnMut($args) + 'static) -> Result<()> {
        let h = handler($iid, move |_, args| if let Some(a) = unsafe { $args::lent(args as _) } { f(a) });
        self.$add(h.as_raw(), &mut 0)
    }
} }
macro_rules! signal { ($f:ident $add:ident $iid:literal) => {
    pub fn $f(&self, mut f: impl FnMut() + 'static) -> Result<()> { let h = handler($iid, move |_, _| f()); self.$add(h.as_raw(), &mut 0) }
} }

impl Environment {
    pub fn controller(&self, parent: HWND, mut done: impl FnMut(Result<Controller>) + 'static) -> Result<()> {
        let h = handler(0x6c4819f3_c9b7_4260_8127_c9f5bde7f68c, move |hr, c| done(ended(hr).and_then(|_| unsafe { Controller::lent(c as _) }.ok_or(E_POINTER.into()))));
        self.create_controller_(parent, h.as_raw())
    }
}
impl Controller {
    pub fn core(&self) -> Result<Core> { unsafe { Core::own(object(|o| self.core_(o))?) } }
    pub fn visible(&self, on: bool) { let _ = self.set_visible_(on.into()); }
    pub fn bounds(&self, r: RECT) { let _ = self.set_bounds_(r); }
    pub fn focus(&self) { let _ = self.move_focus_(0); }
    pub fn moved(&self) { let _ = self.moved_(); }
    pub fn close(&self) { let _ = self.close_(); }
}
impl Core {
    pub fn source(&self) -> String { text(|o| self.source_(o)).unwrap_or_default() }
    pub fn navigate(&self, url: &str) -> Result<()> { self.navigate_(PCWSTR(w(url).as_ptr())) }
    /// The value as JSON.
    pub fn execute(&self, js: &str, mut done: impl FnMut(Result<String>) + 'static) -> Result<()> {
        let h = handler(0x49511172_cc67_4bca_9923_137112f4c4cc, move |hr, v| done(ended(hr).map(|_| unsafe { borrowed_text(v) })));
        self.execute_(PCWSTR(w(js).as_ptr()), h.as_raw())
    }
    /// A DevTools protocol method, with its arguments and answer as JSON.
    pub fn protocol(&self, method: &str, args: &str, mut done: impl FnMut(Result<String>) + 'static) -> Result<()> {
        let h = handler(0x5c4889f0_5ef6_4c5a_952c_d8f1b92d0574, move |hr, v| done(ended(hr).map(|_| unsafe { borrowed_text(v) })));
        self.protocol_(PCWSTR(w(method).as_ptr()), PCWSTR(w(args).as_ptr()), h.as_raw())
    }
    signal!(on_source_changed add_source_changed_ 0x3c067f9f_5388_4772_8b48_79f7ef1ab37c);
    signal!(on_navigated add_navigated_ 0xd33a35bf_1c49_4f98_93ab_006e0533fe1c);
    signal!(on_close add_close_ 0x5c19e9e0_092f_486b_affa_ca8231913039);
    event!(on_new_window add_new_window_ 0xd4c185fe_c81c_4989_97af_2d3fa7ab5651 NewWindowArgs);
    event!(on_permission add_permission_ 0x15e1c6a3_c72a_4df3_91d7_d097fbec6bfd PermissionArgs);
    event!(on_failed add_failed_ 0x79e0aea4_990b_42d9_aa1d_0fcc2e5bc7f1 FailedArgs);
    event!(on_dialog add_dialog_ 0xef381bf9_afa8_4e37_91c4_8ac48524bdfb DialogArgs);

    pub fn environment(&self) -> Result<Environment> { unsafe { Environment::own(object(|o| Core2::of(&self.0)?.environment_(o))?) } }
    pub fn cookies(&self) -> Result<Cookies> { unsafe { Cookies::own(object(|o| Core2::of(&self.0)?.cookies_(o))?) } }
    /// Nothing typed is kept, no developer tools, nothing a page can reach in Rune, no downloads, no permissions, no other app
    /// opened from a page. An error: this browser cannot be locked, so it is not used.
    pub fn lock(&self) -> Result<()> {
        let s = unsafe { Settings::own(object(|o| self.settings_(o))?)? };
        let off = BOOL(0);
        s.set_dev_tools_(off)?;
        s.set_messages_(off)?;
        s.set_host_objects_(off)?;
        let s4 = Settings4::of(&s.0)?;
        s4.set_autofill_(off)?;
        s4.set_passwords_(off)?;
        let stop = handler(0xefedc989_c396_41ca_83f7_07f845a55724, |_, a| if let Some(a) = unsafe { DownloadArgs::lent(a as _) } { let _ = a.set_cancel_(true.into()); });
        Core4::of(&self.0)?.add_download_(stop.as_raw(), &mut 0)?;
        let stop = handler(0x74f712e0_8165_43a9_a13f_0cce597e75df, |_, a| if let Some(a) = unsafe { LaunchArgs::lent(a as _) } { let _ = a.set_cancel_(true.into()); });
        Core18::of(&self.0)?.add_launching_(stop.as_raw(), &mut 0)?;
        self.on_permission(|a| { let _ = a.set_state_(2); })
    }
    /// A page that asks "leave site?" or shows a message does not stop the work: agreed to; its other questions are dismissed.
    pub fn quiet_dialogs(&self) -> Result<()> {
        unsafe { Settings::own(object(|o| self.settings_(o))?)? }.set_dialogs_(BOOL(0))?;
        self.on_dialog(|a| { let mut kind = -1; if a.kind_(&mut kind).is_ok() && matches!(kind, 0 | 3) { let _ = a.accept_(); } })
    }
    /// The caches go (and what was typed or visited, which is not kept anyway); never cookies or a site's storage.
    pub fn clear_caches(&self, mut done: impl FnMut() + 'static) -> Result<()> {
        const KINDS: i32 = 16 | 256 | 1024 | 2048 | 4096; // cache storage, disk cache, autofill, passwords, history
        let profile = unsafe { IUnknown::from_raw(object(|o| Core13::of(&self.0)?.profile_(o)).and_then(|p| if p.is_null() { Err(E_POINTER.into()) } else { Ok(p) })?) };
        let h = handler(0xe9710a06_1d1d_49b2_8234_226f35846ae5, move |_, _| done());
        Profile2::of(&profile)?.clear_(KINDS, h.as_raw())
    }
}
impl Cookies {
    /// Every cookie of the profile.
    pub fn all(&self, mut done: impl FnMut(Vec<(super::accounts::Cookie, CookieItem)>) + 'static) -> Result<()> {
        let h = handler(0x5a4f5069_5c15_47c3_8646_f4de1c116670, move |hr, list| {
            let list = if ended(hr).is_ok() { unsafe { CookieList::lent(list as _) } } else { None };
            done(list.map(|l| l.read()).unwrap_or_default())
        });
        self.get_(PCWSTR::null(), h.as_raw())
    }
    pub fn delete(&self, c: &CookieItem) { let _ = self.delete_(c.0.as_raw()); }
}
impl CookieList {
    fn read(&self) -> Vec<(super::accounts::Cookie, CookieItem)> {
        let mut n = 0;
        let _ = self.count_(&mut n);
        (0..n).filter_map(|i| {
            let c = unsafe { CookieItem::own(object(|o| self.at_(i, o)).ok()?) }.ok()?;
            Some((super::accounts::Cookie { name: text(|o| c.name_(o)).ok()?, domain: text(|o| c.domain_(o)).ok()?, value: text(|o| c.value_(o)).ok()? }, c))
        }).collect()
    }
}
impl NewWindowArgs {
    pub fn defer(&self) -> Result<Deferral> { unsafe { Deferral::own(object(|o| self.deferral_(o))?) } }
    /// The page shows in `core`'s window; None: it is not opened at all.
    pub fn answer(&self, core: Option<&Core>) {
        if let Some(c) = core { let _ = self.set_window_(c.0.as_raw()); }
        let _ = self.set_handled_(true.into());
    }
    /// The size the page asked for.
    pub fn size(&self) -> Option<(u32, u32)> {
        let f = unsafe { Features::own(object(|o| self.features_(o)).ok()?) }.ok()?;
        let (mut on, mut w, mut h) = (BOOL(0), 0, 0);
        f.has_size_(&mut on).and_then(|_| f.width_(&mut w)).and_then(|_| f.height_(&mut h)).ok()?;
        (on.as_bool() && w > 0 && h > 0).then_some((w, h))
    }
}
impl FailedArgs {
    /// The browser or the page's own process is gone; a lost helper (the graphics one) starts again by itself.
    pub fn fatal(&self) -> bool { let mut kind = -1; self.kind_(&mut kind).is_ok() && matches!(kind, 0 | 1) }
}
impl Deferral { pub fn complete(&self) { let _ = self.complete_(); } }

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn a_callback_is_a_whole_com_object() {
        let seen = Rc::new(Cell::new((0, 0)));
        let s = seen.clone();
        const ID: u128 = 0x49511172_cc67_4bca_9923_137112f4c4cc;
        let h = handler(ID, move |a, b| s.set((a, b)));
        let mut p = std::ptr::null_mut();
        unsafe {
            assert!(h.query(&GUID::from_u128(ID), &mut p).is_ok());
            let again = IUnknown::from_raw(p);
            assert!(h.query(&GUID::from_u128(1), &mut p).is_err() && p.is_null());
            let table = *(again.as_raw() as *const *const HandlerTable);
            assert_eq!(((*table).invoke)(again.as_raw() as _, 3, 4), S_OK);
        }
        assert_eq!(seen.get(), (3, 4));
        drop(h);
        assert_eq!(Rc::strong_count(&seen), 1, "let go with its last count");
    }
    #[test]
    fn the_options_give_their_words() {
        let o = Box::into_raw(Box::new(Options { table: &OPTIONS, count: AtomicU32::new(1) }));
        assert_eq!(text(|out| unsafe { o_language(o, out).ok() }).unwrap(), "en-US");
        assert_eq!(unsafe { o_release(o) }, 0);
    }
    #[test]
    fn the_loader_answers() {
        // Under Wine there is no runtime: the loader itself must load and say so.
        assert!(loader().is_ok());
        let _ = version();
    }
}
