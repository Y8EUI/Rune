//! The sites Rune posts to as accounts: which cookie a signed-in session keeps, which addresses are the site's own (to sign out
//! of one and leave the others), and where to sign in.
use rune_core::settings::SharePlatform::{self, *};

pub const SITES: [SharePlatform; 4] = [X, TikTok, Instagram, YouTube];

/// A cookie of Rune's site browser: only what deciding needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Cookie { pub name: String, pub domain: String, pub value: String }

/// Which sites are signed in, as last seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SignedIn(u8);
impl SignedIn {
    pub const NONE: SignedIn = SignedIn(0);
    fn bit(site: SharePlatform) -> u8 { SITES.iter().position(|&s| s == site).map_or(0, |i| 1 << i) }
    pub fn has(self, site: SharePlatform) -> bool { self.0 & Self::bit(site) != 0 }
    pub fn set(&mut self, site: SharePlatform, on: bool) { if on { self.0 |= Self::bit(site) } else { self.0 &= !Self::bit(site) } }
    pub fn sites(self) -> impl Iterator<Item = SharePlatform> { SITES.into_iter().filter(move |&s| self.has(s)) }
    pub fn of(cookies: &[Cookie]) -> SignedIn {
        let mut s = SignedIn::default();
        for site in SITES { s.set(site, session(site, cookies).is_some()); }
        s
    }
    /// One "site=1|0" line each.
    pub fn format(self) -> String { SITES.iter().map(|&s| format!("{}={}\n", s.id(), self.has(s) as u8)).collect() }
    /// None when no site is in it.
    pub fn parse(text: &str) -> Option<SignedIn> {
        let (mut s, mut any) = (SignedIn::default(), false);
        for (name, on) in text.lines().filter_map(|l| l.trim().split_once('=')) {
            if let Some(&site) = SITES.iter().find(|x| x.id().eq_ignore_ascii_case(name)) { s.set(site, on == "1"); any = true; }
        }
        any.then_some(s)
    }
}

pub fn domains(site: SharePlatform) -> &'static [&'static str] {
    match site {
        X => &["x.com", "twitter.com"],
        TikTok => &["tiktok.com"],
        Instagram => &["instagram.com"],
        Streamable => &["streamable.com"],
        // A YouTube account is a Google account: its sign-in lives on youtube.com; youtu.be is where a new video's link points.
        YouTube => &["youtube.com", "youtu.be"],
        Copy | All => &[],
    }
}
/// The pages whose stored data (beyond cookies) goes with the sign-in.
pub fn origins(site: SharePlatform) -> &'static [&'static str] {
    match site {
        X => &["https://x.com", "https://twitter.com"],
        TikTok => &["https://www.tiktok.com", "https://tiktok.com"],
        Instagram => &["https://www.instagram.com", "https://instagram.com"],
        YouTube => &["https://www.youtube.com", "https://studio.youtube.com", "https://m.youtube.com"],
        _ => &[],
    }
}
/// TikTok's opens on its QR code: no password typed here. YouTube's is Google's own page, back on YouTube once done.
pub fn sign_in_url(site: SharePlatform) -> Option<&'static str> {
    Some(match site {
        X => "https://x.com/i/flow/login",
        TikTok => "https://www.tiktok.com/login/qrcode",
        Instagram => "https://www.instagram.com/accounts/login/",
        YouTube => "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fwww.youtube.com%2Fsignin%3Faction_handle_signin%3Dtrue%26next%3D%2F",
        _ => return None,
    })
}
/// The site's own page to look at a post whose address is not known.
pub fn home(site: SharePlatform) -> &'static str {
    match site {
        X => "https://x.com/home",
        TikTok => "https://www.tiktok.com/tiktokstudio/content",
        Streamable => "https://streamable.com/",
        YouTube => "https://studio.youtube.com/",
        _ => "https://www.instagram.com/",
    }
}

