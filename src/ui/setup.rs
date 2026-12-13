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
    /// Does this font draw the Braille spinner, which few fonts have?
    Spinner,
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
    /// What the terminal reported about itself, measured once at the start.
    pub environment: Environment,
    /// What mpv can draw inside a terminal; `None` without mpv.
    outputs: Option<Vec<Output>>,
    /// Whether a full-resolution output the terminal did not report is hidden.
    more_outputs: bool,
    /// Every output this mpv has, for `a`.
    all_outputs: Option<Vec<Output>>,
    /// Whether the font drew the Braille spinner.
    braille: bool,
    return_to: Screen,
}

/// What was measured about the terminal, used to explain and suggest answers.
#[derive(Clone, Copy)]
pub struct Environment {
    /// The graphics protocol the terminal reported, if any.
    pub protocol: Option<Posters>,
    /// One character cell on screen, from the query. Tiny cells mean a small
    /// font, where half blocks are clearer than at default size.
    pub cell: Option<(u16, u16)>,
    /// Whether the terminal claimed 24-bit colour.
    pub truecolor: bool,
    /// Whether the user agreed the Unicode symbols were clear, which half
    /// blocks need.
    pub unicode: bool,
}

impl Environment {
    /// How the cell size reads in the wizard.
    pub fn cell_note(&self) -> String {
        match self.cell {
            Some((width, height)) => format!("{width}×{height}px cells"),
            None => "cell size unknown".to_string(),
        }
    }

    /// Small cells make each half-block smaller than the glyph it is made of.
    fn small_cells(&self) -> bool {
        self.cell.is_some_and(|(_, height)| height < 16)
    }
}

impl Setup {
    /// The video output the current video step is about.
    pub fn output(&self, at: usize) -> Option<Output> {
        self.outputs.as_ref()?.get(at).copied()
    }

    /// Whether trying a hidden output would show anything new.
    pub fn hidden_outputs(&self) -> bool {
        self.more_outputs
    }

    /// Which question this is, and how many there are in all.
    ///
    /// A font without Unicode skips the icon and spinner questions, so the
    /// total is counted from the answers so far rather than fixed. The video
    /// step asks twice: whether to play the test, then whether it looked sharp.
    pub fn progress(&self) -> String {
        let unicode = usize::from(self.environment.unicode);
        let after_unicode = match &self.step {
            Step::Symbols => 0,
            // Only reached when Unicode works, so both are always shown.
            Step::Icons => 1,
            Step::Spinner => 2,
            Step::Colour => 1 + unicode * 2,
            Step::Posters { .. } => 2 + unicode * 2,
            Step::Layout => 3 + unicode * 2,
            Step::Video { played: false, .. } => 4 + unicode * 2,
            Step::Video { played: true, .. } => 5 + unicode * 2,
            Step::NoPlayer => 4 + unicode * 2,
        };
        // Symbols, colour, posters, layout, the test and the verdict; plus the
        // two Unicode questions.
        let total = 6 + unicode * 2;
        format!("{} of {total}", after_unicode + 1)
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

/// The poster styles to offer, the recommended one first and text art never by
/// itself.
///
/// A terminal that reported graphics gets that protocol first. One that
/// reported none is not offered a full image first: the poster would not be
/// drawn, and nothing would say so. Half blocks need Unicode, so a terminal
/// without it is offered text art first.
fn poster_choices(symbols: SymbolSet, environment: Environment) -> Vec<Posters> {
    let mut first = recommended(environment);
    if first == Posters::Blocks && symbols == SymbolSet::Ascii {
        first = Posters::Ascii;
    }
    let mut choices = vec![first];
    for choice in [
        Posters::Blocks,
        Posters::Ascii,
        Posters::Off,
        Posters::Kitty,
        Posters::Iterm2,
        Posters::Sixel,
    ] {
        // The suggestion is already first, and half blocks are Unicode.
        let allowed = choice != Posters::Blocks || symbols != SymbolSet::Ascii;
        if allowed && !choices.contains(&choice) {
            choices.push(choice);
        }
    }
    choices
}

/// The poster style that fits how this terminal measured up.
///
/// A graphics protocol reported at startup draws full pictures; failing that,
/// half blocks do unless the terminal has no Unicode, and small cells make the
/// half-block glyph smaller than the font it is drawn with, which looks worse
/// than the same picture in text.
fn recommended(environment: Environment) -> Posters {
    match environment.protocol {
        Some(Posters::Kitty) => Posters::Kitty,
        Some(Posters::Sixel) => Posters::Sixel,
        Some(Posters::Iterm2) => Posters::Iterm2,
        _ if environment.small_cells() => Posters::Ascii,
        _ if environment.unicode => Posters::Blocks,
        _ => Posters::Ascii,
    }
}

/// One mpv video output, and what picking it costs.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Output {
    Kitty,
    Sixel,
    Tct,
}

impl Output {
    pub fn of(name: &str) -> Option<Self> {
        match name {
            "kitty" => Some(Self::Kitty),
            "sixel" => Some(Self::Sixel),
            "tct" => Some(Self::Tct),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Kitty => "kitty",
            Self::Sixel => "sixel",
            Self::Tct => "tct",
        }
    }

