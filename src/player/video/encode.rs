//! Turns a frame into what one kind of terminal draws.
//!
//! Every way of drawing keeps the bytes per frame low, since the terminal,
//! not the decoder, is what limits the frame rate: Kitty frames are PNG and
//! scaled up by the terminal, iTerm2 frames are JPEG, Sixel uses a small
//! fixed palette, and text blocks only rewrite cells that changed (ratatui
//! does that part).

use super::frames::RawFrame;
use crate::config::TerminalVideo;
use base64::{engine::general_purpose::STANDARD, Engine};
use fast_image_resize::{
    images::{TypedImage, TypedImageRef},
    pixels::U8x3,
    FilterType as ResizeFilter, ResizeAlg, ResizeOptions, Resizer,
};
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::io::Write;

/// Kitty image ids used for video, two so a frame is replaced only once the
/// next one is up. High enough not to meet the ids posters use.
const KITTY_IDS: [u32; 2] = [0x00a7_1e01, 0x00a7_1e02];
const CHUNK: usize = 4096;

/// Where and how a frame is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    /// The cells the video may cover.
    pub area: Rect,
    /// One cell in pixels.
    pub cell: (u16, u16),
    pub truecolor: bool,
    /// Kitty only: send PNG rather than raw pixels.
    pub compress: bool,
    /// Percent of the frame's size to send, for outputs the terminal
    /// scales; lowered while the terminal falls behind.
    pub scale: u8,
}

pub enum Encoded {
    /// Escape sequences to write as they are.
    Bytes(Vec<u8>),
    /// Coloured half blocks, top and bottom colour per cell, row by row.
    Cells {
        area: Rect,
        cells: Vec<(Color, Color)>,
    },
}

pub struct Encoder {
    output: TerminalVideo,
    rgb: Vec<u8>,
    scaled: Vec<u8>,
    resizer: Resizer,
    /// Which of the two Kitty ids is on screen.
    shown: Option<usize>,
}

impl Encoder {
    pub fn new(output: TerminalVideo) -> Self {
        Self {
            output,
            rgb: Vec::new(),
            scaled: Vec::new(),
            resizer: Resizer::new(),
            shown: None,
        }
    }

    pub fn encode(&mut self, frame: &RawFrame, target: &Target) -> Option<Encoded> {
        let upscale = self.output != TerminalVideo::Sixel;
        let cell = match self.output {
            TerminalVideo::Blocks => (1, 2),
            _ => target.cell,
        };
        let original = (frame.width, frame.height);
        let place = fit(original, target.area, cell, upscale)?;
        let size = match self.output {
            TerminalVideo::Sixel => (
                (u32::from(place.width) * u32::from(cell.0)).min(frame.width),
                (u32::from(place.height) * u32::from(cell.1)).min(frame.height),
            ),
            TerminalVideo::Blocks => (u32::from(place.width), u32::from(place.height) * 2),
            _ if target.scale < 100 => {
                let scaled = |n: u32| (n * u32::from(target.scale.max(10)) / 100).max(2);
                (scaled(frame.width), scaled(frame.height))
            }
            _ => original,
        };
        if size == original && self.output == TerminalVideo::Kitty && !target.compress {
            return Some(Encoded::Bytes(self.kitty(
                size,
                &frame.base64,
                place,
                false,
            )));
        }
        self.decode(frame)?;
        let rgb = if size == original {
            &self.rgb
        } else {
            // Filter before shrinking so a one-pixel stroke cannot fall between samples.
            let src =
                TypedImageRef::<U8x3>::from_buffer(frame.width, frame.height, &self.rgb).ok()?;
            self.scaled.resize(size.0 as usize * size.1 as usize * 3, 0);
            let mut dst = TypedImage::<U8x3>::from_buffer(size.0, size.1, &mut self.scaled).ok()?;
            let options =
                ResizeOptions::new().resize_alg(ResizeAlg::Convolution(ResizeFilter::CatmullRom));
            self.resizer.resize_typed(&src, &mut dst, &options).ok()?;
            &self.scaled
        };
        Some(match self.output {
            TerminalVideo::Kitty => {
                let data = if target.compress {
                    STANDARD.encode(encode_png(rgb, size)?)
                } else {
                    STANDARD.encode(rgb)
                };
                Encoded::Bytes(self.kitty(size, data.as_bytes(), place, target.compress))
            }
            TerminalVideo::Iterm2 => Encoded::Bytes(iterm2(rgb, size, place)?),
            TerminalVideo::Sixel => Encoded::Bytes(sixel(rgb, size, place)),
            TerminalVideo::Blocks => Encoded::Cells {
                area: place,
                cells: blocks(rgb, size, target.truecolor),
            },
        })
    }