/// The sign-in services the sites offer ("Continue with Google"...). Left signed in, anyone at this PC could sign in to a site again with one click.
const SERVICES: [&str; 6] = ["google.com", "youtube.com", "apple.com", "facebook.com", "line.me", "kakao.com"];
pub const SERVICE_ORIGINS: [&str; 8] = ["https://accounts.google.com", "https://www.google.com", "https://accounts.youtube.com", "https://appleid.apple.com",
    "https://www.facebook.com", "https://m.facebook.com", "https://access.line.me", "https://accounts.kakao.com"];

/// The host is one of the domains or under it, never a lookalike ("max.com" for x.com).
fn on_any(host: &str, domains: &[&str]) -> bool {
    let h = host.trim_start_matches('.').to_ascii_lowercase();
    domains.iter().any(|d| h.strip_suffix(d).is_some_and(|front| front.is_empty() || front.ends_with('.')))
}
pub fn owns(site: SharePlatform, host: &str) -> bool { on_any(host, domains(site)) }
/// A sign-in service's cookie, Google's country sites too (google.com.au, google.co.uk).
pub fn is_service(host: &str) -> bool {
    if on_any(host, &SERVICES) { return true; }
    let h = host.trim_start_matches('.').to_ascii_lowercase();
    let mut from_end = h.rsplit('.');
    let country = from_end.next().is_some_and(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_lowercase()));
    let second = from_end.next();
    country && (second == Some("google") || (matches!(second, Some("co" | "com")) && from_end.next() == Some("google")))
}
/// Signing out of `site` takes this cookie: the site's own, or a sign-in service's that is not another site's own.
pub fn sign_out_removes(site: SharePlatform, host: &str) -> bool {
    owns(site, host) || (is_service(host) && !SITES.iter().any(|&s| s != site && owns(s, host)))
}
/// After a sign-in, a service's cookie is forgotten unless it is a signed-in site's own (YouTube's youtube.com).
pub fn forgets(host: &str, signed_in: SignedIn) -> bool { is_service(host) && !signed_in.sites().any(|s| owns(s, host)) }

/// The site's session cookie's value; None: signed out. A new value is a new sign-in.
pub fn session(site: SharePlatform, cookies: &[Cookie]) -> Option<&str> {
    let name = match site { X => "auth_token", YouTube => "LOGIN_INFO", _ => "sessionid" };
    cookies.iter().find(|c| c.name == name && !c.value.is_empty() && owns(site, &c.domain)).map(|c| c.value.as_str())
}

/// When the sign-in window is done: the session appeared or changed, or a kept one stayed while the site's own page (no sign-in,
/// no security check) showed two looks in a row.
pub struct SignInWatch { before: Option<String>, on_site: u32 }
impl SignInWatch {
    pub fn new(before: Option<&str>) -> SignInWatch { SignInWatch { before: before.map(Into::into), on_site: 0 } }
    pub fn signed_in(&mut self, now: Option<&str>, site_page: bool) -> bool {
        self.on_site = if now.is_some() && site_page { self.on_site + 1 } else { 0 };
        now.is_some() && (now != self.before.as_deref() || self.on_site >= 2)
    }
}

