//! Home: the focused show large at the top, rows of shows below.

use super::widgets::{self, fit, paragraph, poster, poster_columns, text};
use crate::anilist::Info;
use crate::ui::app::{App, Card};
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::Frame;

pub fn draw(app: &mut App, frame: &mut Frame, area: Rect) {
    let visible = app.home.visible();
    if visible.is_empty() {
        let message = "Press / to find something to watch";
        text(
            frame,
            widgets::centered(area, widgets::width(message), 1),
            message,
            app.theme.muted(),
        );
        return;
    }
    // The hero takes what the rows leave, within limits.
    let hero_height = if app.covers.enabled() {
        (area.height * 2 / 5).clamp(8, 16)
    } else {
        9
    };
    let hero_area = Rect {
        x: area.x + 2,
        width: area.width.saturating_sub(4),
        height: hero_height,
        ..area
    };
    if let Some(card) = app.home.selected().cloned() {
        hero(app, frame, hero_area, &card);
    }
    let rows_area = Rect {
        y: area.y + hero_height + 1,
        height: area.height.saturating_sub(hero_height + 1),
        ..area
    };
    // Room for the poster, a progress line and a caption under each row title.
    // Each row: its title, the posters, a progress line, a caption, a gap.
    let fits_two = rows_area.height >= 2 * (8 + 4);
    let card_height = if fits_two {
        (rows_area.height / 2).saturating_sub(4).min(13)
    } else {
        rows_area.height.saturating_sub(4).min(13)
    };
    let card_height = card_height.max(3);
    let row_height = card_height + 4;
    // The selected row is always the first shown, as rows move up.
    let start = visible.iter().position(|&i| i == app.home.row).unwrap_or(0);
    let mut y = rows_area.y;
    for &index in &visible[start..] {
        if y + row_height > rows_area.bottom() + 1 {
            break;
        }
        let rect = Rect {
            y,
            height: (row_height - 1).min(rows_area.bottom() - y),
            ..rows_area
        };
        row(app, frame, rect, index, card_height);
        y += row_height;
    }
}

