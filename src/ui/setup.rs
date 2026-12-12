//! Asks what this terminal can show and saves the answers.

use super::app::{App, Screen};
use super::images::Picture;
use super::input::Action;
use super::theme::Theme;
use crate::config::{PlayerMode, Posters, SymbolSet};
use image::{DynamicImage, Rgb, RgbImage};
use ratatui_image::picker::ProtocolType;

pub enum Step {
    /// Are the plain Unicode characters readable?
    Symbols,
    /// Is a Nerd Font installed?
    Icons,
    Colour,
    /// The user browses the ways of drawing a picture and picks one.
    Posters {
        choices: Vec<Posters>,
        at: usize,
    },
    /// Likewise for the layout presets.
    Layout,
    /// Offer to play a test video with each mpv output in turn.
    Video {
        at: usize,
        played: bool,
    },
    /// mpv is missing, so there is nothing to offer.
    NoPlayer,
}

pub struct Setup {
    pub step: Step,
    pub card: Picture,
    detected: Option<Posters>,
    /// What mpv can draw inside a terminal; `None` without mpv.
    outputs: Option<Vec<String>>,
    return_to: Screen,
}

impl Setup {
    /// The video output the current video step is about.
    pub fn output(&self, at: usize) -> Option<&str> {
        self.outputs.as_ref()?.get(at).map(String::as_str)
    }
}

fn graphics(protocol: ProtocolType) -> Option<Posters> {
    match protocol {
        ProtocolType::Kitty => Some(Posters::Kitty),
        ProtocolType::Sixel => Some(Posters::Sixel),
        ProtocolType::Iterm2 => Some(Posters::Iterm2),
        ProtocolType::Halfblocks => None,
    }
}

/// The poster styles to offer: the likely ones first, text art never by itself.
fn poster_choices(detected: Option<Posters>, symbols: SymbolSet) -> Vec<Posters> {
    let mut choices: Vec<Posters> = detected.into_iter().collect();
    // Half blocks are Unicode characters.
    if symbols != SymbolSet::Ascii {
        choices.extend([Posters::Blocks, Posters::Ascii, Posters::Off]);
    } else {
        choices.extend([Posters::Off, Posters::Ascii]);
    }
    // The terminal did not report these, but it may still draw them.
    for other in [Posters::Kitty, Posters::Iterm2, Posters::Sixel] {
        if !choices.contains(&other) {
            choices.push(other);
        }
    }
    choices
}

/// A picture with fine lines, which only real graphics can show sharply.
fn test_card() -> DynamicImage {
    DynamicImage::ImageRgb8(RgbImage::from_fn(240, 240, |x, y| {
        let (dx, dy) = (x as f32 - 119.5, y as f32 - 119.5);
        match (dx * dx + dy * dy).sqrt() {
            r if r < 50.0 => Rgb([255, 170, 40]),
            r if (86.0..92.0).contains(&r) || (102.0..104.0).contains(&r) => Rgb([255; 3]),
            _ => Rgb([(x / 3) as u8 + 20, 30, (y / 2) as u8 + 60]),
        }
    }))
}

impl App {
    /// `detected` and `outputs` describe the terminal and the installed mpv.
    pub(super) fn start_setup(&mut self, detected: ProtocolType, outputs: Option<Vec<String>>) {
        let return_to = match (&self.setup, self.screen) {
            (Some(setup), Screen::Setup) => setup.return_to,
            (_, screen) => screen,
        };
        self.setup = Some(Setup {
            step: Step::Symbols,
            card: Picture::new(test_card()),
            detected: graphics(detected),
            outputs,
            return_to,
        });
        self.screen = Screen::Setup;
        self.overlay = None;
        self.clear_screen = true;
    }

    pub(super) fn on_setup(&mut self, action: Action) {
        match action {
            Action::Select => self.answer(true),
            // Enter must not say yes to a question about what is visible.
            Action::Confirm if self.picking() => self.answer(true),
            Action::Confirm => {
                if let Some(Step::NoPlayer) = self.setup.as_ref().map(|setup| &setup.step) {
                    self.answer(true);
                }
            }
            Action::No if self.picking() => self.browse(true),
            Action::Right => self.browse(true),
            Action::Left => self.browse(false),
            Action::No => self.answer(false),
            Action::Back => self.finish_setup(),
            Action::Quit => self.quit = true,
            _ => {}
        }
    }

