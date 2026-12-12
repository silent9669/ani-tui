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
}

impl Theme {
    pub fn new(ui: &UiConfig) -> Self {
        // Terminals without 24-bit colour (such as older Terminal.app) garble RGB.
        let truecolor = ui.truecolor.unwrap_or_else(|| {
            std::env::var("COLORTERM")
                .is_ok_and(|value| value.contains("truecolor") || value.contains("24bit"))
                || cfg!(windows)
        });
        let accent = parse_hex(&ui.accent)
            .filter(|_| truecolor)
            .unwrap_or(Color::Red);
        Self {
            accent,
            truecolor,
            symbols: Symbols::of(ui.symbols),
        }
    }

    pub fn heading(self) -> Style {
        Style::new().fg(self.accent).add_modifier(Modifier::BOLD)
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