fn hero(app: &mut App, frame: &mut Frame, area: Rect, card: &Card) {
    let theme = app.theme;
    let name = card.name().to_string();
    let info = app.info_for(&name).cloned();
    let cover = app.poster(&name, card.cover());
    let poster_width = if app.covers.enabled() {
        poster_columns(app, area.height).min(area.width / 3)
    } else {
        0
    };
    if poster_width > 0 {
        poster(
            app,
            frame,
            Rect {
                width: poster_width,
                ..area
            },
            &name,
            &cover,
            true,
        );
    }
    let x = area.x + poster_width + if poster_width > 0 { 3 } else { 0 };
    let right = Rect {
        x,
        width: area.right().saturating_sub(x).min(90),
        ..area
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
    let meta = meta_line(app, info.as_ref());
    frame.render_widget(
        meta,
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
    let buttons_y = right.bottom().saturating_sub(1);
    let synopsis = info
        .as_ref()
        .and_then(|i| i.description.clone())
        .or_else(|| match card {
            Card::Saved(anime) => anime.synopsis.clone(),
            _ => None,
        });
    if let Some(synopsis) = synopsis {
        paragraph(
            frame,
            Rect {
                y,
                height: buttons_y.saturating_sub(y + 1),
                ..right
            },
            &synopsis,
            theme.muted(),
        );
    }
    let play = match card {
        Card::History(entry) if entry.resumable() => {
            format!("{} Resume E{}", theme.symbols.play, entry.episode)
        }
        Card::History(entry) => format!("{} Play E{}", theme.symbols.play, entry.episode + 1),
        _ => format!("{} Play", theme.symbols.play),
    };
    let mut spans = vec![
        widgets::button(&play, theme.primary_button()),
        Span::raw("  "),
        widgets::button("Details", theme.secondary_button()),
    ];
    if let Card::History(entry) = card {
        if entry.resumable() {
            let left = entry.duration.saturating_sub(entry.position) / 60;
            spans.push(Span::raw("  "));
            spans.extend(widgets::progress(&theme, entry.progress(), 12).spans);
            spans.push(Span::styled(format!(" {left} min left"), theme.muted()));
        }
    }
    frame.render_widget(
        Line::from(spans),
        Rect {
            y: buttons_y,
            height: 1,
            ..right
        },
    );
}

/// Score, year, kind and length, as far as they are known.
pub fn meta_line(app: &App, info: Option<&Info>) -> Line<'static> {
    let theme = &app.theme;
    let Some(info) = info else {
        return Line::default();
    };
    let mut spans = Vec::new();
    if let Some(score) = info.score {
        spans.push(Span::styled(
            format!("{score}% rating"),
            ratatui::style::Style::new()
                .fg(theme.good)
                .add_modifier(Modifier::BOLD),
        ));
    }
    let mut rest: Vec<String> = Vec::new();
    rest.extend(info.year.map(|y| y.to_string()));
    rest.extend(info.format.clone());
    rest.extend(info.episodes.map(|n| format!("{n} episodes")));
    if info.airing {
        rest.push("Airing".into());
    }
    for item in rest {
        if !spans.is_empty() {
            spans.push(Span::raw("  "));
        }
        spans.push(Span::styled(item, theme.muted()));
    }
    Line::from(spans)
}

fn row(app: &mut App, frame: &mut Frame, area: Rect, index: usize, card_height: u16) {
    let theme = app.theme;
    let selected_row = index == app.home.row;
    let (kind, loading, cursor, count) = {
        let row = &app.home.rows[index];
        (row.kind, row.loading, row.cursor, row.cards.len())
    };
    let title_style = if selected_row {
        theme.bold()
    } else {
        theme.muted()
    };
    let mut title = vec![Span::styled(format!("  {}", kind.title()), title_style)];
    if loading {
        title.push(Span::styled(
            format!("  {}", theme.spinner(app.tick)),
            theme.accent(),
        ));
    }
    frame.render_widget(Line::from(title), Rect { height: 1, ..area });
    let card_width = poster_columns(app, card_height).max(8);
    let gap = 2;
    let per_page =
        (usize::from(area.width.saturating_sub(4)) / usize::from(card_width + gap)).max(1);
    // Rows move a page at a time.
    let first = (cursor / per_page) * per_page;
    let cards_area = Rect {
        x: area.x + 2,
        y: area.y + 1,
        width: area.width.saturating_sub(4),
        height: area.height.saturating_sub(1),
    };
    if first > 0 {
        text(
            frame,
            Rect {
                x: area.x,
                y: cards_area.y + card_height / 2,
                width: 1,
                height: 1,
            },
            theme.symbols.left,
            theme.bold(),
        );
    }
    if first + per_page < count {
        text(
            frame,
            Rect {
                x: area.right() - 1,
                y: cards_area.y + card_height / 2,
                width: 1,
                height: 1,
            },
            theme.symbols.right,
            theme.bold(),
        );
    }
    for (slot, at) in (first..count.min(first + per_page)).enumerate() {
        let card = app.home.rows[index].cards[at].clone();
        let x = cards_area.x + slot as u16 * (card_width + gap);
        let rect = Rect {
            x,
            y: cards_area.y,
            width: card_width,
            height: card_height,
        };
        let selected = selected_row && at == cursor;
        let name = card.name().to_string();
        let cover = app.poster(&name, card.cover());
        poster(app, frame, rect, &name, &cover, selected);
        let under = Rect {
            y: rect.bottom(),
            height: 1,
            ..rect
        };
        if let Card::History(entry) = &card {
            frame.render_widget(
                widgets::progress(&theme, entry.progress(), card_width),
                under,
            );
        }
        let caption = match &card {
            Card::History(entry) => format!("E{} {}", entry.episode, name),
            _ => name.clone(),
        };
        let caption_style = if selected {
            theme.primary_button()
        } else {
            theme.muted()
        };
        let caption_rect = Rect {
            y: rect.bottom() + 1,
            height: 1,
            ..rect
        };
        if caption_rect.bottom() <= area.bottom() {
            frame.render_widget(
                Line::styled(fit(&caption, usize::from(card_width)), caption_style),
                caption_rect,
            );
        }
    }
}
