//! The editor over the pages: `rune_editor::ui` does all of it, this passes on what it asks for.
use crate::shell::{Ctx, Overlay};
use rune_editor::ui::{Host, Out, View};
use rune_uikit::Ui;
use std::path::PathBuf;

struct Editor(Box<dyn View>);
/// `go_on`: from the edit that is kept, without asking.
pub fn open(clip: PathBuf, go_on: bool, ctx: &Ctx) -> Option<Box<dyn Overlay>> {
    crate::clips::media();
    // The editor on made-up media in the real window, where nothing decodes video (Wine).
    #[cfg(debug_assertions)]
    if std::env::var_os("RUNE_DEMO").is_some() {
        use rune_editor::ui::demo;
        let folder = std::env::temp_dir();
        return Some(Box::new(Editor(Box::new(demo::editor(&folder, demo::project(&folder, rune_core::text::rtl()), ctx.waker.clone())))));
    }
    let host = Host { waker: ctx.waker.clone(), settings: ctx.settings.clone(), go_on };
    rune_editor::ui::open(&clip, host).map(|v| Box::new(Editor(v)) as _)
}
impl Overlay for Editor {
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        self.0.front(ctx.front);
        let mut on = true;
        for o in self.0.show(ui) {
            match o {
                Out::Close => on = false,
                Out::Share(f) => ctx.open_share(vec![f]),
                Out::Saved(_) => ctx.clips.look(),
                Out::Play(f) => ctx.open_player(f),
            }
        }
        if !on { ctx.edited += 1; }
        on
    }
    fn left(&mut self, ctx: &mut Ctx) { ctx.edited += 1; }
    fn hidden(&mut self) { self.0.front(false); }
    fn place(&self) -> Option<&'static str> { Some("nav.editor") }
    fn closing(&mut self, ui: &mut Ui, _ctx: &mut Ctx) -> bool { self.0.closing(ui) }
}
