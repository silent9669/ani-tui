//! The first-run setup: what this terminal can show, and how to watch.

use super::app::{App, Screen};
use super::posters::{self, Picture};
use crate::config::{
    Audio, Choice, PlayerMode, Posters, SubtitleLanguage, SymbolSet, TerminalVideo,
};
use crate::player::video::{self, Stats};
use crate::player::web;
use image::{DynamicImage, Rgb, RgbImage};
use ratatui::crossterm::event::KeyCode;
use ratatui::DefaultTerminal;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Welcome,
    Posters,
    Watch,
    Video,
    Icons,
    Language,
    Done,
}

impl Step {
    pub const ALL: [Step; 7] = [
        Step::Welcome,
        Step::Posters,
        Step::Watch,
        Step::Video,
        Step::Icons,
        Step::Language,
        Step::Done,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Welcome => "Welcome",
            Self::Posters => "Posters",
            Self::Watch => "Where to watch",
            Self::Video => "Video test",
            Self::Icons => "Icons",
            Self::Language => "Language",
            Self::Done => "Ready",
        }
    }
}

pub const LANGUAGES: [(&str, SubtitleLanguage, Audio); 3] = [
    (
        "Japanese audio, English subtitles",
        SubtitleLanguage::English,
        Audio::Japanese,
    ),
    (
        "Japanese audio, Vietnamese subtitles",
        SubtitleLanguage::Vietnamese,
        Audio::Japanese,
    ),
    ("English dub", SubtitleLanguage::English, Audio::English),
];

pub enum Tested {
    /// Played; was it smooth?
    Played(Stats),
    Failed(String),
}

pub struct Setup {
    pub step: Step,
    pub cursor: usize,
    pub tested: Option<(TerminalVideo, Tested)>,
    pub card: Picture,
}

impl Default for Setup {
    fn default() -> Self {
        Self::new()
    }
}

impl Setup {
    pub fn new() -> Self {
        Self {
            step: Step::Welcome,
            cursor: 0,
            tested: None,
            card: Picture::new(test_card()),
        }
    }
}

/// The choices on a step, as labels.
pub fn options(app: &App, step: Step) -> Vec<String> {
    match step {
        Step::Posters => Posters::ALL
            .iter()
            .map(|p| match p {
                Posters::Auto => format!(
                    "Automatic ({})",
                    posters::video_for(
                        app.covers
                            .detected()
                            .unwrap_or(ratatui_image::picker::ProtocolType::Halfblocks)
                    )
                    .label()
                ),
                other => other.label().to_string(),
            })
            .collect(),
        Step::Watch => vec![
            "In a window".into(),
            "In this terminal".into(),
            "In a browser or on a phone".into(),
        ],
        Step::Video => TerminalVideo::ALL
            .iter()
            .map(|v| v.label().to_string())
            .collect(),
        Step::Icons => SymbolSet::ALL
            .iter()
            .map(|s| s.label().to_string())
            .collect(),
        Step::Language => LANGUAGES
            .iter()
            .map(|(label, ..)| label.to_string())
            .collect(),
        Step::Welcome | Step::Done => Vec::new(),
    }
}

/// A poster-shaped picture with colour bands, to judge the posters with.
fn test_card() -> DynamicImage {
    let (width, height) = (240u32, 360u32);
    let image = RgbImage::from_fn(width, height, |x, y| {
        let band = y * 6 / height;
        let t = x as f32 / width as f32;
        let colors = [
            [229, 9, 20],
            [243, 156, 18],
            [39, 174, 96],
            [46, 134, 222],
            [142, 68, 173],
            [236, 236, 236],
        ];
        let [r, g, b] = colors[band as usize];
        let shade = |c: u8| (f32::from(c) * (0.35 + 0.65 * t)) as u8;
        // A white frame and diagonal, which show a misplaced or stretched picture.
        let edge = x < 6 || y < 6 || x >= width - 6 || y >= height - 6;
        let diagonal = (x as i32 * height as i32 / width as i32 - y as i32).abs() < 3;
        if edge || diagonal {
            Rgb([255, 255, 255])
        } else {
            Rgb([shade(r), shade(g), shade(b)])
        }
    });
    DynamicImage::ImageRgb8(image)
}

impl App {
    fn setup_step(&mut self, step: Step) {
        let Some(setup) = self.setup.as_mut() else {
            return;
        };
        setup.step = step;
        setup.tested = None;
        setup.cursor = match step {
            Step::Posters => Posters::ALL
                .iter()
                .position(|p| *p == self.config.ui.posters)
                .unwrap_or(0),
            // From a phone, over ssh or inside iSH, only a browser has sound.
            Step::Watch
                if self.config.player.mode == PlayerMode::Window
                    && (web::over_ssh() || web::in_ish()) =>
            {
                2
            }
            Step::Watch => PlayerMode::ALL
                .iter()
                .position(|m| *m == self.config.player.mode)
                .unwrap_or(0),
            Step::Video => {
                let current = self
                    .config
                    .player
                    .terminal_video
                    .unwrap_or_else(|| posters::video_for(self.covers.protocol()));
                TerminalVideo::ALL
                    .iter()
                    .position(|v| *v == current)
                    .unwrap_or(0)
            }
            Step::Icons => SymbolSet::ALL
                .iter()
                .position(|s| *s == self.config.ui.symbols)
                .unwrap_or(0),
            Step::Language => LANGUAGES
                .iter()
                .position(|(_, s, a)| {
                    *s == self.config.player.subtitles && *a == self.config.player.audio
                })
                .unwrap_or(0),
            Step::Welcome | Step::Done => 0,
        };
    }

