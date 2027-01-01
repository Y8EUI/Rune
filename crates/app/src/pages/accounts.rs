//! The sites Rune posts to: signed in or not, sign in, sign out, and what is kept of them.
use super::parts::group;
use crate::shell::{Ctx, Page, PageId, page_body};
use rune_core::settings::SharePlatform as Site;
use rune_core::text::t;
use rune_share::sites::{self, accounts::SignedIn};
use rune_share::{Job, ShareError};
use rune_uikit::*;

/// Microsoft's own page for the browser runtime.
const RUNTIME: &str = "https://developer.microsoft.com/microsoft-edge/webview2/";

enum Doing { In(Site, Job<bool>), Out(Site, Job<SignedIn>), Clear(Job<()>) }
#[derive(Default)]
struct Here {
    first: crate::shell::Task<(bool, SignedIn)>,
    /// The browser runtime is on this PC; None: not known yet.
    there: Option<bool>,
    known: Option<SignedIn>,
    look: Option<Job<SignedIn>>,
    doing: Option<Doing>,
    sure: bool,
}
pub fn page() -> Box<dyn Page> { Box::<Here>::default() }

fn wake<T: Clone + Send + 'static>(job: Job<T>, ctx: &Ctx) -> Job<T> { let w = ctx.waker.clone(); job.on_change(move || w.wake()); job }
impl Here {
    fn look(&mut self, ctx: &Ctx) { if self.look.is_none() { self.look = Some(wake(sites::check(), ctx)); } }
    /// The end of what was going on; an error for a toast.
    fn poll(&mut self, ctx: &Ctx) -> Result<Option<&'static str>, ShareError> {
        if let Some((there, known)) = self.first.take() {
            self.there = Some(there);
            if there { self.known.get_or_insert(known); self.look(ctx); }
        }
        if let Some(r) = self.look.as_ref().and_then(|j| j.result()) {
            self.look = None;
            // What showed before stays when it could not look.
            if let Ok(s) = r { self.known = Some(s); }
        }
        let done = match &self.doing {
            Some(Doing::In(site, j)) => j.result().map(|r| r.map(|on| { if on && let Some(k) = &mut self.known { k.set(*site, true); } None })),
            Some(Doing::Out(_, j)) => j.result().map(|r| r.map(|s| { self.known = Some(s); None })),
            Some(Doing::Clear(j)) => j.result().map(|r| r.map(|_| { self.known = Some(SignedIn::default()); Some("accounts.cleared") })),
            None => None,
        };
        let Some(r) = done else { return Ok(None) };
        let looks = matches!(self.doing, Some(Doing::In(..)));
        self.doing = None;
        if looks { self.look(ctx); }
        r
    }
    fn busy_with(&self, site: Site) -> bool { match &self.doing { Some(Doing::In(s, _) | Doing::Out(s, _)) => *s == site, Some(Doing::Clear(_)) => self.known.is_some_and(|k| k.has(site)), None => false } }
}
impl Page for Here {
    fn opened(&mut self, ctx: &mut Ctx) {
        if ctx.demo() {
            let mut k = SignedIn::default();
            k.set(Site::X, true);
            k.set(Site::YouTube, true);
            (self.there, self.known) = (Some(std::env::var_os("RUNE_SHARE").is_none_or(|v| v != "no-runtime")), Some(k));
            return;
        }
        self.first = crate::shell::Task::run(&ctx.waker, || (sites::available(), sites::last_known()));
    }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        match self.poll(ctx) {
            Ok(Some(k)) => ui.toast(Toast::good(t(k))),
            Ok(None) => {}
            Err(e) if e.is_cancelled() => {}
            Err(e) => ui.toast(Toast::bad(t(if e.key == "share.err.offline" { e.key } else { "accounts.failed" }))),
        }
        page_body(ui, PageId::Accounts, |ui| {
            ui.text(Text::new(t("accounts.subtitle")).muted().wrap());
            if self.there == Some(false) {
                ui.card_in(lay().gap(12.0).align(Align::Start), |ui| {
                    ui.text(Text::new(t("accounts.unavailable")).wrap());
                    if Button::new(&t("accounts.getRuntime")).end_icon("arrow-square-out").show(ui).clicked { rune_win::open(RUNTIME); }
                });
            } else {
                self.sites(ui, ctx);
            }
            privacy(ui);
            if self.there != Some(false) { self.clear(ui, ctx); }
        });
        // Asked over the page.
        let mut sure = self.sure;
        if ui.ask(&mut sure, Question { title: &t("accounts.clearAsk"), text: &t("accounts.clearAbout"), yes: &t("accounts.clearYes"), no: &t("share.cancel"), danger: true }) && !ctx.demo() { self.doing = Some(Doing::Clear(wake(sites::sign_out_all(), ctx))); }
        self.sure = sure;
    }
}
impl Here {
    fn sites(&mut self, ui: &mut Ui, ctx: &Ctx) {
        let mut act = None;
        group(ui, "", |ui| for (n, site) in sites::sites().into_iter().enumerate() {
            if n == 0 { ui.mark_here("#sites"); }
            if n > 0 { ui.key(("line", n), |ui| ui.divider()); }
            let on = self.known.map(|k| k.has(site));
            // Kept, but the site asked for it again during a post.
            let stale = on == Some(true) && !ctx.demo() && sites::asks_again(site);
            let busy = self.busy_with(site);
            let name = crate::share::site_name(site);
            ui.key(site.id(), |ui| ui.row(lay().min_h(72.0).gap(16.0), |ui| {
                if let Some(l) = crate::share::site_logo(site) { crate::share::logo_mark(ui, l, 42.0); }
                ui.col(lay().grow().gap(3.0), |ui| {
                    ui.text(Text::new(name.as_str()).size(15.0).semi());
                    let th = &ui.theme;
                    let (dot, words) = if busy { (th.accent_text, "accounts.working") } else if stale { (th.warning, "accounts.signInAgain") } else { match on { Some(true) => (th.success, "accounts.connected"), Some(false) => (th.control_stroke, "accounts.notConnected"), None => (th.control_stroke, "accounts.checking") } };
                    ui.row(lay().gap(8.0), |ui| { ui.canvas(lay().size(8.0, 8.0), Sense::NONE, |p, _| { let c = p.rect().center(); p.circle(c, 4.0, dot); }); ui.text(Text::new(t(words)).size(12.5).muted()); });
                });
                // Signing in stands out, signing out is the quiet one; neither while it is not known.
                let Some(on) = on else { return };
                let free = self.doing.is_none();
                // A sign-in goes on in its own window: that comes up again.
                if busy && matches!(self.doing, Some(Doing::In(..))) { if ui.button(&t("share.showWindow")).clicked { sites::reveal(site); } return; }
                if on && !stale { if Button::new(&t("accounts.signOut")).kind(Kind::Outline).busy(busy).enabled(free).show(ui).clicked { act = Some((site, false)); } }
                else if Button::new(&t("accounts.signIn")).kind(Kind::Accent).busy(busy).enabled(free).show(ui).clicked { act = Some((site, true)); }
            }));
        });
        let Some((site, sign_in)) = act.filter(|_| !ctx.demo()) else { return };
        self.doing = Some(if sign_in { Doing::In(site, wake(sites::sign_in(site), ctx)) } else { Doing::Out(site, wake(sites::sign_out(site), ctx)) });
    }
    fn clear(&mut self, ui: &mut Ui, ctx: &Ctx) {
        let busy = matches!(self.doing, Some(Doing::Clear(_)));
        // Something may be kept even when nothing is signed in.
        group(ui, "", |ui| ui.setting_icon("trash", &t("accounts.clear"), &t("accounts.clearAbout"), |ui| {
            if Button::new(&t("accounts.clearYes")).danger().busy(busy).enabled(self.doing.is_none() && self.known.is_some() || ctx.demo()).show(ui).clicked { self.sure = true; }
        }));
    }
}
fn privacy(ui: &mut Ui) {
    group(ui, &t("accounts.privacyTitle"), |ui| ui.col(lay().gap(10.0).pads(0.0, 14.0, 0.0, 0.0), |ui| {
        for (icon, words) in [("keyboard", "accounts.privacy1"), ("desktop", "accounts.privacy2"), ("app-window", "accounts.privacy3")] {
            let c = ui.theme.text2;
            ui.key(words, |ui| ui.row(lay().gap(12.0).align(Align::Start), |ui| { ui.icon(icon, 19.0, c); ui.text_in(Text::new(t(words)).muted().wrap(), lay().grow()); }));
        }
    }));
}