    fn decode(&mut self, frame: &RawFrame) -> Option<()> {
        let size = frame.width as usize * frame.height as usize * 3;
        self.rgb.resize(size + 3, 0);
        let written = STANDARD.decode_slice(&frame.base64, &mut self.rgb).ok()?;
        (written >= size).then(|| self.rgb.truncate(size))
    }

    fn kitty(&mut self, size: (u32, u32), data: &[u8], place: Rect, png: bool) -> Vec<u8> {
        let next = self.shown.map_or(0, |shown| 1 - shown);
        let mut out = Vec::with_capacity(data.len() + data.len() / CHUNK * 16 + 128);
        let _ = write!(out, "\x1b[{};{}H", place.y + 1, place.x + 1);
        let chunks: Vec<&[u8]> = data.chunks(CHUNK).collect();
        let count = chunks.len().max(1);
        for index in 0..count {
            let more = u8::from(index + 1 < count);
            if index == 0 {
                let format = if png { 100 } else { 24 };
                let _ = write!(
                    out,
                    "\x1b_Ga=T,f={format},s={},v={},i={},p=1,c={},r={},C=1,q=2,m={more};",
                    size.0, size.1, KITTY_IDS[next], place.width, place.height,
                );
            } else {
                let _ = write!(out, "\x1b_Gm={more};");
            }
            out.extend_from_slice(chunks.get(index).copied().unwrap_or_default());
            out.extend_from_slice(b"\x1b\\");
        }
        if let Some(shown) = self.shown {
            let _ = write!(out, "\x1b_Ga=d,d=I,i={},q=2\x1b\\", KITTY_IDS[shown]);
        }
        self.shown = Some(next);
        out
    }

    /// What removes the video from the screen when playback ends.
    pub fn clear(&mut self) -> Vec<u8> {
        self.shown = None;
        match self.output {
            TerminalVideo::Kitty => KITTY_IDS
                .iter()
                .flat_map(|id| format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\").into_bytes())
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// The largest rectangle of cells inside `area` with the frame's shape,
/// centred. `upscale` is false where the terminal cannot scale pictures.
pub fn fit(frame: (u32, u32), area: Rect, cell: (u16, u16), upscale: bool) -> Option<Rect> {
    let (cell_w, cell_h) = (f64::from(cell.0.max(1)), f64::from(cell.1.max(1)));
    let (frame_w, frame_h) = (f64::from(frame.0), f64::from(frame.1));
    if area.is_empty() || frame_w < 1.0 || frame_h < 1.0 {
        return None;
    }
    let (area_w, area_h) = (
        f64::from(area.width) * cell_w,
        f64::from(area.height) * cell_h,
    );
    let mut scale = (area_w / frame_w).min(area_h / frame_h);
    if !upscale {
        scale = scale.min(1.0);
    }
    let width = ((frame_w * scale / cell_w).round() as u16).clamp(1, area.width);
    let height = ((frame_h * scale / cell_h).round() as u16).clamp(1, area.height);
    Some(Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    })
}

/// A fixed Paeth filter avoids trying four filters for each scanline.
fn encode_png(rgb: &[u8], size: (u32, u32)) -> Option<Vec<u8>> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let mut png = Vec::with_capacity(rgb.len() / 2);
    image::ImageEncoder::write_image(
        PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Paeth),
        rgb,
        size.0,
        size.1,
        image::ExtendedColorType::Rgb8,
    )
    .ok()?;
    Some(png)
}

fn iterm2(rgb: &[u8], size: (u32, u32), place: Rect) -> Option<Vec<u8>> {
    let mut jpeg = Vec::with_capacity(rgb.len() / 10);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80)
        .encode(rgb, size.0, size.1, image::ExtendedColorType::Rgb8)
        .ok()?;
    let mut out = Vec::with_capacity(jpeg.len() * 4 / 3 + 128);
    let _ = write!(
        out,
        "\x1b[{};{}H\x1b]1337;File=inline=1;size={};width={};height={};preserveAspectRatio=0;doNotMoveCursor=1:",
        place.y + 1,
        place.x + 1,
        jpeg.len(),
        place.width,
        place.height
    );
    out.extend_from_slice(STANDARD.encode(&jpeg).as_bytes());
    out.push(0x07);
    Some(out)
}