    /// Whether full-resolution picture output, rather than coloured cells.
    fn sharp(self) -> bool {
        self != Self::Tct
    }

    /// What the wizard says about this one, before it is chosen.
    pub fn describe(self) -> &'static str {
        match self {
            Self::Kitty => "sharpest: full picture, needs a Kitty terminal",
            Self::Sixel => "sharp: full picture, needs Sixel support",
            Self::Tct => "works anywhere: made of coloured text, so it is blocky",
        }
    }
}

/// The outputs to offer for this terminal, best first.
///
/// A terminal that reported Kitty is not offered `sixel`: mpv would draw
/// nothing and never fall through to `tct`, which is how a video could start
/// and look frozen. `tct` always works, so it is tried before a graphic output
/// this terminal never claimed.
fn output_choices(available: &[String], environment: Environment) -> Vec<Output> {
    let mut outputs: Vec<Output> = available
        .iter()
        .filter_map(|name| Output::of(name))
        .filter(|output| match environment.protocol {
            Some(Posters::Kitty) => *output != Output::Sixel,
            Some(Posters::Sixel) => *output != Output::Kitty,
            _ => true,
        })
        .collect();
    let reported = match environment.protocol {
        Some(Posters::Kitty) => Some(Output::Kitty),
        Some(Posters::Sixel) => Some(Output::Sixel),
        _ => None,
    };
    // What the terminal claimed leads; then what always works; then the rest.
    outputs.sort_by_key(|output| match output {
        output if Some(*output) == reported => 0,
        Output::Tct => 1,
        _ => 2,
    });
    outputs
}

