//! One show: its poster with the name and description under it, its sources,
//! playback choices and episodes.

use super::super::app::{App, Load};
use crate::config::{Audio, LayoutStyle, PlayerMode, Quality, SubtitleLanguage};
use ratatui::{
    layout::{Alignment, Constraint, Layout, Rect},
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
    let poster_text = poster_pane(app, cover, &title, layout != LayoutStyle::Compact);
    app.covers
        .render(frame, poster_text.picture, title.cover_url());
    if poster_text.name.height > 0 {
        frame.render_widget(
            Paragraph::new(Line::styled(title.name.clone(), app.theme.title()))
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: true }),
            poster_text.name,
        );
    }
    if poster_text.description.height > 0 {
        let description: Vec<Line> = wrapped_lines(
            &super::search::synopsis_lines(app, &title),
            poster_text.description.width,
        )
        .into_iter()
        .map(|line| Line::raw(line).centered())
        .collect();
        frame.render_widget(
            Paragraph::new(description)
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: true }),
            poster_text.description,
        );
    }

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
        let languages = app.speaks_languages(anime);
        let labels = languages
            .iter()
            .map(|language| language.to_string())
            .collect::<Vec<_>>()
            .join("");
        sources.push(Span::styled(
            format!(" {} {labels} ", anime.provider),
            style,
        ));
    }
    sources.push(Span::styled("  s to choose", app.theme.dim()));
    if show.favorite {
        let favorite = format!("  {}", app.theme.symbols.favorite);
        sources.push(Span::styled(favorite, app.theme.heading()));
    }
    let player = &app.config.player;
    // The subtitle choice is the one Tab changes, so it is highlighted rather
    // than sitting in the same grey run as the audio and quality.
    let subtitles = Line::from(vec![
        Span::styled(" Subs ", app.theme.dim()),
        Span::styled(
            match player.subtitles {
                SubtitleLanguage::English => " EN ",
                SubtitleLanguage::Vietnamese => " VI ",
            },
            app.theme.selected(),
        ),
        Span::styled("  Tab to switch", app.theme.dim()),
    ]);
    let choices = format!(
        "Audio {} {dot} {} {dot} {}",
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
    let mut lines: Vec<Line> = Vec::new();
    if let Some(facts) = super::search::facts(app, &title) {
        lines.push(facts.centered());
    }
    lines.push(Line::default());
    lines.push(Line::from(sources).centered());
    lines.push(subtitles.centered());
    lines.push(Line::raw(choices).centered());
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        text,
    );

    draw_episodes(app, frame, episodes);
}

/// The poster's own column: the picture, the name under it, and the show's
/// description under the name. Everything a poster is read with is in one
/// place, centered.
struct PosterPane {
    picture: Rect,
    name: Rect,
    description: Rect,
}

/// Splits the poster column, if there is one, into picture, name and
/// description. Without posters the name and description stay in the details.
fn poster_pane(
    app: &App,
    area: Rect,
    title: &super::super::library::Title,
    described: bool,
) -> PosterPane {
    if area.width == 0 || area.height == 0 {
        return PosterPane {
            picture: area,
            name: Rect::default(),
            description: Rect::default(),
        };
    }
    // The description is wrapped to the column and bounded so a long synopsis
    // never eats the picture.
    let description = if described {
        wrapped_lines(&super::search::synopsis_lines(app, title), area.width)
    } else {
        Vec::new()
    };
    let description = description.len() as u16;
    let description = description.min(area.height / 3);
    let captioned = 2 + description;
    if area.height <= captioned {
        // Not enough room for both captions: the picture keeps the pane.
        return PosterPane {
            picture: area,
            name: Rect::default(),
            description: Rect::default(),
        };
    }
    let [picture, name, description] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(2),
        Constraint::Length(description),
    ])
    .areas(area);
    PosterPane {
        picture,
        name,
        description,
    }
}

