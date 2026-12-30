//! Sound devices: which there are, which Windows uses, and who plays on them.
use rune_core::ipc::Named;
use std::collections::HashSet;
use windows::Win32::Devices::FunctionDiscovery::{PKEY_Device_EnumeratorName, PKEY_Device_FriendlyName};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::*;
use windows::core::*;

/// A string Windows gave, freed.
pub unsafe fn take(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}
pub fn enumerator() -> Result<IMMDeviceEnumerator> { unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } }
pub fn id_of(d: &IMMDevice) -> String { unsafe { d.GetId().map(|p| take(p)).unwrap_or_default() } }
fn property(d: &IMMDevice, key: &PROPERTYKEY) -> String {
    unsafe {
        let Ok(mut v) = d.OpenPropertyStore(STGM_READ).and_then(|s| s.GetValue(key)) else { return String::new() };
        let s = PropVariantToStringAlloc(&v).map(|p| take(p)).unwrap_or_default();
        let _ = PropVariantClear(&mut v);
        s
    }
}
pub fn name_of(d: &IMMDevice) -> String { property(d, &PKEY_Device_FriendlyName) }
/// A headset's hands-free microphone: opening it drops the headset's sound to a phone call's.
fn hands_free(d: &IMMDevice) -> bool { property(d, &PKEY_Device_EnumeratorName).eq_ignore_ascii_case("BTHHFENUM") }

fn all(e: &IMMDeviceEnumerator, flow: EDataFlow) -> Vec<IMMDevice> {
    unsafe {
        let Ok(c) = e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) else { return vec![] };
        (0..c.GetCount().unwrap_or(0)).filter_map(|i| c.Item(i).ok()).collect()
    }
}
/// Windows's playback device, the microphone "Default" opens, and the hands-free ones.
pub fn defaults() -> (String, String, Vec<String>) {
    let Ok(e) = enumerator() else { return Default::default() };
    let id = |render| find(&e, "default", render).map(|d| id_of(&d)).unwrap_or_default();
    (id(true), id(false), all(&e, eCapture).iter().filter(|d| hands_free(d)).map(id_of).collect())
}
/// Spatial sound (Windows Sonic, Dolby Atmos, DTS) is on for Windows's playback device: a game hands its surround mix to
/// Windows, and what Windows gives of that one program is the front left and right only, without the voices in the middle.
pub fn spatial() -> bool {
    unsafe {
        let Ok(d) = enumerator().and_then(|e| e.GetDefaultAudioEndpoint(eRender, eConsole)) else { return false };
        // It gives objects only while spatial sound is on; over HDMI (9) and S/PDIF (8) a home theatre may be behind it.
        let objects = d.Activate::<ISpatialAudioClient>(CLSCTX_ALL, None).and_then(|c| c.GetMaxDynamicObjectCount()).unwrap_or(0);
        objects > 0 && !matches!(property(&d, &PKEY_AudioEndpoint_FormFactor).as_str(), "8" | "9")
    }
}
pub fn list(render: bool) -> Vec<Named> {
    let Ok(e) = enumerator() else { return vec![] };
    all(&e, if render { eRender } else { eCapture }).iter().map(|d| Named { id: id_of(d), name: name_of(d) }).collect()
}
/// The device a setting means now. "default" is what Windows uses; for a microphone never a Bluetooth headset's
/// hands-free one while there is another.
pub fn find(e: &IMMDeviceEnumerator, id: &str, render: bool) -> Result<IMMDevice> {
    unsafe {
        if !matches!(id, "" | "default") { return e.GetDevice(PCWSTR(rune_win::wide(id).as_ptr())); }
        if render { return e.GetDefaultAudioEndpoint(eRender, eConsole); }
        let calls = e.GetDefaultAudioEndpoint(eCapture, eCommunications)?;
        if !hands_free(&calls) { return Ok(calls); }
        let own = e.GetDefaultAudioEndpoint(eCapture, eConsole).ok().filter(|d| !hands_free(d));
        Ok(own.or_else(|| all(e, eCapture).into_iter().find(|d| !hands_free(d))).unwrap_or(calls))
    }
}

