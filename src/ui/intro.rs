//! The startup splash: the name in big letters, the version, a tagline.
//!
//! It shows for about a second and any key ends it, so it is a greeting
//! rather than a wait. The letters are the ANSI-shadow FIGlet style, kept
//! as text so no font parsing runs at start.

use ratatui::{
    layout::{Alignment, Constraint, Layout},
    style::Style,
    text::Line,
    widgets::Paragraph,
    Frame,
};

/// Rows of the logo. Two spaces are trimmed from each line's start so it
/// centers true; the FIGlet original indents the whole figure.
const LOGO: &[&str] = &[
    "  /$$$$$$  /$$   /$$ /$$$$$$    /$$$$$$$$ /$$   /$$ /$$$$$$",
    " /$$__  $$| $$$ | $$|_  $$_/   |__  $$__/| $$  | $$|_  $$_/",
    "| $$  \\ $$| $$$$| $$  | $$        | $$   | $$  | $$  | $$  ",
    "| $$$$$$$$| $$ $$ $$  | $$ /$$$$$$| $$   | $$  | $$  | $$  ",
    "| $$__  $$| $$  $$$$  | $$|______/| $$   | $$  | $$  | $$  ",
    "| $$  | $$| $$\\  $$$  | $$        | $$   | $$  | $$  | $$  ",
    "| $$  | $$| $$ \\  $$ /$$$$$$      | $$   |  $$$$$$/ /$$$$$$",
    "|__/  |__/|__/  \\__/|______/      |__/    \\______/ |______/",
];

/// A terminal narrower than the logo shows the plain name instead: clipped
/// block letters are worse than none.
const NARROW: &[&str] = &["a n i - t u i"];

/// How many frames the splash stays. The event loop draws about 16 a second,
/// so this is close to a second and a quarter.
const FRAMES: u16 = 20;

pub struct Intro {
    /// Frames left before the splash leaves on its own.
    left: u16,
}

impl Intro {
    pub fn new() -> Self {
        Self { left: FRAMES }
    }

    /// One frame passed. Returns false when the splash is over.
    pub fn tick(&mut self) -> bool {
        self.left = self.left.saturating_sub(1);
        self.left > 0
    }
}

/// Draws the splash in the middle of the screen.
pub fn draw(accent: Style, dim: Style, version: &str, frame: &mut Frame) {
    let area = frame.area();
    let logo = if area.width >= 60 { LOGO } else { NARROW };
    let [_, block, _] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(logo.len() as u16 + 4),
        Constraint::Fill(1),
    ])
    .areas(area);
    let [name, _, tagline, meta] = Layout::vertical([
        Constraint::Length(logo.len() as u16),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(block);

    let lines: Vec<Line> = logo.iter().map(|row| Line::styled(*row, accent)).collect();
    frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), name);
    frame.render_widget(
        Paragraph::new(Line::styled("watch anime in the terminal", dim))
            .alignment(Alignment::Center),
        tagline,
    );
    frame.render_widget(
        Paragraph::new(Line::styled(
            format!("{version}  ·  any key continues"),
            dim,
        ))
        .alignment(Alignment::Center),
        meta,
    );
}
