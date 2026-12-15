//! Drawing. Every screen shares the bar at the top, the player bar at the
//! bottom and the overlays.

mod home;
mod search;
mod settings;
mod setup;
mod show;
pub mod widgets;

use super::app::{App, Overlay, Screen, UP_NEXT_SECONDS};
use super::keys;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;
use std::time::Duration;
use widgets::{centered, fit, text, width};

const SPLASH: Duration = Duration::from_millis(900);

/// The name in block letters, for the splash.
const LOGO: &[&str] = &[
    " █████╗ ███╗   ██╗██╗   ████████╗██╗   ██╗██╗",
    "██╔══██╗████╗  ██║██║   ╚══██╔══╝██║   ██║██║",
    "███████║██╔██╗ ██║██║█████╗██║   ██║   ██║██║",
    "██╔══██║██║╚██╗██║██║╚════╝██║   ██║   ██║██║",
    "██║  ██║██║ ╚████║██║      ██║   ╚██████╔╝██║",
    "╚═╝  ╚═╝╚═╝  ╚═══╝╚═╝      ╚═╝    ╚═════╝ ╚═╝",
];

pub fn draw(app: &mut App, frame: &mut Frame) {
    let area = frame.area();
    frame.render_widget(Block::new().style(app.theme.base()), area);
    if app.splash.is_some_and(|at| at.elapsed() < SPLASH) {
        return splash(app, frame);
    }
    app.splash = None;
    if area.width < 40 || area.height < 12 {
        let message = "Make the terminal larger";
        text(
            frame,
            centered(area, width(message), 1),
            message,
            app.theme.muted(),
        );
        return;
    }
    if app.screen == Screen::Setup {
        return setup::draw(app, frame, area);
    }
    // The player bar, and under it the page's address when it plays in a browser.
    let page = app.playing.as_ref().and_then(|p| p.url.clone());
    let bottom = u16::from(app.playing.is_some()) + u16::from(page.is_some());
    let body = Rect {
        y: area.y + 2,
        height: area.height.saturating_sub(2 + bottom),
        ..area
    };
    nav(app, frame, Rect { height: 1, ..area });
    match app.screen {
        Screen::Home => home::draw(app, frame, body),
        Screen::Search => search::draw(app, frame, body),
        Screen::Show => show::draw(app, frame, body),
        Screen::Settings => settings::draw(app, frame, body),
        Screen::Setup => {}
    }
    if bottom > 0 {
        player_bar(
            app,
            frame,
            Rect {
                y: area.bottom() - bottom,
                height: 1,
                ..area
            },
        );
    }
    if let Some(page) = page {
        let row = Rect {
            y: area.bottom() - 1,
            height: 1,
            ..area
        };
        frame
            .buffer_mut()
            .set_style(row, Style::new().bg(app.theme.surface));
        let line = Line::from(vec![
            Span::styled("   Open ", app.theme.muted()),
            Span::styled(
                page,
                app.theme
                    .accent()
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            ),
        ]);
        frame.render_widget(line, row);
    }
    if app.up_next.is_some() {
        up_next(app, frame, area);
    }
    toast(app, frame, area);
    match app.overlay {
        Some(Overlay::Help) => help(app, frame, area),
        Some(Overlay::Log) => log(app, frame, area),
        Some(Overlay::Sources) => sources(app, frame, area),
        None => {}
    }
}

fn splash(app: &App, frame: &mut Frame) {
    let area = frame.area();
    let logo: Vec<&str> = if area.width >= 50 {
        LOGO.to_vec()
    } else {
        vec!["ANI-TUI"]
    };
    let height = logo.len() as u16 + 2;
    let block = centered(area, area.width, height);
    let lines: Vec<Line> = logo
        .iter()
        .map(|row| Line::styled(*row, app.theme.accent().add_modifier(Modifier::BOLD)))
        .collect();
    frame.render_widget(
        Paragraph::new(lines).centered(),
        Rect {
            height: height - 2,
            ..block
        },
    );
    let version = format!("v{}", crate::update::VERSION);
    frame.render_widget(
        Line::styled(version, app.theme.faint()).centered(),
        Rect {
            y: block.bottom() - 1,
            height: 1,
            ..block
        },
    );
}

