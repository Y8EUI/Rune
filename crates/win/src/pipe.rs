//! The engine's pipe: one line of JSON each way (`rune_core::ipc`). Only this user's programs on this PC may open it, and nobody
//! on it can hold the other side up: every read and write has its time.
use super::wide;
use rune_core::ipc::{Reply, Request};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::*;
use windows::Win32::System::Threading::{CreateEventW, GetCurrentProcess, INFINITE, OpenProcessToken, WaitForSingleObject};
use windows::core::{Error, PCWSTR, PWSTR, Result};

/// The longest request and the longest answer (a PC's lists of devices and windows).
const ASKED: usize = 1 << 20;
const ANSWERED: usize = 8 << 20;
/// How long the engine gives a program to say its line, and to take the answer.
const PATIENCE: Duration = Duration::from_secs(2);
/// How long a program waits for the engine: it may have to ask the graphics driver first.
const ANSWER: Duration = Duration::from_secs(20);

fn name() -> Vec<u16> { wide(rune_core::info::pipe_name(super::session())) }

/// One end of a pipe and the event its reads and writes end with.
struct End { pipe: HANDLE, event: HANDLE }
impl Drop for End { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.pipe); let _ = CloseHandle(self.event); } } }
impl End {
    fn new(pipe: HANDLE) -> Result<End> {
        match unsafe { CreateEventW(None, true, false, None) } { Ok(event) => Ok(End { pipe, event }), Err(e) => { unsafe { let _ = CloseHandle(pipe); } Err(e) } }
    }
    /// Starts something and waits for its end, `ms` at most; the bytes it moved.
    fn run(&self, ms: u32, start: impl FnOnce(*mut OVERLAPPED) -> Result<()>) -> Result<u32> {
        let (mut o, mut n) = (OVERLAPPED { hEvent: self.event, ..Default::default() }, 0);
        let o: *mut OVERLAPPED = &mut o;
        // SAFETY: Windows is done with `o` (and with what `start` lent it) before this returns, given up or not.
        unsafe {
            if let Err(e) = start(o) {
                if e.code() != ERROR_IO_PENDING.to_hresult() { return Err(e); }
                if WaitForSingleObject(self.event, ms) != WAIT_OBJECT_0 {
                    let _ = CancelIoEx(self.pipe, Some(o));
                    let _ = GetOverlappedResult(self.pipe, o, &mut n, true);
                    return Err(ERROR_TIMEOUT.to_hresult().into());
                }
            }
            GetOverlappedResult(self.pipe, o, &mut n, false)?;
        }
        Ok(n)
    }
    /// The bytes up to a line's end, without it.
    fn read_line(&self, most: usize, time: Duration) -> Result<Vec<u8>> {
        let until = Instant::now() + time;
        let (mut line, mut b) = (vec![], [0u8; 4096]);
        loop {
            let left = until.saturating_duration_since(Instant::now()).as_millis() as u32;
            let n = self.run(left, |o| unsafe { ReadFile(self.pipe, Some(&mut b), None, Some(o)) })? as usize;
            if let Some(end) = b[..n].iter().position(|c| *c == b'\n') { line.extend_from_slice(&b[..end]); return Ok(line); }
            line.extend_from_slice(&b[..n]);
            if n == 0 || line.len() > most { return Err(ERROR_INVALID_DATA.to_hresult().into()); }
        }
    }
    fn write_line(&self, mut line: &[u8], time: Duration) -> Result<()> {
        let until = Instant::now() + time;
        while !line.is_empty() {
            let left = until.saturating_duration_since(Instant::now()).as_millis() as u32;
            let n = self.run(left, |o| unsafe { WriteFile(self.pipe, Some(line), None, Some(o)) })? as usize;
            if n == 0 { return Err(ERROR_BROKEN_PIPE.to_hresult().into()); }
            line = &line[n.min(line.len())..];
        }
        Ok(())
    }
}

