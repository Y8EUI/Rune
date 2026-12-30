//! Trophies: a card for each Steam achievement unlocked in the running game. `Watcher` notices them, `Queue` gives each its
//! turn.
mod watcher;

pub use watcher::Watcher;

use rune_core::settings;
use rune_core::text::t;
use std::collections::VecDeque;
use std::path::PathBuf;

/// As a PlayStation names them: by how few players have the achievement, platinum after a game's last one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tier { Bronze, Silver, Gold, Platinum }
impl Tier {
    pub fn id(self) -> &'static str { match self { Tier::Bronze => "bronze", Tier::Silver => "silver", Tier::Gold => "gold", Tier::Platinum => "platinum" } }
    /// Gold under 10 % of players, silver under 25 %, else bronze (also when Steam gave no share).
    pub fn of(percent: Option<f32>) -> Tier { match percent { Some(p) if (0.0..10.0).contains(&p) => Tier::Gold, Some(p) if (10.0..25.0).contains(&p) => Tier::Silver, _ => Tier::Bronze } }
}

/// One card to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub title: String,
    /// The achievement's name; a platinum's: the game's.
    pub text: String,
    pub description: String,
    pub icon: Option<PathBuf>,
    pub tier: Tier,
    pub app: u32,
    pub percent: Option<f32>,
}
impl Card {
    fn platinum(app: u32, game: String) -> Card { Card { title: t("trophy.platinum"), text: game, description: String::new(), icon: None, tier: Tier::Platinum, app, percent: None } }
}
/// The Try button's: a sample trophy, then a platinum.
pub fn samples() -> [Card; 2] {
    [Card { title: t("trophy.earned"), text: t("trophies.sample"), description: String::new(), icon: None, tier: Tier::Gold, app: 0, percent: None }, Card::platinum(0, "Rune".into())]
}

/// A trophy's clip: the quick clip when it is on (true, its own length), else the replay's last quick-clip seconds.
pub fn clip_of(r: &settings::Replay) -> (bool, u32) { if r.quick_enabled { (true, 0) } else { (false, r.quick_seconds) } }

/// How long each card has the screen, and how long after an unlock a clip holds the moment and the whole card.
pub const CARD_MS: u64 = 6200;
pub const CLIP_DELAY_MS: u64 = CARD_MS + 800;

/// Cards one after another, each with its whole time. The caller owns the clock: `next` on every add, and again when it says.
#[derive(Default)]
pub struct Queue { waiting: VecDeque<Card>, until: Option<u64> }
impl Queue {
    pub fn add(&mut self, c: Card) { self.waiting.push_back(c); }
    /// The card to show now, and in how many milliseconds to ask again (None: when one is added).
    pub fn next(&mut self, now_ms: u64) -> (Option<Card>, Option<u64>) {
        if let Some(until) = self.until && now_ms < until { return (None, Some(until - now_ms)); }
        let card = self.waiting.pop_front();
        self.until = card.is_some().then_some(now_ms + CARD_MS);
        (card, self.until.map(|_| CARD_MS))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rarer_achievements_earn_better_tiers() {
        assert_eq!([Some(4.5), Some(10.0), Some(24.9), Some(25.0), Some(f32::NAN), None].map(Tier::of), [Tier::Gold, Tier::Silver, Tier::Silver, Tier::Bronze, Tier::Bronze, Tier::Bronze]);
        let mut r = settings::Replay::default();
        assert_eq!(clip_of(&r), (false, 30));
        r.quick_enabled = true;
        assert_eq!(clip_of(&r), (true, 0));
    }
    #[test]
    fn cards_unlocked_together_each_get_their_whole_turn() {
        let mut q = Queue::default();
        let [a, b] = samples();
        q.add(a.clone());
        assert_eq!(q.next(1000), (Some(a.clone()), Some(CARD_MS)));
        q.add(b.clone());
        assert_eq!(q.next(1100), (None, Some(CARD_MS - 100)));
        assert_eq!(q.next(1000 + CARD_MS), (Some(b), Some(CARD_MS)));
        assert_eq!(q.next(1000 + 2 * CARD_MS), (None, None), "nothing waits: no more waking");
        q.add(a.clone());
        assert_eq!(q.next(1001 + 2 * CARD_MS).0, Some(a), "a later one shows at once");
    }
}
