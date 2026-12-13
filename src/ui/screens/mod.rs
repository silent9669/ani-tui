//! Drawing. Every screen is a header line, a body and a status line.

mod home;
mod search;
mod settings;
mod setup;
mod show;

use super::app::{App, Overlay, Screen};
use super::input;
use crate::config::LayoutStyle;
use crate::player::Player;
use crate::providers::Language;
use ratatui::{
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, Row, Table},
    Frame,
};

pub fn draw(app: &mut App, frame: &mut Frame) {
    let [header, body, status] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(frame.area().inner(ratatui::layout::Margin::new(1, 0)));

    match app.screen {
        Screen::Home => home::draw(app, frame, header, body),
        Screen::Search => search::draw(app, frame, header, body),
        Screen::Show => show::draw(app, frame, header, body),
        Screen::Settings => settings::draw(app, frame, header, body),
        Screen::Setup => setup::draw(app, frame, header.union(body)),
    }
    draw_status(app, frame, status);
    match app.overlay {
        Some(Overlay::Help) => draw_help(app, frame),
        Some(Overlay::Log) => draw_log(app, frame),
        Some(Overlay::Sources) => draw_sources(app, frame),
        None => {}
    }
}

/// The sources that have this show, each with its languages, and which one is
/// playing. A list to choose from beats a blind cycle.
fn draw_sources(app: &App, frame: &mut Frame) {
    let Some(show) = app.show.as_ref() else {
        return;
    };
    let sources: Vec<Line> = show
        .title
        .sources
        .iter()
        .enumerate()
        .map(|(index, anime)| {
            let languages = app.speaks_languages(anime);
            let text = format!(
                "{} {}",
                anime.provider,
                languages
                    .iter()
                    .map(Language::to_string)
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            if index == app.source_picked {
                Line::styled(text, app.theme.selected())
            } else if index == show.source {
                Line::styled(text, app.theme.heading())
            } else {
                Line::raw(text)
            }
        })
        .collect();
    let area = popup(frame, 34, sources.len() as u16 + 2);
    frame.render_widget(
        Paragraph::new(sources).block(
            Block::bordered()
                .border_set(app.theme.symbols.border)
                .title(" Source ")
                .border_style(app.theme.heading()),
        ),
        area,
    );
}

/// The screen's own content and the key that lists the others.
fn draw_header(app: &App, frame: &mut Frame, area: Rect, content: Line) {
    let hint = if app.screen == Screen::Search {
        "F1"
    } else {
        "?"
    };
    let [middle, keys] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(hint.len() as u16)])
            .areas(Rect { height: 1, ..area });
    frame.render_widget(content, middle);
    frame.render_widget(Line::styled(hint, app.theme.dim()), keys);
}

pub(super) fn spinner(app: &App) -> &'static str {
    let frames = app.theme.symbols.spinner;
    frames[app.ticks % frames.len()]
}

fn draw_status(app: &App, frame: &mut Frame, area: Rect) {
    let playing = app.playing.as_ref().map(|playing| {
        let symbols = app.theme.symbols;
        let what = format!(
            "{} {} {}",
            playing.anime.title, symbols.dot, playing.episode.number
        );
        if playing.started {
            let time = if playing.duration > 0 {
                format!(
                    "  {} / {}",
                    clock(playing.position),
                    clock(playing.duration)
                )
            } else {
                String::new()
            };
            format!(
                "{} {what}{time}  ({})",
                symbols.play, playing.anime.provider
            )
        } else {
            format!("{} {what}  ({})", spinner(app), playing.anime.provider)
        }
    });
    let message = app.status.as_ref().map(|(message, _)| message.clone());
    // The keys worth remembering on this screen, kept on the right of the
    // status line: they are the ones a new user looks for.
    let hint = match app.screen {
        Screen::Home => "Enter resume  / search  , settings",
        Screen::Search => "Enter open  Tab EN/VI",
        Screen::Show => "Enter play  s source  Tab subs  p layout",
        Screen::Settings => "Enter change  Esc back",
        Screen::Setup => "",
    };
    let [left, right] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(40)]).areas(area);
    let text = match (message, playing) {
        (Some(message), _) => Line::styled(message, app.theme.heading()),
        (None, Some(playing)) => Line::raw(playing),
        _ => Line::default(),
    };
    frame.render_widget(text, left);
    frame.render_widget(Line::styled(hint, app.theme.dim()).right_aligned(), right);
}

