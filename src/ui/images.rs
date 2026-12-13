//! Cover art, drawn with whatever graphics protocol the terminal has.

use super::app::Msg;
use super::setup::Environment;
use crate::config::Posters;
use crate::db::Database;
use image::{imageops::FilterType, DynamicImage, Rgb, RgbImage};
use ratatui::{
    buffer::Buffer,
    layout::{Rect, Size},
    style::Color,
    Frame,
};
use ratatui_image::{
    picker::{Picker, ProtocolType},
    protocol::StatefulProtocol,
    Resize, StatefulImage,
};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

const MAX_BYTES: usize = 10 * 1024 * 1024;
const KEPT: usize = 40;
/// From dark to light.
const RAMP: &[u8] = b" .:-=+*#%@";

enum Cover {
    Loading,
    Missing,
    Ready(Box<Picture>),
}

/// A decoded picture and whatever has been made from it for drawing.
pub struct Picture {
    image: DynamicImage,
    encoded: Option<StatefulProtocol>,
    /// The picture shrunk to one pixel per character.
    text: Option<RgbImage>,
}

impl Picture {
    pub fn new(image: DynamicImage) -> Self {
        Self {
            image,
            encoded: None,
            text: None,
        }
    }

    /// Drops the terminal encoding, which belongs to one protocol and screen.
    pub fn redraw(&mut self) {
        self.encoded = None;
    }
}