/// The outputs offered at the start of the video step, and whether a hidden
/// one is shown. A terminal whose graphics did not work in the poster step is
/// not offered full-resolution video first, because it is the same question.
/// The outputs offered at the start of the video step, and whether a hidden
/// one is shown. A graphic output this terminal never claimed is hidden rather
/// than leading, because the poster step just asked the same question.
fn video_sequence(detected: Option<Posters>, available: &[String]) -> (Vec<Output>, bool) {
    let environment = Environment {
        protocol: detected,
        cell: None,
        truecolor: false,
        unicode: true,
    };
    let outputs = output_choices(available, environment);
    let graphics_other_way = match detected {
        Some(Posters::Kitty) | Some(Posters::Sixel) => false,
        _ => outputs.iter().any(|output| output.sharp()),
    };
    (outputs, graphics_other_way)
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
    pub(super) fn start_setup(
        &mut self,
        detected: ProtocolType,
        outputs: Option<Vec<String>>,
        environment: Environment,
    ) {
        let return_to = match (&self.setup, self.screen) {
            (Some(setup), Screen::Setup) => setup.return_to,
            (_, screen) => screen,
        };
        // A tested video output is kept: skipping the setup must not lose the
        // answer the test video gave. Answering the video question overwrites
        // it, and refusing every output sets the window mode instead.
        let all = |names: &[String]| -> Vec<Output> {
            names.iter().filter_map(|name| Output::of(name)).collect()
        };
        let all_outputs = outputs.as_deref().map(all);
        // Without a full-resolution output that still has to prove itself,
        // text playback is the only thing left to try.
        let (mut offered, mut more_outputs) = match outputs.as_deref() {
            Some(names) => video_sequence(graphics(detected), names),
            None => (Vec::new(), false),
        };
        // `tct` is the way back when the terminal's graphics turn out not to
        // work, so it is always offered, last.
        if more_outputs && !offered.contains(&Output::Tct) {
            offered.push(Output::Tct);
        }
        if offered.is_empty() {
            more_outputs = false;
        }
        self.setup = Some(Setup {
            step: Step::Symbols,
            card: Picture::new(test_card()),
            detected: graphics(detected),
            environment,
            outputs: outputs.as_ref().map(|_| offered),
            more_outputs,
            all_outputs,
            braille: true,
            return_to,
        });
        self.screen = Screen::Setup;
        self.overlay = None;
        self.clear_screen = true;
    }

    /// Offers the full-resolution outputs the poster step ruled out.
    fn show_all_outputs(&mut self) {
        let Some(setup) = self.setup.as_mut() else {
            return;
        };
        let Step::Video { .. } = setup.step else {
            return;
        };
        let Some(all) = setup.all_outputs.clone() else {
            return;
        };
        setup.more_outputs = false;
        setup.outputs = Some(all);
        setup.step = Step::Video {
            at: 0,
            played: false,
        };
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
            // Try a video output that this terminal did not report.
            Action::Other => self.show_all_outputs(),
            Action::Right => self.browse(true),
            Action::Left => self.browse(false),
            Action::No => self.answer(false),
            // Back undoes the last answer instead of abandoning the whole
            // setup: a wrong key should cost one step, not every choice made.
            Action::Back => self.step_back(),
            Action::Quit => self.quit = true,
            _ => {}
        }
    }

    /// Returns to the previous question, or finishes from the first one.
    fn step_back(&mut self) {
        let Some(setup) = self.setup.as_mut() else {
            return;
        };
        let previous = match &setup.step {
            Step::Symbols => None,
            Step::Icons | Step::Colour => Some(Step::Symbols),
            Step::Spinner => Some(Step::Icons),
            Step::Posters { .. } => Some(if setup.environment.unicode {
                Step::Spinner
            } else {
                Step::Colour
            }),
            Step::Layout => Some(Step::Colour),
            Step::Video { .. } | Step::NoPlayer => Some(Step::Layout),
        };
        match previous {
            Some(step) => {
                setup.step = step;
                // The rows on a browsable step are kept, so the arrows work.
                self.preview_answers();
            }
            None => self.finish_setup(),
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
                setup.environment.unicode = yes;
                setup.step = if yes { Step::Icons } else { Step::Colour };
            }
            Step::Icons => {
                if yes {
                    self.config.ui.symbols = SymbolSet::Nerd;
                    setup.environment.unicode = true;
                }
                // Only worth asking when the rest of the set is being used.
                setup.step = if setup.environment.unicode {
                    Step::Spinner
                } else {
                    Step::Colour
                };
            }
            Step::Spinner => {
                setup.braille = yes;
                self.config.ui.plain_spinner = !yes;
                setup.step = Step::Colour;
            }
            Step::Colour => {
                self.config.ui.truecolor = Some(yes);
                setup.environment.truecolor = yes;
                let choices = poster_choices(self.config.ui.symbols, setup.environment);
                // Start on the saved choice if it works anywhere. `0` is the
                // measured recommendation, which `poster_choices` puts first.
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
                    Posters::Kitty => Output::Kitty,
                    Posters::Sixel => Output::Sixel,
                    _ => Output::Tct,
                };
                if let Some(outputs) = setup.outputs.as_mut() {
                    outputs.sort_by_key(|output| match *output {
                        output if output == preferred => 0,
                        Output::Tct => 1,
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
                setup.step = if setup.outputs.as_ref().is_some_and(|o| !o.is_empty()) {
                    Step::Video {
                        at: 0,
                        played: false,
                    }
                } else {
                    Step::NoPlayer
                };
            }
            Step::Video { at, played: false } => {
                let at = *at;
                match setup.output(at) {
                    Some(output) if yes => self.video_test = Some(output.name().to_string()),
                    _ => return self.finish_setup(),
                }
            }
            Step::Video { at, played: true } => {
                let at = *at;
                match (yes, setup.output(at)) {
                    (true, Some(output)) => {
                        self.config.player.terminal_video = Some(output.name().to_string());
                        self.config.player.mode = PlayerMode::Terminal;
                        return self.finish_setup();
                    }
                    (true, None) => return self.finish_setup(),
                    _ => {}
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
        self.covers
            .set_mode(mode, self.theme.truecolor, false, None);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn environment(protocol: Option<Posters>, cell: Option<(u16, u16)>) -> Environment {
        Environment {
            protocol,
            cell,
            truecolor: true,
            unicode: true,
        }
    }

    fn names(outputs: &[Output]) -> Vec<&'static str> {
        outputs.iter().map(|output| output.name()).collect()
    }

    #[test]
    fn a_kitty_terminal_is_never_offered_a_sixel_video_output() {
        // mpv draws nothing for `sixel` in a Kitty terminal and does not fall
        // through to `tct`, which is how a video could start and look frozen.
        let available = ["kitty".to_string(), "sixel".to_string(), "tct".to_string()];
        let chosen = output_choices(&available, environment(Some(Posters::Kitty), None));
        assert_eq!(names(&chosen), ["kitty", "tct"]);
    }

    #[test]
    fn a_sixel_terminal_is_never_offered_a_kitty_video_output() {
        let available = ["kitty".to_string(), "sixel".to_string(), "tct".to_string()];
        let chosen = output_choices(&available, environment(Some(Posters::Sixel), None));
        assert_eq!(names(&chosen), ["sixel", "tct"]);
    }

    #[test]
    fn a_terminal_without_graphics_keeps_every_output_it_could_try() {
        let available = ["kitty".to_string(), "sixel".to_string(), "tct".to_string()];
        let chosen = output_choices(&available, environment(None, None));
        // `tct` always works, so it is tried before a graphic output this
        // terminal never claimed.
        assert_eq!(names(&chosen), ["tct", "kitty", "sixel"]);
    }

    #[test]
    fn text_playback_leads_when_the_terminal_showed_no_graphics() {
        let available = ["kitty".to_string(), "tct".to_string()];
        let (chosen, more) = video_sequence(None, &available);
        assert!(more, "the unproven graphic output stays reachable");
        assert_eq!(chosen.first(), Some(&Output::Tct));
        assert_eq!(chosen.last(), Some(&Output::Kitty));
    }

    #[test]
    fn working_graphics_lead_when_the_terminal_reported_them() {
        let available = ["kitty".to_string(), "tct".to_string()];
        let (chosen, more) = video_sequence(Some(Posters::Kitty), &available);
        assert!(!more, "nothing is hidden from a Kitty terminal");
        assert_eq!(chosen.first(), Some(&Output::Kitty));
    }

    #[test]
    fn the_recommended_poster_uses_the_terminal_graphics() {
        for poster in [Posters::Kitty, Posters::Sixel, Posters::Iterm2] {
            assert_eq!(recommended(environment(Some(poster), None)), poster);
        }
    }

    #[test]
    fn small_cells_recommend_text_over_half_blocks() {
        // A half block is two pixels the height of one character, so small
        // cells make it smaller than the font it is drawn with.
        let tiny = environment(None, Some((6, 10)));
        assert_eq!(recommended(tiny), Posters::Ascii);
        let normal = environment(None, Some((10, 20)));
        assert_eq!(recommended(normal), Posters::Blocks);
    }

    #[test]
    fn a_terminal_without_unicode_is_never_recommended_half_blocks() {
        let mut environment = environment(None, Some((10, 20)));
        environment.unicode = false;
        assert_eq!(recommended(environment), Posters::Ascii);
    }

    #[test]
    fn the_recommended_poster_is_offered_first() {
        let choices = poster_choices(SymbolSet::Unicode, environment(Some(Posters::Sixel), None));
        assert_eq!(choices.first(), Some(&Posters::Sixel));

        let choices = poster_choices(SymbolSet::Ascii, environment(None, None));
        assert_eq!(choices.first(), Some(&Posters::Ascii));
    }

    #[test]
    fn every_output_says_what_it_costs() {
        for output in [Output::Kitty, Output::Sixel, Output::Tct] {
            assert!(!output.describe().is_empty());
            assert_eq!(Output::of(output.name()), Some(output));
        }
        assert!(!Output::Tct.sharp());
        assert!(Output::Kitty.sharp());
    }

    #[test]
    fn a_terminal_mpv_can_draw_for_is_offered_full_pictures() {
        // What `environment` reports after `detect` promoted the picker to what
        // mpv can draw: the setup must suggest a full picture, not half blocks.
        let promoted = environment(Some(Posters::Kitty), Some((10, 20)));
        assert_eq!(recommended(promoted), Posters::Kitty);
        assert_eq!(
            poster_choices(SymbolSet::Nerd, promoted).first(),
            Some(&Posters::Kitty)
        );

        // A terminal with no graphics at all still gets a usable suggestion.
        let none = environment(None, Some((10, 20)));
        assert_eq!(recommended(none), Posters::Blocks);
    }
}
