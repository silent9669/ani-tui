//! The terminal interface.
//!
//! `app` holds state and reacts to messages from background tasks, `keys`
//! maps keys to actions, `playback` finds streams, `draw` draws.

mod app;
mod draw;
mod keys;
mod playback;
mod posters;
mod settings;
mod setup;
pub mod theme;

pub use app::App;

#[cfg(test)]
mod tests;