/// Asks the running engine; None: it does not run (or did not answer).
pub fn ask(r: &Request) -> Option<Reply> {
    let n = name();
    // Whoever made the pipe may see who asks, never act as them.
    let flags = FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION;
    let open = || unsafe {
        let _ = WaitNamedPipeW(PCWSTR(n.as_ptr()), 400);
        CreateFileW(PCWSTR(n.as_ptr()), (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_NONE, None, OPEN_EXISTING, flags, None)
    };
    // Busy: it answers another one just now.
    let h = (0..10).map(|_| open()).find(|h| !h.as_ref().is_err_and(|e| e.code() == ERROR_PIPE_BUSY.to_hresult()))?.ok()?;
    let end = End::new(h).ok()?;
    let mut line = serde_json::to_string(r).ok()?;
    line.push('\n');
    end.write_line(line.as_bytes(), PATIENCE).ok()?;
    serde_json::from_slice(&end.read_line(ANSWERED, ANSWER).ok()?).ok()
}

/// A pipe's rights: everything for this user, nothing for anybody else (Windows's own default lets everyone read, and so hold it up).
struct OnlyMe(PSECURITY_DESCRIPTOR);
impl Drop for OnlyMe { fn drop(&mut self) { unsafe { LocalFree(Some(HLOCAL(self.0.0))); } } }
fn only_me() -> Result<OnlyMe> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        // In 8-byte words: the structure holds a pointer. A SID has 68 bytes at most.
        let (mut b, mut size) = ([0u64; 32], 0);
        let read = GetTokenInformation(token, TokenUser, Some(b.as_mut_ptr() as _), size_of_val(&b) as u32, &mut size);
        let _ = CloseHandle(token);
        read?;
        let mut sid = PWSTR::null();
        ConvertSidToStringSidW((*(b.as_ptr() as *const TOKEN_USER)).User.Sid, &mut sid)?;
        let words = wide(format!("D:P(A;;GA;;;{})", String::from_utf16_lossy(sid.as_wide())));
        LocalFree(Some(HLOCAL(sid.0 as _)));
        let mut d = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(words.as_ptr()), SDDL_REVISION_1, &mut d, None)?;
        Ok(OnlyMe(d))
    }
}

/// Answers one connection after another on this thread (asleep in Windows between them) until `answer` gives None. One pipe
/// serves them all: made anew each time, there would be moments with none, and an ask would say that no engine runs.
pub fn serve(mut answer: impl FnMut(Request) -> Option<Reply>) -> Result<()> {
    let (n, rights) = (name(), only_me()?);
    let rights = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: rights.0.0, bInheritHandle: false.into() };
    // One instance, this PC only, and no other program's of that name.
    let h = unsafe {
        CreateNamedPipeW(PCWSTR(n.as_ptr()), PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 1, 1 << 16, 1 << 16, 0, Some(&rights))
    };
    if h.is_invalid() { return Err(Error::from_thread()); }
    let end = End::new(h)?;
    loop {
        if let Err(e) = end.run(INFINITE, |o| unsafe { ConnectNamedPipe(h, Some(o)) }) {
            match e.code() {
                c if c == ERROR_PIPE_CONNECTED.to_hresult() => {}
                // One came and went before it was heard.
                c if c == ERROR_NO_DATA.to_hresult() || c == ERROR_BROKEN_PIPE.to_hresult() => { unsafe { let _ = DisconnectNamedPipe(h); } continue; }
                _ => return Err(e),
            }
        }
        let request = end.read_line(ASKED, PATIENCE).ok().and_then(|l| serde_json::from_slice::<Request>(&l).ok());
        let reply = match request { Some(r) => answer(r), None => Some(Reply::Error { text: "bad request".into() }) };
        let last = reply.is_none();
        let mut out = serde_json::to_string(&reply.unwrap_or(Reply::Ok)).unwrap_or_default();
        out.push('\n');
        // What was not read when the pipe is let go is lost: until the other side has read it all and closes.
        if end.write_line(out.as_bytes(), PATIENCE).is_ok() { let _ = end.run(PATIENCE.as_millis() as u32, |o| unsafe { ReadFile(h, Some(&mut [0u8; 1]), None, Some(o)) }); }
        unsafe { let _ = DisconnectNamedPipe(h); }
        if last { return Ok(()); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn asks_in_a_row_are_all_answered() {
        // SAFETY: no other thread of this test program reads the environment meanwhile.
        unsafe { std::env::set_var("RUNE_PIPE", format!("rune-test-{}", std::process::id())); }
        let t = std::thread::spawn(|| { let mut n = 0; serve(|r| { n += 1; (!matches!(r, Request::Exit)).then_some(Reply::Error { text: n.to_string() }) }) });
        std::thread::sleep(std::time::Duration::from_millis(200));
        for i in 1..=100 { assert!(matches!(ask(&Request::Status), Some(Reply::Error { text }) if text == i.to_string()), "{i}"); }
        // One that says nothing, and one whose line never ends: the next is still answered.
        // The one before may still be let go.
        let once = || std::fs::OpenOptions::new().read(true).write(true).open(rune_core::info::pipe_name(super::super::session()));
        let open = || (0..100).find_map(|_| once().inspect_err(|_| std::thread::sleep(Duration::from_millis(20))).ok()).unwrap();
        let start = Instant::now();
        let silent = open();
        assert!(matches!(ask(&Request::Status), Some(Reply::Error { .. })));
        assert!(start.elapsed() < Duration::from_secs(8));
        drop(silent);
        let mut endless = open();
        let words = vec![b'['; 1 << 16];
        while std::io::Write::write_all(&mut endless, &words).is_ok() {}
        assert!(matches!(ask(&Request::Status), Some(Reply::Error { .. })));
        drop(endless);
        assert!(matches!(ask(&Request::Exit), Some(Reply::Ok)));
        t.join().unwrap().unwrap();
        assert!(ask(&Request::Status).is_none());
    }
}
