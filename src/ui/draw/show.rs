//! A show: its poster and details, then its episodes.

use super::home::meta_line;
use super::widgets::{self, fit, paragraph, poster, poster_columns, text};
use crate::config::SubtitleLanguage;
use crate::providers::Language;
use crate::ui::app::{App, Load};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

pub fn draw(app: &mut App, frame: &mut Frame, area: Rect) {
    let Some(show) = app.show.as_ref() else {
        return;
    };
    let theme = app.theme;
    let name = show.title.name.clone();
    let info = app.info_for(&name).cloned();
    let cover = app.poster(&name, show.title.cover_url());
    let area = Rect {
        x: area.x + 2,
        width: area.width.saturating_sub(4),
        ..area
    };
    let hero_height = if app.covers.enabled() {
        (area.height / 2).clamp(9, 18)
    } else {
        11
    };
    let hero = Rect {
        height: hero_height,
        ..area
    };
    let poster_width = if app.covers.enabled() {
        poster_columns(app, hero_height).min(area.width / 3)
    } else {
        0
    };
    if poster_width > 0 {
        poster(
            app,
            frame,
            Rect {
                width: poster_width,
                ..hero
            },
            &name,
            &cover,
            true,
        );
    }
    let Some(show) = app.show.as_ref() else {
        return;
    };
    let x = hero.x + poster_width + if poster_width > 0 { 3 } else { 0 };
    let right = Rect {
        x,
        width: hero.right().saturating_sub(x).min(96),
        ..hero
    };
    let mut y = right.y;
    text(
        frame,
        Rect {
            y,
            height: 1,
            ..right
        },
        &name,
        theme.bold().add_modifier(Modifier::BOLD),
    );
    y += 1;
    frame.render_widget(
        meta_line(app, info.as_ref()),
        Rect {
            y,
            height: 1,
            ..right
        },
    );
    y += 1;
    if let Some(info) = &info {
        text(
            frame,
            Rect {
                y,
                height: 1,
                ..right
            },
            &info.genres.join(&format!(" {} ", theme.symbols.dot)),
            theme.muted(),
        );
    }
    y += 2;
    let bottom = right.bottom();
    let synopsis = info
        .as_ref()
        .and_then(|i| i.description.clone())
        .or_else(|| show.title.synopsis().map(str::to_string));
    if let Some(synopsis) = synopsis {
        paragraph(
            frame,
            Rect {
                y,
                height: bottom.saturating_sub(y + 3),
                ..right
            },
            &synopsis,
            theme.muted(),
        );
    }

    // What Play does, and the source.
    let next = show.next_up();
    let resume = show
        .history
        .as_ref()
        .filter(|h| Some(h.episode) == next && h.resumable());
    let play = match (next, resume) {
        (Some(n), Some(_)) => format!("{} Resume E{n}", theme.symbols.play),
        (Some(n), None) => format!("{} Play E{n}", theme.symbols.play),
        (None, _) => format!("{} Play", theme.symbols.play),
    };
    let list = if show.favorite {
        format!("{} My List", theme.symbols.added)
    } else {
        format!("{} My List", theme.symbols.add)
    };
    let mut buttons = vec![
        widgets::button(&play, theme.primary_button()),
        Span::raw("  "),
        widgets::button(&list, theme.secondary_button()),
    ];
    if let Some(history) = resume {
        buttons.push(Span::raw("  "));
        buttons.extend(widgets::progress(&theme, history.progress(), 12).spans);
        buttons.push(Span::styled(
            format!(
                " {} min left",
                history.duration.saturating_sub(history.position) / 60
            ),
            theme.muted(),
        ));
    }
    frame.render_widget(
        Line::from(buttons),
        Rect {
            y: bottom.saturating_sub(2),
            height: 1,
            ..right
        },
    );
    let mut source = vec![Span::styled("Source  ", theme.faint())];
    match show.anime() {
        Some(anime) => {
            let languages = theme.languages(app.registry.languages_of(&anime.provider));
            source.push(Span::styled(
                anime.provider.clone(),
                theme.source(&anime.provider),
            ));
            source.push(Span::styled(format!(" {languages}"), theme.text_style()));
            let others = show.title.sources.len().saturating_sub(1);
            if others > 0 {
                source.push(Span::styled(format!("   {others} more  s"), theme.muted()));
            }
        }
        None => source.push(Span::styled("none yet", theme.muted())),
    }
    if show.finding {
        source.push(Span::styled(
            format!("   {} looking on more sources", theme.spinner(app.tick)),
            theme.faint(),
        ));
    }
    let subtitles = match app.config.player.subtitles {
        SubtitleLanguage::English => Language::English,
        SubtitleLanguage::Vietnamese => Language::Vietnamese,
    };
    let settings = format!(
        "   {} {} {} subtitles",
        app.config.player.audio.label_short(),
        theme.symbols.dot,
        theme.language(subtitles)
    );
    source.push(Span::styled(settings, theme.faint()));
    frame.render_widget(
        Line::from(source),
        Rect {
            y: bottom.saturating_sub(1),
            height: 1,
            ..right
        },
    );

    // Episodes.
    let list_area = Rect {
        y: hero.bottom() + 1,
        height: area.bottom().saturating_sub(hero.bottom() + 1),
        ..area
    };
    episodes(app, frame, list_area);
}

