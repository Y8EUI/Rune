//! "Send to phone": hands clips and screenshots to a phone on the same network. A page at an address with a one-time key, only on this PC's
//! home network address, for the first device that opens it, for ten minutes at most, and until every file was saved once. Nothing about
//! it (the address, the key, the device) is ever logged.
use crate::job::{Cancel, Result, ShareError};
use rune_core::text;
use rune_win::{hash, http};
use qrcodegen::{QrCode, QrCodeEcc};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::Win32::NetworkManagement::IpHelper::{GetAdaptersInfo, IP_ADAPTER_INFO, IP_ADDR_STRING};

/// How long a code works.
pub const LIFE: Duration = Duration::from_secs(600);
/// The most connections at once; a phone's player opens a few.
const ROOM: usize = 16;
/// Of one device's: another one on the network that only holds connections open leaves the phone its places.
const EACH: usize = 8;
const HEAD: usize = 8192;

/// A file for the phone and the name it is saved under (without its extension).
#[derive(Clone, Debug, PartialEq)]
pub struct PhoneFile { pub path: PathBuf, pub name: String }
impl PhoneFile {
    /// Under its own file name.
    pub fn new(path: &Path) -> PhoneFile { PhoneFile { path: path.into(), name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned() } }
    fn kind(&self) -> (&'static str, &'static str) {
        let e = self.path.extension().unwrap_or_default().to_ascii_lowercase();
        match e.to_str().unwrap_or("") { "png" => ("png", "image/png"), "jpg" | "jpeg" => ("jpg", "image/jpeg"), "gif" => ("gif", "image/gif"), _ => ("mp4", "video/mp4") }
    }
}

/// What the phone did last.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Waiting,
    Opened,
    /// The share of all the files that is on the phone, and how many are there whole.
    Saving { share: f32, files: usize },
    /// All of them; the code takes no one else.
    Saved,
    /// Its time is up.
    Expired,
}

/// The code to scan: `size` x `size` squares, true is dark. Leave four light squares around it.
#[derive(Clone, Debug, PartialEq)]
pub struct Qr { pub size: usize, pub dark: Vec<bool> }
/// Any text (a link too) as a code; None: too long for one.
pub fn qr(text: &str) -> Option<Qr> {
    let q = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let n = q.size();
    Some(Qr { size: n as usize, dark: (0..n * n).map(|i| q.get_module(i % n, i / n)).collect() })
}

struct Served { file: PhoneFile, size: AtomicU64, at: AtomicU64, saved: AtomicBool }
struct Inner {
    files: Vec<Served>,
    title: String,
    key: String,
    at: SocketAddr,
    /// New visitors are no longer taken (its time is up, or all is saved).
    closed: AtomicBool,
    /// Everything stops, downloads under way too: the card was closed.
    stop: Cancel,
    device: Mutex<Option<IpAddr>>,
    /// Who has a connection now, one entry each.
    room: Mutex<Vec<IpAddr>>,
    step: Mutex<(Step, Option<Arc<dyn Fn() + Send + Sync>>)>,
}
fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// Serves while it lives; dropping it ends everything.
pub struct PhoneServer(Arc<Inner>);