const LEVELS: [usize; 3] = [6, 7, 6];
const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Sixel with a fixed 252-colour palette and ordered dithering: no palette
/// search per frame, and steady colours from one frame to the next.
fn sixel(rgb: &[u8], size: (u32, u32), place: Rect) -> Vec<u8> {
    let (width, height) = (size.0 as usize, size.1 as usize);
    // levels[channel][threshold][value] -> level
    let mut table = vec![[[0u8; 256]; 16]; 3];
    for (channel, &levels) in LEVELS.iter().enumerate() {
        let step = 255.0 / (levels - 1) as f32;
        for (threshold, row) in table[channel].iter_mut().enumerate() {
            let bias = (threshold as f32 + 0.5) / 16.0 - 0.5;
            for (value, level) in row.iter_mut().enumerate() {
                *level = (value as f32 / step + bias)
                    .round()
                    .clamp(0.0, (levels - 1) as f32) as u8;
            }
        }
    }
    let mut index = vec![0u8; width * height];
    let mut used = [false; 252];
    for y in 0..height {
        for x in 0..width {
            let at = (y * width + x) * 3;
            let threshold = usize::from(BAYER[y % 4][x % 4]);
            let r = table[0][threshold][usize::from(rgb[at])];
            let g = table[1][threshold][usize::from(rgb[at + 1])];
            let b = table[2][threshold][usize::from(rgb[at + 2])];
            let colour = r * 42 + g * 6 + b;
            index[y * width + x] = colour;
            used[usize::from(colour)] = true;
        }
    }
    let mut out = Vec::with_capacity(width * height);
    let _ = write!(
        out,
        "\x1b[{};{}H\x1bP0;1;0q\"1;1;{width};{height}",
        place.y + 1,
        place.x + 1
    );
    for (colour, _) in used.iter().enumerate().filter(|(_, used)| **used) {
        let percent = |level: usize, levels: usize| level * 100 / (levels - 1);
        let _ = write!(
            out,
            "#{colour};2;{};{};{}",
            percent(colour / 42, LEVELS[0]),
            percent(colour / 6 % 7, LEVELS[1]),
            percent(colour % 6, LEVELS[2])
        );
    }
    let mut slot_of = [usize::MAX; 252];
    let mut masks: Vec<Vec<u8>> = Vec::new();
    let mut colours: Vec<usize> = Vec::new();
    for band in (0..height).step_by(6) {
        for y in band..(band + 6).min(height) {
            let bit = 1u8 << (y - band);
            for x in 0..width {
                let colour = usize::from(index[y * width + x]);
                if slot_of[colour] == usize::MAX {
                    slot_of[colour] = colours.len();
                    if masks.len() <= colours.len() {
                        masks.push(vec![0; width]);
                    }
                    colours.push(colour);
                }
                masks[slot_of[colour]][x] |= bit;
            }
        }
        for (slot, &colour) in colours.iter().enumerate() {
            if slot > 0 {
                out.push(b'$');
            }
            let _ = write!(out, "#{colour}");
            let mask = &mut masks[slot];
            let mut x = 0;
            while x < width {
                let value = mask[x];
                let run = mask[x..].iter().take_while(|&&m| m == value).count();
                let symbol = value + 63;
                if run > 3 {
                    let _ = write!(out, "!{run}");
                    out.push(symbol);
                } else {
                    out.extend(std::iter::repeat_n(symbol, run));
                }
                x += run;
            }
            mask.fill(0);
            slot_of[colour] = usize::MAX;
        }
        colours.clear();
        out.push(b'-');
    }
    out.extend_from_slice(b"\x1b\\");
    out
}

