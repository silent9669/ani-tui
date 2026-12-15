//! NguonC (phim.nguonc.com): a JSON API with Vietnamese-subtitled episodes
//! behind its StreamC player. The player hands out its playlist through an
//! AES-GCM "bootstrap" exchange over HTTP/2; the opened playlist is saved
//! locally for the player.

use super::{episode_number, Anime, Episode, Language, Provider, StreamInfo};
use crate::net;
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit};
use anyhow::{Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use hmac::{Hmac, Mac};
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::Duration;
use url::Url;

const NAME: &str = "NguonC";
const SITE: &str = "https://phim.nguonc.com";

pub struct NguonC {
    client: reqwest::Client,
}

impl Default for NguonC {
    fn default() -> Self {
        Self::new()
    }
}

impl NguonC {
    pub fn new() -> Self {
        // The player's host refuses HTTP/1.1, and rustls offers HTTP/2.
        let client = reqwest::Client::builder()
            .use_rustls_tls()
            .user_agent(net::BROWSER)
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(8))
            .build()
            .unwrap_or_default();
        Self { client }
    }

    async fn detail(&self, slug: &str) -> Result<Value> {
        anyhow::ensure!(net::is_slug(slug), "NguonC show id is invalid");
        net::json(&self.client, NAME, &format!("{SITE}/api/film/{slug}"), &[]).await
    }

    /// The player's playlist for an embed page, opened.
    async fn playlist(&self, embed: &str, movie_page: &str) -> Result<(String, String)> {
        let embed_url = Url::parse(embed).context("NguonC's player link is invalid")?;
        anyhow::ensure!(
            embed_url.scheme() == "https",
            "NguonC's player link is not HTTPS"
        );
        let origin = embed_url.origin().ascii_serialization();
        let page = net::text(&self.client, NAME, embed, &[("Referer", movie_page)]).await?;
        let api = parse_bootstrap_api(&page).context("NguonC's player changed")?;
        anyhow::ensure!(
            Url::parse(&api)?.origin() == embed_url.origin(),
            "NguonC's player points elsewhere"
        );
        let body = json!({
            "action": "bootstrap",
            "referrer": movie_page,
            "frame_origins": [SITE],
            "request_grant": true,
            "playlist_format": "aesgcm-v2",
            "pretty_url": true,
            "path_chunks": true,
            "bootstrap_format": "aesgcm-v1",
        });
        let response = self
            .client
            .post(&api)
            .header("Origin", &origin)
            .header("Referer", embed)
            .json(&body)
            .send()
            .await
            .context("NguonC's player did not answer")?;
        let status = response.status();
        anyhow::ensure!(
            status.is_success(),
            "NguonC's player answered HTTP {status}"
        );
        let envelope: Value = response
            .json()
            .await
            .context("NguonC's player sent something that is not JSON")?;
        let opened = open_bootstrap(&envelope, &api)?;
        anyhow::ensure!(
            !(opened["turnstileEnabled"] == true && opened["preissued"].is_null()),
            "NguonC asked for a browser check; try again later"
        );
        let playlist_url = opened["preissued"]["playlist"]
            .as_str()
            .context("NguonC's player gave no playlist")?;
        let playlist_url = Url::parse(playlist_url)?;
        anyhow::ensure!(
            playlist_url.origin() == embed_url.origin(),
            "NguonC's playlist points elsewhere"
        );
        let video = opened["video"]
            .as_str()
            .map(str::to_string)
            .or_else(|| {
                embed_url
                    .query_pairs()
                    .find(|(k, _)| k == "hash")
                    .map(|(_, v)| v.into())
            })
            .unwrap_or_default();
        let playlist = net::text(
            &self.client,
            NAME,
            playlist_url.as_str(),
            &[("Referer", embed)],
        )
        .await?;
        let playlist = if playlist.contains("#ENC-AESGCM") {
            decrypt_playlist(&playlist, &video)?
        } else {
            playlist
        };
        Ok((local_playlist(&playlist, &playlist_url)?, video))
    }
}

fn parse_search(response: &Value) -> Vec<Anime> {
    response["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let (slug, name) = (item["slug"].as_str()?, item["name"].as_str()?);
            if slug.is_empty() || name.is_empty() {
                return None;
            }
            let mut anime = Anime::new(NAME, slug, name);
            // Other names are listed together: "Sousou no Frieren, Frieren: ...".
            anime.alt_title = item["original_name"]
                .as_str()
                .and_then(|names| names.split(", ").next())
                .map(str::to_string);
            anime.cover_url = item["thumb_url"]
                .as_str()
                .or(item["poster_url"].as_str())
                .unwrap_or_default()
                .to_string();
            anime.total_episodes = item["total_episodes"].as_u64().map(|n| n as u32);
            anime.synopsis = item["description"].as_str().map(net::strip_tags);
            Some(anime)
        })
        .collect()
}