pub(super) fn clock(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// The list, and a preview column if the layout has one and there is room.
pub(super) fn with_preview(app: &App, area: Rect) -> (Rect, Option<Rect>) {
    let layout = app.config.ui.layout;
    if area.width < 70 || layout == LayoutStyle::Compact {
        return (area, None);
    }
    let (left, right) = match layout {
        LayoutStyle::Poster => (1, 1),
        _ => (3, 2),
    };
    let [left, _, right] = Layout::horizontal([
        Constraint::Fill(left),
        Constraint::Length(2),
        Constraint::Fill(right),
    ])
    .areas(area);
    match layout {
        LayoutStyle::Poster => (right, Some(left)),
        _ => (left, Some(right)),
    }
}

/// Rows for a poster `width` cells wide: two by three, with cells twice as tall
/// as they are wide.
pub(super) fn poster_height(width: u16) -> u16 {
    width.saturating_mul(3) / 4
}

/// A list with a highlighted row that scrolls to stay visible.
pub(super) fn list(
    app: &App,
    frame: &mut Frame,
    area: Rect,
    rows: Vec<(Line<'_>, String)>,
    selected: usize,
) {
    grouped_list(app, frame, area, rows, selected, None);
}

/// A list with a blank line after row `gap`.
pub(super) fn grouped_list(
    app: &App,
    frame: &mut Frame,
    area: Rect,
    rows: Vec<(Line<'_>, String)>,
    selected: usize,
    gap: Option<usize>,
) {
    let width = rows
        .iter()
        .map(|(_, side)| Line::raw(side.as_str()).width())
        .max()
        .unwrap_or(0) as u16;
    let table = Table::new(
        rows.into_iter().enumerate().map(|(index, (main, side))| {
            Row::new([main, Line::styled(side, app.theme.dim()).right_aligned()])
                .bottom_margin(u16::from(gap == Some(index)))
        }),
        [Constraint::Fill(1), Constraint::Length(width)],
    )
    .column_spacing(2)
    .row_highlight_style(app.theme.selected());
    let mut state = ratatui::widgets::TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}

fn popup(frame: &mut Frame, width: u16, height: u16) -> Rect {
    let area = frame.area();
    let (width, height) = (width.min(area.width), height.min(area.height));
    let area = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, area);
    area
}

fn draw_help(app: &App, frame: &mut Frame) {
    let mut rows: Vec<Row> = input::bindings(app.screen)
        .filter(|binding| {
            // The update keys only exist while an update is waiting.
            !matches!(binding.3, input::Action::Update | input::Action::Dismiss)
                || app.update.is_some()
        })
        .map(|binding| {
            let mut keys = binding.1.to_string();
            if app.theme.symbols.ascii {
                for (arrow, name) in [("↑", "Up"), ("↓", "Down"), ("←", "Left"), ("→", "Right")]
                {
                    keys = keys.replace(arrow, name);
                }
            }
            Row::new([keys, binding.2.to_string()])
        })
        .collect();
    if app.screen == Screen::Show {
        rows.push(Row::new(["0-9".to_string(), "Jump to episode".to_string()]));
    }
    let area = popup(frame, 48, rows.len() as u16 + 2);
    let table = Table::new(rows, [Constraint::Length(12), Constraint::Fill(1)]).block(
        Block::bordered()
            .border_set(app.theme.symbols.border)
            .title(" Keys ")
            .border_style(app.theme.heading()),
    );
    frame.render_widget(table, area);
}

fn draw_log(app: &App, frame: &mut Frame) {
    let screen = frame.area();
    let area = popup(
        frame,
        screen.width.saturating_sub(4),
        screen.height.saturating_sub(2),
    );
    let player = std::fs::read(Player::log_path()).unwrap_or_default();
    let player = String::from_utf8_lossy(&player);
    let lines: Vec<&str> = player.lines().collect();
    let tail = &lines[lines.len().saturating_sub(200)..];
    let inner = usize::from(area.height.saturating_sub(2));
    let text: Vec<Line> = app
        .log
        .iter()
        .map(|entry| Line::from(Span::styled(entry.as_str(), app.theme.heading())))
        .chain(tail.iter().map(|line| Line::raw(*line)))
        .collect();
    // Newest entries are at the bottom. Long lines are cut, not wrapped.
    let skipped = text.len().saturating_sub(inner) as u16;
    frame.render_widget(
        Paragraph::new(text).scroll((skipped, 0)).block(
            Block::bordered()
                .border_set(app.theme.symbols.border)
                .title(" Log ")
                .border_style(app.theme.heading()),
        ),
        area,
    );
}
