//! Search: the query, a language filter, and a grid of shows.

use super::widgets::{self, fit, poster, poster_rows, text};
use crate::providers::Language;
use crate::ui::app::App;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders};
use ratatui::Frame;

pub fn draw(app: &mut App, frame: &mut Frame, area: Rect) {
    let theme = app.theme;
    let area = Rect {
        x: area.x + 2,
        width: area.width.saturating_sub(4),
        ..area
    };
    // The search box.
    let box_width = area.width.min(64);
    let input = Rect {
        width: box_width,
        height: 3,
        ..area
    };
    let border = if app.search.editing {
        theme.accent()
    } else {
        theme.faint()
    };
    let block = Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(border);
    let inner = block.inner(input);
    frame.render_widget(block, input);
    let caret = if app.search.editing && (app.tick / 6).is_multiple_of(2) {
        theme.symbols.caret
    } else {
        " "
    };
    let query = {
        let room = usize::from(inner.width.saturating_sub(4));
        let shown: String = app
            .search
            .query
            .chars()
            .rev()
            .take(room)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        Span::styled(shown, theme.bold())
    };
    frame.render_widget(
        Line::from(vec![
            Span::styled(format!(" {} ", theme.symbols.search), theme.muted()),
            query,
            Span::styled(caret, theme.accent()),
        ]),
        inner,
    );

    // Language chips beside it.
    let chips: Vec<Span> = [
        (None, "All", ""),
        (Some(Language::English), "English", theme.symbols.flag_en),
        (
            Some(Language::Vietnamese),
            "Vietnamese",
            theme.symbols.flag_vi,
        ),
    ]
    .into_iter()
    .flat_map(|(language, label, flag)| {
        let style = if app.search.filter == language {
            theme.primary_button()
        } else {
            theme.secondary_button()
        };
        let label = if flag.is_empty() {
            label.to_string()
        } else {
            format!("{flag} {label}")
        };
        [widgets::button(&label, style), Span::raw(" ")]
    })
    .collect();
    let chips = Line::from(chips);
    let beside = area.right().saturating_sub(input.right() + 2) >= chips.width() as u16;
    let chips_area = if beside {
        Rect {
            x: input.right() + 2,
            y: input.y + 1,
            width: area.right() - input.right() - 2,
            height: 1,
        }
    } else {
        Rect {
            y: input.bottom(),
            height: 1,
            ..area
        }
    };
    frame.render_widget(chips, chips_area);
    let input = if beside {
        input
    } else {
        Rect {
            height: input.height + 1,
            ..input
        }
    };

    // What the search found so far.
    let titles: Vec<_> = app.results().into_iter().cloned().collect();
    let count = titles.len();
    let status_area = Rect {
        y: input.bottom(),
        height: 1,
        ..area
    };
    let status = if app.search.pending > 0 {
        let total = app.registry.all().len();
        Line::from(vec![
            Span::styled(format!("{} ", theme.spinner(app.tick)), theme.accent()),
            Span::styled(
                format!(
                    "Searching {} of {total} sources",
                    total - app.search.pending
                ),
                theme.muted(),
            ),
        ])
    } else if app.search.searched.is_empty() {
        Line::default()
    } else if count == 0 {
        Line::styled(
            format!("Nothing found for \u{201c}{}\u{201d}", app.search.searched),
            theme.muted(),
        )
    } else {
        let failed = app.search.failures.len();
        let shows = if count == 1 {
            "1 show".to_string()
        } else {
            format!("{count} shows")
        };
        let mut spans = vec![Span::styled(shows, theme.muted())];
        if failed > 0 {
            spans.push(Span::styled(
                format!("  {failed} sources did not answer (L)"),
                theme.faint(),
            ));
        }
        Line::from(spans)
    };
    frame.render_widget(
        status,
        Rect {
            x: status_area.x + 1,
            ..status_area
        },
    );

    let grid = Rect {
        y: status_area.bottom() + 1,
        height: area.bottom().saturating_sub(status_area.bottom() + 1),
        ..area
    };
    let card_width: u16 = if grid.width >= 120 { 18 } else { 14 };
    let card_height = poster_rows(app, card_width)
        .min(grid.height.saturating_sub(3))
        .max(3);
    let gap = 2;
    let columns = (usize::from(grid.width + gap) / usize::from(card_width + gap)).max(1);
    app.search_columns = columns;
    let cell_height = card_height + 3;
    let visible_rows = (usize::from(grid.height) / usize::from(cell_height)).max(1);
    let cursor = app.search.cursor.min(count.saturating_sub(1));
    let first_row = (cursor / columns).saturating_sub(visible_rows - 1);
    for (index, title) in titles
        .iter()
        .enumerate()
        .skip(first_row * columns)
        .take(visible_rows * columns)
    {
        let (row, column) = (index / columns - first_row, index % columns);
        let rect = Rect {
            x: grid.x + column as u16 * (card_width + gap),
            y: grid.y + row as u16 * cell_height,
            width: card_width,
            height: card_height,
        };
        let selected = !app.search.editing && index == cursor;
        let cover = app.poster(&title.name, title.cover_url());
        poster(app, frame, rect, &title.name, &cover, selected);
        let caption = Rect {
            y: rect.bottom(),
            height: 1,
            ..rect
        };
        let style = if selected {
            theme.primary_button()
        } else {
            theme.bold()
        };
        frame.render_widget(
            Line::styled(fit(&title.name, usize::from(card_width)), style),
            caption,
        );
        let mut languages: Vec<Language> = title
            .sources
            .iter()
            .flat_map(|a| app.registry.languages_of(&a.provider))
            .copied()
            .collect();
        languages.sort_unstable_by_key(|l| l.code());
        languages.dedup();
        let languages: Vec<&str> = languages.iter().map(|l| theme.flag(*l)).collect();
        let languages = languages.join(" ");
        let detail = match title.episodes() {
            Some(n) => format!("{languages} {} {n} ep", theme.symbols.dot),
            None => languages,
        };
        text(
            frame,
            Rect {
                y: caption.bottom(),
                ..caption
            },
            &detail,
            Style::new().fg(theme.muted),
        );
    }
}
