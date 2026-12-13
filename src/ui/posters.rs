//! Cover art, drawn with whatever graphics the terminal has.

use super::app::Msg;
use crate::config::{Posters, TerminalVideo};
use crate::db::Database;
use image::DynamicImage;
use ratatui::layout::{Rect, Size};
use ratatui::Frame;
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::StatefulProtocol;
use ratatui_image::{Resize, StatefulImage};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

const MAX_BYTES: usize = 10 * 1024 * 1024;
const KEPT: usize = 80;

enum Cover {
    Loading,
    Missing,
    Ready(Box<Picture>),
}

/// A decoded picture, and its encodings for the sizes it is drawn at.
pub struct Picture {
    image: DynamicImage,
    encoded: Vec<((u16, u16), StatefulProtocol)>,
}

impl Picture {
    pub fn new(image: DynamicImage) -> Self {
        Self {
            image,
            encoded: Vec::new(),
        }
    }
}

/// The graphics a terminal is known to draw, from the variables it sets.
/// Used when the terminal does not answer the graphics query in a form the
/// query understands; Rex is one that draws Kitty graphics regardless.
pub fn guess_from_env(var: impl Fn(&str) -> Option<String>) -> Option<ProtocolType> {
    let program = var("TERM_PROGRAM").unwrap_or_default().to_lowercase();
    let term = var("TERM").unwrap_or_default();
    match () {
        _ if var("KITTY_WINDOW_ID").is_some() || term == "xterm-kitty" => Some(ProtocolType::Kitty),
        _ if ["ghostty", "wezterm", "rex"].contains(&program.as_str())
            || term == "xterm-ghostty" =>
        {
            Some(ProtocolType::Kitty)
        }
        _ if program == "iterm.app"
            || program == "warpterminal"
            || var("LC_TERMINAL").is_some_and(|t| t == "iTerm2") =>
        {
            Some(ProtocolType::Iterm2)
        }
        _ if term.starts_with("foot") || var("WT_SESSION").is_some() => Some(ProtocolType::Sixel),
        _ if var("KONSOLE_VERSION").is_some() => Some(ProtocolType::Kitty),
        _ => None,
    }
}

pub fn protocol_of(posters: Posters) -> Option<ProtocolType> {
    match posters {
        Posters::Kitty => Some(ProtocolType::Kitty),
        Posters::Sixel => Some(ProtocolType::Sixel),
        Posters::Iterm2 => Some(ProtocolType::Iterm2),
        Posters::Blocks | Posters::Ascii => Some(ProtocolType::Halfblocks),
        Posters::Auto | Posters::Off => None,
    }
}

pub fn video_for(protocol: ProtocolType) -> TerminalVideo {
    match protocol {
        ProtocolType::Kitty => TerminalVideo::Kitty,
        ProtocolType::Sixel => TerminalVideo::Sixel,
        ProtocolType::Iterm2 => TerminalVideo::Iterm2,
        ProtocolType::Halfblocks => TerminalVideo::Blocks,
    }
}

pub struct Covers {
    picker: Picker,
    /// What the terminal draws, once asked.
    detected: Option<ProtocolType>,
    mode: Posters,
    covers: HashMap<String, Cover>,
    db: Arc<Database>,
    client: reqwest::Client,
    tx: UnboundedSender<Msg>,
}

impl Covers {
    pub fn new(db: Arc<Database>, tx: UnboundedSender<Msg>) -> Self {
        Self {
            picker: Picker::halfblocks(),
            detected: None,
            mode: Posters::Auto,
            covers: HashMap::new(),
            db,
            client: crate::net::client(std::time::Duration::from_secs(15)),
            tx,
        }
    }

    /// Asks the terminal what it draws. Only the first call does anything,
    /// and it must run before anything else reads input.
    pub fn detect(&mut self) -> ProtocolType {
        if let Some(detected) = self.detected {
            return detected;
        }
        match Picker::from_query_stdio() {
            Ok(picker) => self.picker = picker,
            Err(error) => tracing::warn!("The terminal did not answer the graphics query: {error}"),
        }
        if self.picker.protocol_type() == ProtocolType::Halfblocks {
            if let Some(protocol) = guess_from_env(|name| std::env::var(name).ok()) {
                self.picker.set_protocol_type(protocol);
            }
        }
        // Warp garbles Kitty graphics but draws iTerm2 images.
        if std::env::var("TERM_PROGRAM").is_ok_and(|name| name == "WarpTerminal") {
            self.picker.set_protocol_type(ProtocolType::Iterm2);
        }
        let detected = self.picker.protocol_type();
        self.detected = Some(detected);
        detected
    }