/// Servers in the order to try: Vietnamese subtitles before Vietnamese dubs.
fn servers(detail: &Value) -> Vec<&Value> {
    let mut servers: Vec<&Value> = detail["movie"]["episodes"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    servers.sort_by_key(|server| {
        !server["server_name"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase()
            .contains("vietsub")
    });
    servers
}

fn parse_episodes(slug: &str, detail: &Value) -> Vec<Episode> {
    let mut episodes: Vec<Episode> = servers(detail)
        .into_iter()
        .flat_map(|server| server["items"].as_array().into_iter().flatten())
        .filter_map(|item| {
            let number = episode_number(item["name"].as_str()?);
            (number > 0).then(|| Episode::new(format!("{slug}:{number}"), number))
        })
        .collect();
    episodes.sort_by_key(|e| e.number);
    episodes.dedup_by_key(|e| e.number);
    episodes
}

fn find_embed(detail: &Value, number: u32) -> Option<String> {
    servers(detail)
        .into_iter()
        .flat_map(|server| server["items"].as_array().into_iter().flatten())
        .filter(|item| {
            item["name"]
                .as_str()
                .is_some_and(|name| episode_number(name) == number)
        })
        .find_map(|item| {
            item["embed"]
                .as_str()
                .filter(|link| link.starts_with("https://"))
                .map(str::to_string)
        })
}

fn parse_bootstrap_api(page: &str) -> Option<String> {
    let script = Regex::new(r#"(?s)<script id="stream-bootstrap"[^>]*>(.*?)</script>"#).ok()?;
    let meta: Value = serde_json::from_str(script.captures(page)?.get(1)?.as_str()).ok()?;
    meta["api"].as_str().map(str::to_string)
}

fn hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

fn aes_gcm_open(key: &[u8], iv: &str, data: &str, aad: &[u8]) -> Result<Vec<u8>> {
    let iv = hex(iv)
        .filter(|iv| iv.len() == 12)
        .context("NguonC's lock is malformed")?;
    let data = STANDARD
        .decode(data.trim())
        .context("NguonC's data is not base64")?;
    Aes256Gcm::new_from_slice(key)?
        .decrypt(iv.as_slice().into(), Payload { msg: &data, aad })
        .ok()
        .context("NguonC changed how it locks its player")
}

/// The bootstrap reply, opened when it is locked: the key and the extra
/// authenticated data are both derived from the bootstrap address.
fn open_bootstrap(envelope: &Value, api: &str) -> Result<Value> {
    if envelope["format"] != "aesgcm-v1" {
        return Ok(envelope.clone());
    }
    let aad = format!("stream-bootstrap-v1\n{api}");
    let key = Sha256::digest(aad.as_bytes());
    let plain = aes_gcm_open(
        &key,
        envelope["iv"].as_str().unwrap_or_default(),
        envelope["data"].as_str().unwrap_or_default(),
        aad.as_bytes(),
    )?;
    serde_json::from_slice(&plain).context("NguonC's player sent something that is not JSON")
}

fn playlist_key(video: &str) -> Result<Vec<u8>> {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(b"stream-derive-v1")?;
    mac.update(video.as_bytes());
    Ok(mac.finalize().into_bytes().to_vec())
}

/// A locked playlist: an IV line and one base64 line, keyed by the video.
fn decrypt_playlist(locked: &str, video: &str) -> Result<String> {
    let iv = Regex::new(r"#ENC-AESGCM;iv=([0-9a-fA-F]+)")?
        .captures(locked)
        .context("NguonC's playlist is malformed")?[1]
        .to_string();
    let data = locked
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .context("NguonC's playlist is empty")?;
    let plain = aes_gcm_open(&playlist_key(video)?, &iv, data, &[])?;
    String::from_utf8(plain).context("NguonC's playlist is not text")
}

/// The playlist with every segment as an absolute HTTPS address, since the
/// player reads it from disk.
fn local_playlist(playlist: &str, base: &Url) -> Result<String> {
    let mut out = String::new();
    let mut segments = 0;
    for line in playlist.lines().map(str::trim) {
        anyhow::ensure!(
            !line.contains("URI="),
            "NguonC's playlist uses an unsupported tag"
        );
        if line.is_empty() || line.starts_with('#') {
            out.push_str(line);
        } else {
            let segment = base.join(line)?;
            anyhow::ensure!(
                segment.scheme() == "https",
                "NguonC's playlist has a non-HTTPS segment"
            );
            out.push_str(segment.as_str());
            segments += 1;
        }
        out.push('\n');
    }
    anyhow::ensure!(
        segments > 0 && out.starts_with("#EXTM3U"),
        "NguonC's playlist is empty"
    );
    Ok(out)
}

#[async_trait]
impl Provider for NguonC {
    fn name(&self) -> &'static str {
        NAME
    }

    fn languages(&self) -> &'static [Language] {
        &[Language::Vietnamese]
    }

    async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        let mut url = Url::parse(&format!("{SITE}/api/films/search"))?;
        url.query_pairs_mut().append_pair("keyword", query);
        Ok(parse_search(
            &net::json(&self.client, NAME, url.as_str(), &[]).await?,
        ))
    }

    async fn episodes(&self, anime_id: &str) -> Result<Vec<Episode>> {
        Ok(parse_episodes(anime_id, &self.detail(anime_id).await?))
    }

    async fn stream(&self, episode_id: &str, dub: bool) -> Result<StreamInfo> {
        anyhow::ensure!(!dub, "NguonC has no English dubs");
        let (slug, number) = episode_id
            .split_once(':')
            .context("NguonC episode id is invalid")?;
        let number: u32 = number.parse().context("NguonC episode id is invalid")?;
        let embed = find_embed(&self.detail(slug).await?, number)
            .context("NguonC has no stream for this episode")?;
        let (playlist, video) = self
            .playlist(&embed, &format!("{SITE}/phim/{slug}"))
            .await?;
        anyhow::ensure!(net::is_slug(&video), "NguonC's video id is invalid");
        let path = crate::paths::cache_dir().join(format!("nguonc-{video}.m3u8"));
        std::fs::write(&path, playlist)?;
        let referer = format!("{}/", Url::parse(&embed)?.origin().ascii_serialization());
        // The subtitles are burned into the picture.
        Ok(StreamInfo {
            video_url: path.display().to_string(),
            subtitles: Vec::new(),
            headers: HashMap::from([
                ("User-Agent".to_string(), net::BROWSER.to_string()),
                ("Referer".to_string(), referer),
            ]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock(key: &[u8], iv: &[u8; 12], plain: &str, aad: &[u8]) -> String {
        let data = Aes256Gcm::new_from_slice(key)
            .unwrap()
            .encrypt(
                iv.into(),
                Payload {
                    msg: plain.as_bytes(),
                    aad,
                },
            )
            .unwrap();
        STANDARD.encode(data)
    }

    #[test]
    fn reads_search_and_vietsub_episodes_first() {
        let search = json!({"items": [
            {"slug": "phap-su-tien-tang-phan-1", "name": "Pháp Sư Tiễn Táng (Phần 1)",
             "original_name": "Sousou no Frieren, Frieren: Beyond Journey's End",
             "thumb_url": "https://img/f.jpg", "total_episodes": 28}
        ]});
        let results = parse_search(&search);
        assert_eq!(results[0].alt_title.as_deref(), Some("Sousou no Frieren"));
        assert_eq!(results[0].total_episodes, Some(28));

        let detail = json!({"movie": {"episodes": [
            {"server_name": "Lồng Tiếng #1", "items": [{"name": "1", "embed": "https://e/dub"}]},
            {"server_name": "Vietsub #1", "items": [{"name": "1", "embed": "https://e/sub"}, {"name": "2", "embed": "https://e/sub2"}]}
        ]}});
        let episodes = parse_episodes("frieren", &detail);
        assert_eq!(episodes.len(), 2);
        assert_eq!(episodes[1].id, "frieren:2");
        assert_eq!(find_embed(&detail, 1).as_deref(), Some("https://e/sub"));
    }

    #[test]
    fn opens_the_bootstrap_and_the_playlist() {
        let page = r#"<script id="stream-bootstrap" type="application/json">{"api":"https://embed.example/embed.php?hash=ab12","assets":{}}</script>"#;
        let api = parse_bootstrap_api(page).unwrap();
        assert_eq!(api, "https://embed.example/embed.php?hash=ab12");

        let aad = format!("stream-bootstrap-v1\n{api}");
        let key = Sha256::digest(aad.as_bytes());
        let envelope = json!({
            "format": "aesgcm-v1",
            "iv": "000102030405060708090a0b",
            "data": lock(&key, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
                r#"{"video":"ab12","preissued":{"playlist":"https://embed.example/p.m3u8"}}"#, aad.as_bytes()),
        });
        let opened = open_bootstrap(&envelope, &api).unwrap();
        assert_eq!(opened["video"], "ab12");
        assert!(open_bootstrap(&envelope, "https://other.example/").is_err());

        let inner = "#EXTM3U\n#EXTINF:10,\nhttps://cdn.example/a0.png\n#EXTINF:10,\nseg1.png\n";
        let locked = format!(
            "#EXTM3U\n#ENC-AESGCM;iv=0b0a09080706050403020100\n#EXT-X-B65:0-1\n{}\n",
            lock(
                &playlist_key("ab12").unwrap(),
                &[11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0],
                inner,
                &[]
            )
        );
        let plain = decrypt_playlist(&locked, "ab12").unwrap();
        assert_eq!(plain, inner);
        assert!(decrypt_playlist(&locked, "other").is_err());

        let base = Url::parse("https://embed.example/v/p.m3u8").unwrap();
        let local = local_playlist(&plain, &base).unwrap();
        assert!(local.contains("https://cdn.example/a0.png\n"));
        assert!(local.contains("https://embed.example/v/seg1.png\n"));
        assert!(local_playlist("#EXTM3U\n#EXT-X-KEY:URI=\"file:///k\"\nx.ts\n", &base).is_err());
        assert!(local_playlist("#EXTM3U\nhttp://plain/x.ts\n", &base).is_err());
    }
}
