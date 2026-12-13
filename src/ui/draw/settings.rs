//! Settings: one list, grouped, the value of each on the right.

use super::widgets::fit;
use crate::ui::app::App;
use crate::ui::settings::items;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

pub fn draw(app: &mut App, frame: &mut Frame, area: Rect) {
    let theme = app.theme;
    let entries = items(app);
    let width = area.width.saturating_sub(4).min(76);
    let column = Rect {
        x: area.x + (area.width - width) / 2,
        width,
        ..area
    };
    // Lines: a heading and a gap before each section, then the entries.
    let mut lines: Vec<(Option<usize>, Line)> = Vec::new();
    let mut section = "";
    for (index, entry) in entries.iter().enumerate() {
        if entry.section != section {
            if !section.is_empty() {
                lines.push((None, Line::default()));
            }
            section = entry.section;
            lines.push((
                None,
                Line::styled(
                    section.to_string(),
                    theme.accent().add_modifier(Modifier::BOLD),
                ),
            ));
        }
        let selected = index == app.settings_cursor;
        let room = usize::from(width).saturating_sub(4);
        let value = fit(&entry.value, room / 2);
        let label = fit(&entry.label, room.saturating_sub(value.chars().count() + 2));
        let pad = room.saturating_sub(label.chars().count() + value.chars().count());
        let (style, value_style) = if selected {
            (
                Style::new()
                    .fg(theme.text)
                    .bg(theme.surface)
                    .add_modifier(Modifier::BOLD),
                Style::new()
                    .fg(theme.accent)
                    .bg(theme.surface)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            (Style::new().fg(theme.text), theme.muted())
        };
        let marker = if selected { theme.symbols.right } else { " " };
        lines.push((
            Some(index),
            Line::from(vec![
                Span::styled(
                    format!("{marker} "),
                    Style::new().fg(theme.accent).bg(if selected {
                        theme.surface
                    } else {
                        theme.bg
                    }),
                ),
                Span::styled(format!("{label}{}", " ".repeat(pad)), style),
                Span::styled(format!("{value}  "), value_style),
            ]),
        ));
    }
    // Scroll so the selected entry is in view.
    let height = usize::from(area.height);
    let at = lines
        .iter()
        .position(|(index, _)| *index == Some(app.settings_cursor))
        .unwrap_or(0);
    let first = at.saturating_sub(height.saturating_sub(3));
    for (row, (_, line)) in lines.into_iter().skip(first).take(height).enumerate() {
        frame.render_widget(
            line,
            Rect {
                y: column.y + row as u16,
                height: 1,
                ..column
            },
        );
    }
}
