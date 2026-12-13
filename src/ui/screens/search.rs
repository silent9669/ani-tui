//! Search across every source.

use super::super::app::{App, Filter};
use super::super::library::Title;
use crate::providers::Language;
use ratatui::{
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
    Frame,
};

pub fn draw(app: &mut App, frame: &mut Frame, header: Rect, body: Rect) {
    let filter = |label: &'static str, filter: Filter| {
        let style = if app.filter == filter {
            app.theme.selected()
        } else {
            app.theme.dim()
        };
        Span::styled(format!(" {label} "), style)
    };
    let mut content = vec![
        filter("All", Filter::All),
        filter("EN", Filter::Only(Language::English)),
        filter("VI", Filter::Only(Language::Vietnamese)),
        Span::raw("  / "),
        Span::raw(app.search.query.clone()),
        Span::styled(app.theme.symbols.caret, app.theme.heading()),
    ];
    if app.search.waiting > 0 {
        let total = app.registry.list_providers().len();
        content.push(Span::styled(
            format!(
                "  {} {}/{total}",
                super::spinner(app),
                total.saturating_sub(app.search.waiting)
            ),
            app.theme.dim(),
        ));
    }
    super::draw_header(app, frame, header, Line::from(content));

    let visible: Vec<Title> = app.visible().into_iter().cloned().collect();
    if visible.is_empty() {
        if !app.search.sent.is_empty() && app.search.waiting == 0 {
            frame.render_widget(Line::styled("No results", app.theme.dim()), body);
        }
        return;
    }
    let (list_area, preview) = super::with_preview(app, body);
    let rows = visible
        .iter()
        .map(|title| {
            let languages: Vec<String> = app
                .languages(title)
                .iter()
                .map(Language::to_string)
                .collect();
            (Line::raw(title.name.clone()), languages.join(" "))
        })
        .collect();
    super::list(app, frame, list_area, rows, app.search.selected);

    if let (Some(area), Some(title)) = (preview, visible.get(app.search.selected)) {
        // The poster sits centered with its name and description under it,
        // mirroring the show screen.
        let described = synopsis_lines(app, title);
        let image_height = if app.covers.enabled() {
            super::poster_height(area.width).min(
                area.height
                    .saturating_sub(3 + (described.len() as u16).min(area.height / 3))
                    .max(area.height * 3 / 5),
            )
        } else {
            0
        };
        let [image, text] =
            Layout::vertical([Constraint::Length(image_height), Constraint::Min(0)]).areas(area);
        app.covers.render(frame, image, title.cover_url());
        let mut lines = vec![Line::styled(title.name.clone(), app.theme.heading()).centered()];
        lines.extend(facts(app, title).map(Line::centered));
        lines.push(Line::default());
        lines.extend(described.into_iter().map(|line| Line::raw(line).centered()));
        frame.render_widget(
            Paragraph::new(lines)
                .alignment(ratatui::layout::Alignment::Center)
                .wrap(Wrap { trim: true }),
            text,
        );
    }
}

/// Score, length and genres, whichever are known.
pub(super) fn facts<'a>(app: &App, title: &Title) -> Option<Line<'a>> {
    let info = app.info.get(&title.name).and_then(Option::as_ref);
    let mut facts = Vec::new();
    if let Some(score) = info.and_then(|info| info.rating) {
        facts.push(format!(
            "{} {:.1}",
            app.theme.symbols.star,
            score as f64 / 10.0
        ));
    }
    let episodes = title
        .sources
        .iter()
        .filter_map(|anime| anime.total_episodes)
        .max();
    if let Some(episodes) = episodes {
        facts.push(format!("{episodes} ep"));
    }
    if let Some(info) = info {
        facts.extend(info.genres.iter().take(2).cloned());
    }
    let separator = format!(" {} ", app.theme.symbols.dot);
    (!facts.is_empty()).then(|| Line::raw(facts.join(&separator)))
}

/// The description as plain lines, before alignment is decided by the caller.
pub(super) fn synopsis_lines(app: &App, title: &Title) -> Vec<String> {
    let info = app.info.get(&title.name).and_then(Option::as_ref);
    let synopsis = info
        .and_then(|info| info.description.as_deref())
        .or_else(|| title.sources.iter().find_map(|a| a.synopsis.as_deref()));
    synopsis
        .map(|synopsis| plain_text(synopsis).lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// Synopses arrive with HTML tags and entities.
fn plain_text(html: &str) -> String {
    let html = html.replace("<br>", "\n").replace("<br />", "\n");
    let mut text = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag && (c == '\n' || !c.is_control()) => text.push(c),
            _ => {}
        }
    }
    text.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .replace("\n\n\n", "\n\n")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn synopsis_markup_is_removed() {
        assert_eq!(
            super::plain_text("<p>A<br>B &amp; <i>C</i></p>"),
            "A\nB & C"
        );
    }
}
