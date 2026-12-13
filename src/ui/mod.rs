//! Terminal interface.
//!
//! `app` holds the state and reacts to messages from background tasks,
//! `input` maps keys to actions, `playback` starts videos and `screens` draw.

mod app;
mod images;
mod input;
mod intro;
mod library;
mod playback;
mod screens;
mod setup;
mod theme;

pub use app::App;

#[cfg(test)]
mod tests;
