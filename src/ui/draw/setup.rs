//! The setup, one step at a time.

use super::widgets::{self, centered, paragraph, text};
use crate::config::Choice;
use crate::ui::app::App;
use crate::ui::setup::{options, Step, Tested};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

pub fn draw(app: &mut App, frame: &mut Frame, area: Rect) {
    let theme = app.theme;
    let Some(step) = app.setup.as_ref().map(|s| s.step) else {
        return;
    };
    let panel = centered(
        area,
        area.width.saturating_sub(4).min(92),
        area.height.saturating_sub(2).min(26),
    );
    // Where in the setup this is.
    let mut spans = vec![Span::styled(
        "ANI-TUI  ",
        theme.accent().add_modifier(Modifier::BOLD),
    )];
    for (index, each) in Step::ALL.iter().enumerate() {
        let style = if *each == step {
            theme.bold()
        } else {
            theme.faint()
        };
        if index > 0 {
            spans.push(Span::styled(
                format!(" {} ", theme.symbols.dot),
                theme.faint(),
            ));
        }
        spans.push(Span::styled(each.name(), style));
    }
    frame.render_widget(Line::from(spans), Rect { height: 1, ..panel });
    let body = Rect {
        y: panel.y + 2,
        height: panel.height.saturating_sub(4),
        ..panel
    };
    let footer = Rect {
        y: panel.bottom().saturating_sub(1),
        height: 1,
        ..panel
    };

    let (heading, keys) = match step {
        Step::Welcome => ("Set up ani-tui for this terminal", "Enter start   Esc skip"),
        Step::Posters => (
            "How do these posters look?",
            "↑↓ choose   Enter keep   Esc back",
        ),
        Step::Watch => (
            "Where should videos play?",
            "↑↓ choose   Enter keep   Esc back",
        ),
        Step::Video => (
            "Test video in the terminal",
            "↑↓ choose   Enter play the test   Esc back",
        ),
        Step::Icons => (
            "Which icons does your font show?",
            "↑↓ choose   Enter keep   Esc back",
        ),
        Step::Language => (
            "What do you watch with?",
            "↑↓ choose   Enter keep   Esc back",
        ),
        Step::Done => ("All set", "Enter start watching   Esc back"),
    };
    text(
        frame,
        Rect { height: 1, ..body },
        heading,
        theme.bold().add_modifier(Modifier::BOLD),
    );
    let content = Rect {
        y: body.y + 2,
        height: body.height.saturating_sub(2),
        ..body
    };
    let keys = match (step, app.setup.as_ref().and_then(|s| s.tested.as_ref())) {
        (Step::Video, Some((_, Tested::Played(_)))) => {
            "y smooth, keep it   n try the next   Enter play again"
        }
        _ => keys,
    };
    text(frame, footer, keys, theme.muted());

    match step {
        Step::Welcome => welcome(app, frame, content),
        Step::Done => done(app, frame, content),
        _ => choices(app, frame, content, step),
    }
}

fn check(app: &App, ok: bool, label: &str, detail: String) -> Line<'static> {
    let theme = &app.theme;
    let (mark, style) = if ok {
        (theme.symbols.done, Style::new().fg(theme.good))
    } else {
        ("!", Style::new().fg(theme.bad))
    };
    Line::from(vec![
        Span::styled(format!(" {mark}  "), style.add_modifier(Modifier::BOLD)),
        Span::styled(format!("{label:<16}"), theme.bold()),
        Span::styled(detail, theme.muted()),
    ])
}

fn welcome(app: &mut App, frame: &mut Frame, area: Rect) {
    let protocol = app.covers.detected().map(super::super::posters::video_for);
    let graphics = protocol.is_some_and(|p| p != crate::config::TerminalVideo::Blocks);
    let mpv = app.mpv.clone().unwrap_or_default();
    let size = frame.area();
    let lines = vec![
        check(
            app,
            graphics,
            "Pictures",
            protocol.map_or("Text blocks".into(), |p| p.label().to_string()),
        ),
        check(
            app,
            app.theme.truecolor,
            "Colours",
            if app.theme.truecolor {
                "24-bit".into()
            } else {
                "256 colours".into()
            },
        ),
        check(
            app,
            !mpv.program.is_empty(),
            "Player",
            if mpv.program.is_empty() {
                install_hint().into()
            } else {
                format!("mpv {}", mpv.version.trim_start_matches('v'))
            },
        ),
        check(
            app,
            mpv.draws_frames(),
            "Terminal video",
            if mpv.draws_frames() {
                "Supported".into()
            } else {
                "Needs mpv 0.36 or newer".into()
            },
        ),
        check(
            app,
            size.width >= 100 && size.height >= 30,
            "Size",
            format!("{} x {}", size.width, size.height),
        ),
    ];
    frame.render_widget(ratatui::widgets::Paragraph::new(lines), area);
}

fn install_hint() -> &'static str {
    if cfg!(windows) {
        "Not found: winget install shinchiro.mpv"
    } else if cfg!(target_os = "macos") {
        "Not found: brew install mpv"
    } else {
        "Not found: install mpv with your package manager"
    }
}

