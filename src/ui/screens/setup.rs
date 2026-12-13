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
    "winget install shinchiro.mpv"
} else {
    "sudo apt install mpv"
};

pub fn draw(app: &mut App, frame: &mut Frame, area: Rect) {
    let Some(mut setup) = app.setup.take() else {
        return;
    };
    let sample_height = match setup.step {
        Step::Posters { .. } | Step::Layout => area.height.saturating_sub(10).min(16),
        _ => 1,
    };
    // The questions sit in the middle of the terminal, with the sample in
    // front of them; a wizard at the top edge reads as a log, not a dialog.
    let block_height = 7 + sample_height;
    let top = if area.height > block_height {
        (area.height - block_height) / 2
    } else {
        0
    };
    let area = Rect {
        y: area.y + top,
        height: area.height.min(block_height),
        ..area
    };
    let [title, progress, question, detail, sample, _, keys, _] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(sample_height),
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(area);

    // A first-run user should know what is asking and why it asks.
    frame.render_widget(
        Line::styled(
            concat!("ani-tui ", env!("CARGO_PKG_VERSION"), " setup"),
            app.theme.title(),
        )
        .centered(),
        title,
    );
    // How far through the questions this is, so the last one is not a surprise.
    frame.render_widget(
        Line::styled(setup.progress(), app.theme.dim()).centered(),
        progress,
    );
    let (text, detail_text, keys_text) = describe(app, &setup);
    frame.render_widget(Line::styled(text, app.theme.heading()).centered(), question);
    frame.render_widget(
        Line::styled(detail_text, app.theme.dim()).centered(),
        detail,
    );
    frame.render_widget(Line::styled(keys_text, app.theme.dim()).centered(), keys);
    draw_sample(app, &mut setup, frame, sample);
    app.setup = Some(setup);
}

/// The question, what the current choice means, and the keys to press.
fn describe(app: &App, setup: &Setup) -> (String, String, String) {
    let yes_no = |yes: &str, no: &str| format!("y {yes}   n {no}   Esc skip");
    let pick = || {
        let arrows = if app.theme.symbols.ascii {
            "Left/Right"
        } else {
            "← →"
        };
        format!("{arrows} change   Enter choose   Esc skip")
    };
    let measured = setup.environment;
    match &setup.step {
        Step::Symbols | Step::Icons | Step::Spinner => {
            let (question, detail) = match setup.step {
                Step::Symbols => (
                    "Are all of these clear?",
                    "box drawing, play and spinner marks",
                ),
                Step::Icons => (
                    "Are these four icons?",
                    "a Nerd Font adds icons; skip it if they are boxes",
                ),
                _ => (
                    "Does this spin clearly?",
                    "loading marks; many fonts have none, and plain text will do",
                ),
            };
            (
                question.to_string(),
                detail.to_string(),
                yes_no("yes", "no"),
            )
        }
        Step::Colour => (
            "Is this a smooth fade?".to_string(),
            format!(
                "your terminal reported 24-bit colour: {}",
                it_is(measured.truecolor)
            ),
            yes_no("yes", "no"),
        ),
        Step::Posters { choices, at } => {
            let name = match choices[*at] {
                Posters::Kitty => "Full image (Kitty)",
                Posters::Sixel => "Full image (Sixel)",
                Posters::Iterm2 => "Full image (iTerm2)",
                Posters::Blocks => "Half blocks",
                Posters::Ascii => "ASCII art",
                Posters::Auto | Posters::Off => "No image",
            };
            let detail = match choices[*at] {
                Posters::Kitty | Posters::Sixel | Posters::Iterm2 => {
                    "sharpest, drawn by the terminal itself"
                }
                Posters::Blocks => "coloured half blocks: two pixels per character",
                Posters::Ascii => "text only, readable in any font size",
                Posters::Auto | Posters::Off => "no picture, the least to go wrong",
            };
            (
                format!("Posters: {name}"),
                format!("{detail} · {}", measured.cell_note()),
                pick(),
            )
        }
        Step::Layout => (
            format!("Layout: {}", app.config.ui.layout.name()),
            "how the list and the poster share the screen".to_string(),
            pick(),
        ),
        Step::Video { at, played: false } => {
            let output = setup.output(*at);
            let name = output.map_or("", |output| output.name());
            let detail = output.map_or_else(
                || "no video output found".to_string(),
                |output| {
                    let more = if setup.hidden_outputs() {
                        "   ·   a tries the rest"
                    } else {
                        ""
                    };
                    format!(
                        "{}   ·   a 3-second clip, then this question {more}",
                        output.describe()
                    )
                },
            );
            (
                format!("Play a test video inside this terminal? ({name})"),
                detail,
                yes_no("try it", "keep the window"),
            )
        }
        Step::Video { at, played: true } => {
            let no = match setup.output(at + 1) {
                Some(_) => "try another",
                None => "no, use a window",
            };
            (
                "Did it play, and did it look sharp?".to_string(),
                "a sharp picture means full resolution, not coloured text".to_string(),
                yes_no("yes", no),
            )
        }
        Step::NoPlayer => (
            format!("Playing inside the terminal needs mpv: {INSTALL_MPV}"),
            "episodes will open in a window until it is installed".to_string(),
            "Enter continue".to_string(),
        ),
    }
}

/// Words the measurement for a sentence the wizard says.
fn it_is(yes: bool) -> &'static str {
    if yes {
        "it does"
    } else {
        "it does not"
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
        // The whole frame the spinner is drawn in, so a font without Braille
        // shows what would be wrong rather than one isolated box.
        Step::Spinner => frame.render_widget(Line::raw("⠋ ⠙ ⠹ ⠸ ⠼ ⠴ ⠦ ⠧").centered(), area),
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
