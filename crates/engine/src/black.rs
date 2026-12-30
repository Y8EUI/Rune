//! On some PCs Windows hands over a black screen and calls it a picture. So the picture is looked at now and then: a black one is
//! tried the other way Windows has, and then the first way afresh.
use rune_core::packet::{SECOND, Ticks};
use rune_media::Gpu;
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_FORMAT_P010};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::core::Result;

/// When to look, and which way to copy the screen.
pub struct Watch { step: Step, due: Ticks, wait: Ticks, first: bool, dark: u32 }
enum Step { Look, Other, Again { other: bool } }
#[derive(Debug, PartialEq)]
pub enum Do {
    Nothing,
    /// Copy the screen the other way than usual, or the usual way again; both anew.
    Other, Usual,
    /// The other way is the usual one from now on; `always`: for later sessions of this run too.
    Change { always: bool },
}
impl Watch {
    const FIRST: Ticks = 6 * SECOND;
    const EVERY: Ticks = 10 * SECOND;
    /// A copy begun anew has its picture by then.
    const SETTLE: Ticks = 5 * SECOND / 2;
    /// So many black looks in a row before anything is tried: films fade and games load.
    const DARK: u32 = 3;
    pub fn new(t: Ticks) -> Watch { Watch { step: Step::Look, due: t + Self::FIRST, wait: Self::EVERY, first: true, dark: 0 } }
    pub fn due(&self, t: Ticks) -> bool { t >= self.due }
    pub fn seen(&mut self, black: bool, t: Ticks) -> Do {
        self.due = t + Self::EVERY;
        match self.step {
            Step::Look if !black => { (self.first, self.dark, self.wait) = (false, 0, Self::EVERY); Do::Nothing }
            Step::Look => {
                self.dark += 1;
                if !self.first && self.dark < Self::DARK { return Do::Nothing; }
                (self.step, self.due) = (Step::Other, t + Self::SETTLE);
                Do::Other
            }
            Step::Other => { (self.step, self.due) = (Step::Again { other: !black }, t + Self::SETTLE); Do::Usual }
            Step::Again { other } => {
                self.step = Step::Look;
                let first = std::mem::take(&mut self.first);
                if !black || other { (self.dark, self.wait) = (0, Self::EVERY); return if black { Do::Change { always: first } } else { Do::Nothing }; }
                // Black both ways: the screen is off, or what it shows is. Asked less and less often.
                self.wait = (self.wait * 2).min(300 * SECOND);
                (self.due, self.dark) = (t + self.wait, Self::DARK);
                Do::Nothing
            }
        }
    }
}

/// A copy of a video picture on its way from the card.
pub struct Copy { texture: ID3D11Texture2D, size: (u32, u32), ten: bool }
impl Copy {
    /// None: a format without a brightness of its own to read.
    pub fn of(gpu: &Gpu, t: &ID3D11Texture2D) -> Option<Copy> {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe { t.GetDesc(&mut d); }
        if d.Format != DXGI_FORMAT_NV12 && d.Format != DXGI_FORMAT_P010 { return None; }
        let (size, ten) = ((d.Width, d.Height), d.Format == DXGI_FORMAT_P010);
        let d = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0, ..d };
        let mut texture = None;
        unsafe { gpu.device.CreateTexture2D(&d, None, Some(&mut texture)).ok()?; }
        let texture = texture?;
        unsafe { gpu.context.CopyResource(&texture, t); }
        Some(Copy { texture, size, ten })
    }
    /// Whether it is black; None: not there yet.
    pub fn black(&self, gpu: &Gpu) -> Result<Option<bool>> {
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            match gpu.context.Map(&self.texture, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut m)) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => return Ok(None),
                Err(e) => return Err(e),
            }
            if m.pData.is_null() { return Err(E_FAIL.into()); }
            let light = std::slice::from_raw_parts(m.pData as *const u8, m.RowPitch as usize * self.size.1 as usize);
            let r = is_black(light, m.RowPitch as usize, self.size, self.ten);
            gpu.context.Unmap(&self.texture, 0);
            Ok(Some(r))
        }
    }
}
/// Next to nothing above near-black, by some thousands of points of its brightness (video range: black is 16 of 255).
fn is_black(light: &[u8], pitch: usize, (w, h): (u32, u32), ten: bool) -> bool {
    const ACROSS: usize = 96;
    const DOWN: usize = 54;
    let lit = (0..DOWN).flat_map(|y| (0..ACROSS).map(move |x| (x, y))).filter(|&(x, y)| {
        let (x, y) = ((x * 2 + 1) * w as usize / (ACROSS * 2), (y * 2 + 1) * h as usize / (DOWN * 2));
        // Ten bits stand at the top of two bytes: the upper one says enough.
        light.get(y * pitch + if ten { x * 2 + 1 } else { x }).is_some_and(|&v| v > 30)
    }).count();
    lit * 200 < ACROSS * DOWN
}

#[cfg(test)]
mod tests {
    use super::*;
    /// What it does over so many looks at a screen that shows (or not) each way.
    fn run(usual: bool, other: bool, looks: usize) -> (Vec<Do>, Ticks) {
        let (mut w, mut t, mut now_other, mut swapped, mut did) = (Watch::new(0), 0, false, false, vec![]);
        for _ in 0..looks {
            t = w.due;
            let shows = if now_other != swapped { other } else { usual };
            let d = w.seen(!shows, t);
            match d { Do::Other => now_other = true, Do::Usual => now_other = false, Do::Change { .. } => swapped = !swapped, Do::Nothing => continue }
            did.push(d);
        }
        (did, t)
    }
    #[test]
    fn a_black_copy_is_tried_the_other_way() {
        assert!(run(true, true, 50).0.is_empty());
        assert_eq!(run(false, true, 20).0, [Do::Other, Do::Usual, Do::Change { always: true }]);
        // Black whatever is done: tried again more and more rarely.
        let (did, t) = run(false, false, 60);
        assert!(did.len() == 40 && t > 3600 * SECOND, "{} in {} s", did.len(), t / SECOND);
    }
    #[test]
    fn a_dark_moment_changes_nothing() {
        let mut w = Watch::new(0);
        assert_eq!(w.seen(false, w.due), Do::Nothing);
        for _ in 0..2 { assert_eq!(w.seen(true, w.due), Do::Nothing); }
        assert_eq!(w.seen(false, w.due), Do::Nothing);
        for _ in 0..2 { assert_eq!(w.seen(true, w.due), Do::Nothing); }
        assert_eq!(w.seen(true, w.due), Do::Other);
        assert_eq!(w.seen(true, w.due), Do::Usual);
        // It was over by itself.
        assert_eq!(w.seen(false, w.due), Do::Nothing);
    }
    #[test]
    fn black_by_its_light() {
        let mut p = vec![16u8; 1920 * 1080];
        assert!(is_black(&p, 1920, (1920, 1080), false));
        // A pointer on a black screen is no picture; a taskbar is.
        for y in 500..530 { p[y * 1920 + 900..][..30].fill(235); }
        assert!(is_black(&p, 1920, (1920, 1080), false));
        for y in 1040..1080 { p[y * 1920..][..1920].fill(60); }
        assert!(!is_black(&p, 1920, (1920, 1080), false));
        assert!(!is_black(&[0, 40].repeat(640 * 360), 1280, (640, 360), true));
        assert!(is_black(&[255, 16].repeat(640 * 360), 1280, (640, 360), true));
    }
}