/// The device Windows gives to calls, when All PC sound from device `id` would miss a voice chat there: it is another one, both are
/// real (what a mixer's device plays comes out of a real one again) or neither is, and somebody has sound on it.
pub fn calls_beside(e: &IMMDeviceEnumerator, id: &str) -> Option<String> {
    let calls = unsafe { e.GetDefaultAudioEndpoint(eRender, eCommunications).ok()? };
    let recorded = find(e, id, true).ok()?;
    let own = id_of(&calls);
    let main = find(e, "default", true).map(|d| id_of(&d)).unwrap_or_default();
    // A headset's link for calls: opened, all it plays sounds like a phone.
    if own.is_empty() || own == main || own == id_of(&recorded) || hands_free(&calls) { return None; }
    let made_up = |d: &IMMDevice| rune_core::mixers::splits(&name_of(d)) || property(d, &PKEY_Device_EnumeratorName).eq_ignore_ascii_case("ROOT");
    let me = std::process::id();
    (made_up(&calls) == made_up(&recorded) && sessions(&calls).is_ok_and(|s| s.iter().any(|s| s.0 != me))).then_some(own)
}
/// The name of a device chosen by its id, plugged in or not.
pub fn name(e: &IMMDeviceEnumerator, id: &str) -> Option<String> {
    if matches!(id, "" | "default") { return None; }
    unsafe { e.GetDevice(PCWSTR(rune_win::wide(id).as_ptr())).ok() }.map(|d| name_of(&d)).filter(|n| !n.is_empty())
}

/// Who has a sound session, and where.
#[derive(Default)]
pub struct Players {
    /// Every process with one, playing or quiet.
    pub all: HashSet<u32>,
    /// On a device that is a row: playing, or only a quiet session left there.
    pub on_rows: HashSet<u32>, pub quiet_on_rows: HashSet<u32>,
    /// Playing on Windows's main device while that is no row; and on any other that is none.
    pub on_main: HashSet<u32>, pub elsewhere: HashSet<u32>,
}
/// `rows`: the devices recorded as rows of their own.
pub fn players(e: &IMMDeviceEnumerator, rows: &[String]) -> Players {
    let mut p = Players::default();
    let main = unsafe { e.GetDefaultAudioEndpoint(eRender, eConsole).map(|d| id_of(&d)).unwrap_or_default() };
    for d in all(e, eRender) {
        let id = id_of(&d);
        let row = rows.contains(&id);
        for (pid, active) in sessions(&d).unwrap_or_default() {
            p.all.insert(pid);
            match (row, active) {
                (true, true) => p.on_rows.insert(pid),
                (true, false) => p.quiet_on_rows.insert(pid),
                (false, true) => if id == main { p.on_main.insert(pid) } else { p.elsewhere.insert(pid) },
                _ => false,
            };
        }
    }
    p
}

/// The processes heard on a device that is a row: one that plays there, and one only quiet there until it plays on another
/// device (Windows keeps a quiet session until its app closes). One that plays there and on the main device at once keeps
/// its own row, which hears all of it.
#[derive(Default)]
pub struct RowPlayers { held: HashSet<u32>, moved: HashSet<u32> }
impl RowPlayers {
    pub fn look(&mut self, p: &Players, any_row: bool) -> HashSet<u32> {
        if !any_row { *self = Self::default(); return HashSet::new(); }
        for &pid in p.elsewhere.iter().chain(&p.on_main) {
            if !p.on_rows.contains(&pid) || p.on_main.contains(&pid) { self.held.remove(&pid); self.moved.insert(pid); }
        }
        for &pid in p.on_rows.difference(&p.on_main) { self.held.insert(pid); self.moved.remove(&pid); }
        self.held.extend(p.quiet_on_rows.difference(&self.moved));
        self.held.retain(|pid| p.on_rows.contains(pid) || p.quiet_on_rows.contains(pid));
        self.moved.retain(|pid| p.quiet_on_rows.contains(pid) || p.elsewhere.contains(pid) || p.on_main.contains(pid));
        self.held.clone()
    }
}
fn sessions(d: &IMMDevice) -> Result<Vec<(u32, bool)>> {
    unsafe {
        let m: IAudioSessionManager2 = d.Activate(CLSCTX_ALL, None)?;
        let s = m.GetSessionEnumerator()?;
        Ok((0..s.GetCount()?).filter_map(|i| {
            let c = s.GetSession(i).ok()?;
            let state = c.GetState().ok()?;
            let pid = c.cast::<IAudioSessionControl2>().ok()?.GetProcessId().ok()?;
            (pid != 0 && state != AudioSessionStateExpired).then_some((pid, state == AudioSessionStateActive))
        }).collect())
    }
}