/// How the lines read once wrapped to `width` cells, as the paragraph will
/// wrap them: the estimate is what decides how many rows to give it.
fn wrapped_lines(lines: &[String], width: u16) -> Vec<String> {
    let width = usize::from(width.max(1));
    let mut wrapped = Vec::new();
    for line in lines {
        if line.chars().count() <= width {
            wrapped.push(line.clone());
            continue;
        }
        let mut row = String::new();
        for word in line.split_whitespace() {
            let added = row.chars().count() + word.chars().count() + 1;
            if !row.is_empty() && added > width {
                wrapped.push(std::mem::take(&mut row));
            }
            if !row.is_empty() {
                row.push(' ');
            }
            row.push_str(word);
        }
        if !row.is_empty() {
            wrapped.push(row);
        }
    }
    wrapped
}

/// Where the poster with its caption, the details and the episodes go.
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
    let details = |height: u16| (height * 2 / 5).clamp(6, 14);
    // A poster column about a third of the screen wide, but never narrower
    // than a poster is tall: the description under the poster needs the room.
    // A tiny terminal gets whatever is left, so this can never exceed it.
    let poster_width = |body: Rect| (body.width / 3).min(24.max(body.height * 3 / 2));
    match layout {
        // The poster keeps the whole height of its column: the picture above,
        // the name and the description under it.
        LayoutStyle::Split => {
            let [text, episodes] =
                Layout::vertical([Constraint::Length(details(body.height)), Constraint::Min(0)])
                    .areas(body);
            let (cover, text) = beside(text, poster_width(body));
            [cover, text, episodes]
        }
        LayoutStyle::Poster => {
            let width = (body.width * 2 / 5).min(body.height.saturating_mul(4) / 3);
            let (cover, rest) = beside(body, width);
            let [text, episodes] =
                Layout::vertical([Constraint::Length(details(rest.height)), Constraint::Min(0)])
                    .areas(rest);
            [cover, text, episodes]
        }
        // A big poster and its details along the top, so the episode list
        // gets the whole width underneath.
        LayoutStyle::Wide => {
            let [top, episodes] = Layout::vertical([
                Constraint::Length(details(body.height).max(12)),
                Constraint::Min(0),
            ])
            .areas(body);
            let (cover, text) = beside(top, poster_width(body).min(top.height * 4 / 3));
            [cover, text, episodes]
        }
        // One column, poster first: for a narrow terminal or a small window.
        LayoutStyle::Stacked => {
            let [top, episodes] = Layout::vertical([
                Constraint::Length(details(body.height).max(10)),
                Constraint::Min(0),
            ])
            .areas(body);
            let [cover, text] =
                Layout::horizontal([Constraint::Fill(2), Constraint::Fill(3)]).areas(top);
            [cover, text, episodes]
        }
        // Text only panes, the most room for lists and episodes.
        LayoutStyle::Compact => {
            let [text, episodes] =
                Layout::vertical([Constraint::Length(4), Constraint::Min(0)]).areas(body);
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
                Paragraph::new(error.as_str())
                    .alignment(Alignment::Center)
                    .wrap(Wrap { trim: true }),
                inner,
            );
            return;
        }
        Some(Load::Ready(_)) => {}
        _ => {
            frame.render_widget(
                Line::raw(format!("{} Loading episodes", super::spinner(app)))
                    .alignment(Alignment::Center),
                inner,
            );
            return;
        }
    }

    let digits = list.last().map_or(1, |e| e.number.to_string().len()).max(2);
    // The marker, the number, and a full space on each side, so the grid
    // reads as numbers rather than a run of digits.
    let cell = digits as u16 + 4;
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
        // The row is centred in the list, matching the details above it.
        let spare = inner
            .width
            .saturating_sub(columns as u16 * cell)
            .min(inner.width / 2);
        let position = Rect {
            x: inner.x + spare + (index % columns) as u16 * cell,
            y: inner.y + (index / columns - first_row) as u16,
            width: cell - 1,
            height: 1,
        }
        .intersection(inner);
        frame.render_widget(
            Line::styled(format!("{marker} {:>digits$}", episode.number), style),
            position,
        );
    }
    app.columns = columns;
}
