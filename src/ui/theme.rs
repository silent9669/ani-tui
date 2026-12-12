use crate::config::{SymbolSet, UiConfig};
use ratatui::{
    style::{Color, Modifier, Style},
    symbols::border,
};

/// Colours and characters. Backgrounds and normal text stay the terminal's own,
/// so light and dark profiles both work.
#[derive(Clone, Copy)]
pub struct Theme {
    pub accent: Color,
    pub truecolor: bool,
    pub symbols: Symbols,
}

/// Every character the interface adds that is not plain ASCII, per font support.
#[derive(Clone, Copy)]
pub struct Symbols {
    pub ascii: bool,
    pub play: &'static str,
    pub done: &'static str,
    pub favorite: &'static str,
    pub star: &'static str,
    pub dot: &'static str,
    pub caret: &'static str,
    pub spinner: &'static [&'static str],
    pub border: border::Set<'static>,
}

const UNICODE: Symbols = Symbols {
    ascii: false,
    play: "▶",
    done: "✓",
    favorite: "♥",
    star: "★",
    dot: "·",
    caret: "▏",
    spinner: &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"],
    border: border::PLAIN,
};

const NERD: Symbols = Symbols {
    play: "\u{f04b}",
    done: "\u{f00c}",
    favorite: "\u{f004}",
    star: "\u{f005}",
    ..UNICODE
};

const ASCII: Symbols = Symbols {
    ascii: true,
    play: ">",
    done: "+",
    favorite: "<3",
    star: "*",
    dot: "-",
    caret: "_",
    spinner: &["|", "/", "-", "\\"],
    border: border::Set {
        top_left: "+",
        top_right: "+",
        bottom_left: "+",
        bottom_right: "+",
        vertical_left: "|",
        vertical_right: "|",
        horizontal_top: "-",
        horizontal_bottom: "-",
    },
};

impl Symbols {
    pub fn of(set: SymbolSet) -> Self {
        match set {
            SymbolSet::Unicode => UNICODE,
            SymbolSet::Nerd => NERD,
            SymbolSet::Ascii => ASCII,
        }
    }

    /// The same set with a plain spinner, for fonts without Braille.
    ///
    /// The Braille patterns are the least supported part of the Unicode set:
    /// far fewer fonts have them than the arrows, stars and boxes, and the
    /// spinner is on screen constantly while a list loads. Replacing only the
    /// spinner keeps the rest of the interface, instead of dropping every
    /// character for ASCII because of one.
    pub fn with_plain_spinner(self) -> Self {
        Self {
            spinner: ASCII.spinner,
            ..self
        }
    }
}

impl Theme {
    pub fn new(ui: &UiConfig) -> Self {
        // Terminals without 24-bit colour (such as older Terminal.app) garble RGB.
        let truecolor = ui.truecolor.unwrap_or_else(|| {
            std::env::var("COLORTERM")
                .is_ok_and(|value| value.contains("truecolor") || value.contains("24bit"))
                || cfg!(windows)
        });
        // An explicit colour wins; otherwise the preset supplies the hue.
        let chosen = if ui.accent.trim().is_empty() {
            ui.theme.accent()
        } else {
            ui.accent.as_str()
        };
        let accent = parse_hex(chosen)
            .filter(|_| truecolor)
            .unwrap_or(Color::Red);
        let mut symbols = Symbols::of(ui.symbols);
        if ui.plain_spinner {
            symbols = symbols.with_plain_spinner();
        }
        Self {
            accent,
            truecolor,
            symbols,
        }
    }

    pub fn heading(self) -> Style {
        Style::new().fg(self.accent).add_modifier(Modifier::BOLD)
    }

    /// A show's name, set apart from body text.
    ///
    /// A terminal draws one font size, so weight and colour carry the
    /// hierarchy: the name is bold, accented and underlined, which reads as a
    /// heading under a poster without needing a larger font.
    pub fn title(self) -> Style {
        Style::new()
            .fg(self.accent)
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    }

    pub fn selected(self) -> Style {
        Style::new()
            .fg(Color::White)
            .bg(self.accent)
            .add_modifier(Modifier::BOLD)
    }

    pub fn dim(self) -> Style {
        Style::new().add_modifier(Modifier::DIM)
    }
}

fn parse_hex(hex: &str) -> Option<Color> {
    let digits = hex.strip_prefix('#')?;
    if digits.len() != 6 || !digits.is_ascii() {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some(Color::Rgb(channel(0)?, channel(2)?, channel(4)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ThemePreset;

    #[test]
    fn a_font_without_braille_keeps_every_other_character() {
        let plain = Symbols::of(SymbolSet::Unicode).with_plain_spinner();
        // Only the spinner changes; the spinner's own frames lose Braille.
        for frame in plain.spinner {
            assert!(frame.is_ascii(), "{frame:?} is still Braille");
        }
        assert_eq!(plain.play, UNICODE.play);
        assert_eq!(plain.done, UNICODE.done);
        assert_eq!(plain.favorite, UNICODE.favorite);
        assert_eq!(plain.star, UNICODE.star);
        assert!(!plain.ascii, "the rest of the interface is not plain text");
    }

    #[test]
    fn nerd_icons_also_take_the_plain_spinner() {
        let plain = Symbols::of(SymbolSet::Nerd).with_plain_spinner();
        assert!(plain.spinner.iter().all(|frame| frame.is_ascii()));
        assert_eq!(plain.play, NERD.play);
    }

    #[test]
    fn the_setting_reaches_the_theme() {
        let without_braille = UiConfig {
            plain_spinner: true,
            ..UiConfig::default()
        };
        assert!(Theme::new(&without_braille)
            .symbols
            .spinner
            .iter()
            .all(|frame| frame.is_ascii()));

        let with_braille = UiConfig::default();
        assert_eq!(Theme::new(&with_braille).symbols.spinner, UNICODE.spinner);
    }

    #[test]
    fn each_theme_has_its_own_accent() {
        for theme in ThemePreset::ALL {
            let ui = UiConfig {
                theme,
                ..UiConfig::default()
            };
            let colour = Theme::new(&ui).accent;
            // Every preset parses to a real colour, not the fallback red.
            assert_eq!(
                colour,
                parse_hex(theme.accent()).unwrap(),
                "{} did not apply",
                theme.name()
            );
        }
    }

    #[test]
    fn an_explicit_accent_wins_over_the_theme() {
        let ui = UiConfig {
            theme: ThemePreset::Mono,
            accent: "#00ff00".into(),
            ..UiConfig::default()
        };
        assert_eq!(Theme::new(&ui).accent, Color::Rgb(0, 255, 0));
    }
}