/// Says when a device or a program's sound comes or goes, on Windows's own threads.
pub struct Watch { devices: IMMDeviceEnumerator, client: IMMNotificationClient, sessions: Vec<(IAudioSessionManager2, IAudioSessionNotification)>, tell: Tell }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Change { Devices, Session }
type Tell = std::sync::Arc<dyn Fn(Change) + Send + Sync>;

#[implement(IMMNotificationClient)]
struct Devices(Tell);
impl IMMNotificationClient_Impl for Devices_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> { (self.0)(Change::Devices); Ok(()) }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> { (self.0)(Change::Devices); Ok(()) }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> { (self.0)(Change::Devices); Ok(()) }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> { Ok(()) }
}
#[implement(IAudioSessionNotification)]
struct Sessions(Tell);
impl IAudioSessionNotification_Impl for Sessions_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> { (self.0)(Change::Session); Ok(()) }
}

impl Watch {
    pub fn new(e: &IMMDeviceEnumerator, tell: Tell) -> Result<Watch> {
        let client: IMMNotificationClient = Devices(tell.clone()).into();
        unsafe { e.RegisterEndpointNotificationCallback(&client)?; }
        Ok(Watch { devices: e.clone(), client, sessions: vec![], tell })
    }
    /// Listens for new sessions on every playback device there is now (again after a device change).
    pub fn sessions(&mut self, on: bool) {
        self.drop_sessions();
        if !on { return; }
        for d in all(&self.devices, eRender) {
            unsafe {
                let Ok(m) = d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let n: IAudioSessionNotification = Sessions(self.tell.clone()).into();
                // Windows tells of new sessions only once the present ones were asked for.
                if m.RegisterSessionNotification(&n).is_ok() { let _ = m.GetSessionEnumerator().and_then(|s| s.GetCount()); self.sessions.push((m, n)); }
            }
        }
    }
    fn drop_sessions(&mut self) { for (m, n) in self.sessions.drain(..) { unsafe { let _ = m.UnregisterSessionNotification(&n); } } }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.drop_sessions();
        unsafe { let _ = self.devices.UnregisterEndpointNotificationCallback(&self.client); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_quiet_session_left_behind_holds_nobody() {
        let mut r = RowPlayers::default();
        let set = |v: &[u32]| v.iter().copied().collect::<HashSet<u32>>();
        let p = |on: &[u32], quiet: &[u32], main: &[u32], other: &[u32]| Players { all: HashSet::new(), on_rows: set(on), quiet_on_rows: set(quiet), on_main: set(main), elsewhere: set(other) };
        assert_eq!(r.look(&p(&[1], &[], &[], &[]), true), set(&[1]));
        assert_eq!(r.look(&p(&[], &[1], &[], &[]), true), set(&[1]), "quiet there: its sound comes back there");
        assert_eq!(r.look(&p(&[], &[1], &[], &[1]), true), set(&[]), "it plays on another device now");
        assert_eq!(r.look(&p(&[], &[1], &[], &[]), true), set(&[]));
        assert_eq!(r.look(&p(&[1], &[], &[], &[]), true), set(&[1]));
        assert_eq!(r.look(&p(&[1], &[], &[1], &[]), true), set(&[]), "on both: its own row");
        assert_eq!(r.look(&p(&[1], &[], &[], &[1]), true), set(&[1]));
        assert_eq!(r.look(&p(&[1], &[], &[], &[]), false), set(&[]));
    }
}