/// An address as (host, path), only when it is a plain https one: no user, no port of its own.
pub fn https_parts(url: &str) -> Option<(&str, &str)> {
    if url.bytes().any(|b| b <= b' ' || b == b'\\') { return None; }
    let rest = url.strip_prefix("https://")?;
    let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(cut);
    (!host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')).then_some((host, path))
}
/// The address when it is an https page of that site itself. Windows opens whatever it is given, so a file or another app's link is never passed on.
pub fn post_address(site: SharePlatform, url: &str) -> Option<&str> { https_parts(url).filter(|(h, _)| owns(site, h)).map(|_| url) }

/// Google's "This browser or app may not be secure" page (read in English, the browser's language).
pub fn google_refused(url: &str, text: &str) -> bool {
    let t = text.to_lowercase();
    is_google_sign_in(url) && (url.contains("disallowed_useragent") || url.contains("/signin/rejected")
        || t.contains("may not be secure") || t.contains("not secure") || t.contains("isn't secure") || t.contains("isn’t secure"))
}
pub fn is_google_sign_in(url: &str) -> bool { https_parts(url).is_some_and(|(h, _)| h.eq_ignore_ascii_case("accounts.google.com")) }

#[cfg(test)]
mod tests {
    use super::*;
    fn c(name: &str, domain: &str, value: &str) -> Cookie { Cookie { name: name.into(), domain: domain.into(), value: value.into() } }

    #[test]
    fn only_the_sites_own_session_counts() {
        let all = [c("auth_token", ".x.com", "abc"), c("guest_id", ".x.com", "v1"), c("sessionid", ".instagram.com", "123"), c("sessionid", ".example.com", "zzz")];
        let s = SignedIn::of(&all);
        assert_eq!(s.sites().collect::<Vec<_>>(), [X, Instagram]);
        assert!(!SignedIn::of(&[c("auth_token", ".x.com", "")]).has(X), "an emptied cookie is signed out");
        assert_eq!(session(X, &all), Some("abc"));
        assert_eq!(SignedIn::parse(&s.format()), Some(s));
        assert_eq!(SignedIn::parse("garbage\nCopy=1"), None);
    }
    #[test]
    fn hosts_and_lookalikes() {
        assert!(owns(X, ".x.com") && owns(X, "api.x.com") && owns(X, ".twitter.com"));
        assert!(!owns(X, "max.com") && !owns(X, "x.com.evil.net"));
        for d in [".google.com", "accounts.google.com.au", ".google.co.uk", ".google.de", ".youtube.com", "appleid.apple.com", ".facebook.com"] { assert!(is_service(d), "{d}"); }
        for d in [".x.com", "google.example.com", "notgoogle.com", ".instagram.com", "google.com.evil.net", "notgoogle.de"] { assert!(!is_service(d), "{d}"); }
        assert!(sign_out_removes(X, ".google.co.uk") && !sign_out_removes(X, ".youtube.com") && sign_out_removes(YouTube, ".youtube.com"));
        let mut yt = SignedIn::default();
        assert!(forgets(".youtube.com", yt));
        yt.set(YouTube, true);
        assert!(!forgets(".youtube.com", yt) && forgets(".google.com", yt));
    }
    #[test]
    fn addresses() {
        assert!(post_address(X, "https://x.com/a/status/1").is_some());
        for bad in ["http://x.com/a", "https://x.com:444/a", "https://u@x.com/a", "https://x.com.evil.net/", "file:///c:/x", "https://evil.com\\x.com/", ""] { assert!(post_address(X, bad).is_none(), "{bad}"); }
        for s in SITES { assert!(https_parts(sign_in_url(s).unwrap()).is_some_and(|(h, _)| owns(s, h) || h == "accounts.google.com")); }
    }
    #[test]
    fn the_sign_in_window_is_done() {
        let mut fresh = SignInWatch::new(None);
        assert!(!fresh.signed_in(None, false) && fresh.signed_in(Some("new"), false));
        let mut kept = SignInWatch::new(Some("old"));
        assert!(!kept.signed_in(Some("old"), true) && !kept.signed_in(Some("old"), false) && !kept.signed_in(Some("old"), true) && kept.signed_in(Some("old"), true));
        let mut gone = SignInWatch::new(Some("old"));
        assert!(!gone.signed_in(Some("old"), true) && !gone.signed_in(None, true) && !gone.signed_in(None, true));
    }
    #[test]
    fn googles_refusal() {
        assert!(google_refused("https://accounts.google.com/signin/rejected?x", ""));
        assert!(google_refused("https://accounts.google.com/v3/signin/identifier", "This browser or app may not be secure."));
        assert!(!google_refused("https://accounts.google.com/v3/signin/identifier", "Sign in\nto continue to X"));
        assert!(!google_refused("https://accounts.google.com.evil.example/signin/rejected", "may not be secure"));
    }
}
