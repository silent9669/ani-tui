use ratatui::style::{Color, Modifier, Style};

/// Colours. Backgrounds and normal text stay the terminal's own, so light and
/// dark profiles both work.
#[derive(Clone, Copy)]
pub struct Theme {
    pub accent: Color,
}

impl Theme {
    pub fn new(hex: &str) -> Self {
        // Terminals without 24-bit colour (such as older Terminal.app) garble RGB.
        let truecolor = std::env::var("COLORTERM")
            .is_ok_and(|value| value.contains("truecolor") || value.contains("24bit"))
            || cfg!(windows);
        let accent = parse_hex(hex).filter(|_| truecolor).unwrap_or(Color::Red);
        Self { accent }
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