pub struct Covers {
    picker: Picker,
    /// What the terminal said it can draw, once asked.
    detected: Option<ProtocolType>,
    mode: Posters,
    color: bool,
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
            color: true,
            covers: HashMap::new(),
            db,
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .user_agent(concat!("ani-tui/", env!("CARGO_PKG_VERSION")))
                .build()
                .unwrap_or_default(),
            tx,
        }
    }

    /// Asks the terminal what it can draw. Only the first call does anything,
    /// and it must not run while something else is reading input.
    ///
    /// `terminal_outputs` is what mpv said it can draw inside this terminal.
    /// Some terminals answer the graphics query in a form this library does
    /// not recognise and are reported as half blocks, though they draw
    /// pictures perfectly well (the terminal this was reported on does). mpv
    /// has already asked the terminal the same question and its answer is the
    /// one that decides whether a video will be visible, so it wins when the
    /// query found no graphics of its own — except on Windows, where the
    /// query never receives a reply (ConPTY does not deliver it) and
    /// `mpv --vo=help` lists what that mpv build compiled in rather than what
    /// this terminal draws. Trusting it there is how a terminal that draws
    /// only text was shown a frozen picture.
    pub fn detect(&mut self, terminal_outputs: Option<&[String]>) -> ProtocolType {
        if let Some(detected) = self.detected {
            return detected;
        }
        // A terminal that never answered keeps the half-block picker it
        // started with; mpv may still know better below.
        if let Ok(picker) = Picker::from_query_stdio() {
            self.picker = picker;
        } else {
            tracing::warn!("Image detection failed; using half blocks");
        }
        // Warp mangles Kitty graphics but draws the iTerm2 protocol well.
        if std::env::var("TERM_PROGRAM").is_ok_and(|name| name == "WarpTerminal") {
            self.picker.set_protocol_type(ProtocolType::Iterm2);
        } else if !cfg!(windows) && self.picker.protocol_type() == ProtocolType::Halfblocks {
            if let Some(protocol) = Self::drawn_by_mpv(terminal_outputs) {
                tracing::info!(
                    "The terminal reported no graphics; drawing {protocol:?} as mpv can"
                );
                self.picker.set_protocol_type(protocol);
            }
        }
        // An unanswered query (seen in tmux) leaves a thread reading input, so
        // the next keys are lost. This request is one every terminal answers,
        // which lets that thread finish; a second reply is ignored. Not on
        // Windows, where a reply can arrive as key presses.
        if cfg!(unix) && self.picker.capabilities().is_empty() {
            print!("\x1b[5n");
            let _ = std::io::Write::flush(&mut std::io::stdout());
        }
        let detected = self.picker.protocol_type();
        self.detected = Some(detected);
        detected
    }

    /// The graphics protocol mpv offered, if the terminal draws one.
    fn drawn_by_mpv(terminal_outputs: Option<&[String]>) -> Option<ProtocolType> {
        let outputs = terminal_outputs?;
        ["kitty", "sixel"]
            .into_iter()
            .find(|wanted| outputs.iter().any(|output| output == wanted))
            .map(|wanted| match wanted {
                "kitty" => ProtocolType::Kitty,
                _ => ProtocolType::Sixel,
            })
    }

    pub fn mode(&self) -> Posters {
        self.mode
    }

    /// Switches how posters are drawn. `ask` allows querying the terminal, and
    /// `terminal_outputs` is what mpv said it can draw inside it.
    pub fn set_mode(
        &mut self,
        mode: Posters,
        color: bool,
        ask: bool,
        terminal_outputs: Option<&[String]>,
    ) {
        (self.mode, self.color) = (mode, color);
        let wanted = match mode {
            Posters::Auto => None,
            Posters::Kitty => Some(ProtocolType::Kitty),
            Posters::Sixel => Some(ProtocolType::Sixel),
            Posters::Iterm2 => Some(ProtocolType::Iterm2),
            Posters::Blocks => Some(ProtocolType::Halfblocks),
            Posters::Ascii | Posters::Off => return self.redraw(),
        };
        // Graphics also need the real cell size, which only the query gives.
        // The first call decides the protocol, so mpv's answer is passed here
        // rather than only where the setup asks.
        if ask && mode != Posters::Blocks {
            self.detect(terminal_outputs);
        }
        if let Some(protocol) = wanted.or(self.detected) {
            self.picker.set_protocol_type(protocol);
        }
        self.redraw();
    }

    /// Whether screens should leave room for posters.
    pub fn enabled(&self) -> bool {
        self.mode != Posters::Off
    }

    /// The mpv video output for this terminal, when the setup has not chosen
    /// one. Guessing a graphics protocol here is how a terminal that cannot
    /// draw it ended up with a frozen picture, so text is the safe answer.
    pub fn video_output(&self) -> &'static str {
        match self.picker.protocol_type() {
            ProtocolType::Kitty => "kitty",
            ProtocolType::Sixel => "sixel",
            _ => "tct",
        }
    }

    /// What the terminal can draw, for the setup to explain and recommend from.
    ///
    /// This reports the picker's protocol, not the raw query: `detect` may have
    /// promoted it to what mpv can draw. Reading the query instead is how the
    /// setup suggested half blocks while video played at full resolution.
    pub fn environment(&self) -> Environment {
        let cell = self.picker.font_size();
        Environment {
            protocol: Self::posters_for(self.picker.protocol_type()),
            cell: (cell.width > 0 && cell.height > 0).then_some((cell.width, cell.height)),
            truecolor: self.color,
            unicode: true,
        }
    }

    /// The poster style a graphics protocol corresponds to, or none of them.
    fn posters_for(protocol: ProtocolType) -> Option<Posters> {
        match protocol {
            ProtocolType::Kitty => Some(Posters::Kitty),
            ProtocolType::Sixel => Some(Posters::Sixel),
            ProtocolType::Iterm2 => Some(Posters::Iterm2),
            ProtocolType::Halfblocks => None,
        }
    }

    /// Draws the poster at `url` in the middle of `area`.
    pub fn render(&mut self, frame: &mut Frame, area: Rect, url: &str) {
        if !self.enabled() || area.is_empty() || !url.starts_with("https://") {
            return;
        }
        match self.covers.get_mut(url) {
            None => self.load(url),
            Some(Cover::Ready(picture)) => {
                draw(picture, &self.picker, self.mode, self.color, frame, area)
            }
            Some(_) => {}
        }
    }

    /// Draws a picture that did not come from a source, such as a test card.
    pub fn render_picture(&self, frame: &mut Frame, area: Rect, picture: &mut Picture) {
        if self.enabled() && !area.is_empty() {
            draw(picture, &self.picker, self.mode, self.color, frame, area);
        }
    }

    fn load(&mut self, url: &str) {
        if self.covers.len() >= KEPT {
            self.covers.clear();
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

    /// Terminal graphics are lost when the screen is handed to another program.
    pub fn redraw(&mut self) {
        for cover in self.covers.values_mut() {
            if let Cover::Ready(picture) = cover {
                picture.redraw();
            }
        }
    }
}

fn draw(
    picture: &mut Picture,
    picker: &Picker,
    mode: Posters,
    color: bool,
    frame: &mut Frame,
    area: Rect,
) {
    if mode == Posters::Ascii {
        draw_text(picture, color, frame.buffer_mut(), area);
        return;
    }
    let encoded = picture
        .encoded
        .get_or_insert_with(|| picker.new_resize_protocol(picture.image.clone()));
    let size = encoded.size_for(Resize::Fit(None), area.into());
    let widget: StatefulImage<StatefulProtocol> = StatefulImage::new();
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

fn draw_text(picture: &mut Picture, color: bool, buffer: &mut Buffer, area: Rect) {
    // A character cell is about twice as tall as it is wide.
    let (width, height) = (picture.image.width(), picture.image.height().max(1));
    let columns = u32::from(area.width).min(u32::from(area.height) * 2 * width / height);
    let rows = (columns * height / width.max(1) / 2).min(u32::from(area.height));
    if columns == 0 || rows == 0 {
        return;
    }
    let fits = picture
        .text
        .as_ref()
        .is_some_and(|text| text.dimensions() == (columns, rows));
    if !fits {
        let small = picture
            .image
            .resize_exact(columns, rows, FilterType::Triangle);
        picture.text = Some(small.to_rgb8());
    }
    let Some(text) = picture.text.as_ref() else {
        return;
    };
    let target = centered(area, Size::new(columns as u16, rows as u16));
    let light =
        |&Rgb([r, g, b]): &Rgb<u8>| (u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b)) / 10;
    // Use the whole ramp even for a dark or flat picture.
    let darkest = text.pixels().map(light).min().unwrap_or(0);
    let range = text.pixels().map(light).max().unwrap_or(255) - darkest;
    for (x, y, pixel) in text.enumerate_pixels() {
        let Rgb([r, g, b]) = *pixel;
        let step = if range == 0 {
            RAMP.len() - 1
        } else {
            (light(pixel) - darkest) as usize * (RAMP.len() - 1) / range as usize
        };
        let glyph = RAMP[step];
        let cell = &mut buffer[(target.x + x as u16, target.y + y as u16)];
        cell.set_char(char::from(glyph));
        if color {
            // Brighten: the character only covers part of its cell.
            let lift = |channel: u8| channel.saturating_add(channel / 3).saturating_add(30);
            cell.set_fg(Color::Rgb(lift(r), lift(g), lift(b)));
        }
    }
}

async fn fetch(db: &Database, client: &reqwest::Client, url: &str) -> Option<DynamicImage> {
    let cached = db.get_cached_image(url).await.ok().flatten();
    let data = match cached {
        Some(cached) => cached.data,
        None => {
            let response = client.get(url).send().await.ok()?.error_for_status().ok()?;
            let data = read_capped(response, MAX_BYTES).await?;
            let _ = db.cache_image(url, url, &data).await;
            data
        }
    };
    tokio::task::spawn_blocking(move || decode(data))
        .await
        .ok()
        .flatten()
}

/// Stops as soon as the body passes `cap`; a host need not announce its size.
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
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn response(body: &'static [u8]) -> reqwest::Response {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = server.accept().await.unwrap();
            let _ = socket.read(&mut [0; 1024]).await;
            // No Content-Length: the end is where the connection closes.
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
                .await;
            let _ = socket.write_all(body).await;
        });
        reqwest::get(url).await.unwrap()
    }

    /// Columns left blank on each side, and rows above and below.
    fn margins(buffer: &Buffer) -> (u16, u16, u16, u16) {
        let area = buffer.area;
        let drawn: Vec<(u16, u16)> = (0..area.height)
            .flat_map(|y| (0..area.width).map(move |x| (x, y)))
            // Solid half blocks can be a coloured space.
            .filter(|&(x, y)| {
                let cell = &buffer[(x, y)];
                cell.symbol() != " " || cell.bg != Color::Reset
            })
            .collect();
        let xs = drawn.iter().map(|point| point.0);
        let ys = drawn.iter().map(|point| point.1);
        (
            xs.clone().min().unwrap(),
            area.width - 1 - xs.max().unwrap(),
            ys.clone().min().unwrap(),
            area.height - 1 - ys.max().unwrap(),
        )
    }

    #[test]
    fn posters_sit_in_the_middle() {
        let white = DynamicImage::ImageRgb8(RgbImage::from_pixel(200, 300, Rgb([255; 3])));
        for mode in [Posters::Blocks, Posters::Ascii] {
            for (width, height) in [(60, 12), (20, 30)] {
                let mut picture = Picture::new(white.clone());
                let picker = Picker::halfblocks();
                let backend = ratatui::backend::TestBackend::new(width, height);
                let mut terminal = ratatui::Terminal::new(backend).unwrap();
                terminal
                    .draw(|frame| {
                        let area = frame.area();
                        draw(&mut picture, &picker, mode, true, frame, area);
                    })
                    .unwrap();
                let (left, right, top, bottom) = margins(terminal.backend().buffer());
                assert!(left.abs_diff(right) <= 1, "{mode:?} {left} {right}");
                assert!(top.abs_diff(bottom) <= 1, "{mode:?} {top} {bottom}");
            }
        }
    }

    #[tokio::test]
    async fn oversized_covers_are_refused() {
        let body = b"0123456789";
        assert_eq!(
            read_capped(response(body).await, 10).await.as_deref(),
            Some(&body[..])
        );
        assert_eq!(read_capped(response(body).await, 9).await, None);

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
    fn mpv_graphics_are_trusted_when_the_terminal_reports_none() {
        // Some terminals answer the graphics query in a form this library does
        // not parse and are reported as half blocks, though they draw pictures.
        let outputs = vec!["kitty".to_string(), "tct".to_string()];
        assert_eq!(
            Covers::drawn_by_mpv(Some(&outputs)),
            Some(ProtocolType::Kitty)
        );

        let outputs = vec!["sixel".to_string(), "tct".to_string()];
        assert_eq!(
            Covers::drawn_by_mpv(Some(&outputs)),
            Some(ProtocolType::Sixel)
        );

        // Kitty is the sharper of the two when mpv offers both.
        let outputs = vec!["kitty".to_string(), "sixel".to_string(), "tct".to_string()];
        assert_eq!(
            Covers::drawn_by_mpv(Some(&outputs)),
            Some(ProtocolType::Kitty)
        );
    }

    #[test]
    fn text_only_playback_is_not_a_graphics_protocol() {
        let outputs = vec!["tct".to_string()];
        assert_eq!(Covers::drawn_by_mpv(Some(&outputs)), None);
        assert_eq!(Covers::drawn_by_mpv(None), None);
        assert_eq!(Covers::drawn_by_mpv(Some(&[])), None);
    }

    #[test]
    fn a_protocol_maps_to_the_matching_poster_style() {
        assert_eq!(
            Covers::posters_for(ProtocolType::Kitty),
            Some(Posters::Kitty)
        );
        assert_eq!(
            Covers::posters_for(ProtocolType::Sixel),
            Some(Posters::Sixel)
        );
        assert_eq!(
            Covers::posters_for(ProtocolType::Iterm2),
            Some(Posters::Iterm2)
        );
        // Half blocks are not a graphics protocol, so there is nothing to offer.
        assert_eq!(Covers::posters_for(ProtocolType::Halfblocks), None);
    }
}
