//! What Rune does around a game, never in it: the screen's colours, Steam's achievements to look at, and a card for each one unlocked.
//! Nothing here runs, loads or allocates until one of its functions is called.
pub mod leftovers;
pub mod library;
pub mod steam;
pub mod trophies;
mod util;
pub mod vibrance;
