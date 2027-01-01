//! What instant replay keeps: how long, on the disk or in RAM, and the quick clip beside it.
use super::parts::*;
use super::quality::outcome;
use crate::shell::{Ctx, Page, PageId, Task, page_body};
use rune_core::quality;
use rune_core::text::{duration, ltr, t, tf};
use rune_uikit::*;
use rune_win::wide;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::core::PCWSTR;

pub fn page() -> Box<dyn Page> { Box::new(ReplayPage::default()) }

#[derive(Default)]
struct ReplayPage { drives: Vec<Drive>, looking: Task<Vec<Drive>>, memory: (u64, u64) }
impl Page for ReplayPage {
    fn opened(&mut self, ctx: &mut Ctx) {
        send(ctx, rune_core::ipc::Request::Caps);
        self.memory = if ctx.demo() { (32 << 30, 20 << 30) } else { memory() };
        if ctx.demo() { self.drives = vec![Drive { name: "C:".into(), free: 214 << 30, hdd: Some(false) }, Drive { name: "D:".into(), free: 1240 << 30, hdd: Some(true) }]; } else { self.looking = Task::run(&ctx.waker, drives); }
    }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        if let Some(d) = self.looking.take() { self.drives = d; }
        page_body(ui, PageId::Replay, |ui| {
            let (size, hdr) = screen(ctx).map_or(((2560, 1440), false), |m| ((m.width, m.height), m.hdr));
            self.replay(ui, ctx, size, hdr);
        });
    }
}
impl ReplayPage {
    fn replay(&mut self, ui: &mut Ui, ctx: &mut Ctx, size: (u32, u32), hdr: bool) {
        let o = outcome(&ctx.settings, size, hdr, ctx.settings.video.quality);
        let clips = ctx.settings.output.folder.clone();
        let quick_key = ctx.settings.hotkeys.quick.is_empty();
        let mut changed = false;
        let mut to_keys = false;
        let mut on = ctx.settings.replay.enabled;
        let r = &mut ctx.settings.replay;
        let turned = group_toggle(ui, "", &t("capture.replay"), &mut on, |ui| {
            ui.space(12.0);
            ui.row(lay().gap(16.0), |ui| {
                ui.mark_here("#length");
                ui.text_in(Text::new(t("capture.length")).size(14.0).medium(), lay().grow());
                ui.text(Text::new(duration(r.seconds as u64)).size(26.0).semi().ltr());
            });
            let steps = with_own(&LENGTHS, r.seconds);
            let mut at = steps.iter().position(|s| *s == r.seconds).unwrap_or(0) as u32;
            let last = steps.len() as u32 - 1;
            let s = Slider::new(&mut at, 0..=last).ticks(last + 1).show_as(&|n| duration(steps[(n as usize).min(steps.len() - 1)] as u64)).show(ui);
            ui.mark(s.id, "#length");
            if s.changed { r.seconds = steps[at as usize]; }
            changed |= s.settled();
            // The ring holds the quick clip's seconds too, and a little more: a save starts at a key picture.
            let seconds = r.seconds.max(if r.quick_enabled { r.quick_seconds } else { 0 }) + 3;
            let kbps = o.kbps + o.sound_kbps;
            let need = kbps as u64 * 125 * seconds as u64;
            let taken = if r.on_disk { quality::ring_bytes(kbps, seconds) } else { quality::ring_bytes_in_ram(kbps, seconds, self.memory.0, self.memory.1) };
            ui.space(2.0);
            ui.caption(&tf(if r.on_disk { "capture.takesDisk" } else { "capture.takesRam" }, &[&bytes(taken)]));
            let drive = r.disk_drive.clone().unwrap_or_else(|| home(&clips)).to_uppercase();
            let on = self.drives.iter().find(|d| d.name.eq_ignore_ascii_case(&drive));
            // The engine leaves a gigabyte of the drive free.
            let room = if r.on_disk { on.map(|d| d.free.saturating_sub(1 << 30)) } else { Some(taken) };
            if room.is_some_and(|room| room < need) { warn_line(ui, &tf("status.replayShort", &[&duration(r.seconds as u64)])); }
            ui.space(12.0);
            ui.divider();
            ui.setting(&t("capture.onDisk"), &t(if r.on_disk { "capture.onDiskTip" } else { "capture.inRamTip" }), |ui| {
                let kind = match on.and_then(|d| d.hdd) { Some(true) => "HDD", Some(false) => "SSD", None => "SSD/HDD" };
                changed |= ui.segmented_icons(&mut r.on_disk, &[(true, "hard-drive", kind), (false, "stack", "RAM")]).changed;
            });
            if r.on_disk {
                if !self.drives.is_empty() {
                    let mut items: Vec<(String, String, String)> = self.drives.iter().map(|d| (d.name.clone(), ltr(&format!("{}{}", d.name, match d.hdd { Some(true) => " · HDD", Some(false) => " · SSD", None => "" })), tf("capture.diskFree", &[&bytes(d.free)]))).collect();
                    if on.is_none() { items.push((drive.clone(), ltr(&drive), t("capture.driveGone"))); }
                    let mut pick = drive.clone();
                    ui.divider();
                    let row = ui.setting(&t("capture.drive"), "", |ui| Dropdown::detailed(&mut pick, &items).width(230.0).show(ui));
                    if row.changed { r.disk_drive = Some(pick); changed = true; }
                }
                if on.is_some_and(|d| d.hdd == Some(true)) { warn_line(ui, &t("capture.diskHdd")); }
            }
            ui.divider();
            ui.setting(&t("capture.quick"), &t("capture.quickTip"), |ui| ui.row(lay().fit_w().gap(14.0), |ui| {
                if r.quick_enabled {
                    let items: Vec<(u32, String)> = with_own(&[10, 15, 20, 30, 45, 60], r.quick_seconds).into_iter().map(|s| (s, tf("unit.seconds", &[&s.to_string()]))).collect();
                    changed |= Dropdown::new(&mut r.quick_seconds, &items).width(104.0).show(ui).changed;
                }
                changed |= ui.toggle(&mut r.quick_enabled).changed;
            }));
            if r.quick_enabled && quick_key { ui.row(lay().pads(0.0, 0.0, 0.0, 10.0), |ui| to_keys = ui.link(&t("capture.quickNoKey")).clicked); }
            ui.divider();
            changed |= ui.setting_toggle(&t("capture.fresh"), "", &mut r.fresh_after_save).changed;
        });
        if turned.changed { ctx.settings.replay.enabled = on; changed = true; }
        if to_keys { ctx.go(PageId::Hotkeys); }
        if changed { ctx.saved(); }
    }
}

