//! Windows's own "open files" window, on a thread of its own.
use super::state::Pick;
use rune_core::text::t;
use rune_win::wide;
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::{PCWSTR, Result};

const VIDEO: &str = "*.mp4;*.mov;*.mkv;*.webm;*.avi;*.m4v;*.wmv;*.ts";
const SOUND: &str = "*.mp3;*.wav;*.m4a;*.aac;*.flac;*.ogg;*.opus;*.wma";
const IMAGE: &str = "*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.jxr";

/// Blocks until it is answered. Empty: nothing chosen.
pub fn open_files(kind: Pick, folder: Option<&Path>) -> Vec<PathBuf> { on_thread(kind, folder.map(Path::to_path_buf), false) }
pub fn open_folder(folder: Option<&Path>) -> Option<PathBuf> { on_thread(Pick::Any, folder.map(Path::to_path_buf), true).pop() }
fn on_thread(kind: Pick, folder: Option<PathBuf>, folders: bool) -> Vec<PathBuf> {
    // The window wants a single-threaded apartment, which the caller's thread may not be.
    std::thread::spawn(move || { rune_win::com(false); unsafe { ask(kind, folder.as_deref(), folders) }.unwrap_or_default() }).join().unwrap_or_default()
}
unsafe fn ask(kind: Pick, folder: Option<&Path>, folders: bool) -> Result<Vec<PathBuf>> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        d.SetOptions(d.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | if folders { FOS_PICKFOLDERS } else { FOS_ALLOWMULTISELECT })?;
        let all = format!("{VIDEO};{SOUND};{IMAGE}");
        let (name, spec) = match kind { Pick::Any => ("editor.addMedia", &all[..]), Pick::Video => ("editor.add.video", VIDEO), Pick::Sound => ("editor.add.sound", SOUND), Pick::Image => ("editor.add.image", IMAGE) };
        let (name, spec) = (wide(t(name)), wide(spec));
        if !folders { d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) }])?; }
        if let Some(f) = folder && let Ok(i) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide(f).as_ptr()), None) { let _ = d.SetFolder(&i); }
        d.Show(Some(GetForegroundWindow()))?;
        let got = d.GetResults()?;
        Ok((0..got.GetCount()?).filter_map(|i| {
            let p = got.GetItemAt(i).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            s.map(PathBuf::from)
        }).collect())
    }
}