/// The bar at the top: the name, where you are, and what is going on.
fn nav(app: &App, frame: &mut Frame, area: Rect) {
    let theme = &app.theme;
    let mut spans = vec![
        Span::raw(" "),
        Span::styled("ANI-TUI", theme.accent().add_modifier(Modifier::BOLD)),
        Span::raw("   "),
    ];
    let tabs = [
        (Screen::Home, "Home"),
        (Screen::Search, "Search"),
        (Screen::Settings, "Settings"),
    ];
    let current = if app.screen == Screen::Show {
        app.came_from
    } else {
        app.screen
    };
    for (screen, label) in tabs {
        let style = if screen == current {
            theme.bold()
        } else {
            theme.muted()
        };
        spans.push(Span::styled(label, style));
        spans.push(Span::raw("   "));
    }
    frame.render_widget(Line::from(spans), area);
    let mut right = Vec::new();
    if let Some(version) = &app.update {
        right.push(Span::styled(
            format!(" {version} available  U "),
            theme.secondary_button(),
        ));
        right.push(Span::raw("  "));
    }
    right.push(Span::styled("? keys ", theme.faint()));
    frame.render_widget(Line::from(right).right_aligned(), area);
}

/// What is playing, or being looked for, at the bottom.
fn player_bar(app: &App, frame: &mut Frame, area: Rect) {
    let Some(playing) = &app.playing else {
        return;
    };
    let theme = &app.theme;
    frame
        .buffer_mut()
        .set_style(area, Style::new().bg(theme.surface));
    let label = format!(
        " {} {} · Episode {}",
        theme.symbols.play, playing.title.name, playing.episode
    );
    if !playing.started {
        let line = Line::from(vec![
            Span::styled(format!(" {} ", theme.spinner(app.tick)), theme.accent()),
            Span::styled(
                format!(
                    "Finding a stream for {} · Episode {}",
                    playing.title.name, playing.episode
                ),
                theme.bold(),
            ),
            Span::styled("   Esc cancels", theme.muted()),
        ]);
        frame.render_widget(line, area);
        return;
    }
    let times = format!(
        " {} / {} ",
        crate::player::video::clock(playing.position),
        crate::player::video::clock(playing.duration)
    );
    let label = fit(&label, usize::from(area.width / 2));
    let bar = area.width.saturating_sub(width(&label) + width(&times) + 2);
    let fraction = if playing.duration > 0.0 {
        playing.position / playing.duration
    } else {
        0.0
    };
    let source = playing
        .anime
        .as_ref()
        .map(|a| format!(" {} ", a.provider))
        .unwrap_or_default();
    let bar = bar.saturating_sub(width(&source));
    let mut spans = vec![Span::styled(label, theme.bold())];
    if let Some(anime) = &playing.anime {
        spans.push(Span::styled(source, theme.source(&anime.provider)));
    }
    spans.push(Span::raw(" "));
    spans.extend(widgets::progress(theme, fraction, bar).spans);
    spans.push(Span::styled(times, theme.muted()));
    frame.render_widget(Line::from(spans), area);
}

fn toast(app: &App, frame: &mut Frame, area: Rect) {
    let Some(toast) = &app.toast else {
        return;
    };
    let theme = &app.theme;
    let message = fit(
        &toast.text,
        usize::from(area.width.saturating_sub(8)).min(70),
    );
    let box_width = width(&message) + 4;
    let y = area.bottom().saturating_sub(
        3 + u16::from(app.playing.is_some())
            + u16::from(app.playing.as_ref().is_some_and(|p| p.url.is_some())),
    );
    let rect = Rect {
        x: area.right().saturating_sub(box_width + 2),
        y,
        width: box_width,
        height: 1,
    };
    let style = if toast.error {
        Style::new().fg(theme.bg).bg(theme.bad)
    } else {
        theme.primary_button()
    };
    frame.render_widget(Clear, rect);
    frame.render_widget(Line::styled(format!("  {message}  "), style), rect);
}

fn up_next(app: &App, frame: &mut Frame, area: Rect) {
    let Some(up) = &app.up_next else {
        return;
    };
    let theme = &app.theme;
    let left = UP_NEXT_SECONDS.saturating_sub(up.at.elapsed().as_secs());
    let rect = Rect {
        x: area.right().saturating_sub(44),
        y: area.bottom().saturating_sub(7),
        width: 42.min(area.width),
        height: 5,
    };
    frame.render_widget(Clear, rect);
    let block = Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(theme.accent())
        .style(Style::new().bg(theme.surface).fg(theme.text));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let lines = vec![
        Line::styled(format!("Next: Episode {}", up.episode), theme.bold()),
        Line::styled(fit(&up.title.name, usize::from(inner.width)), theme.muted()),
        Line::from(vec![
            widgets::button(
                &format!("{} Play now", theme.symbols.play),
                theme.primary_button(),
            ),
            Span::styled(format!("  in {left}s · Esc cancels"), theme.muted()),
        ]),
    ];
    frame.render_widget(Paragraph::new(lines), inner);
}