/// The clips folder's drive: where the replay goes until another is chosen.
fn home(clips: &str) -> String { if clips.as_bytes().get(1) == Some(&b':') { clips[..2].to_string() } else { "C:".into() } }

/// A fixed drive ("D:"), its free bytes, and whether it is a hard disk (None: Windows does not say).
#[derive(Clone, Debug)]
struct Drive { name: String, free: u64, hdd: Option<bool> }
fn drives() -> Vec<Drive> {
    let letters = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| letters & 1 << i != 0).filter_map(|i| {
        let name = format!("{}:", (b'A' + i) as char);
        let root = wide(format!("{name}\\"));
        const FIXED: u32 = 3;
        let mut free = 0;
        // SAFETY: the strings and the answer's place live through the calls.
        let there = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == FIXED && GetDiskFreeSpaceExW(PCWSTR(root.as_ptr()), Some(&mut free), None, None).is_ok() };
        there.then(|| Drive { hdd: is_hdd(&name), name, free })
    }).collect()
}
/// Windows's "seek penalty" of the disk a volume is on. No administrator's right is needed for that question.
fn is_hdd(drive: &str) -> Option<bool> {
    struct Closed(HANDLE);
    impl Drop for Closed { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }
    // SAFETY: the question and the answer are of the sizes told.
    unsafe {
        let h = Closed(CreateFileW(PCWSTR(wide(format!(r"\\.\{drive}")).as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?);
        let ask = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceSeekPenaltyProperty, QueryType: PropertyStandardQuery, ..Default::default() };
        let (mut answer, mut got) = (DEVICE_SEEK_PENALTY_DESCRIPTOR::default(), 0);
        DeviceIoControl(h.0, IOCTL_STORAGE_QUERY_PROPERTY, Some(&ask as *const _ as _), size_of_val(&ask) as u32, Some(&mut answer as *mut _ as _), size_of_val(&answer) as u32, Some(&mut got), None).ok()?;
        Some(answer.IncursSeekPenalty != 0)
    }
}
/// The PC's memory and what of it is free.
fn memory() -> (u64, u64) {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() { (m.ullTotalPhys, m.ullAvailPhys) } else { (0, 0) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_replay_goes_to_the_clips_drive() { assert_eq!((home(r"D:\Clips"), home(r"\\nas\clips")), ("D:".into(), "C:".into())); }
}