impl PhoneServer {
    /// Starts it on this PC's home network address. `title` heads the page. An error of "share.phone.noNetwork": there is none.
    pub fn start(files: Vec<PhoneFile>, title: &str) -> Result<PhoneServer> {
        let ip = pick(&adapters()).ok_or_else(|| ShareError::new("share.phone.noNetwork", "no private address"))?;
        PhoneServer::start_on(ip, files, title, LIFE)
    }
    fn start_on(ip: Ipv4Addr, files: Vec<PhoneFile>, title: &str, life: Duration) -> Result<PhoneServer> {
        if files.is_empty() { return Err(ShareError::new("share.err.gone", "no files")); }
        let failed = |e: io::Error| ShareError::new("share.phone.noNetwork", e);
        let listener = TcpListener::bind((ip, 0)).map_err(failed)?;
        let inner = Arc::new(Inner {
            files: files.into_iter().map(|f| Served { size: AtomicU64::new(std::fs::metadata(&f.path).map(|m| m.len()).unwrap_or(0)), file: f, at: AtomicU64::new(0), saved: AtomicBool::new(false) }).collect(),
            title: title.into(), key: hash::hex(&hash::random::<16>()?), at: listener.local_addr().map_err(failed)?,
            closed: AtomicBool::new(false), stop: Cancel::new(), device: Mutex::new(None), room: Mutex::new(vec![]), step: Mutex::new((Step::Waiting, None)),
        });
        let thread = |name: &str, f: Box<dyn FnOnce() + Send>| std::thread::Builder::new().name(name.into()).spawn(f).map(|_| ());
        let (a, b) = (inner.clone(), inner.clone());
        thread("phone", Box::new(move || a.accept(listener)))?;
        thread("phone time", Box::new(move || if b.stop.sleep(life) && b.close() { b.tell(Step::Expired) }))?;
        Ok(PhoneServer(inner))
    }
    /// What the phone opens. Not for the log.
    pub fn url(&self) -> String { format!("http://{}/{}", self.0.at, self.0.key) }
    pub fn qr(&self) -> Option<Qr> { qr(&self.url()) }
    pub fn step(&self) -> Step { held(&self.0.step).0 }
    /// Called on a work thread at every new step (a saving: at each whole percent), and once now.
    pub fn on_change(&self, wake: impl Fn() + Send + Sync + 'static) {
        let w: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        held(&self.0.step).1 = Some(w.clone());
        w();
    }
}
impl Drop for PhoneServer { fn drop(&mut self) { self.0.stop.cancel(); self.0.close(); } }

/// A place among the connections.
struct Seat(Arc<Inner>, IpAddr);
impl Seat {
    /// None: no room for this one now, or it is not the device the code is for.
    fn take(of: &Arc<Inner>, ip: IpAddr) -> Option<Seat> {
        if held(&of.device).is_some_and(|d| d != ip) { return None; }
        let mut room = held(&of.room);
        if room.len() >= ROOM || room.iter().filter(|i| **i == ip).count() >= EACH { return None; }
        room.push(ip);
        Some(Seat(of.clone(), ip))
    }
}
impl Drop for Seat { fn drop(&mut self) { let mut r = held(&self.0.room); if let Some(i) = r.iter().position(|i| *i == self.1) { r.swap_remove(i); } } }

impl Inner {
    fn tell(&self, step: Step) {
        let wake = {
            let mut s = held(&self.step);
            // Once all is saved nothing takes that back.
            if s.0 == step || s.0 == Step::Saved { return; }
            s.0 = step;
            s.1.clone()
        };
        if let Some(w) = wake { w(); }
    }
    /// Takes no one new; true the first time.
    fn close(&self) -> bool {
        if self.closed.swap(true, Ordering::AcqRel) { return false; }
        // The accepting thread sleeps in Windows until someone comes: that is us now.
        let _ = TcpStream::connect_timeout(&self.at, Duration::from_secs(1));
        true
    }
    fn accept(self: Arc<Inner>, listener: TcpListener) {
        loop {
            let next = listener.accept();
            if self.closed.load(Ordering::Acquire) { return; }
            let Ok((stream, from)) = next else { if !self.stop.sleep(Duration::from_millis(100)) { return; } continue };
            let Some(seat) = Seat::take(&self, from.ip()) else { continue }; // busy: a phone asks again
            let _ = std::thread::Builder::new().name("phone page".into()).stack_size(256 << 10).spawn(move || {
                let _ = seat.0.serve(&stream, from.ip());
                let _ = stream.shutdown(Shutdown::Write);
            });
        }
    }
    /// The first device that opens the code is the one it is for.
    fn admits(&self, ip: IpAddr) -> bool { *held(&self.device).get_or_insert(ip) == ip }

