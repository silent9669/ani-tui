//! Continue watching and favorites.

use super::super::app::{App, HomeTab};
use ratatui::{
    layout::{Constraint, Flex, Layout, Rect},
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
    Frame,
};

pub fn draw(app: &mut App, frame: &mut Frame, header: Rect, body: Rect) {
    let tab = |label: &'static str, tab: HomeTab| {
        if app.home_tab == tab {
            Span::styled(format!(" {label} "), app.theme.selected())
        } else {
            Span::styled(format!(" {label} "), app.theme.dim())
        }
    };
    let tabs = Line::from(vec![
        tab("Continue", HomeTab::Continue),
        tab("Favorites", HomeTab::Favorites),
    ]);
    super::draw_header(app, frame, header, tabs);

    if app.home_len() == 0 {
        let empty = match app.home_tab {
            HomeTab::Continue => "Nothing to resume",
            HomeTab::Favorites => "No favorites",
        };
        frame.render_widget(Line::styled(empty, app.theme.dim()), body);
        return;
    }

    let (list_area, preview) = super::with_preview(app, body);
    let rows = match app.home_tab {
        HomeTab::Continue => app
            .history
            .iter()
            .map(|entry| {
                let progress = (entry.position_seconds * 100)
                    .checked_div(entry.total_seconds)
                    .map(|percent| format!(" {} {}%", app.theme.symbols.dot, percent.min(100)))
                    .unwrap_or_default();
                (
                    Line::raw(entry.title.clone()),
                    format!("Ep {}{progress}", entry.episode_number),
                )
            })
            .collect(),
        HomeTab::Favorites => app
            .favorites
            .iter()
            .map(|anime| (Line::raw(anime.title.clone()), anime.provider.clone()))
            .collect(),
    };
    super::list(app, frame, list_area, rows, app.home_selected);

    let Some(area) = preview else {
        return;
    };
    let (title, cover, detail) = match app.home_tab {
        HomeTab::Continue => {
            let Some(entry) = app.history.get(app.home_selected) else {
                return;
            };
            let at = if entry.total_seconds > 0 {
                format!(
                    "{} / {}",
                    super::clock(entry.position_seconds),
                    super::clock(entry.total_seconds)
                )
            } else {
                String::new()
            };
            (entry.title.clone(), entry.cover_url.clone(), at)
        }
        HomeTab::Favorites => {
            let Some(anime) = app.favorites.get(app.home_selected) else {
                return;
            };
            (anime.title.clone(), anime.cover_url.clone(), String::new())
        }
    };
    let image_height = if app.covers.enabled() {
        // The poster takes the room the caption does not need, so it fills the
        // pane instead of sitting small in the middle of it.
        super::poster_height(area.width).min(area.height.saturating_sub(5))
    } else {
        0
    };
    // The poster and its caption sit together in the middle of the pane.
    let [image, text] = Layout::vertical([Constraint::Length(image_height), Constraint::Length(5)])
        .flex(Flex::Center)
        .areas(area);
    app.covers.render(frame, image, &cover);
    frame.render_widget(
        Paragraph::new(vec![
            Line::default(),
            Line::styled(title, app.theme.title()),
            Line::default(),
            Line::styled(detail, app.theme.dim()),
        ])
        .centered()
        .wrap(Wrap { trim: true }),
        text,
    );
}
