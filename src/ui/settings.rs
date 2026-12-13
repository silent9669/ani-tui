//! The settings page: what can be changed, and changing it.

use super::app::{App, Screen};
use super::setup::Setup;
use crate::config::{Choice, PlayerMode, Posters, TerminalVideo};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Item {
    Mode,
    Video,
    Size,
    Quality,
    Audio,
    Subtitles,
    SkipIntro,
    Autoplay,
    TestVideo,
    Theme,
    Background,
    Posters,
    Symbols,
    Colours,
    Source(usize),
    Setup,
    Update,
}

pub struct Entry {
    pub section: &'static str,
    pub item: Item,
    pub label: String,
    pub value: String,
}

fn on(value: bool) -> String {
    (if value { "On" } else { "Off" }).to_string()
}

pub fn items(app: &mut App) -> Vec<Entry> {
    let player = &app.config.player;
    let ui = &app.config.ui;
    let detected = super::posters::video_for(app.covers.protocol()).label();
    let mut list = vec![
        (
            "Playback",
            Item::Mode,
            "Watch in",
            player.mode.label().to_string(),
        ),
        (
            "Playback",
            Item::Video,
            "Video in the terminal",
            player
                .terminal_video
                .map_or(format!("Automatic ({detected})"), |v| v.label().to_string()),
        ),
        (
            "Playback",
            Item::Size,
            "Picture size in the terminal",
            player.video_quality.label().to_string(),
        ),
        (
            "Playback",
            Item::Quality,
            "Stream quality",
            player.quality.label().to_string(),
        ),
        (
            "Playback",
            Item::Audio,
            "Audio",
            player.audio.label().to_string(),
        ),
        (
            "Playback",
            Item::Subtitles,
            "Subtitles",
            player.subtitles.label().to_string(),
        ),
        (
            "Playback",
            Item::SkipIntro,
            "Skip openings and endings",
            on(player.skip_intro),
        ),
        (
            "Playback",
            Item::Autoplay,
            "Play the next episode",
            on(player.autoplay_next),
        ),
        (
            "Playback",
            Item::TestVideo,
            "Test video in the terminal",
            String::new(),
        ),
        (
            "Appearance",
            Item::Theme,
            "Theme",
            ui.theme.label().to_string(),
        ),
        (
            "Appearance",
            Item::Background,
            "Background",
            (if ui.dark_background {
                "Dark"
            } else {
                "Terminal"
            })
            .to_string(),
        ),
        (
            "Appearance",
            Item::Posters,
            "Posters",
            ui.posters.label().to_string(),
        ),
        (
            "Appearance",
            Item::Symbols,
            "Icons",
            ui.symbols.label().to_string(),
        ),
        (
            "Appearance",
            Item::Colours,
            "Colours",
            ui.truecolor
                .map_or("Automatic", |t| if t { "24-bit" } else { "256" })
                .to_string(),
        ),
    ]
    .into_iter()
    .map(|(section, item, label, value)| Entry {
        section,
        item,
        label: label.to_string(),
        value,
    })
    .collect::<Vec<_>>();
    for (index, (name, enabled)) in app.config.sources.entries().into_iter().enumerate() {
        list.push(Entry {
            section: "Sources",
            item: Item::Source(index),
            label: name.to_string(),
            value: on(*enabled),
        });
    }
    let update = match &app.update {
        Some(version) => format!("Install {version}"),
        None => format!("{} is the latest", crate::update::VERSION),
    };
    list.push(Entry {
        section: "ani-tui",
        item: Item::Setup,
        label: "Run the setup again".into(),
        value: String::new(),
    });
    list.push(Entry {
        section: "ani-tui",
        item: Item::Update,
        label: "Version".into(),
        value: update,
    });
    list
}

pub fn change(app: &mut App, index: usize) {
    let Some(item) = items(app).get(index).map(|e| e.item) else {
        return;
    };
    let player = &mut app.config.player;
    let ui = &mut app.config.ui;
    match item {
        Item::Mode => player.mode = player.mode.next(),
        Item::Video => {
            player.terminal_video = match player.terminal_video {
                None => Some(TerminalVideo::ALL[0]),
                Some(current) if current == *TerminalVideo::ALL.last().unwrap_or(&current) => None,
                Some(current) => Some(current.next()),
            }
        }
        Item::Size => player.video_quality = player.video_quality.next(),
        Item::Quality => player.quality = player.quality.next(),
        Item::Audio => player.audio = player.audio.next(),
        Item::Subtitles => player.subtitles = player.subtitles.next(),
        Item::SkipIntro => player.skip_intro = !player.skip_intro,
        Item::Autoplay => player.autoplay_next = !player.autoplay_next,
        Item::TestVideo => {
            app.video_test = true;
            return;
        }
        Item::Theme => {
            ui.theme = ui.theme.next();
            ui.accent.clear();
        }
        Item::Background => ui.dark_background = !ui.dark_background,
        Item::Posters => {
            ui.posters = ui.posters.next();
            let mode = ui.posters;
            app.covers.set_mode(mode);
            app.ask_terminal = mode != Posters::Off;
        }
        Item::Symbols => ui.symbols = ui.symbols.next(),
        Item::Colours => {
            ui.truecolor = match ui.truecolor {
                None => Some(true),
                Some(true) => Some(false),
                Some(false) => None,
            }
        }
        Item::Source(index) => {
            if let Some((_, enabled)) = app.config.sources.entries().into_iter().nth(index) {
                *enabled = !*enabled;
            }
            app.save_config();
            app.reload_sources();
            return;
        }
        Item::Setup => {
            app.setup = Some(Setup::new());
            app.screen = Screen::Setup;
            return;
        }
        Item::Update => {
            app.install_update();
            return;
        }
    }
    if item == Item::Mode
        && app.config.player.mode == PlayerMode::Terminal
        && app.config.player.terminal_video.is_none()
    {
        app.notify("Run the video test to check the picture");
    }
    app.save_config();
}