    fn setup_move(&mut self, forward: bool) {
        let Some(step) = self.setup.as_ref().map(|s| s.step) else {
            return;
        };
        let at = Step::ALL.iter().position(|s| *s == step).unwrap_or(0);
        let mut next = if forward {
            (at + 1).min(Step::ALL.len() - 1)
        } else {
            at.saturating_sub(1)
        };
        // The video test only matters for watching in the terminal.
        if Step::ALL[next] == Step::Video && self.config.player.mode != PlayerMode::Terminal {
            next = if forward { next + 1 } else { next - 1 };
        }
        self.setup_step(Step::ALL[next]);
    }

    pub fn finish_setup(&mut self) {
        self.config.ui.setup_done = true;
        self.save_config();
        self.setup = None;
        self.screen = Screen::Home;
        self.wipe = true;
        self.refresh_home();
    }

    pub fn on_setup_key(&mut self, code: KeyCode) {
        let Some(setup) = self.setup.as_mut() else {
            return;
        };
        let step = setup.step;
        let count = options(self, step).len();
        let setup = self.setup.as_mut().expect("checked above");
        match code {
            KeyCode::Up | KeyCode::Char('k') if count > 0 => {
                setup.cursor = setup.cursor.saturating_sub(1)
            }
            KeyCode::Down | KeyCode::Char('j') if count > 0 => {
                setup.cursor = (setup.cursor + 1).min(count - 1)
            }
            KeyCode::Esc if step == Step::Welcome => self.finish_setup(),
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Left => {
                self.setup_move(false);
                return;
            }
            KeyCode::Char('y')
                if step == Step::Video && matches!(setup.tested, Some((_, Tested::Played(_)))) =>
            {
                self.config.player.terminal_video =
                    setup.tested.as_ref().map(|(output, _)| *output);
                self.setup_move(true);
                return;
            }
            KeyCode::Char('n') if step == Step::Video && setup.tested.is_some() => {
                setup.tested = None;
                setup.cursor = (setup.cursor + 1).min(count - 1);
            }
            KeyCode::Enter | KeyCode::Right => {
                let cursor = setup.cursor;
                match step {
                    Step::Posters => self.config.ui.posters = Posters::ALL[cursor],
                    Step::Watch => self.config.player.mode = PlayerMode::ALL[cursor],
                    Step::Video => {
                        self.video_test = true;
                        return;
                    }
                    Step::Icons => self.config.ui.symbols = SymbolSet::ALL[cursor],
                    Step::Language => {
                        (_, self.config.player.subtitles, self.config.player.audio) =
                            LANGUAGES[cursor]
                    }
                    Step::Done => {
                        self.finish_setup();
                        return;
                    }
                    Step::Welcome => {}
                }
                self.save_config();
                self.setup_move(true);
                return;
            }
            _ => return,
        }
        // Show the poster style under the cursor as it moves.
        if step == Step::Posters {
            let mode = Posters::ALL[self.setup.as_ref().map_or(0, |s| s.cursor)];
            self.covers.set_mode(mode);
        }
    }

    /// Plays the test picture with the output chosen in the setup, or the
    /// configured one when started from the settings.
    pub fn run_video_test(&mut self, terminal: &mut DefaultTerminal) {
        let mut options = self.video_options();
        if let Some(setup) = self.setup.as_ref().filter(|s| s.step == Step::Video) {
            options.output = TerminalVideo::ALL[setup.cursor.min(TerminalVideo::ALL.len() - 1)];
        }
        let result = video::test(terminal, self.config.player.command.as_deref(), &options);
        self.covers.redraw();
        self.wipe = true;
        let tested = match result {
            Ok(stats) => Tested::Played(stats),
            Err(error) => Tested::Failed(format!("{error:#}")),
        };
        match self.setup.as_mut().filter(|s| s.step == Step::Video) {
            Some(setup) => setup.tested = Some((options.output, tested)),
            None => match tested {
                Tested::Played(stats) => {
                    let (_, shown) = stats.fps();
                    self.notify(format!(
                        "{}: {shown:.0} frames a second, {:.0}% shown",
                        options.output.label(),
                        stats.delivered() * 100.0
                    ));
                }
                Tested::Failed(error) => self.error(error),
            },
        }
    }
}