    fn serve(&self, mut s: &TcpStream, from: IpAddr) -> io::Result<()> {
        s.set_write_timeout(Some(Duration::from_secs(30)))?;
        let Some(ask) = read_ask(s)? else { return plain(s, "400 Bad Request") };
        if !ask.get && !ask.head { return plain(s, "405 Method Not Allowed"); }
        let (path, query) = ask.path.split_once('?').unwrap_or((&ask.path, ""));
        let what = path.strip_prefix('/').and_then(|p| p.split_at_checked(self.key.len())).filter(|(k, _)| same(k, &self.key)).map(|x| x.1);
        let file = what.and_then(|w| w.strip_prefix('/')).and_then(|w| (0..self.files.len()).find(|&i| self.part(i) == w));
        if (what != Some("") && file.is_none()) || !self.admits(from) { return plain(s, "404 Not Found"); }
        if let Some(i) = file { return self.send(s, i, &ask, query == "save=1"); }
        let nonce = hash::hex(&hash::random::<12>().map_err(io::Error::other)?);
        let body = self.page(&nonce);
        write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
            Content-Security-Policy: default-src 'none'; img-src 'self'; media-src 'self'; style-src 'nonce-{nonce}'; script-src 'nonce-{nonce}'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n{PRIVATE}\r\n", body.len())?;
        if ask.head { return Ok(()); }
        s.write_all(body.as_bytes())?;
        if self.step_now() == Step::Waiting { self.tell(Step::Opened); }
        Ok(())
    }
    fn step_now(&self) -> Step { held(&self.step).0 }
    /// A file's name in the address: its number and kind.
    fn part(&self, i: usize) -> String { format!("{i}.{}", self.files[i].file.kind().0) }

    fn page(&self, nonce: &str) -> String {
        let many = self.files.len() > 1;
        let save = safe(&text::t("share.phone.save"));
        let mut files = String::new();
        for (i, f) in self.files.iter().enumerate() {
            let (src, name) = (format!("/{}/{}", self.key, self.part(i)), safe(&f.file.name));
            files += "<figure>";
            // An iPhone shows a video's first picture only when told where to start.
            files += &if f.file.kind().0 == "mp4" { format!("<video src=\"{src}#t=0.1\" controls playsinline preload=\"metadata\"></video>") } else { format!("<img src=\"{src}\" alt=\"\">") };
            if many { files += &format!("<figcaption><span dir=\"auto\">{name}</span><a class=\"s\" href=\"{src}?save=1\" download>{save}</a></figcaption>"); }
            files += "</figure>";
        }
        let all = if many { safe(&text::tf("share.phone.saveAll", &[&self.files.len().to_string()])) } else { save };
        let first = format!("/{}/{}?save=1", self.key, self.part(0));
        fill(include_str!("phone.html"), &[("lang", text::language()), ("dir", if text::rtl() { "rtl" } else { "ltr" }), ("title", &safe(&self.title)), ("nonce", nonce),
            ("class", if many { "many" } else { "one" }), ("files", &files), ("first", &first), ("all", &all)])
    }

