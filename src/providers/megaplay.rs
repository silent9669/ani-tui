//! MegaPlay: the player behind HiAnime's mirrors, reached by AniList id.
//! Shows and episode counts come from AniList; the player page names a file
//! whose source arrives AES-CBC encrypted with a fixed key.

use super::{Anime, Episode, Language, Provider, StreamInfo, Subtitle};
use crate::anilist::{AniList, Info};
use crate::net;
use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use anyhow::{Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;

const NAME: &str = "MegaPlay";
const SITE: &str = "https://megaplay.buzz";
/// Zero-padded to 32 bytes, so AES-256.
const KEY: &[u8] = b"i?LMTAx0Q6,:}50U";
const IV: &[u8; 16] = b"W0;27ToaUpl_P%'c";

pub struct MegaPlay {
    client: reqwest::Client,
    anilist: AniList,
}

impl Default for MegaPlay {
    fn default() -> Self {
        Self::new()
    }
}

impl MegaPlay {
    pub fn new() -> Self {
        Self {
            client: net::client(Duration::from_secs(15)),
            anilist: AniList::new(),
        }
    }
}

fn to_anime(info: Info) -> Anime {
    let mut anime = Anime::new(NAME, info.id.to_string(), info.title);
    anime.alt_title = info.romaji;
    anime.cover_url = info.cover.unwrap_or_default();
    anime.total_episodes = info.aired.or(info.episodes);
    anime.synopsis = info.description;
    anime.anilist_id = Some(info.id);
    anime
}

/// The file the player page plays, or `None` when it has no such episode.
fn parse_file_id(html: &str) -> Option<String> {
    let id = Regex::new(r#"data-id="(\d+)""#).ok()?;
    Some(id.captures(html)?[1].to_string())
}

fn decrypt(encoded: &str) -> Result<String> {
    let cleaned: String = encoded
        .trim()
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            c => c,
        })
        .filter(|c| *c != '=')
        .collect();
    let padded = format!("{cleaned}{}", "=".repeat((4 - cleaned.len() % 4) % 4));
    let data = STANDARD
        .decode(padded)
        .context("MegaPlay's source is not base64")?;
    let mut key = [0u8; 32];
    key[..KEY.len()].copy_from_slice(KEY);
    let plain = cbc::Decryptor::<aes::Aes256>::new(&key.into(), IV.into())
        .decrypt_padded_vec_mut::<Pkcs7>(&data)
        .ok()
        .context("MegaPlay changed how it locks its source")?;
    String::from_utf8(plain).context("MegaPlay's source is not text")
}

fn parse_sources(sources: &Value) -> Result<StreamInfo> {
    let source = match sources["enc"].as_str().filter(|e| !e.is_empty()) {
        Some(encoded) => {
            serde_json::from_str(&decrypt(encoded)?).context("MegaPlay's source is not JSON")?
        }
        None => sources["sources"].clone(),
    };
    let video_url = source["file"]
        .as_str()
        .or(source[0]["file"].as_str())
        .filter(|url| url.starts_with("https://"))
        .context("MegaPlay lists no video")?
        .to_string();
    let subtitles = sources["tracks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|track| track["kind"] == "captions")
        .filter_map(|track| {
            let label = track["label"].as_str()?;
            let url = track["file"].as_str()?;
            (label.starts_with("English") || label.starts_with("Vietnamese")).then(|| Subtitle {
                language: label.to_string(),
                url: url.to_string(),
            })
        })
        .collect();
    Ok(StreamInfo {
        video_url,
        subtitles,
        headers: HashMap::from([
            ("User-Agent".to_string(), net::BROWSER.to_string()),
            ("Referer".to_string(), format!("{SITE}/")),
            ("Origin".to_string(), SITE.to_string()),
        ]),
    })
}

fn parse_episode_id(episode_id: &str) -> Option<(&str, &str)> {
    let (show, number) = episode_id.split_once('/')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(show) && digits(number)).then_some((show, number))
}

