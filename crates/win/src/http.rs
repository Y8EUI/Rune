//! HTTP over Windows's own WinHTTP: requests that block the calling thread (never the window's), stop at once when
//! cancelled, stream both ways and report progress; and file downloads that resume and are verified.
//! https only, apart from this PC itself (tests). Nothing stays in memory between requests.
use super::{hash, wide};
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;
use windows::Win32::Networking::WinHttp::*;
use windows::core::PCWSTR;

const BUFFER: usize = 1 << 16;
/// The callbacks asked for: every operation's end, and the handle's own (WinHTTP's ALL_COMPLETIONS and HANDLES flags).
const EVENTS: u32 = WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE | WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE | WINHTTP_CALLBACK_STATUS_DATA_AVAILABLE
    | WINHTTP_CALLBACK_STATUS_READ_COMPLETE | WINHTTP_CALLBACK_STATUS_WRITE_COMPLETE | WINHTTP_CALLBACK_STATUS_REQUEST_ERROR | WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING;

// ---------------------------------------------------------------- stopping

/// Stops the work it was given to, from any thread. Cheap to clone; every clone is the same switch.
#[derive(Clone, Default)]
pub struct Cancel(Arc<Switch>);
#[derive(Default)]
struct Switch { on: AtomicBool, next: AtomicU64, hooks: Mutex<Vec<(u64, Hook)>> }
type Hook = Arc<dyn Fn() + Send + Sync>;

impl Cancel {
    pub fn new() -> Cancel { Cancel::default() }
    pub fn is_cancelled(&self) -> bool { self.0.on.load(Ordering::Acquire) }
    pub fn cancel(&self) {
        if self.0.on.swap(true, Ordering::AcqRel) { return; }
        let hooks: Vec<Hook> = held(&self.0.hooks).iter().map(|h| h.1.clone()).collect();
        for h in hooks { h(); }
    }
    /// Calls `f` when cancelled (at once when it already is), until the returned guard goes.
    pub fn on_cancel(&self, f: impl Fn() + Send + Sync + 'static) -> OnCancel {
        let (id, f): (u64, Hook) = (self.0.next.fetch_add(1, Ordering::Relaxed), Arc::new(f));
        held(&self.0.hooks).push((id, f.clone()));
        if self.is_cancelled() { f(); }
        OnCancel(self.clone(), id)
    }
    /// Sleeps; false when cancelled meanwhile.
    pub fn sleep(&self, time: Duration) -> bool {
        let pair = Arc::new((Mutex::new(false), Condvar::new()));
        let p = pair.clone();
        let _hook = self.on_cancel(move || { *held(&p.0) = true; p.1.notify_all(); });
        let _ = pair.1.wait_timeout_while(held(&pair.0), time, |stop| !*stop);
        !self.is_cancelled()
    }
}
pub struct OnCancel(Cancel, u64);
impl Drop for OnCancel { fn drop(&mut self) { held(&self.0.0.hooks).retain(|h| h.0 != self.1); } }

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

// ---------------------------------------------------------------- errors