    pub fn set_detected_for_tests(&mut self, protocol: ProtocolType) {
        self.detected = Some(protocol);
        self.picker.set_protocol_type(protocol);
    }

    pub fn detected(&self) -> Option<ProtocolType> {
        self.detected
    }

    /// One cell in pixels, when the terminal said.
    pub fn cell(&self) -> Option<(u16, u16)> {
        let size = self.picker.font_size();
        (self.detected.is_some() && size.width > 0 && size.height > 0)
            .then_some((size.width, size.height))
    }

    pub fn mode(&self) -> Posters {
        self.mode
    }

    pub fn set_mode(&mut self, mode: Posters) {
        self.mode = mode;
        if let Some(protocol) = protocol_of(mode).or(self.detected) {
            self.picker.set_protocol_type(protocol);
        }
        self.redraw();
    }

    /// The protocol posters are drawn with now.
    pub fn protocol(&self) -> ProtocolType {
        self.picker.protocol_type()
    }

    pub fn enabled(&self) -> bool {
        self.mode != Posters::Off
    }

    /// Whether the poster at `url` is ready to draw.
    pub fn ready(&self, url: &str) -> bool {
        matches!(self.covers.get(url), Some(Cover::Ready(_)))
    }

    /// Draws the poster at `url` filling `area` (cropped to fit), loading it
    /// first if needed. Returns false while there is nothing to show.
    pub fn render(&mut self, frame: &mut Frame, area: Rect, url: &str) -> bool {
        if !self.enabled() || area.is_empty() || !url.starts_with("https://") {
            return false;
        }
        match self.covers.get_mut(url) {
            None => {
                self.load(url);
                false
            }
            Some(Cover::Ready(picture)) => {
                draw(picture, &self.picker, frame, area);
                true
            }
            Some(_) => false,
        }
    }

    pub fn render_picture(&self, frame: &mut Frame, area: Rect, picture: &mut Picture) {
        if !area.is_empty() {
            draw(picture, &self.picker, frame, area);
        }
    }

    fn load(&mut self, url: &str) {
        if self.covers.len() >= KEPT {
            self.covers
                .retain(|_, cover| matches!(cover, Cover::Loading));
        }
        self.covers.insert(url.to_string(), Cover::Loading);
        let (db, client, tx, url) = (
            self.db.clone(),
            self.client.clone(),
            self.tx.clone(),
            url.to_string(),
        );
        tokio::spawn(async move {
            let image = fetch(&db, &client, &url).await;
            let _ = tx.send(Msg::Cover { url, image });
        });
    }

    pub fn loaded(&mut self, url: String, image: Option<DynamicImage>) {
        let cover = image.map_or(Cover::Missing, |image| {
            Cover::Ready(Box::new(Picture::new(image)))
        });
        self.covers.insert(url, cover);
    }

    /// Terminal graphics are lost when the screen is given to something else.
    pub fn redraw(&mut self) {
        for cover in self.covers.values_mut() {
            if let Cover::Ready(picture) = cover {
                picture.encoded.clear();
            }
        }
    }
}

