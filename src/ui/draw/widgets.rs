//! Pieces the screens share: cards, buttons, bars and text that fits.

use crate::ui::app::App;
use crate::ui::theme::Theme;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// `text` cut to `width` columns, with an ellipsis when cut.
pub fn fit(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        out.push(c);
        used += w;
    }
    if width > 0 {
        out.push('…');
    }
    out
}

pub fn width(text: &str) -> u16 {
    text.width() as u16
}

/// A rectangle of `width` x `height` in the middle of `area`.
pub fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let (width, height) = (width.min(area.width), height.min(area.height));
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

/// How tall a poster `columns` wide is, for this terminal's cells.
pub fn poster_rows(app: &App, columns: u16) -> u16 {
    let (cell_w, cell_h) = app.covers.cell().unwrap_or((8, 16));
    ((f32::from(columns) * f32::from(cell_w) * 1.5 / f32::from(cell_h.max(1))).round() as u16)
        .max(1)
}

/// How wide a poster `rows` tall is.
pub fn poster_columns(app: &App, rows: u16) -> u16 {
    let (cell_w, cell_h) = app.covers.cell().unwrap_or((8, 16));
    ((f32::from(rows) * f32::from(cell_h) / 1.5 / f32::from(cell_w.max(1))).round() as u16).max(1)
}

/// A poster, or a coloured tile with the name while there is none.
pub fn poster(app: &mut App, frame: &mut Frame, area: Rect, name: &str, url: &str, selected: bool) {
    if area.is_empty() {
        return;
    }
    let theme = app.theme;
    let drawn = app.covers.enabled() && app.covers.render(frame, area, url);
    if drawn {
        return;
    }
    let tint = theme.tint(name);
    frame.buffer_mut().set_style(area, Style::new().bg(tint));
    let inner = Rect {
        x: area.x + 1,
        y: area.y + area.height / 3,
        width: area.width.saturating_sub(2),
        height: area.height - area.height / 3,
    };
    let style = Style::new()
        .fg(theme.text)
        .bg(tint)
        .add_modifier(Modifier::BOLD);
    let style = if selected {
        style
    } else {
        style.remove_modifier(Modifier::BOLD)
    };
    frame.render_widget(
        Paragraph::new(name.to_string())
            .style(style)
            .centered()
            .wrap(Wrap { trim: true }),
        inner,
    );
}

/// A button: ` label ` in the given style.
pub fn button(label: &str, style: Style) -> Span<'static> {
    Span::styled(format!(" {label} "), style)
}

/// A thin progress bar `width` long.
pub fn progress(theme: &Theme, fraction: f64, width: u16) -> Line<'static> {
    let done =
        ((fraction.clamp(0.0, 1.0) * f64::from(width)).round() as usize).min(usize::from(width));
    Line::from(vec![
        Span::styled(theme.symbols.bar_full.repeat(done), theme.accent()),
        Span::styled(
            theme.symbols.bar_empty.repeat(usize::from(width) - done),
            theme.faint(),
        ),
    ])
}

/// Text in a line, cut to fit.
pub fn text(frame: &mut Frame, area: Rect, content: &str, style: Style) {
    if !area.is_empty() {
        frame.render_widget(
            Line::styled(fit(content, usize::from(area.width)), style),
            area,
        );
    }
}

/// Wrapped text, at most `area.height` lines; the last shows an ellipsis
/// when there is more.
pub fn paragraph(frame: &mut Frame, area: Rect, content: &str, style: Style) {
    if area.is_empty() {
        return;
    }
    let lines = wrap(content, usize::from(area.width), usize::from(area.height));
    frame.render_widget(
        Paragraph::new(lines.into_iter().map(Line::from).collect::<Vec<_>>()).style(style),
        area,
    );
}

pub fn wrap(content: &str, width: usize, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cut = false;
    'outer: for paragraph in content.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let next = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if next.width() > width && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                if lines.len() == max_lines {
                    cut = true;
                    break 'outer;
                }
                line = word.to_string();
            } else {
                line = next;
            }
        }
        if !line.is_empty() {
            lines.push(line);
            if lines.len() == max_lines {
                cut = paragraph != content.lines().last().unwrap_or_default();
                break;
            }
        }
    }
    if cut {
        if let Some(last) = lines.last_mut() {
            *last = fit(&format!("{last} …"), width);
            if !last.ends_with('…') {
                last.push('…');
            }
        }
    }
    lines.truncate(max_lines);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_fits_its_space() {
        assert_eq!(fit("Frieren", 10), "Frieren");
        assert_eq!(fit("Frieren: Beyond", 8), "Frieren…");
        assert_eq!(width(&fit("葬送のフリーレン", 7)), 7);
        let lines = wrap("one two three four five six", 9, 2);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'));
        assert_eq!(wrap("short", 20, 3), ["short"]);
    }
}