#[derive(Debug)]
pub enum Error {
    Cancelled,
    /// No connection: offline, no such server, or it was lost on the way.
    Offline(u32),
    Timeout,
    /// The server's certificate or the encryption was refused.
    Tls(u32),
    /// The server answered with this status instead of a success.
    Status(u16),
    BadUrl,
    /// More bytes than allowed.
    TooBig,
    /// The file is not the one expected (its size or SHA-256).
    Corrupt,
    Io(io::Error),
    Windows(u32),
}
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    fn code(code: u32) -> Error {
        match code {
            ERROR_WINHTTP_TIMEOUT => Error::Timeout,
            ERROR_WINHTTP_OPERATION_CANCELLED => Error::Cancelled,
            ERROR_WINHTTP_NAME_NOT_RESOLVED | ERROR_WINHTTP_CANNOT_CONNECT | ERROR_WINHTTP_CONNECTION_ERROR | ERROR_WINHTTP_INVALID_SERVER_RESPONSE => Error::Offline(code),
            ERROR_WINHTTP_SECURE_FAILURE | ERROR_WINHTTP_SECURE_CHANNEL_ERROR | ERROR_WINHTTP_SECURE_CERT_CN_INVALID | ERROR_WINHTTP_SECURE_CERT_DATE_INVALID
            | ERROR_WINHTTP_SECURE_CERT_REVOKED | ERROR_WINHTTP_SECURE_CERT_REV_FAILED | ERROR_WINHTTP_SECURE_INVALID_CA | ERROR_WINHTTP_SECURE_INVALID_CERT => Error::Tls(code),
            ERROR_WINHTTP_INVALID_URL | ERROR_WINHTTP_UNRECOGNIZED_SCHEME => Error::BadUrl,
            _ => Error::Windows(code),
        }
    }
    fn win(e: windows::core::Error) -> Error { Error::code(e.code().0 as u32 & 0xFFFF) }
    fn last() -> Error { Error::win(windows::core::Error::from_thread()) }
    pub fn is_cancelled(&self) -> bool { matches!(self, Error::Cancelled) }
    /// Worth another try in a moment: a lost connection, a slow or busy server.
    pub fn passing(&self) -> bool { matches!(self, Error::Offline(_) | Error::Timeout | Error::Status(408 | 429 | 500 | 502 | 503 | 504)) }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Cancelled => f.write_str("cancelled"),
            Error::Offline(c) => write!(f, "no connection ({c})"),
            Error::Timeout => f.write_str("the server took too long"),
            Error::Tls(c) => write!(f, "not a secure connection ({c})"),
            Error::Status(s) => write!(f, "the server answered {s}"),
            Error::BadUrl => f.write_str("not a web address"),
            Error::TooBig => f.write_str("too big an answer"),
            Error::Corrupt => f.write_str("the file is not the one expected"),
            Error::Io(e) => write!(f, "{e}"),
            Error::Windows(c) => write!(f, "Windows error {c}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<io::Error> for Error { fn from(e: io::Error) -> Error { Error::Io(e) } }

// ---------------------------------------------------------------- what is sent

/// A request's body: bytes and files, read as they are sent.
#[derive(Default)]
pub struct Body { parts: Vec<Chunk>, kind: Option<String> }
enum Chunk { Bytes(Vec<u8>), File(PathBuf, u64) }

impl Body {
    pub fn bytes(kind: &str, bytes: impl Into<Vec<u8>>) -> Body { Body { parts: vec![Chunk::Bytes(bytes.into())], kind: Some(kind.into()) } }
    pub fn json(value: &serde_json::Value) -> Body { Body::bytes("application/json", value.to_string()) }
    /// A whole file as the body.
    pub fn file(kind: &str, path: &Path) -> io::Result<Body> {
        Ok(Body { parts: vec![Chunk::File(path.into(), std::fs::metadata(path)?.len())], kind: Some(kind.into()) })
    }
    /// A form (multipart/form-data): start with this, then `field` and `file_field`.
    pub fn form() -> Form {
        let mark = hash::random::<16>().map(|b| hash::hex(&b)).unwrap_or_else(|_| "9f2c1c5e7a".into());
        Form { mark: format!("rune-{mark}"), body: Body::default() }
    }
    pub fn len(&self) -> u64 { self.parts.iter().map(|p| match p { Chunk::Bytes(b) => b.len() as u64, Chunk::File(_, n) => *n }).sum() }
    pub fn is_empty(&self) -> bool { self.len() == 0 }
}
pub struct Form { mark: String, body: Body }
impl Form {
    fn head(&mut self, name: &str, more: &str) {
        let name = quoted(name);
        self.body.parts.push(Chunk::Bytes(format!("--{}\r\nContent-Disposition: form-data; name=\"{name}\"{more}\r\n\r\n", self.mark).into_bytes()));
    }
    pub fn field(mut self, name: &str, value: &str) -> Form {
        self.head(name, "");
        self.body.parts.push(Chunk::Bytes(format!("{value}\r\n").into_bytes()));
        self
    }
    /// A file, under the name the server is told.
    pub fn file_field(mut self, name: &str, path: &Path, shown: &str, kind: &str) -> io::Result<Form> {
        let len = std::fs::metadata(path)?.len();
        self.head(name, &format!("; filename=\"{}\"\r\nContent-Type: {kind}", quoted(shown)));
        self.body.parts.push(Chunk::File(path.into(), len));
        self.body.parts.push(Chunk::Bytes(b"\r\n".to_vec()));
        Ok(self)
    }
    pub fn done(mut self) -> Body {
        self.body.parts.push(Chunk::Bytes(format!("--{}--\r\n", self.mark).into_bytes()));
        self.body.kind = Some(format!("multipart/form-data; boundary={}", self.mark));
        self.body
    }
}
/// As browsers write a form's names.
fn quoted(s: &str) -> String { s.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A") }

/// What a web address says, checked.
struct Url { secure: bool, host: String, port: u16, path: String }
fn split(url: &str) -> Option<Url> {
    let (secure, rest) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) { (Some(r), _) => (true, r), (_, Some(r)) => (false, r), _ => return None };
    let rest = rest.split('#').next()?;
    let cut = rest.find(['/', '?']).unwrap_or(rest.len());
    let (place, path) = rest.split_at(cut);
    let (host, port) = match place.rsplit_once(':') { Some((h, p)) => (h, p.parse().ok()?), None => (place, if secure { 443 } else { 80 }) };
    if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') { return None; }
    if !secure && !matches!(host, "127.0.0.1" | "localhost") { return None; }
    let mut clean = String::with_capacity(path.len() + 1);
    if !path.starts_with('/') { clean.push('/'); }
    for b in path.bytes() {
        if b.is_ascii_control() { return None; }
        if b == b' ' || b >= 0x80 { clean.push_str(&format!("%{b:02X}")); } else { clean.push(b as char); }
    }
    Some(Url { secure, host: host.into(), port, path: clean })
}
/// A value for a query string or a path, percent-encoded.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { out.push(b as char) } else { out.push_str(&format!("%{b:02X}")) }
    }
    out
}

