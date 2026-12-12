//! Cover art, drawn with whatever graphics protocol the terminal has.

use super::app::Msg;
use crate::db::Database;
use image::DynamicImage;
use ratatui::{layout::Rect, Frame};
use ratatui_image::{
    picker::{Picker, ProtocolType},
    protocol::StatefulProtocol,
    StatefulImage,
};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

const MAX_BYTES: usize = 10 * 1024 * 1024;
const KEPT: usize = 40;

enum Cover {
    Loading,
    Missing,
    /// The decoded picture, and its terminal encoding once it has been drawn.
    Ready(DynamicImage, Option<Box<StatefulProtocol>>),
}

pub struct Covers {
    picker: Picker,
    covers: HashMap<String, Cover>,
    db: Arc<Database>,
    client: reqwest::Client,
    tx: UnboundedSender<Msg>,
}

impl Covers {
    pub fn new(db: Arc<Database>, tx: UnboundedSender<Msg>) -> Self {
        Self {
            picker: Picker::halfblocks(),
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

    /// Asks the terminal what it can draw. Call once, before reading keys.
    pub fn detect(&mut self) {
        match Picker::from_query_stdio() {
            Ok(picker) => self.picker = picker,
            Err(error) => tracing::warn!("Image detection failed: {error}"),
        }
        // Warp mangles Kitty graphics but draws the iTerm2 protocol well.
        if std::env::var("TERM_PROGRAM").is_ok_and(|name| name == "WarpTerminal") {
            self.picker.set_protocol_type(ProtocolType::Iterm2);
        }
    }

    /// The mpv video outputs to try for playing inside this terminal.
    pub fn video_output(&self) -> &'static str {
        match self.picker.protocol_type() {
            ProtocolType::Kitty => "kitty,tct",
            ProtocolType::Sixel => "sixel,tct",
            _ => "tct",
        }
    }

    pub fn render(&mut self, frame: &mut Frame, area: Rect, url: &str) {
        if area.width == 0 || area.height == 0 || !url.starts_with("https://") {
            return;
        }
        match self.covers.get_mut(url) {
            None => self.load(url),
            Some(Cover::Ready(image, protocol)) => {
                let protocol = protocol.get_or_insert_with(|| {
                    Box::new(self.picker.new_resize_protocol(image.clone()))
                });
                frame.render_stateful_widget(StatefulImage::new(), area, protocol.as_mut());
            }
            Some(_) => {}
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
        let cover = image.map_or(Cover::Missing, |image| Cover::Ready(image, None));
        self.covers.insert(url, cover);
    }

    /// Terminal graphics are lost when the screen is handed to another program.
    pub fn redraw(&mut self) {
        for cover in self.covers.values_mut() {
            if let Cover::Ready(_, protocol) = cover {
                *protocol = None;
            }
        }
    }
}

async fn fetch(db: &Database, client: &reqwest::Client, url: &str) -> Option<DynamicImage> {
    let cached = db.get_cached_image(url).await.ok().flatten();
    let data = match cached {
        Some(cached) => cached.data,
        None => {
            let response = client.get(url).send().await.ok()?.error_for_status().ok()?;
            if response.content_length().unwrap_or(0) > MAX_BYTES as u64 {
                return None;
            }
            let data = response.bytes().await.ok()?.to_vec();
            if data.len() > MAX_BYTES {
                return None;
            }
            let _ = db.cache_image(url, url, &data).await;
            data
        }
    };
    tokio::task::spawn_blocking(move || {
        image::load_from_memory(&data)
            .ok()
            .map(|image| image.thumbnail(600, 900))
    })
    .await
    .ok()
    .flatten()
}