fn choices(app: &mut App, frame: &mut Frame, area: Rect, step: Step) {
    let theme = app.theme;
    let labels = options(app, step);
    let cursor = app.setup.as_ref().map_or(0, |s| s.cursor);
    let list_width = 36.min(area.width);
    for (index, label) in labels.iter().enumerate() {
        let selected = index == cursor;
        let style = if selected {
            theme.primary_button()
        } else {
            Style::new().fg(theme.text).bg(theme.surface)
        };
        let line = format!(
            "  {:<width$}",
            label,
            width = usize::from(list_width).saturating_sub(2)
        );
        frame.render_widget(
            Line::styled(line, style),
            Rect {
                y: area.y + index as u16 * 2,
                height: 1,
                width: list_width,
                ..area
            },
        );
    }
    let side = Rect {
        x: area.x + list_width + 4,
        width: area.width.saturating_sub(list_width + 4),
        ..area
    };
    match step {
        Step::Posters => {
            let height = side.height.min(14);
            let width = widgets::poster_columns(app, height);
            if let Some(setup) = app.setup.as_mut() {
                if app.covers.enabled() {
                    app.covers.render_picture(
                        frame,
                        Rect {
                            width: width.min(side.width),
                            height,
                            ..side
                        },
                        &mut setup.card,
                    );
                }
            }
        }
        Step::Watch => {
            let remote = crate::player::web::over_ssh() || crate::player::web::in_ish();
            let note = match cursor {
                0 if remote => "mpv opens on the computer ani-tui runs on, not on this device.",
                0 => "mpv opens its own window. ani-tui keeps track of where you stopped.",
                1 if remote => "The picture comes here, but the sound plays on the computer ani-tui runs on.",
                1 => "The picture is drawn in this window, with a player bar under it. Space pauses, arrows seek, q stops.",
                _ => "Each episode opens a page with picture and sound on the device that opens it: a phone that reaches this computer over ssh or the same network, or this computer.",
            };
            paragraph(frame, side, note, theme.muted());
        }
        Step::Video => video(app, frame, side),
        Step::Icons => {
            let samples = [
                crate::ui::theme::Symbols::of(crate::config::SymbolSet::Unicode),
                crate::ui::theme::Symbols::of(crate::config::SymbolSet::Nerd),
                crate::ui::theme::Symbols::of(crate::config::SymbolSet::Ascii),
            ];
            let s = samples[cursor.min(2)];
            let sample = format!(
                "{}  {}  {}  {}  {}{}{}  {}",
                s.play,
                s.done,
                s.star,
                s.search,
                s.bar_full,
                s.bar_full,
                s.bar_empty,
                s.spinner.concat()
            );
            text(frame, Rect { height: 1, ..side }, &sample, theme.bold());
            text(
                frame,
                Rect {
                    y: side.y + 2,
                    height: 1,
                    ..side
                },
                "Pick the first row with no boxes or question marks",
                theme.muted(),
            );
        }
        _ => {}
    }
}

fn video(app: &mut App, frame: &mut Frame, area: Rect) {
    let theme = app.theme;
    let Some(setup) = app.setup.as_ref() else {
        return;
    };
    let lines = match &setup.tested {
        None => vec![Line::styled(
            "A 5-second moving picture plays here, drawn the way episodes will be.",
            theme.muted(),
        )],
        Some((output, Tested::Played(stats))) => {
            let (decoded, shown) = stats.fps();
            let smooth = stats.delivered() >= 0.9;
            vec![
                Line::from(vec![
                    Span::styled(output.label(), theme.bold()),
                    Span::styled(
                        format!("  {shown:.0} of {decoded:.0} frames a second"),
                        theme.muted(),
                    ),
                ]),
                Line::styled(
                    if smooth {
                        "Every frame reached the screen."
                    } else {
                        "Some frames were skipped to stay in time. A smaller picture size in Settings helps."
                    },
                    Style::new().fg(if smooth { theme.good } else { theme.muted }),
                ),
                Line::default(),
                Line::styled("Did you see a moving picture?", theme.bold()),
            ]
        }
        Some((output, Tested::Failed(error))) => vec![
            Line::styled(
                format!("{} did not play", output.label()),
                Style::new().fg(theme.bad),
            ),
            Line::styled(error.clone(), theme.muted()),
        ],
    };
    frame.render_widget(
        ratatui::widgets::Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: true }),
        area,
    );
}

fn done(app: &mut App, frame: &mut Frame, area: Rect) {
    let config = &app.config;
    let video = match config.player.mode {
        crate::config::PlayerMode::Window => "In a window".to_string(),
        crate::config::PlayerMode::Terminal => format!(
            "In the terminal, {}",
            config
                .player
                .terminal_video
                .map_or("automatic", |v| v.label())
        ),
        crate::config::PlayerMode::Browser => "In a browser".to_string(),
    };
    let rows = [
        ("Posters", config.ui.posters.label().to_string()),
        ("Videos", video),
        ("Icons", config.ui.symbols.label().to_string()),
        ("Audio", config.player.audio.label().to_string()),
        ("Subtitles", config.player.subtitles.label().to_string()),
    ];
    let lines: Vec<Line> = rows
        .into_iter()
        .map(|(k, v)| {
            Line::from(vec![
                Span::styled(format!("{k:<12}"), app.theme.muted()),
                Span::styled(v, app.theme.bold()),
            ])
        })
        .collect();
    frame.render_widget(ratatui::widgets::Paragraph::new(lines), area);
    text(
        frame,
        Rect {
            y: area.y + 7,
            height: 1,
            ..area
        },
        "Change any of these later in Settings (,)",
        app.theme.faint(),
    );
}