fn blocks(rgb: &[u8], size: (u32, u32), truecolor: bool) -> Vec<(Color, Color)> {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let colour = |x: usize, y: usize| {
        let at = (y * width + x) * 3;
        let rgb = Color::Rgb(rgb[at], rgb[at + 1], rgb[at + 2]);
        if truecolor {
            rgb
        } else {
            crate::color::nearest_256(rgb)
        }
    };
    let mut cells = Vec::with_capacity(width * height / 2);
    for row in 0..height / 2 {
        for x in 0..width {
            cells.push((colour(x, row * 2), colour(x, row * 2 + 1)));
        }
    }
    cells
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: u32, height: u32, fill: u8) -> RawFrame {
        RawFrame {
            width,
            height,
            base64: STANDARD
                .encode(vec![fill; (width * height * 3) as usize])
                .into_bytes(),
        }
    }

    fn target(width: u16, height: u16) -> Target {
        Target {
            area: Rect::new(0, 0, width, height),
            cell: (10, 20),
            truecolor: true,
            compress: true,
            scale: 100,
        }
    }

    #[test]
    fn fit_keeps_the_shape_and_centres() {
        // 16:9 into a 100x50 cell area of 10x20 px cells (1000x1000 px).
        let place = fit((1600, 900), Rect::new(0, 0, 100, 50), (10, 20), true).unwrap();
        assert_eq!((place.width, place.height), (100, 28));
        assert_eq!(place.y, 11);
        // Sixel never grows a picture.
        let place = fit((320, 180), Rect::new(0, 0, 100, 50), (10, 20), false).unwrap();
        assert_eq!((place.width, place.height), (32, 9));
        assert_eq!(fit((0, 10), Rect::new(0, 0, 10, 10), (1, 1), true), None);
    }

    fn bytes(encoded: Option<Encoded>) -> Vec<u8> {
        match encoded {
            Some(Encoded::Bytes(bytes)) => bytes,
            _ => panic!("expected bytes"),
        }
    }

    #[test]
    fn kitty_frames_alternate_ids_and_delete_the_old_one() {
        let mut encoder = Encoder::new(TerminalVideo::Kitty);
        let first =
            String::from_utf8(bytes(encoder.encode(&frame(64, 36, 9), &target(40, 20)))).unwrap();
        assert!(first.contains(&format!("i={}", KITTY_IDS[0])));
        assert!(first.contains("f=100") && first.contains("c=40") && !first.contains("a=d"));
        let second =
            String::from_utf8(bytes(encoder.encode(&frame(64, 36, 9), &target(40, 20)))).unwrap();
        assert!(second.contains(&format!("i={}", KITTY_IDS[1])));
        assert!(second.ends_with(&format!("a=d,d=I,i={},q=2\x1b\\", KITTY_IDS[0])));
    }

    fn payload(text: &str) -> Vec<u8> {
        let data: String = text
            .split("\x1b\\")
            .filter_map(|part| part.split_once("\x1b_G"))
            .filter(|(_, command)| !command.contains("a=d"))
            .filter_map(|(_, command)| command.split_once(';').map(|(_, data)| data.to_string()))
            .collect();
        STANDARD.decode(data).unwrap()
    }

    #[test]
    fn png_kitty_frames_decode_back() {
        let mut encoder = Encoder::new(TerminalVideo::Kitty);
        let text =
            String::from_utf8(bytes(encoder.encode(&frame(32, 18, 200), &target(16, 9)))).unwrap();
        let image = image::load_from_memory(&payload(&text)).unwrap().to_rgb8();
        assert_eq!(image.dimensions(), (32, 18));
        assert!(image.pixels().all(|p| p.0 == [200; 3]));
    }

    #[test]
    fn a_lower_scale_sends_a_smaller_picture_in_the_same_cells() {
        let mut encoder = Encoder::new(TerminalVideo::Kitty);
        let mut half = target(40, 20);
        half.scale = 50;
        let text = String::from_utf8(bytes(encoder.encode(&frame(64, 36, 9), &half))).unwrap();
        assert!(text.contains("s=32,v=18") && text.contains("c=40"));
        assert_eq!(
            image::load_from_memory(&payload(&text)).unwrap().width(),
            32
        );
    }

    #[test]
    fn scaled_kitty_preserves_fine_strokes() {
        let mut source = frame(32, 18, 0);
        // Single-pixel strokes on alternating columns and rows should blend, not disappear.
        let pixels: Vec<u8> = (0..18)
            .flat_map(|y| (0..32).flat_map(move |x| [(x % 2) * 255, (y % 2) * 255, 51]))
            .collect();
        source.base64 = STANDARD.encode(pixels).into_bytes();
        let mut dest = target(40, 20);
        dest.scale = 50;
        let mut encoder = Encoder::new(TerminalVideo::Kitty);
        let mut previous = None;
        for compress in [true, false] {
            dest.compress = compress;
            let text = String::from_utf8(bytes(encoder.encode(&source, &dest))).unwrap();
            assert!(text.contains("s=16,v=9") && text.contains("c=40"));
            let data = payload(&text);
            let pixels = if compress {
                image::load_from_memory(&data)
                    .unwrap()
                    .into_rgb8()
                    .into_raw()
            } else {
                data
            };
            let [r, g, b] = pixels.as_chunks::<3>().0[4 * 16 + 8];
            assert!(r.abs_diff(128) <= 4 && g.abs_diff(128) <= 4, "{r}, {g}");
            assert_eq!(b, 51);
            if let Some(first) = previous.replace(pixels.clone()) {
                assert_eq!(pixels, first);
            }
        }
    }

    #[test]
    fn uncompressed_kitty_passes_mpvs_data_through() {
        let mut encoder = Encoder::new(TerminalVideo::Kitty);
        let raw = frame(8, 8, 1);
        let mut plain = target(8, 4);
        plain.compress = false;
        let out = bytes(encoder.encode(&raw, &plain));
        let needle = &raw.base64[..64];
        assert!(out.windows(needle.len()).any(|window| window == needle));
    }

    #[test]
    fn sixel_is_well_formed() {
        let mut encoder = Encoder::new(TerminalVideo::Sixel);
        let out =
            String::from_utf8(bytes(encoder.encode(&frame(20, 13, 255), &target(10, 10)))).unwrap();
        assert!(out.contains("\x1bP0;1;0q\"1;1;20;13"));
        assert!(out.ends_with("\x1b\\"));
        // 13 rows are three bands; white is the last palette entry.
        assert_eq!(out.matches('-').count(), 3);
        assert!(out.contains("#251;2;100;100;100"));
    }

    #[test]
    fn iterm2_sends_a_jpeg() {
        let mut encoder = Encoder::new(TerminalVideo::Iterm2);
        let out =
            String::from_utf8(bytes(encoder.encode(&frame(16, 9, 128), &target(16, 9)))).unwrap();
        let data = out.split(':').next_back().unwrap().trim_end_matches('\x07');
        assert!(STANDARD.decode(data).unwrap().starts_with(&[0xff, 0xd8]));
    }

    #[test]
    fn blocks_fill_the_area_with_two_pixels_per_cell() {
        let mut encoder = Encoder::new(TerminalVideo::Blocks);
        let Some(Encoded::Cells { area, cells }) =
            encoder.encode(&frame(40, 20, 50), &target(40, 10))
        else {
            panic!("expected cells");
        };
        assert_eq!((area.width, area.height), (40, 10));
        assert_eq!(cells.len(), 400);
        assert_eq!(cells[0], (Color::Rgb(50, 50, 50), Color::Rgb(50, 50, 50)));
    }
}