fn episodes(app: &mut App, frame: &mut Frame, area: Rect) {
    let theme = app.theme;
    let Some(show) = app.show.as_ref() else {
        return;
    };
    let list = match show.list() {
        Some(Load::Ready(list)) => list.clone(),
        Some(Load::Failed(error)) => {
            text(
                frame,
                Rect { height: 1, ..area },
                &format!("Episodes could not be loaded: {error}"),
                Style::new().fg(theme.bad),
            );
            return;
        }
        Some(Load::Loading) => {
            text(
                frame,
                Rect { height: 1, ..area },
                &format!("{} Loading episodes", theme.spinner(app.tick)),
                theme.muted(),
            );
            return;
        }
        None => {
            let message = if show.finding {
                format!(
                    "{} Finding this show on the sources",
                    theme.spinner(app.tick)
                )
            } else {
                "No source has this show".to_string()
            };
            text(frame, Rect { height: 1, ..area }, &message, theme.muted());
            return;
        }
    };
    let cursor = show.cursor.min(list.len().saturating_sub(1));
    let selected = list.get(cursor);
    let mut header = vec![
        Span::styled("Episodes", theme.bold()),
        Span::styled(format!("  {}", list.len()), theme.muted()),
    ];
    if let Some(episode) = selected {
        let title = episode.title.clone().unwrap_or_default();
        header.push(Span::styled(
            format!("   E{} ", episode.number),
            theme.accent().add_modifier(Modifier::BOLD),
        ));
        header.push(Span::styled(
            fit(&title, usize::from(area.width / 2)),
            theme.text_style(),
        ));
    }
    frame.render_widget(Line::from(header), Rect { height: 1, ..area });

    let widest = list
        .iter()
        .map(|e| e.number.to_string().len())
        .max()
        .unwrap_or(1) as u16;
    let tile = widest + 4;
    let columns = usize::from((area.width + 1) / (tile + 1)).max(1);
    app.episode_columns = columns;
    let grid = Rect {
        y: area.y + 2,
        height: area.height.saturating_sub(2),
        ..area
    };
    // A gap between rows of tiles.
    let rows = usize::from(grid.height.div_ceil(2)).max(1);
    let first_row = (cursor / columns).saturating_sub(rows - 1);
    let Some(show) = app.show.as_ref() else {
        return;
    };
    let resume = show
        .history
        .as_ref()
        .filter(|h| h.resumable())
        .map(|h| h.episode);
    for (index, episode) in list
        .iter()
        .enumerate()
        .skip(first_row * columns)
        .take(rows * columns)
    {
        let (row, column) = (index / columns - first_row, index % columns);
        let rect = Rect {
            x: grid.x + column as u16 * (tile + 1),
            y: grid.y + row as u16 * 2,
            width: tile,
            height: 1,
        };
        let watched = show.watched.contains(&episode.number);
        let mark = if watched {
            theme.symbols.done
        } else if resume == Some(episode.number) {
            theme.symbols.play
        } else {
            " "
        };
        let label = format!(
            "{mark}{:>width$}  ",
            episode.number,
            width = usize::from(widest) + 1
        );
        let style = if index == cursor {
            theme.primary_button()
        } else if resume == Some(episode.number) {
            Style::new()
                .fg(theme.accent)
                .bg(theme.surface)
                .add_modifier(Modifier::BOLD)
        } else if watched {
            Style::new().fg(theme.faint).bg(theme.surface)
        } else {
            Style::new().fg(theme.text).bg(theme.surface)
        };
        frame.render_widget(Line::styled(label, style), rect);
    }
}