    fn answer(&mut self, yes: bool) {
        let Some(setup) = self.setup.as_mut() else {
            return;
        };
        match &mut setup.step {
            Step::Symbols => {
                self.config.ui.symbols = if yes {
                    SymbolSet::Unicode
                } else {
                    SymbolSet::Ascii
                };
                setup.step = if yes { Step::Icons } else { Step::Colour };
            }
            Step::Icons => {
                if yes {
                    self.config.ui.symbols = SymbolSet::Nerd;
                }
                setup.step = Step::Colour;
            }
            Step::Colour => {
                self.config.ui.truecolor = Some(yes);
                let choices = poster_choices(setup.detected, self.config.ui.symbols);
                // Start on the saved choice if it works anywhere, otherwise on
                // what this terminal reports.
                let saved = Some(self.config.ui.posters()).filter(|saved| {
                    matches!(saved, Posters::Blocks | Posters::Ascii | Posters::Off)
                });
                let at = saved
                    .and_then(|saved| choices.iter().position(|c| *c == saved))
                    .unwrap_or(0);
                setup.step = Step::Posters { choices, at };
            }
            Step::Posters { choices, at } => {
                let chosen = choices[*at];
                // Try mpv's version of what was picked first, else plain text.
                let preferred = match chosen {
                    Posters::Kitty => "kitty",
                    Posters::Sixel => "sixel",
                    _ => "tct",
                };
                if let Some(outputs) = setup.outputs.as_mut() {
                    outputs.sort_by_key(|output| match output.as_str() {
                        output if output == preferred => 0,
                        "tct" => 1,
                        _ => 2,
                    });
                }
                // What would be chosen anyway is checked again at each start,
                // so it follows the terminal.
                let automatic = setup.detected.unwrap_or(Posters::Blocks);
                self.config.ui.posters = Some(if chosen == automatic {
                    Posters::Auto
                } else {
                    chosen
                });
                setup.step = Step::Layout;
            }
            Step::Layout => {
                setup.step = match setup.outputs {
                    Some(_) => Step::Video {
                        at: 0,
                        played: false,
                    },
                    None => Step::NoPlayer,
                };
            }
            Step::Video { at, played: false } => {
                let at = *at;
                match setup.output(at).map(str::to_string) {
                    Some(output) if yes => self.video_test = Some(output),
                    _ => return self.finish_setup(),
                }
            }
            Step::Video { at, played: true } => {
                let at = *at;
                if let (true, Some(output)) = (yes, setup.output(at)) {
                    self.config.player.terminal_video = Some(output.to_string());
                    self.config.player.mode = PlayerMode::Terminal;
                    return self.finish_setup();
                }
                if setup.output(at + 1).is_none() {
                    self.config.player.mode = PlayerMode::Window;
                    return self.finish_setup();
                }
                setup.step = Step::Video {
                    at: at + 1,
                    played: false,
                };
            }
            Step::NoPlayer => return self.finish_setup(),
        }
        self.preview_answers();
    }

    fn picking(&self) -> bool {
        matches!(
            self.setup.as_ref().map(|setup| &setup.step),
            Some(Step::Posters { .. } | Step::Layout)
        )
    }

    /// Shows the next or previous choice without taking it.
    fn browse(&mut self, forward: bool) {
        let Some(setup) = self.setup.as_mut() else {
            return;
        };
        match &mut setup.step {
            Step::Posters { choices, at } => {
                let by = if forward { 1 } else { choices.len() - 1 };
                *at = (*at + by) % choices.len();
            }
            Step::Layout => {
                let layout = &mut self.config.ui.layout;
                *layout = if forward {
                    layout.next()
                } else {
                    layout.next().next()
                };
            }
            _ => return,
        }
        self.preview_answers();
    }

    /// The test video ran, so ask what the user saw.
    pub(super) fn video_tested(&mut self, result: Result<(), String>) {
        if let Some(Setup {
            step: Step::Video { played, .. },
            ..
        }) = self.setup.as_mut()
        {
            *played = true;
        }
        if let Err(error) = result {
            self.report(error);
        }
    }

    /// Draws the rest of the setup with the answers so far.
    fn preview_answers(&mut self) {
        self.theme = Theme::new(&self.config.ui);
        let mode = match self.setup.as_ref().map(|setup| &setup.step) {
            Some(Step::Posters { choices, at }) => choices[*at],
            _ => self.config.ui.posters(),
        };
        self.covers.set_mode(mode, self.theme.truecolor, false);
        if let Some(setup) = self.setup.as_mut() {
            setup.card.redraw();
        }
        self.clear_screen = true;
    }

    fn finish_setup(&mut self) {
        let Some(setup) = self.setup.take() else {
            return;
        };
        self.screen = setup.return_to;
        self.config.ui.setup_done = true;
        self.preview_answers();
        self.save_config();
    }
}
