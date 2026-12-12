//! One question at a time, with the thing being asked about in front of it.

use super::super::app::App;
use super::super::setup::{Setup, Step};
use crate::config::{LayoutStyle, Posters};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::Color,
    text::{Line, Span},
    widgets::Block,
    Frame,
};

const INSTALL_MPV: &str = if cfg!(target_os = "macos") {
    "brew install mpv"
} else if cfg!(windows) {
    "scoop install mpv"
} else {
    "sudo apt install mpv"
};

pub fn draw(app: &mut App, frame: &mut Frame, area: Rect) {
    let Some(mut setup) = app.setup.take() else {
        return;
    };
    let sample_height = match setup.step {
        Step::Posters { .. } | Step::Layout => area.height.saturating_sub(8).min(16),
        _ => 1,
    };
    let [_, question, _, sample, _, keys, _] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(sample_height),
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(area);

    let (text, answers) = describe(app, &setup);
    frame.render_widget(Line::styled(text, app.theme.heading()).centered(), question);
    frame.render_widget(Line::styled(answers, app.theme.dim()).centered(), keys);
    draw_sample(app, &mut setup, frame, sample);
    app.setup = Some(setup);
}

fn describe(app: &App, setup: &Setup) -> (String, String) {
    let yes_no = |yes: &str, no: &str| format!("y {yes}   n {no}   Esc skip");
    let pick = || {
        let arrows = if app.theme.symbols.ascii {
            "Left/Right"
        } else {
            "← →"
        };
        format!("{arrows} change   Enter choose   Esc skip")
    };
    match &setup.step {
        Step::Symbols | Step::Icons => (
            match setup.step {
                Step::Symbols => "Are all of these clear?",
                _ => "Are these four icons?",
            }
            .to_string(),
            yes_no("yes", "no"),
        ),
        Step::Colour => ("Is this a smooth fade?".to_string(), yes_no("yes", "no")),
        Step::Posters { choices, at } => {
            let name = match choices[*at] {
                Posters::Kitty => "Full image (Kitty)",
                Posters::Sixel => "Full image (Sixel)",
                Posters::Iterm2 => "Full image (iTerm2)",
                Posters::Blocks => "Half blocks",
                Posters::Ascii => "ASCII art",
                Posters::Auto | Posters::Off => "No image",
            };
            (format!("Posters: {name}"), pick())
        }
        Step::Layout => (format!("Layout: {}", app.config.ui.layout.name()), pick()),
        Step::Video { at, played: false } => (
            format!(
                "Test video inside this terminal? ({})",
                setup.output(*at).unwrap_or_default()
            ),
            yes_no("play", "keep the window"),
        ),
        Step::Video { at, played: true } => {
            let no = match setup.output(at + 1) {
                Some(_) => "try another",
                None => "no, use a window",
            };
            (
                "Play episodes here in the terminal?".to_string(),
                yes_no("yes", no),
            )
        }
        Step::NoPlayer => (
            format!("Playing inside the terminal needs mpv: {INSTALL_MPV}"),
            "Enter continue".to_string(),
        ),
    }
}

fn draw_sample(app: &mut App, setup: &mut Setup, frame: &mut Frame, area: Rect) {
    match &setup.step {
        Step::Symbols => {
            frame.render_widget(Line::raw("▶  ✓  ♥  ★  ⠋  ▏  ·  ─  ▀▄").centered(), area)
        }
        Step::Icons => frame.render_widget(
            Line::raw("\u{f04b}   \u{f00c}   \u{f004}   \u{f005}").centered(),
            area,
        ),
        Step::Colour => {
            // Sent as 24-bit colour on purpose: that is what is being tested.
            let width = area.width.min(48);
            let fade: Vec<Span> = (0..width)
                .map(|x| {
                    let level = (u32::from(x) * 255 / u32::from(width.max(2) - 1)) as u8;
                    Span::styled(
                        " ",
                        ratatui::style::Style::new().bg(Color::Rgb(level, 40, 255 - level)),
                    )
                })
                .collect();
            frame.render_widget(Line::from(fade).centered(), area);
        }
        Step::Posters { .. } => app.covers.render_picture(frame, area, &mut setup.card),
        Step::Layout => draw_layout(app, setup, frame, area),
        _ => {}
    }
}

/// A small version of the list screens in the layout being looked at.
fn draw_layout(app: &mut App, setup: &mut Setup, frame: &mut Frame, area: Rect) {
    let width = area.width.min(90);
    let area = Rect {
        x: area.x + (area.width - width) / 2,
        width,
        ..area
    };
    let block = Block::bordered()
        .border_set(app.theme.symbols.border)
        .border_style(app.theme.dim());
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let (list, preview) = super::with_preview(app, inner);
    let rows = ["First show", "Second show", "Third show"]
        .map(|name| (Line::raw(name), "EN VN".to_string()));
    super::list(app, frame, list, rows.to_vec(), 0);
    if let Some(preview) = preview {
        app.covers.render_picture(frame, preview, &mut setup.card);
    }
    // Without a poster, say what makes this one different.
    if app.config.ui.layout == LayoutStyle::Compact {
        let note = Rect {
            y: inner.bottom().saturating_sub(1),
            height: inner.height.min(1),
            ..inner
        };
        frame.render_widget(Line::styled("no posters", app.theme.dim()).centered(), note);
    }
}
