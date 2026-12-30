//! Undo and redo by snapshots (items are shared between them), and when the draft is due.
use super::*;
use std::sync::Arc;

/// The edits made. A change after an undo drops what was undone.
pub struct History {
    steps: Vec<Arc<Project>>,
    at: usize,
    /// What the newest step is still being made by (a slider dragged is one step, not one per move).
    tag: Option<String>,
    /// Counts up at every change: a reader compares it instead of the project.
    pub version: u64,
    saved: u64,
}
impl History {
    const MOST: usize = 300;
    pub fn new(start: Project) -> History { History { steps: vec![Arc::new(start)], at: 0, tag: None, version: 1, saved: 1 } }
    pub fn now(&self) -> &Arc<Project> { &self.steps[self.at] }
    pub fn can_undo(&self) -> bool { self.at > 0 }
    pub fn can_redo(&self) -> bool { self.at + 1 < self.steps.len() }
    /// A finished change.
    pub fn push(&mut self, next: Project) { self.put(None, next) }
    /// A change that goes on: the ones with the same tag, one after another, are one step.
    pub fn amend(&mut self, tag: &str, next: Project) { self.put(Some(tag), next) }
    fn put(&mut self, tag: Option<&str>, next: Project) {
        if next == **self.now() { return; }
        self.steps.truncate(self.at + 1);
        let going_on = tag.is_some() && self.tag.as_deref() == tag && self.at > 0;
        if going_on { self.steps[self.at] = Arc::new(next); } else { self.steps.push(Arc::new(next)); self.at += 1; }
        if self.steps.len() > Self::MOST { self.steps.remove(0); self.at -= 1; }
        self.tag = tag.map(str::to_string);
        self.version += 1;
    }
    /// The next amend starts a step of its own (the slider was let go).
    pub fn settle(&mut self) { self.tag = None; }
    pub fn undo(&mut self) -> bool { self.go(self.can_undo(), -1) }
    pub fn redo(&mut self) -> bool { self.go(self.can_redo(), 1) }
    fn go(&mut self, can: bool, by: isize) -> bool {
        if can { self.at = self.at.wrapping_add_signed(by); self.tag = None; self.version += 1; }
        can
    }
    /// Something changed since the draft was written.
    pub fn unsaved(&self) -> bool { self.version != self.saved }
    pub fn mark_saved(&mut self) { self.saved = self.version; }
}