    fn send(&self, mut s: &TcpStream, i: usize, ask: &Ask, save: bool) -> io::Result<()> {
        let f = &self.files[i];
        // Open to be renamed or deleted meanwhile, as any file being read.
        let Ok(mut file) = std::fs::OpenOptions::new().read(true).share_mode(7).open(&f.file.path) else { return plain(s, "404 Not Found") };
        let size = file.metadata()?.len();
        f.size.store(size, Ordering::Relaxed);
        let range = ask.range.as_deref().map(|r| range(r, size));
        let (from, to, status) = match range {
            Some(None) => return write!(s, "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{size}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            Some(Some((a, b))) => (a, b + 1, "206 Partial Content"),
            None => (0, size, "200 OK"),
        };
        let mut head = format!("HTTP/1.1 {status}\r\nContent-Type: {}\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{PRIVATE}", f.file.kind().1, to - from);
        if range.is_some() { head += &format!("Content-Range: bytes {from}-{}/{size}\r\n", to - 1); }
        if save {
            let kind = f.file.kind().0;
            head += &format!("Content-Disposition: attachment; filename=\"rune-{i}.{kind}\"; filename*=UTF-8''{}.{kind}\r\n", http::encode(&f.file.name));
        }
        head += "\r\n";
        s.write_all(head.as_bytes())?;
        if ask.head { return Ok(()); }
        self.stream(s, &mut file, from, to, save.then_some(f))?;
        if save && from == 0 && to == size { self.saved(f); }
        Ok(())
    }
    fn stream(&self, mut s: &TcpStream, file: &mut File, from: u64, to: u64, saving: Option<&Served>) -> io::Result<()> {
        file.seek(SeekFrom::Start(from))?;
        let mut b = vec![0; 1 << 17];
        let (mut at, mut percent) = (from, u64::MAX);
        while at < to {
            if self.stop.is_cancelled() { return Err(io::ErrorKind::Interrupted.into()); }
            let n = file.read(&mut b[..(to - at).min(1 << 17) as usize])?;
            if n == 0 { return Err(io::ErrorKind::UnexpectedEof.into()); }
            s.write_all(&b[..n])?;
            at += n as u64;
            let Some(f) = saving else { continue };
            f.at.store(at, Ordering::Relaxed);
            let share = self.share();
            if (share * 100.0) as u64 != percent { percent = (share * 100.0) as u64; self.tell(Step::Saving { share, files: self.whole() }); }
        }
        Ok(())
    }
    fn share(&self) -> f32 {
        let (at, all) = self.files.iter().fold((0u64, 0u64), |(a, b), f| { let s = f.size.load(Ordering::Relaxed); (a + f.at.load(Ordering::Relaxed).min(s), b + s) });
        if all == 0 { 1.0 } else { (at as f64 / all as f64) as f32 }
    }
    fn whole(&self) -> usize { self.files.iter().filter(|f| f.saved.load(Ordering::Acquire)).count() }
    /// One was saved from its first byte to its last. All of them: the code has done its job.
    fn saved(&self, f: &Served) {
        f.saved.store(true, Ordering::Release);
        if self.whole() == self.files.len() { self.close(); self.tell(Step::Saved); } else { self.tell(Step::Saving { share: self.share(), files: self.whole() }); }
    }
}

/// The address goes nowhere else, and the browser takes each thing as what it says it is.
const PRIVATE: &str = "Referrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n";
fn plain(mut s: &TcpStream, status: &str) -> io::Result<()> { write!(s, "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n") }

/// As long to compare whatever is wrong with it.
fn same(a: &str, b: &str) -> bool { a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0 }
fn safe(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() { match c { '&' => out += "&amp;", '<' => out += "&lt;", '>' => out += "&gt;", '"' => out += "&quot;", '\'' => out += "&#39;", c => out.push(c) } }
    out
}
/// Puts each value in place of its {name}, in one pass: a value holding "{all}" stays as it is.
fn fill(page: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(page.len() + 1024);
    let mut rest = page;
    while let Some(i) = rest.find('{') {
        out += &rest[..i];
        rest = &rest[i..];
        match values.iter().find(|(n, _)| rest[1..].strip_prefix(n).is_some_and(|r| r.starts_with('}'))) {
            Some((n, v)) => { out += v; rest = &rest[n.len() + 2..]; }
            None => { out.push('{'); rest = &rest[1..]; }
        }
    }
    out + rest
}

#[derive(Debug, PartialEq)]
struct Ask { get: bool, head: bool, path: String, range: Option<String> }
/// A request's head, in ten seconds and 8 KB at most; None: not one.
fn read_ask(mut s: &TcpStream) -> io::Result<Option<Ask>> {
    let until = Instant::now() + Duration::from_secs(10);
    let (mut b, mut n) = ([0u8; HEAD], 0);
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() { return Err(io::ErrorKind::TimedOut.into()); }
        s.set_read_timeout(Some(left))?;
        let got = s.read(&mut b[n..])?;
        if got == 0 { return if n == 0 { Err(io::ErrorKind::UnexpectedEof.into()) } else { Ok(None) }; }
        let from = n.saturating_sub(3);
        n += got;
        if let Some(i) = b[from..n].windows(4).position(|w| w == b"\r\n\r\n") { return Ok(parse(&b[..from + i])); }
        if n == HEAD { return Ok(None); }
    }
}
fn parse(head: &[u8]) -> Option<Ask> {
    let head = std::str::from_utf8(head).ok()?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, path, version) = (first.next()?, first.next()?, first.next()?);
    if !version.starts_with("HTTP/1.") || first.next().is_some() || !path.starts_with('/') { return None; }
    let range = lines.filter_map(|l| l.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case("range")).map(|(_, v)| v.trim().to_string());
    Some(Ask { get: method == "GET", head: method == "HEAD", path: path.into(), range })
}
/// A Range as the first and last byte to send; None: it cannot be met.
fn range(v: &str, size: u64) -> Option<(u64, u64)> {
    let (a, b) = v.strip_prefix("bytes=")?.trim().split_once('-')?;
    let last = size.checked_sub(1)?;
    let number = |s: &str| if !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) { s.parse::<u64>().ok() } else { None };
    if a.is_empty() { return number(b).filter(|&n| n > 0).map(|n| (size.saturating_sub(n), last)); }
    let from = number(a).filter(|&n| n <= last)?;
    if b.is_empty() { return Some((from, last)); }
    number(b).filter(|&to| to >= from).map(|to| (from, to.min(last)))
}