/// A centred panel with a title, for the overlays.
fn panel(app: &App, frame: &mut Frame, area: Rect, title: &str, width: u16, height: u16) -> Rect {
    let rect = centered(area, width, height);
    frame.render_widget(Clear, rect);
    let block = Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(app.theme.faint())
        .title(Span::styled(format!(" {title} "), app.theme.bold()))
        .style(Style::new().bg(app.theme.surface).fg(app.theme.text));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    Rect {
        x: inner.x + 1,
        width: inner.width.saturating_sub(2),
        ..inner
    }
}

fn help(app: &App, frame: &mut Frame, area: Rect) {
    let (own, global) = keys::bindings(app.screen);
    let rows: Vec<(&str, &str)> = own
        .iter()
        .chain(global)
        .map(|b| (b.label, b.help))
        .collect();
    let inner = panel(app, frame, area, "Keys", 52, rows.len() as u16 + 2);
    let lines: Vec<Line> = rows
        .iter()
        .map(|(key, what)| {
            Line::from(vec![
                Span::styled(format!("{key:<8}"), app.theme.accent()),
                Span::raw(*what),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn log(app: &App, frame: &mut Frame, area: Rect) {
    let inner = panel(
        app,
        frame,
        area,
        "Log",
        area.width.saturating_sub(8).min(110),
        area.height.saturating_sub(6),
    );
    let mut lines: Vec<Line> = app
        .log
        .iter()
        .rev()
        .take(usize::from(inner.height))
        .map(|l| Line::raw(l.clone()))
        .collect();
    if lines.is_empty() {
        lines.push(Line::styled("Nothing went wrong", app.theme.muted()));
    }
    lines.push(Line::styled(
        format!("Player log: {}", crate::player::log_path().display()),
        app.theme.faint(),
    ));
    frame.render_widget(
        Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false }),
        inner,
    );
}

fn sources(app: &App, frame: &mut Frame, area: Rect) {
    let Some(show) = &app.show else {
        return;
    };
    let height = show.title.sources.len() as u16 + 2 + u16::from(show.finding);
    let inner = panel(app, frame, area, "Source", 58, height);
    let mut lines: Vec<Line> = show
        .title
        .sources
        .iter()
        .enumerate()
        .map(|(index, anime)| {
            let languages = app
                .theme
                .languages(app.registry.languages_of(&anime.provider));
            let state = match show.episodes.get(&crate::db::key(anime)) {
                Some(super::app::Load::Ready(list)) => format!("{} episodes", list.len()),
                Some(super::app::Load::Failed(_)) => "unavailable".to_string(),
                Some(super::app::Load::Loading) => "loading".to_string(),
                None => anime
                    .total_episodes
                    .map(|n| format!("{n} episodes"))
                    .unwrap_or_default(),
            };
            let selected = index == app.overlay_cursor;
            let marker = if index == show.source {
                app.theme.symbols.done
            } else {
                " "
            };
            let style = if selected {
                app.theme.primary_button()
            } else {
                Style::new()
            };
            let pad = |text: &str, cells: usize| {
                format!(
                    "{text}{}",
                    " ".repeat(cells.saturating_sub(width(text).into()))
                )
            };
            Line::from(vec![
                Span::styled(format!(" {marker} "), style),
                Span::styled(
                    pad(&anime.provider, 10),
                    if selected {
                        style
                    } else {
                        app.theme.source(&anime.provider)
                    },
                ),
                Span::styled(
                    format!(" {}", pad(&languages, 13)),
                    if selected {
                        style
                    } else {
                        app.theme.text_style()
                    },
                ),
                Span::styled(
                    format!(" {state:<16}"),
                    if selected { style } else { app.theme.muted() },
                ),
            ])
        })
        .collect();
    if show.finding {
        lines.push(Line::styled(
            format!(" {} Looking on more sources", app.theme.spinner(app.tick)),
            app.theme.muted(),
        ));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}