/// Called with the bytes sent (or come) and how many there are in all.
type Progress<'a> = Box<dyn FnMut(u64, u64) + 'a>;

pub struct Request<'a> {
    method: &'a str,
    url: String,
    headers: Vec<(String, String)>,
    body: Body,
    cancel: Cancel,
    timeout: Duration,
    sent: Option<Progress<'a>>,
}

pub fn get<'a>(url: &str) -> Request<'a> { Request::new("GET", url) }
pub fn post<'a>(url: &str, body: Body) -> Request<'a> { Request::new("POST", url).body(body) }
pub fn put<'a>(url: &str, body: Body) -> Request<'a> { Request::new("PUT", url).body(body) }

impl<'a> Request<'a> {
    pub fn new(method: &'a str, url: &str) -> Request<'a> {
        Request { method, url: url.into(), headers: vec![], body: Body::default(), cancel: Cancel::new(), timeout: Duration::from_secs(30), sent: None }
    }
    pub fn header(mut self, name: &str, value: &str) -> Self { self.headers.push((name.into(), value.into())); self }
    pub fn body(mut self, body: Body) -> Self { self.body = body; self }
    pub fn cancel(mut self, c: &Cancel) -> Self { self.cancel = c.clone(); self }
    /// The longest silence allowed while sending, waiting for the answer and reading it (30 s).
    pub fn timeout(mut self, t: Duration) -> Self { self.timeout = t; self }
    /// Follows the upload.
    pub fn on_sent(mut self, f: impl FnMut(u64, u64) + 'a) -> Self { self.sent = Some(Box::new(f)); self }

    /// Sends it and gives the answer as soon as its head is here, whatever its status (see `Response::ok`).
    pub fn send(mut self) -> Result<Response> {
        let url = split(&self.url).ok_or(Error::BadUrl)?;
        if self.headers.iter().any(|(n, v)| n.is_empty() || n.contains([':', '\r', '\n']) || v.contains(['\r', '\n', '\0'])) { return Err(Error::Windows(ERROR_WINHTTP_INVALID_HEADER)); }
        let ms = self.timeout.as_millis().clamp(1000, i32::MAX as u128) as i32;
        let len = self.body.len();
        for _ in 0..4 {
            if self.cancel.is_cancelled() { return Err(Error::Cancelled); }
            let wire = Wire::open(&url, self.method, ms, &self.cancel)?;
            let mut heads = String::new();
            for (n, v) in &self.headers { heads.push_str(&format!("{n}: {v}\r\n")); }
            if let Some(k) = &self.body.kind { heads.push_str(&format!("Content-Type: {k}\r\n")); }
            // Above 4 GB the length no longer fits the call: the header says it.
            let total = if len > u32::MAX as u64 { heads.push_str(&format!("Content-Length: {len}\r\n")); WINHTTP_IGNORE_REQUEST_TOTAL_LENGTH } else { len as u32 };
            if !heads.is_empty() {
                let h: Vec<u16> = heads.encode_utf16().collect();
                unsafe { WinHttpAddRequestHeaders(wire.request, &h, WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE) }.map_err(Error::win)?;
            }
            wire.run(WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE, || unsafe { WinHttpSendRequest(wire.request, None, None, 0, total, wire.context()) })?;
            match self.send_body(&wire, len).and_then(|_| wire.run(WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE, || unsafe { WinHttpReceiveResponse(wire.request, std::ptr::null_mut()) })) {
                Err(Error::Windows(ERROR_WINHTTP_RESEND_REQUEST)) => continue, // a sign-in or a dropped connection: from the start
                Err(e) => return Err(e),
                Ok(_) => return Response::new(wire),
            }
        }
        Err(Error::Windows(ERROR_WINHTTP_RESEND_REQUEST))
    }

    fn send_body(&mut self, wire: &Wire, total: u64) -> Result<()> {
        let mut done = 0;
        for part in &self.body.parts {
            let mut from: Box<dyn Read> = match part {
                Chunk::Bytes(b) => Box::new(&b[..]),
                Chunk::File(p, len) => Box::new(File::open(p)?.take(*len)),
            };
            let mut left = match part { Chunk::Bytes(b) => b.len() as u64, Chunk::File(_, n) => *n };
            while left > 0 {
                // Nothing runs in WinHTTP here: the buffer is this thread's.
                let n = from.read(unsafe { wire.buffer() })?;
                if n == 0 { return Err(Error::Io(io::ErrorKind::UnexpectedEof.into())); } // the file was cut short meanwhile
                let p = wire.ctx.buf.get() as *const c_void;
                wire.run(WINHTTP_CALLBACK_STATUS_WRITE_COMPLETE, || unsafe { WinHttpWriteData(wire.request, Some(p), n as u32, std::ptr::null_mut()) })?;
                left -= n as u64;
                done += n as u64;
                if let Some(f) = &mut self.sent { f(done, total); }
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- the wire

/// What WinHTTP's threads and ours share: the last thing that ended, and the buffer it reads into or writes from. WinHTTP
/// holds its own count until the handle's last callback, so nothing it still uses is ever freed.
struct Ctx { state: Mutex<State>, bell: Condvar, buf: UnsafeCell<[u8; BUFFER]> }
#[derive(Default)]
struct State { ended: Option<std::result::Result<(u32, usize), u32>>, stop: bool }
unsafe impl Send for Ctx {}
unsafe impl Sync for Ctx {}

unsafe extern "system" fn called(_: *mut c_void, ctx: usize, status: u32, info: *mut c_void, len: u32) {
    if ctx == 0 { return; }
    let raw = ctx as *const Ctx;
    if status == WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING {
        drop(unsafe { Arc::from_raw(raw) });
        return;
    }
    let ended = match status {
        WINHTTP_CALLBACK_STATUS_REQUEST_ERROR => Err(if info.is_null() { ERROR_WINHTTP_INTERNAL_ERROR } else { unsafe { (*(info as *const WINHTTP_ASYNC_RESULT)).dwError } }),
        WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE | WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE | WINHTTP_CALLBACK_STATUS_WRITE_COMPLETE | WINHTTP_CALLBACK_STATUS_READ_COMPLETE => Ok((status, len as usize)),
        _ => return,
    };
    let ctx = unsafe { &*raw };
    held(&ctx.state).ended = Some(ended);
    ctx.bell.notify_all();
}

struct Wire { session: *mut c_void, connect: *mut c_void, request: *mut c_void, ctx: Arc<Ctx>, patience: Duration, _stop: OnCancel }
unsafe impl Send for Wire {}

impl Wire {
    fn open(url: &Url, method: &str, ms: i32, cancel: &Cancel) -> Result<Wire> {
        let ctx: Arc<Ctx> = Arc::new(Ctx { state: Mutex::default(), bell: Condvar::new(), buf: UnsafeCell::new([0; BUFFER]) });
        let c = Arc::downgrade(&ctx);
        let stop = cancel.on_cancel(move || if let Some(c) = c.upgrade() { held(&c.state).stop = true; c.bell.notify_all(); });
        let mut w = Wire { session: std::ptr::null_mut(), connect: std::ptr::null_mut(), request: std::ptr::null_mut(), ctx, patience: Duration::from_millis(ms as u64 * 3 + 30_000), _stop: stop };
        unsafe {
            let agent = wide(format!("Rune/{}", rune_core::info::VERSION));
            w.session = WinHttpOpen(PCWSTR(agent.as_ptr()), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, WINHTTP_FLAG_ASYNC);
            if w.session.is_null() { return Err(Error::last()); }
            let set = |h: *mut c_void, option: u32, value: u32| WinHttpSetOption(Some(h), option, Some(&value.to_le_bytes()));
            // TLS 1.3 where Windows has it, 1.2 everywhere, nothing older; HTTP/2 when the server speaks it.
            if set(w.session, WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3).is_err() {
                let _ = set(w.session, WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2);
            }
            let _ = set(w.session, WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL, WINHTTP_PROTOCOL_FLAG_HTTP2);
            WinHttpSetTimeouts(w.session, ms.min(15_000), ms.min(15_000), ms, ms).map_err(Error::win)?;
            w.connect = WinHttpConnect(w.session, PCWSTR(wide(&url.host).as_ptr()), url.port, 0);
            if w.connect.is_null() { return Err(Error::last()); }
            w.request = WinHttpOpenRequest(w.connect, PCWSTR(wide(method).as_ptr()), PCWSTR(wide(&url.path).as_ptr()), None, None, std::ptr::null(), if url.secure { WINHTTP_FLAG_SECURE } else { Default::default() });
            if w.request.is_null() { return Err(Error::last()); }
            // The context goes in before the callback: every callback then has it, the closing one too, which gives this count back.
            let raw = Arc::into_raw(w.ctx.clone()) as usize;
            if let Err(e) = WinHttpSetOption(Some(w.request), WINHTTP_OPTION_CONTEXT_VALUE, Some(&raw.to_le_bytes())) {
                drop(Arc::from_raw(raw as *const Ctx));
                return Err(Error::win(e));
            }
            WinHttpSetStatusCallback(w.request, Some(called), EVENTS, 0);
        }
        Ok(w)
    }
    fn context(&self) -> usize { Arc::as_ptr(&self.ctx) as usize }
    /// Only while no operation runs.
    #[allow(clippy::mut_from_ref)]
    unsafe fn buffer(&self) -> &mut [u8; BUFFER] { unsafe { &mut *self.ctx.buf.get() } }

    /// Starts an operation and waits until it ended (`want`), failed, or was cancelled. Gives the bytes it moved.
    fn run(&self, want: u32, start: impl FnOnce() -> windows::core::Result<()>) -> Result<usize> {
        {
            let mut s = held(&self.ctx.state);
            if s.stop { return Err(Error::Cancelled); }
            s.ended = None;
        }
        start().map_err(Error::win)?;
        let mut s = held(&self.ctx.state);
        loop {
            if s.stop { return Err(Error::Cancelled); }
            match s.ended.take() {
                Some(Ok((status, n))) if status == want => return Ok(n),
                Some(Err(code)) => return Err(Error::code(code)),
                _ => {}
            }
            // WinHTTP's own time limits end a silent server; this one only covers a callback that never comes.
            let (next, late) = self.ctx.bell.wait_timeout(s, self.patience).unwrap_or_else(|e| e.into_inner());
            if late.timed_out() && next.ended.is_none() { return Err(Error::Timeout); }
            s = next;
        }
    }
}
impl Drop for Wire {
    fn drop(&mut self) {
        for h in [self.request, self.connect, self.session] { if !h.is_null() { unsafe { let _ = WinHttpCloseHandle(h); } } }
    }
}

// ---------------------------------------------------------------- what comes back

pub struct Response { pub status: u16, headers: Vec<(String, String)>, wire: Wire, have: std::ops::Range<usize>, ended: bool }

impl Response {
    fn new(wire: Wire) -> Result<Response> {
        let (mut status, mut n) = (0u32, 4u32);
        let mut raw = vec![0u16; 1 << 15];
        unsafe {
            WinHttpQueryHeaders(wire.request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, None, Some(&mut status as *mut u32 as _), &mut n, std::ptr::null_mut()).map_err(Error::win)?;
            let mut size = raw.len() as u32 * 2;
            if WinHttpQueryHeaders(wire.request, WINHTTP_QUERY_RAW_HEADERS_CRLF, None, Some(raw.as_mut_ptr() as _), &mut size, std::ptr::null_mut()).is_err() { size = 0; }
            raw.truncate(size as usize / 2);
        }
        let headers = String::from_utf16_lossy(&raw).lines().skip(1).filter_map(|l| l.split_once(':')).map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
        Ok(Response { status: status as u16, headers, wire, have: 0..0, ended: false })
    }
    pub fn header(&self, name: &str) -> Option<&str> { self.headers.iter().find(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1.as_str()) }
    /// The body's length, when the server says it.
    pub fn length(&self) -> Option<u64> { self.header("content-length")?.parse().ok() }
    /// Itself for a 2xx status, `Error::Status` for any other.
    pub fn ok(self) -> Result<Response> { if (200..300).contains(&self.status) { Ok(self) } else { Err(Error::Status(self.status)) } }

    /// The next bytes, at most 64 KB; empty at the end.
    pub fn chunk(&mut self) -> Result<&[u8]> {
        if self.have.is_empty() && !self.ended {
            let p = self.wire.ctx.buf.get() as *mut c_void;
            let n = self.wire.run(WINHTTP_CALLBACK_STATUS_READ_COMPLETE, || unsafe { WinHttpReadData(self.wire.request, p, BUFFER as u32, std::ptr::null_mut()) })?;
            self.have = 0..n.min(BUFFER);
            self.ended = n == 0;
        }
        let r = std::mem::take(&mut self.have);
        Ok(&unsafe { self.wire.buffer() }[r])
    }
    /// The whole body; `Error::TooBig` above `most` bytes.
    pub fn bytes(mut self, most: usize) -> Result<Vec<u8>> {
        let mut all = Vec::with_capacity(self.length().unwrap_or(0).min(most as u64) as usize);
        loop {
            let c = self.chunk()?;
            if c.is_empty() { return Ok(all); }
            if all.len() + c.len() > most { return Err(Error::TooBig); }
            all.extend_from_slice(c);
        }
    }
    pub fn text(self, most: usize) -> Result<String> { Ok(String::from_utf8_lossy(&self.bytes(most)?).into_owned()) }
    pub fn json(self, most: usize) -> Result<serde_json::Value> {
        serde_json::from_slice(&self.bytes(most)?).map_err(|_| Error::Corrupt)
    }
}
impl Read for Response {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        if self.have.is_empty() {
            let n = self.chunk().map_err(|e| io::Error::other(e.to_string()))?.len();
            self.have = 0..n;
        }
        let n = self.have.len().min(to.len());
        let at = self.have.start;
        to[..n].copy_from_slice(&unsafe { self.wire.buffer() }[at..at + n]);
        self.have.start += n;
        Ok(n)
    }
}

// ---------------------------------------------------------------- files

/// A file to download: written beside its place as `<name>.part`, which a later try goes on from; put in place only whole
/// and verified. A lost connection is tried again by itself.
pub struct Download {
    pub url: String,
    pub to: PathBuf,
    /// The size and SHA-256 (hexadecimal) it must have, when known.
    pub size: Option<u64>,
    pub sha256: Option<String>,
    /// Never more than this many bytes.
    pub most: u64,
    pub cancel: Cancel,
}
impl Download {
    pub fn new(url: &str, to: &Path) -> Download {
        Download { url: url.into(), to: to.into(), size: None, sha256: None, most: 8 << 30, cancel: Cancel::new() }
    }
    /// `progress`: the bytes here and, when known, how many there will be.
    pub fn run(&self, mut progress: impl FnMut(u64, Option<u64>)) -> Result<()> {
        let (part, tag) = (beside(&self.to, ".part"), beside(&self.to, ".part.tag"));
        if let Some(d) = self.to.parent() { std::fs::create_dir_all(d)?; }
        let (mut tries, mut fresh, mut reached) = (0, false, 0);
        loop {
            match self.once(&part, &tag, &mut progress) {
                Ok(()) => {
                    let _ = std::fs::remove_file(&tag);
                    std::fs::rename(&part, &self.to)?;
                    return Ok(());
                }
                Err(Error::Corrupt) => {
                    // What an earlier try left may not belong to this file: once more from nothing.
                    let resumed = tag.exists();
                    let _ = std::fs::remove_file(&part);
                    let _ = std::fs::remove_file(&tag);
                    if fresh || !resumed { return Err(Error::Corrupt); }
                    fresh = true;
                }
                Err(e) if e.passing() => {
                    let now = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                    if now > reached { (tries, reached) = (0, now); } // it goes on: a bad line, not a dead one
                    tries += 1;
                    if tries > 4 { return Err(e); }
                    if !self.cancel.sleep(Duration::from_secs(1 << (tries - 1))) { return Err(Error::Cancelled); }
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn once(&self, part: &Path, tag: &Path, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        // One writer at a time (FILE_SHARE_READ): two downloads of the same file never mix.
        let mut file = OpenOptions::new().create(true).read(true).write(true).truncate(false).share_mode(1).open(part)?;
        let mut have = file.metadata()?.len();
        let known = std::fs::read_to_string(tag).unwrap_or_default();
        if known.is_empty() || self.size.is_some_and(|s| have > s) { have = 0; }
        let mut sum = hash::Sha256::new().map_err(Error::win)?;
        if have > 0 && self.size == Some(have) {
            hash_file(&mut file, have, &mut sum, &self.cancel)?; // only the check was missing
            return self.verify(have, sum);
        }
        let mut ask = get(&self.url).cancel(&self.cancel).header("Accept-Encoding", "identity");
        if have > 0 { ask = ask.header("Range", &format!("bytes={have}-")).header("If-Range", &known); }
        let mut answer = ask.send()?;
        if answer.status == 416 { return Err(Error::Corrupt); }
        let goes_on = have > 0 && answer.status == 206 && answer.header("content-range").and_then(range_start) == Some(have);
        if have > 0 && answer.status == 206 && !goes_on { return Err(Error::Corrupt); }
        answer = answer.ok()?;
        if goes_on { hash_file(&mut file, have, &mut sum, &self.cancel)?; } else {
            have = 0;
            file.set_len(0)?;
            file.seek(SeekFrom::Start(0))?;
            // Only a strong mark says that the rest belongs to the same bytes.
            let mark = answer.header("etag").filter(|e| !e.starts_with("W/")).or_else(|| answer.header("last-modified")).unwrap_or("").to_string();
            std::fs::write(tag, mark)?;
        }
        let total = answer.length().map(|l| l + have).or(self.size);
        if total.is_some_and(|t| t > self.most) { return Err(Error::TooBig); }
        if let (Some(t), Some(s)) = (total, self.size) && t != s { return Err(Error::Corrupt); }
        progress(have, total);
        loop {
            let c = answer.chunk()?;
            if c.is_empty() { break; }
            file.write_all(c)?;
            sum.update(c);
            have += c.len() as u64;
            if have > self.most { return Err(Error::TooBig); }
            progress(have, total);
        }
        if total.is_some_and(|t| have < t) { return Err(Error::Offline(ERROR_WINHTTP_CONNECTION_ERROR)); }
        file.sync_data()?;
        self.verify(have, sum)
    }
    fn verify(&self, have: u64, sum: hash::Sha256) -> Result<()> {
        let digest = hash::hex(&sum.finish().map_err(Error::win)?);
        let good = self.size.is_none_or(|s| s == have) && self.sha256.as_ref().is_none_or(|s| s.trim().eq_ignore_ascii_case(&digest));
        if good { Ok(()) } else { Err(Error::Corrupt) }
    }
}
fn beside(p: &Path, end: &str) -> PathBuf { let mut s = p.as_os_str().to_owned(); s.push(end); s.into() }
/// "bytes 100-199/200" starts at 100.
fn range_start(v: &str) -> Option<u64> { v.trim().strip_prefix("bytes ")?.split('-').next()?.parse().ok() }
fn hash_file(file: &mut File, len: u64, sum: &mut hash::Sha256, cancel: &Cancel) -> Result<()> {
    file.seek(SeekFrom::Start(0))?;
    let (mut b, mut left) = (vec![0; BUFFER], len);
    while left > 0 {
        if cancel.is_cancelled() { return Err(Error::Cancelled); }
        let n = file.read(&mut b[..left.min(BUFFER as u64) as usize])?;
        if n == 0 { return Err(Error::Corrupt); }
        sum.update(&b[..n]);
        left -= n as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    /// A tiny server: answers each connection with what `reply` gives for the request's head and body.
    fn server(reply: impl Fn(&str, &[u8]) -> Vec<u8> + Send + 'static) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || for s in l.incoming() {
            let Ok(mut s) = s else { return };
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut head, mut len) = (String::new(), 0);
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" { break; }
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") { len = n.trim().parse().unwrap(); }
                head.push_str(&line);
            }
            let mut body = vec![0; len];
            if r.read_exact(&mut body).is_err() { continue; }
            let _ = s.write_all(&reply(&head, &body));
        });
        at
    }
    fn answer(status: &str, more: &str, body: &[u8]) -> Vec<u8> {
        let mut v = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n{more}Connection: close\r\n\r\n", body.len()).into_bytes();
        v.extend_from_slice(body);
        v
    }
    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rune-http-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn addresses_are_checked() {
        assert!(split("http://example.com/").is_none(), "only https goes out");
        assert!(split("https://user@evil.com/").is_none());
        assert!(split("https://a.com/x\r\nHost: b").is_none());
        assert!(split("ftp://a.com").is_none());
        let u = split("https://a.com?q=é ü#part").unwrap();
        assert_eq!((u.path.as_str(), u.port), ("/?q=%C3%A9%20%C3%BC", 443));
        assert_eq!(encode("#a b/ع"), "%23a%20b%2F%D8%B9");
    }
    #[test]
    fn gets_posts_and_forms() {
        let at = server(|head, body| if head.starts_with("GET /missing") { answer("404 Not Found", "", b"no") } else { answer("200 OK", "X-Test: yes\r\n", &[head.as_bytes(), b"|", body].concat()) });
        let r = get(&format!("{at}/hello")).header("X-One", "1").send().unwrap();
        assert_eq!((r.status, r.header("x-test")), (200, Some("yes")));
        let t = r.text(10_000).unwrap();
        assert!(t.starts_with("GET /hello") && t.contains("X-One: 1") && t.contains("Rune/"), "{t}");
        assert!(matches!(get(&format!("{at}/missing")).send().unwrap().ok(), Err(Error::Status(404))));
        assert!(matches!(get(&at).send().unwrap().bytes(3), Err(Error::TooBig)));
        let d = folder("form");
        let f = d.join("a.bin");
        std::fs::write(&f, vec![7u8; 200_000]).unwrap();
        let mut seen = vec![];
        let form = Body::form().field("title", "x").file_field("file", &f, "ع\".mp4", "video/mp4").unwrap().done();
        let total = form.len();
        let got = post(&at, form).on_sent(|a, b| seen.push((a, b))).send().unwrap().bytes(1 << 20).unwrap();
        let text = String::from_utf8_lossy(&got).into_owned();
        assert!(text.contains("name=\"title\"\r\n\r\nx\r\n") && text.contains("filename=\"ع%22.mp4\"") && text.contains("multipart/form-data; boundary=rune-"));
        assert_eq!(got.iter().filter(|&&b| b == 7).count(), 200_000);
        assert_eq!(*seen.last().unwrap(), (total, total));
        assert!(seen.windows(2).all(|w| w[0].0 < w[1].0));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn cancelling_ends_a_silent_request() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", l.local_addr().unwrap());
        let c = Cancel::new();
        let d = c.clone();
        let t = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(300)); d.cancel(); });
        let start = std::time::Instant::now();
        assert!(matches!(get(&url).cancel(&c).send(), Err(Error::Cancelled)));
        assert!(start.elapsed() < Duration::from_secs(5));
        t.join().unwrap();
        assert!(!c.sleep(Duration::from_secs(60)));
    }
    #[test]
    fn a_download_resumes_and_is_verified() {
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let sum = hash::hex(&hash::sha256(&data).unwrap());
        let served = data.clone();
        let asked = Arc::new(Mutex::new(vec![]));
        let log = asked.clone();
        let at = server(move |head, _| {
            let from = head.lines().find_map(|l| l.strip_prefix("Range: bytes=")?.trim_end_matches('-').parse::<usize>().ok());
            log.lock().unwrap().push(from);
            match from {
                Some(n) => answer("206 Partial Content", &format!("ETag: \"v1\"\r\nContent-Range: bytes {n}-{}/{}\r\n", served.len() - 1, served.len()), &served[n..]),
                // The line drops after 100 000 bytes.
                None => { let mut v = answer("200 OK", "ETag: \"v1\"\r\n", &served); let head = v.len() - served.len(); v.truncate(head + 100_000); v }
            }
        });
        let d = folder("resume");
        let mut job = Download::new(&format!("{at}/f"), &d.join("f.bin"));
        job.size = Some(data.len() as u64);
        job.sha256 = Some(sum.to_uppercase());
        let mut last = (0, None);
        job.run(|a, b| last = (a, b)).unwrap();
        assert_eq!(std::fs::read(d.join("f.bin")).unwrap(), data);
        assert_eq!(last, (300_000, Some(300_000)));
        let asked = asked.lock().unwrap();
        assert!(asked.len() == 2 && asked[0].is_none() && asked[1].is_some_and(|n| n > 0), "{asked:?}");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "nothing left beside it");
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn a_wrong_file_is_never_put_in_place() {
        let at = server(|_, _| answer("200 OK", "", b"something else"));
        let d = folder("wrong");
        let mut job = Download::new(&at, &d.join("f.bin"));
        job.sha256 = Some("00".repeat(32));
        assert!(matches!(job.run(|_, _| {}), Err(Error::Corrupt)));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
        std::fs::remove_dir_all(d).unwrap();
    }
}