// ---------------------------------------------------------------- this PC's address

struct Nic { name: String, ip: Ipv4Addr, gateway: bool }
fn adapters() -> Vec<Nic> {
    let mut all = vec![];
    unsafe {
        let mut size = 0u32;
        GetAdaptersInfo(None, &mut size);
        for _ in 0..3 {
            if size == 0 { return all; }
            // As 64 bit words: the entries hold pointers.
            let mut b = vec![0u64; size as usize / 8 + 1];
            match GetAdaptersInfo(Some(b.as_mut_ptr() as _), &mut size) { 0 => {} 111 => continue, _ => return all } // 111: it grew meanwhile
            let words = |s: &[i8]| s.iter().take_while(|&&c| c != 0).map(|&c| c as u8 as char).collect::<String>();
            let each = |first: &IP_ADDR_STRING, f: &mut dyn FnMut(Ipv4Addr)| {
                let mut p: *const IP_ADDR_STRING = first;
                while let Some(a) = p.as_ref() { if let Ok(ip) = words(&a.IpAddress.String).parse::<Ipv4Addr>() && !ip.is_unspecified() { f(ip); } p = a.Next; }
            };
            let mut p = b.as_ptr() as *const IP_ADAPTER_INFO;
            while let Some(a) = p.as_ref() {
                let mut gateway = false;
                each(&a.GatewayList, &mut |_| gateway = true);
                each(&a.IpAddressList, &mut |ip| all.push(Nic { name: words(&a.Description).to_lowercase(), ip, gateway }));
                p = a.Next;
            }
            return all;
        }
    }
    all
}
/// The real Wi-Fi or Ethernet: a private address on an adapter that is not a virtual one or a VPN, one with a way out first.
fn pick(all: &[Nic]) -> Option<Ipv4Addr> {
    const NOT_HOME: [&str; 15] = ["hyper-v", "docker", "wsl", "vmware", "virtualbox", "virtual", "vpn", "tap-", "tunnel", "wireguard", "tailscale", "zerotier", "hamachi", "npcap", "bluetooth"];
    all.iter().filter(|n| n.ip.is_private() && !NOT_HOME.iter().any(|w| n.name.contains(w))).max_by_key(|n| n.gateway).map(|n| n.ip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rune-phone-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn local(files: &[&Path], title: &str, life: Duration) -> PhoneServer {
        PhoneServer::start_on(Ipv4Addr::LOCALHOST, files.iter().map(|p| PhoneFile::new(p)).collect(), title, life).unwrap()
    }
    fn get(url: &str) -> http::Response { http::get(url).send().unwrap() }
    fn raw(at: SocketAddr, words: &[u8]) -> String {
        let mut s = TcpStream::connect(at).unwrap();
        s.write_all(words).unwrap();
        let mut b = vec![];
        let _ = s.read_to_end(&mut b);
        String::from_utf8_lossy(&b).into_owned()
    }

    #[test]
    fn many_files_each_by_its_number_and_saved_once() {
        let d = folder("many");
        let (clip, shot) = (d.join("لقطة.mp4"), d.join("shot.PNG"));
        std::fs::write(&clip, (0..1_000_000u32).map(|i| i as u8).collect::<Vec<_>>()).unwrap();
        std::fs::write(&shot, vec![1u8; 1000]).unwrap();
        std::fs::write(d.join("secret.txt"), "private").unwrap();
        let server = local(&[&clip, &shot], "2 <b>", LIFE);
        let n = Arc::new(AtomicU32::new(0));
        let m = n.clone();
        server.on_change(move || { m.fetch_add(1, Ordering::Relaxed); });
        let url = server.url();
        let r = get(&url);
        assert_eq!((r.status, r.header("referrer-policy"), r.header("x-content-type-options")), (200, Some("no-referrer"), Some("nosniff")));
        let page = r.text(1 << 20).unwrap();
        assert!(page.contains("<video") && page.contains("<img") && page.contains("/0.mp4?save=1") && page.contains("/1.png?save=1") && page.contains("2 &lt;b&gt;") && !page.contains("<b>") && !page.contains("{title}"), "{page}");
        assert_eq!(server.step(), Step::Opened);
        for bad in ["/2.png", "/1.mp4", "/-1.mp4", "/../secret.txt", "/secret.txt", "/", "x"] { assert_eq!(get(&format!("{url}{bad}")).status, 404, "{bad}"); }
        let root = format!("http://{}", server.0.at);
        for bad in ["/", "/0.mp4", &format!("/{}/0.mp4", "0".repeat(32))] { assert_eq!(get(&format!("{root}{bad}")).status, 404); }
        let part = http::get(&format!("{url}/0.mp4")).header("Range", "bytes=100-199").send().unwrap();
        assert_eq!((part.status, part.header("content-range")), (206, Some("bytes 100-199/1000000")));
        assert_eq!(part.bytes(1000).unwrap(), (100..200).collect::<Vec<u8>>());
        assert_eq!(get(&format!("{url}/0.mp4")).bytes(2 << 20).unwrap().len(), 1_000_000);
        assert_eq!(server.step(), Step::Opened, "watching is not saving");
        let r = get(&format!("{url}/0.mp4?save=1"));
        assert!(r.header("content-disposition").unwrap().contains("filename*=UTF-8''%D9%84"));
        assert_eq!(r.bytes(2 << 20).unwrap().len(), 1_000_000);
        std::thread::sleep(Duration::from_millis(100));
        assert!(matches!(server.step(), Step::Saving { files: 1, .. }), "{:?}", server.step());
        get(&format!("{url}/1.png?save=1")).bytes(2000).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(server.step(), Step::Saved);
        assert!(n.load(Ordering::Relaxed) <= 110, "once a percent");
        assert!(http::get(&url).send().is_err(), "the code takes no one else");
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn hostile_words_get_nothing() {
        let d = folder("bad");
        let f = d.join("a.mp4");
        std::fs::write(&f, b"x").unwrap();
        let server = local(&[&f], "t", LIFE);
        let at = server.0.at;
        for bad in [&b"\r\n\r\n"[..], b"GET\r\n\r\n", b"GET / HTTP/1.1 x\r\n\r\n", b"\xff\xfe / HTTP/1.1\r\n\r\n", b"GET http://x/ HTTP/1.1\r\n\r\n", &[b'a'; 9000], "GET /é HTTP/1.1\r\n\r\n".as_bytes()] {
            let r = raw(at, bad);
            assert!(r.is_empty() || r.starts_with("HTTP/1.1 4"), "{r}");
        }
        assert!(raw(at, b"POST / HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 405"));
        let key = &server.0.key;
        assert!(raw(at, format!("HEAD /{key} HTTP/1.1\r\n\r\n").as_bytes()).starts_with("HTTP/1.1 200"));
        assert_eq!(server.step(), Step::Waiting);
        assert!(raw(at, format!("GET /{key}/0.mp4 HTTP/1.1\r\nRange: bytes=9-\r\n\r\n").as_bytes()).starts_with("HTTP/1.1 416"));
        assert!(server.0.admits("127.0.0.1".parse().unwrap()) && !server.0.admits("192.168.1.31".parse().unwrap()), "only the first device");
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn one_that_only_holds_connections_open_leaves_room() {
        let d = folder("room");
        let f = d.join("a.mp4");
        std::fs::write(&f, b"x").unwrap();
        let server = local(&[&f], "t", LIFE);
        let (bad, phone): (IpAddr, IpAddr) = ("192.168.1.66".parse().unwrap(), "192.168.1.20".parse().unwrap());
        let held: Vec<Seat> = std::iter::from_fn(|| Seat::take(&server.0, bad)).take(100).collect();
        assert_eq!(held.len(), EACH);
        let seat = Seat::take(&server.0, phone).expect("room for the phone");
        assert!(server.0.admits(phone) && Seat::take(&server.0, phone).is_some());
        drop(held);
        assert!(Seat::take(&server.0, bad).is_none(), "not the phone the code is for");
        drop(seat);
        assert!(super::held(&server.0.room).is_empty());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn its_time_ends_it_and_a_running_download_goes_on() {
        let d = folder("time");
        let f = d.join("a.mp4");
        std::fs::write(&f, vec![5u8; 40 << 20]).unwrap();
        let server = local(&[&f], "t", Duration::from_millis(500));
        let mut r = get(&format!("{}/0.mp4", server.url()));
        let first = r.chunk().unwrap().len();
        std::thread::sleep(Duration::from_millis(900));
        assert_eq!(server.step(), Step::Expired);
        assert!(http::get(&server.url()).send().is_err());
        assert_eq!(first + r.bytes(50 << 20).unwrap().len(), 40 << 20);
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn ranges() {
        assert_eq!(range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(range("bytes=90-500", 100), Some((90, 99)));
        assert_eq!(range("bytes=-5", 100), Some((95, 99)));
        for bad in ["bytes=200-", "bytes=5-1", "words=1-2", "bytes=-", "bytes=-0", "bytes=1-2,5-6", "bytes=+1-2", "bytes=99999999999999999999-"] { assert_eq!(range(bad, 100), None, "{bad}"); }
        assert_eq!(range("bytes=0-", 0), None);
    }
    #[test]
    fn the_home_address() {
        let n = |name: &str, ip: &str, gateway| Nic { name: name.to_lowercase(), ip: ip.parse().unwrap(), gateway };
        let all = [n("Hyper-V Virtual Ethernet Adapter", "172.20.0.1", false), n("Tailscale Tunnel", "10.5.0.2", true), n("Realtek", "192.168.56.1", false), n("Intel Wi-Fi", "192.168.1.20", true)];
        assert_eq!(pick(&all), Some("192.168.1.20".parse().unwrap()));
        assert_eq!(pick(&[n("Wi-Fi", "8.8.8.8", true)]), None);
        for a in adapters() { assert!(!a.ip.is_unspecified()); }
    }
    #[test]
    fn a_code_to_scan() {
        let q = qr("http://192.168.100.200:65000/0123456789abcdef0123456789abcdef").unwrap();
        assert!(q.size >= 29 && q.dark.len() == q.size * q.size);
        assert!((0..7).all(|x| q.dark[x]), "the corner square's top");
        assert!(qr(&"x".repeat(5000)).is_none());
    }
}
