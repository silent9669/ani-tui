//! Colours and every character the interface draws that is not ASCII.

use crate::color::{mix, nearest_256, parse_hex};
use crate::config::{SymbolSet, UiConfig};
use ratatui::style::{Color, Modifier, Style};

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub accent: Color,
    pub truecolor: bool,
    /// The canvas, or `Reset` for the terminal's own.
    pub bg: Color,
    /// Raised surfaces: cards without a poster, menus, the selected row.
    pub surface: Color,
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    pub good: Color,
    pub bad: Color,
    pub symbols: Symbols,
}

#[derive(Clone, Copy, Debug)]
pub struct Symbols {
    pub ascii: bool,
    pub play: &'static str,
    pub done: &'static str,
    pub added: &'static str,
    pub add: &'static str,
    pub star: &'static str,
    pub dot: &'static str,
    pub search: &'static str,
    pub caret: &'static str,
    pub left: &'static str,
    pub right: &'static str,
    pub bar_full: &'static str,
    pub bar_empty: &'static str,
    pub spinner: &'static [&'static str],
}

const UNICODE: Symbols = Symbols {
    ascii: false,
    play: "▶",
    done: "✓",
    added: "✓",
    add: "+",
    star: "★",
    dot: "·",
    search: "⌕",
    caret: "▏",
    left: "‹",
    right: "›",
    bar_full: "━",
    bar_empty: "─",
    spinner: &["◐", "◓", "◑", "◒"],
};

const NERD: Symbols = Symbols {
    play: "\u{f04b}",
    done: "\u{f00c}",
    added: "\u{f00c}",
    add: "\u{f067}",
    star: "\u{f005}",
    search: "\u{f002}",
    left: "\u{f104}",
    right: "\u{f105}",
    ..UNICODE
};

const ASCII: Symbols = Symbols {
    ascii: true,
    play: ">",
    done: "*",
    added: "*",
    add: "+",
    star: "*",
    dot: "-",
    search: "/",
    caret: "_",
    left: "<",
    right: ">",
    bar_full: "=",
    bar_empty: "-",
    spinner: &["|", "/", "-", "\\"],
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

/// Whether the terminal shows 24-bit colour, unless the settings say.
pub fn truecolor(ui: &UiConfig) -> bool {
    ui.truecolor.unwrap_or_else(|| {
        std::env::var("COLORTERM").is_ok_and(|v| v.contains("truecolor") || v.contains("24bit"))
            || std::env::var("WT_SESSION").is_ok()
            || std::env::var("TERM_PROGRAM").is_ok_and(|v| v != "Apple_Terminal")
    })
}

impl Theme {
    pub fn new(ui: &UiConfig) -> Self {
        let truecolor = truecolor(ui);
        let chosen = if ui.accent.trim().is_empty() {
            ui.theme.accent()
        } else {
            ui.accent.as_str()
        };
        let rgb = |color: Color| if truecolor { color } else { nearest_256(color) };
        let accent = parse_hex(chosen).map_or(Color::Red, rgb);
        let (bg, surface, text, muted, faint) = if ui.dark_background {
            let bg = Color::Rgb(20, 20, 20);
            (
                rgb(bg),
                rgb(Color::Rgb(38, 38, 38)),
                rgb(Color::Rgb(235, 235, 235)),
                rgb(Color::Rgb(160, 160, 160)),
                rgb(Color::Rgb(95, 95, 95)),
            )
        } else {
            (
                Color::Reset,
                Color::DarkGray,
                Color::Reset,
                Color::Gray,
                Color::DarkGray,
            )
        };
        Self {
            accent,
            truecolor,
            bg,
            surface,
            text,
            muted,
            faint,
            good: rgb(Color::Rgb(70, 211, 105)),
            bad: rgb(Color::Rgb(255, 90, 90)),
            symbols: Symbols::of(ui.symbols),
        }
    }

    pub fn base(&self) -> Style {
        Style::new().fg(self.text).bg(self.bg)
    }

    pub fn muted(&self) -> Style {
        Style::new().fg(self.muted)
    }

    pub fn faint(&self) -> Style {
        Style::new().fg(self.faint)
    }

    pub fn accent(&self) -> Style {
        Style::new().fg(self.accent)
    }

    pub fn text_style(&self) -> Style {
        Style::new().fg(self.text)
    }

    pub fn bold(&self) -> Style {
        Style::new().fg(self.text).add_modifier(Modifier::BOLD)
    }

    /// The bright button, like a "Play" button.
    pub fn primary_button(&self) -> Style {
        let (fg, bg) = if self.bg == Color::Reset {
            (Color::Black, Color::White)
        } else {
            (self.bg, self.text)
        };
        Style::new().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
    }

    /// The quieter button next to it.
    pub fn secondary_button(&self) -> Style {
        Style::new()
            .fg(self.text)
            .bg(self.surface)
            .add_modifier(Modifier::BOLD)
    }

    /// A colour for a show without a poster, from its name.
    pub fn tint(&self, name: &str) -> Color {
        let hash = name
            .bytes()
            .fold(5381u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
        let hues = [
            Color::Rgb(122, 36, 52),
            Color::Rgb(36, 74, 122),
            Color::Rgb(40, 104, 72),
            Color::Rgb(120, 82, 30),
            Color::Rgb(82, 46, 120),
            Color::Rgb(30, 98, 110),
        ];
        let color = mix(
            hues[hash as usize % hues.len()],
            Color::Rgb(20, 20, 20),
            0.15,
        );
        if self.truecolor {
            color
        } else {
            nearest_256(color)
        }
    }

    pub fn spinner(&self, tick: u64) -> &'static str {
        let frames = self.symbols.spinner;
        frames[(tick as usize / 2) % frames.len()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_truecolor_every_colour_is_indexed() {
        let mut ui = UiConfig {
            truecolor: Some(false),
            ..UiConfig::default()
        };
        let theme = Theme::new(&ui);
        for color in [
            theme.accent,
            theme.bg,
            theme.surface,
            theme.text,
            theme.muted,
            theme.tint("x"),
        ] {
            assert!(matches!(color, Color::Indexed(_)), "{color:?}");
        }
        ui.dark_background = false;
        assert_eq!(Theme::new(&ui).bg, Color::Reset);
    }

    #[test]
    fn ascii_symbols_are_ascii() {
        let s = Symbols::of(SymbolSet::Ascii);
        let all = [
            s.play,
            s.done,
            s.added,
            s.add,
            s.star,
            s.dot,
            s.search,
            s.caret,
            s.left,
            s.right,
            s.bar_full,
            s.bar_empty,
        ]
        .concat()
            + &s.spinner.concat();
        assert!(all.is_ascii());
    }
}
