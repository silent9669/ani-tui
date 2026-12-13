//! Settings, saved as soon as they change.

use super::super::app::{App, Screen};
use super::super::input::Action;
use crate::config::{Audio, PlayerMode, Posters, Quality, SubtitleLanguage, SymbolSet};
use ratatui::{layout::Rect, text::Line, Frame};
use std::path::Path;

const IINA: &str = "/Applications/IINA.app/Contents/MacOS/iina-cli";
/// Rows before the list of sources.
const PLAYER_ROWS: usize = 11;

fn on_off(value: bool) -> String {
    if value { "On" } else { "Off" }.to_string()
}

fn rows(app: &App) -> Vec<(&'static str, String)> {
    let player = &app.config.player;
    let mut sources = app.config.sources.clone();
    let mut rows = vec![
        (
            "Play in",
            match player.mode {
                PlayerMode::Window => "Window",
                PlayerMode::Terminal => "Terminal",
            }
            .to_string(),
        ),
        (
            "Player",
            match player.command.as_deref() {
                None => "Automatic".to_string(),
                Some(IINA) => "IINA".to_string(),
                Some(other) => other.to_string(),
            },
        ),
        (
            "Subtitles",
            match player.subtitles {
                SubtitleLanguage::English => "English",
                SubtitleLanguage::Vietnamese => "Vietnamese",
            }
            .to_string(),
        ),
        (
            "Audio",
            match player.audio {
                Audio::Japanese => "Japanese",
                Audio::English => "English",
                Audio::Vietnamese => "Vietnamese",
            }
            .to_string(),
        ),
        (
            "Quality",
            match player.quality {
                Quality::Best => "Best",
                Quality::Low => "Low",
            }
            .to_string(),
        ),
        ("Autoplay next", on_off(player.autoplay_next)),
        ("Skip intro", on_off(player.skip_intro)),
        ("Layout", app.config.ui.layout.name().to_string()),
        ("Theme", app.config.ui.theme.name().to_string()),
        (
            "Posters",
            match app.config.ui.posters() {
                Posters::Auto => "Automatic",
                Posters::Kitty => "Kitty",
                Posters::Sixel => "Sixel",
                Posters::Iterm2 => "iTerm2",
                Posters::Blocks => "Half blocks",
                Posters::Ascii => "ASCII art",
                Posters::Off => "Off",
            }
            .to_string(),
        ),
        ("Run setup again", "Setup".to_string()),
    ];
    rows.extend(
        sources
            .entries()
            .map(|(name, enabled)| (name, on_off(*enabled))),
    );
    rows
}

pub fn draw(app: &mut App, frame: &mut Frame, header: Rect, body: Rect) {
    super::draw_header(app, frame, header, Line::raw("Settings"));
    let rows: Vec<(Line, String)> = rows(app)
        .into_iter()
        .map(|(label, value)| (Line::raw(label), value))
        .collect();
    // The panel floats in the middle of the screen, with room for its widest
    // row. When there are more rows than the screen is tall, it fills the body
    // instead, so the list still scrolls.
    let width = 54.min(body.width);
    let height = body.height.min(rows.len() as u16 + 2);
    let area = Rect {
        x: body.x + (body.width - width) / 2,
        y: body.y + (body.height - height) / 2,
        width,
        height,
    };
    // Sources are their own group.
    let gap = Some(PLAYER_ROWS - 1);
    super::grouped_list(app, frame, area, rows, app.settings_row, gap);
}

impl App {
    pub(in super::super) async fn on_settings(&mut self, action: Action) {
        let count = rows(self).len();
        match action {
            Action::Up => self.settings_row = self.settings_row.saturating_sub(1),
            Action::Down => self.settings_row = (self.settings_row + 1).min(count - 1),
            Action::Select if self.settings_row == PLAYER_ROWS - 1 => {
                self.setup_requested = true;
            }
            Action::Select | Action::Left => {
                self.change_setting(action == Action::Select);
                self.apply_settings();
            }
            Action::Back => {
                self.screen = self.back;
                if self.screen == Screen::Show {
                    self.load_episodes();
                }
            }
            _ => {}
        }
    }

    fn change_setting(&mut self, forward: bool) {
        let player = &mut self.config.player;
        match self.settings_row {
            0 => {
                player.mode = match player.mode {
                    PlayerMode::Window => PlayerMode::Terminal,
                    PlayerMode::Terminal => PlayerMode::Window,
                }
            }
            1 => {
                player.command = match player.command {
                    None if Path::new(IINA).is_file() => Some(IINA.to_string()),
                    _ => None,
                }
            }
            2 => {
                player.subtitles = match player.subtitles {
                    SubtitleLanguage::English => SubtitleLanguage::Vietnamese,
                    SubtitleLanguage::Vietnamese => SubtitleLanguage::English,
                }
            }
            3 => {
                const ORDER: [Audio; 3] = [Audio::Japanese, Audio::English, Audio::Vietnamese];
                let at = ORDER.iter().position(|a| *a == player.audio).unwrap_or(0);
                player.audio = ORDER[(at + if forward { 1 } else { 2 }) % 3];
            }
            4 => {
                player.quality = match player.quality {
                    Quality::Best => Quality::Low,
                    Quality::Low => Quality::Best,
                }
            }
            5 => player.autoplay_next = !player.autoplay_next,
            6 => player.skip_intro = !player.skip_intro,
            7 => {
                let layout = &mut self.config.ui.layout;
                *layout = if forward {
                    layout.next()
                } else {
                    layout.next().next()
                };
            }
            8 => {
                let theme = &mut self.config.ui.theme;
                *theme = if forward {
                    theme.next()
                } else {
                    theme.next().next().next().next()
                };
                // An explicit colour would win over the preset; clear it so the
                // picked theme is the one that shows.
                self.config.ui.accent.clear();
            }
            9 => {
                let mut order = vec![Posters::Auto, Posters::Blocks, Posters::Ascii, Posters::Off];
                if self.config.ui.symbols == SymbolSet::Ascii {
                    order.retain(|posters| *posters != Posters::Blocks);
                }
                let current = self.config.ui.posters();
                let at = order.iter().position(|p| *p == current).unwrap_or(0);
                let by = if forward { 1 } else { order.len() - 1 };
                self.config.ui.posters = Some(order[(at + by) % order.len()]);
            }
            10 => {}
            row => {
                if let Some((_, enabled)) = self
                    .config
                    .sources
                    .entries()
                    .into_iter()
                    .nth(row - PLAYER_ROWS)
                {
                    *enabled = !*enabled;
                }
            }
        }
    }
}