/// Crops the picture to the shape of `area`, so posters of slightly
/// different shapes line up as cards of one size.
fn draw(picture: &mut Picture, picker: &Picker, frame: &mut Frame, area: Rect) {
    let font = picker.font_size();
    let (cell_w, cell_h) = (u32::from(font.width.max(1)), u32::from(font.height.max(1)));
    let wanted = (
        u32::from(area.width) * cell_w,
        u32::from(area.height) * cell_h,
    );
    let key = (area.width, area.height);
    if !picture.encoded.iter().any(|(size, _)| *size == key) {
        if picture.encoded.len() >= 3 {
            picture.encoded.remove(0);
        }
        let (width, height) = (picture.image.width().max(1), picture.image.height().max(1));
        // Crop to the area's aspect ratio, from the centre.
        let (crop_w, crop_h) =
            if u64::from(width) * u64::from(wanted.1) > u64::from(height) * u64::from(wanted.0) {
                (
                    (u64::from(height) * u64::from(wanted.0) / u64::from(wanted.1.max(1))) as u32,
                    height,
                )
            } else {
                (
                    width,
                    (u64::from(width) * u64::from(wanted.1) / u64::from(wanted.0.max(1))) as u32,
                )
            };
        let cropped = picture.image.crop_imm(
            (width - crop_w.min(width)) / 2,
            (height - crop_h.min(height)) / 2,
            crop_w.max(1),
            crop_h.max(1),
        );
        picture
            .encoded
            .push((key, picker.new_resize_protocol(cropped)));
    }
    let Some((_, encoded)) = picture.encoded.iter_mut().find(|(size, _)| *size == key) else {
        return;
    };
    let resize = Resize::Scale(Some(image::imageops::FilterType::Triangle));
    let size = encoded.size_for(resize.clone(), area.into());
    let widget: StatefulImage<StatefulProtocol> = StatefulImage::new().resize(resize);
    frame.render_stateful_widget(widget, centered(area, size), encoded);
}

fn centered(area: Rect, size: Size) -> Rect {
    let (width, height) = (size.width.min(area.width), size.height.min(area.height));
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

async fn fetch(db: &Database, client: &reqwest::Client, url: &str) -> Option<DynamicImage> {
    let data = match db.cached_image(url).ok().flatten() {
        Some(data) => data,
        None => {
            let response = client.get(url).send().await.ok()?.error_for_status().ok()?;
            let data = read_capped(response, MAX_BYTES).await?;
            let _ = db.cache_image(url, &data);
            data
        }
    };
    tokio::task::spawn_blocking(move || decode(data))
        .await
        .ok()
        .flatten()
}

/// Stops once the body passes `cap`; a host need not announce its size.
async fn read_capped(mut response: reqwest::Response, cap: usize) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if data.len() + chunk.len() > cap {
            return None;
        }
        data.extend_from_slice(&chunk);
    }
    Some(data)
}

/// A small file can still claim enormous dimensions, so those are limited too.
fn decode(data: Vec<u8>) -> Option<DynamicImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(6000);
    limits.max_image_height = Some(6000);
    reader.limits(limits);
    Some(reader.decode().ok()?.thumbnail(600, 900))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_terminals_are_recognised() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| v.to_string())
            }
        };
        assert_eq!(
            guess_from_env(env(&[("TERM_PROGRAM", "rex")])),
            Some(ProtocolType::Kitty)
        );
        assert_eq!(
            guess_from_env(env(&[("TERM_PROGRAM", "ghostty")])),
            Some(ProtocolType::Kitty)
        );
        assert_eq!(
            guess_from_env(env(&[("TERM_PROGRAM", "iTerm.app")])),
            Some(ProtocolType::Iterm2)
        );
        assert_eq!(
            guess_from_env(env(&[("WT_SESSION", "x")])),
            Some(ProtocolType::Sixel)
        );
        assert_eq!(
            guess_from_env(env(&[("TERM_PROGRAM", "Apple_Terminal")])),
            None
        );
        assert_eq!(guess_from_env(env(&[])), None);
    }

    #[test]
    fn oversized_images_are_refused() {
        let png = |width| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            DynamicImage::new_rgb8(width, 1)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            bytes.into_inner()
        };
        assert!(decode(png(8)).is_some());
        assert!(decode(png(6001)).is_none());
    }

    #[test]
    fn posters_fill_their_card() {
        let mut picture = Picture::new(DynamicImage::new_rgb8(300, 420));
        let picker = Picker::halfblocks();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(30, 20)).unwrap();
        terminal
            .draw(|frame| draw(&mut picture, &picker, frame, Rect::new(2, 2, 16, 12)))
            .unwrap();
        let buffer = terminal.backend().buffer();
        // Half blocks draw every cell of the card and nothing outside it.
        let drawn = |x: u16, y: u16| {
            buffer[(x, y)].symbol() != " " || buffer[(x, y)].bg != ratatui::style::Color::Reset
        };
        assert!(drawn(2, 2) && drawn(17, 13));
        assert!(!drawn(1, 2) && !drawn(18, 13) && !drawn(2, 14));
    }
}