#[async_trait]
impl Provider for MegaPlay {
    fn name(&self) -> &'static str {
        NAME
    }

    fn languages(&self) -> &'static [Language] {
        &[Language::English]
    }

    fn has_dub(&self) -> bool {
        true
    }

    async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        Ok(self
            .anilist
            .search(query)
            .await?
            .into_iter()
            .map(to_anime)
            .collect())
    }

    async fn episodes(&self, anime_id: &str) -> Result<Vec<Episode>> {
        let id: i64 = anime_id.parse().context("MegaPlay show id is invalid")?;
        let info = self
            .anilist
            .by_id(id)
            .await?
            .context("AniList does not know this show")?;
        let count = info
            .aired
            .or(info.episodes)
            .context("MegaPlay has no episodes of this show yet")?;
        Ok((1..=count)
            .map(|n| Episode::new(format!("{id}/{n}"), n))
            .collect())
    }

    async fn stream(&self, episode_id: &str, dub: bool) -> Result<StreamInfo> {
        let (show, number) =
            parse_episode_id(episode_id).context("MegaPlay episode id is invalid")?;
        let track = if dub { "dub" } else { "sub" };
        let page_url = format!("{SITE}/stream/ani/{show}/{number}/{track}");
        let page = net::text(&self.client, NAME, &page_url, &[("Referer", SITE)]).await?;
        let file = parse_file_id(&page)
            .with_context(|| format!("MegaPlay has no {track} for this episode"))?;
        let sources = net::json(
            &self.client,
            NAME,
            &format!("{SITE}/stream/getSources?id={file}"),
            &[
                ("Referer", page_url.as_str()),
                ("Origin", SITE),
                ("X-Requested-With", "XMLHttpRequest"),
            ],
        )
        .await?;
        parse_sources(&sources)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockEncryptMut;
    use serde_json::json;

    fn encrypt(plain: &str) -> String {
        let mut key = [0u8; 32];
        key[..KEY.len()].copy_from_slice(KEY);
        let data = cbc::Encryptor::<aes::Aes256>::new(&key.into(), IV.into())
            .encrypt_padded_vec_mut::<Pkcs7>(plain.as_bytes());
        STANDARD
            .encode(data)
            .replace('+', "-")
            .replace('/', "_")
            .trim_end_matches('=')
            .to_string()
    }

    #[test]
    fn reads_the_player_page_and_its_locked_source() {
        let page =
            r#"<div id="megaplay-player" data-realid="107257" data-id="13461" data-mediaid="672">"#;
        assert_eq!(parse_file_id(page).as_deref(), Some("13461"));
        assert_eq!(parse_file_id("<h1>File not found</h1>"), None);

        let sources = json!({
            "enc": encrypt(r#"{"file":"https://cdn.example/master.m3u8"}"#),
            "tracks": [
                {"file": "https://s/ara.vtt", "label": "Arabic", "kind": "captions"},
                {"file": "https://s/eng.vtt", "label": "English", "kind": "captions", "default": true},
                {"file": "https://s/thumbs.vtt", "kind": "thumbnails"}
            ]
        });
        let stream = parse_sources(&sources).unwrap();
        assert_eq!(stream.video_url, "https://cdn.example/master.m3u8");
        assert_eq!(stream.subtitles.len(), 1);
        assert_eq!(stream.subtitles[0].url, "https://s/eng.vtt");
        assert_eq!(stream.headers["Referer"], "https://megaplay.buzz/");

        let plain = json!({"sources": {"file": "https://cdn.example/plain.m3u8"}});
        assert_eq!(
            parse_sources(&plain).unwrap().video_url,
            "https://cdn.example/plain.m3u8"
        );
        assert!(parse_sources(&json!({"enc": "bm90IGFlcw"})).is_err());
    }

    #[test]
    fn episode_ids_are_show_and_number() {
        assert_eq!(parse_episode_id("154587/3"), Some(("154587", "3")));
        assert_eq!(parse_episode_id("154587/../3"), None);
        assert_eq!(parse_episode_id("154587"), None);
    }
}
