//! One show: its sources, playback choices and episodes.

use super::super::app::{App, Load};
use crate::config::{Audio, LayoutStyle, PlayerMode, Quality, SubtitleLanguage};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::Modifier,
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Wrap},
    Frame,
};

pub fn draw(app: &mut App, frame: &mut Frame, header: Rect, body: Rect) {
    let Some(show) = app.show.as_ref() else {
        return;
    };
    let title = show.title.clone();
    let name = Line::styled(title.name.clone(), app.theme.heading());
    super::draw_header(app, frame, header, name);

    let layout = app.config.ui.layout;
    let posters = app.covers.enabled() && body.width >= 60;
    let [cover, text, episodes] = areas(layout, body, posters);
    app.covers.render(frame, cover, title.cover_url());

    let Some(show) = app.show.as_ref() else {
        return;
    };
    let mut sources = Vec::new();
    for (index, anime) in title.sources.iter().enumerate() {
        let style = if index == show.source {
            app.theme.selected()
        } else {
            app.theme.dim()
        };
        sources.push(Span::styled(format!(" {} ", anime.provider), style));
    }
    if show.favorite {
        let favorite = format!("  {}", app.theme.symbols.favorite);
        sources.push(Span::styled(favorite, app.theme.heading()));
    }
    let player = &app.config.player;
    let choices = format!(
        "Subs {} {dot} Audio {} {dot} {} {dot} {}",
        match player.subtitles {
            SubtitleLanguage::English => "EN",
            SubtitleLanguage::Vietnamese => "VI",
        },
        match player.audio {
            Audio::Japanese => "JA",
            Audio::English => "EN",
            Audio::Vietnamese => "VI",
        },
        match player.quality {
            Quality::Best => "Best",
            Quality::Low => "Low",
        },
        match player.mode {
            PlayerMode::Window => "Window",
            PlayerMode::Terminal => "Terminal",
        },
        dot = app.theme.symbols.dot,
    );
    let mut lines: Vec<Line> = super::search::facts(app, &title).into_iter().collect();
    lines.push(Line::default());
    lines.push(Line::from(sources));
    lines.push(Line::raw(choices));
    if layout != LayoutStyle::Compact {
        lines.push(Line::default());
        lines.extend(super::search::synopsis(app, &title));
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), text);

    draw_episodes(app, frame, episodes);
}

/// Where the poster, the details and the episodes go.
fn areas(layout: LayoutStyle, body: Rect, posters: bool) -> [Rect; 3] {
    let beside = |area: Rect, width: u16| {
        let width = if posters { width } else { 0 };
        let [cover, _, rest] = Layout::horizontal([
            Constraint::Length(width),
            Constraint::Length(if width == 0 { 0 } else { 2 }),
            Constraint::Min(0),
        ])
        .areas(area);
        (cover, rest)
    };
    let stacked = |area: Rect, top: u16| -> [Rect; 2] {
        Layout::vertical([Constraint::Length(top), Constraint::Min(0)]).areas(area)
    };
    let details = |height: u16| (height * 2 / 5).clamp(6, 14);
    match layout {
        LayoutStyle::Split => {
            let [info, episodes] = stacked(body, details(body.height));
            let (cover, text) = beside(info, info.height * 4 / 3);
            [cover, text, episodes]
        }
        LayoutStyle::Poster => {
            let width = (body.width * 2 / 5).min(body.height.saturating_mul(4) / 3);
            let (cover, rest) = beside(body, width);
            let [text, episodes] = stacked(rest, details(rest.height));
            [cover, text, episodes]
        }
        LayoutStyle::Compact => {
            let [text, episodes] = stacked(body, 4);
            [Rect::default(), text, episodes]
        }
    }
}

fn draw_episodes(app: &mut App, frame: &mut Frame, area: Rect) {
    let Some(show) = app.show.as_ref() else {
        return;
    };
    let provider = &show.anime().provider;
    let list = show.list();
    let mut heading = vec![Span::raw(" ")];
    if let Some(episode) = list.get(show.cursor) {
        heading.push(Span::styled(
            format!("Episode {}", episode.number),
            app.theme.heading(),
        ));
        // Many sources title episodes "Episode 5", which adds nothing.
        if let Some(title) = episode
            .title
            .as_deref()
            .filter(|title| !title.is_empty() && !title.ends_with(&episode.number.to_string()))
        {
            heading.push(Span::raw(format!(" {} {title}", app.theme.symbols.dot)));
        }
        heading.push(Span::styled(format!(" / {}", list.len()), app.theme.dim()));
    }
    if !show.jump.is_empty() {
        heading.push(Span::styled(
            format!("  go to {}", show.jump),
            app.theme.heading(),
        ));
    }
    heading.push(Span::raw(" "));
    let block = Block::new()
        .borders(Borders::TOP)
        .border_set(app.theme.symbols.border)
        .border_style(app.theme.dim())
        .title(Line::from(heading));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    match show.episodes.get(provider) {
        Some(Load::Failed(error)) => {
            frame.render_widget(
                Paragraph::new(error.as_str()).wrap(Wrap { trim: true }),
                inner,
            );
            return;
        }
        Some(Load::Ready(_)) => {}
        _ => {
            frame.render_widget(
                Line::raw(format!("{} Loading episodes", super::spinner(app))),
                inner,
            );
            return;
        }
    }

    let digits = list.last().map_or(1, |e| e.number.to_string().len()).max(2);
    let cell = digits as u16 + 3;
    let columns = usize::from((inner.width / cell).max(1));
    let rows = usize::from(inner.height);
    let cursor_row = show.cursor / columns;
    // Keep the cursor's row in view, centred once the list scrolls.
    let total_rows = list.len().div_ceil(columns);
    let first_row = cursor_row
        .saturating_sub(rows / 2)
        .min(total_rows.saturating_sub(rows));

    for (index, episode) in list
        .iter()
        .enumerate()
        .skip(first_row * columns)
        .take(rows * columns)
    {
        let resume = show.history.as_ref().is_some_and(|entry| {
            entry.episode_number == episode.number && !show.watched.contains(&episode.number)
        });
        let watched = show.watched.contains(&episode.number);
        let marker = if resume {
            app.theme.symbols.play
        } else if watched {
            app.theme.symbols.done
        } else {
            " "
        };
        let mut style = ratatui::style::Style::new();
        if watched {
            style = app.theme.dim();
        }
        if resume {
            style = app.theme.heading();
        }
        if index == show.cursor {
            style = app.theme.selected().remove_modifier(Modifier::DIM);
        }
        let position = Rect {
            x: inner.x + (index % columns) as u16 * cell,
            y: inner.y + (index / columns - first_row) as u16,
            width: cell - 1,
            height: 1,
        }
        .intersection(inner);
        frame.render_widget(
            Line::styled(format!("{marker}{:>digits$}", episode.number), style),
            position,
        );
    }
    app.columns = columns;
}
