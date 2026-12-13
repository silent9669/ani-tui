//! Colour helpers shared by the interface and the video renderer.

use ratatui::style::Color;

pub fn parse_hex(hex: &str) -> Option<Color> {
    let digits = hex.trim().strip_prefix('#')?;
    if digits.len() != 6 || !digits.is_ascii() {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some(Color::Rgb(channel(0)?, channel(2)?, channel(4)?))
}

/// The closest of the 256 indexed colours. The palette is a 6x6x6 cube plus
/// a grey ramp; greys are often the better match for dark or pale colours.
pub fn nearest_256(colour: Color) -> Color {
    let Color::Rgb(r, g, b) = colour else {
        return colour;
    };
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let near = |value: u8| {
        LEVELS
            .iter()
            .enumerate()
            .min_by_key(|(_, level)| level.abs_diff(value))
            .map_or(0, |(index, _)| index)
    };
    let distance = |(cr, cg, cb): (u8, u8, u8)| {
        let d = |x: u8, y: u8| u32::from(x.abs_diff(y)).pow(2);
        d(r, cr) + d(g, cg) + d(b, cb)
    };
    let (ir, ig, ib) = (near(r), near(g), near(b));
    let cube = (LEVELS[ir], LEVELS[ig], LEVELS[ib]);
    let average = (u16::from(r) + u16::from(g) + u16::from(b)) / 3;
    let step = (u32::from(average).saturating_sub(8) / 10).min(23) as u8;
    let level = 8 + step * 10;
    if distance((level, level, level)) < distance(cube) {
        Color::Indexed(232 + step)
    } else {
        Color::Indexed(16 + 36 * ir as u8 + 6 * ig as u8 + ib as u8)
    }
}

/// `colour` moved towards `other` by `amount` (0 to 1); for RGB only.
pub fn mix(colour: Color, other: Color, amount: f32) -> Color {
    match (colour, other) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let blend = |a: u8, b: u8| {
                (f32::from(a) + (f32::from(b) - f32::from(a)) * amount).round() as u8
            };
            Color::Rgb(blend(r1, r2), blend(g1, g2), blend(b1, b2))
        }
        _ => colour,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_maps_colours() {
        assert_eq!(parse_hex("#e50914"), Some(Color::Rgb(0xe5, 0x09, 0x14)));
        assert_eq!(parse_hex("e50914"), None);
        assert_eq!(nearest_256(Color::Rgb(255, 0, 0)), Color::Indexed(196));
        assert_eq!(nearest_256(Color::Rgb(128, 128, 128)), Color::Indexed(244));
        assert_eq!(
            mix(Color::Rgb(0, 0, 0), Color::Rgb(200, 100, 50), 0.5),
            Color::Rgb(100, 50, 25)
        );
    }
}
