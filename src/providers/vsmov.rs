//! VSMov. Its streams hide MPEG-TS segments behind a PNG header; the
//! playlist is rewritten with byte ranges that skip it and saved locally.

use super::{episode_number, Anime, Episode, Language, Provider, StreamInfo, Subtitle};
use crate::net;
use anyhow::{Context, Result};
use async_trait::async_trait;
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;
use url::Url;

const NAME: &str = "VSMov";
const SITE: &str = "https://vsmov.com";

pub struct VsMov {
    client: reqwest::Client,
}

impl Default for VsMov {
    fn default() -> Self {
        Self::new()
    }
}

impl VsMov {
    pub fn new() -> Self {
        Self {
            client: net::client(Duration::from_secs(20)),
        }
    }

    async fn page(&self, url: &str, referer: &str) -> Result<String> {
        net::text(&self.client, NAME, url, &[("Referer", referer)]).await
    }

    async fn detail(&self, slug: &str) -> Result<Value> {
        anyhow::ensure!(net::is_slug(slug), "VSMov show id is invalid");
        let body = self.page(&format!("{SITE}/api/phim/{slug}"), SITE).await?;
        serde_json::from_str(&body).context("VSMov sent something that is not JSON")
    }

    /// The master playlist, or a local rewrite of it when segments are disguised.
    async fn playable(&self, master: &str, origin: &str, hash: &str) -> Result<String> {
        let playlist = self.page(master, origin).await?;
        let Some(first) = playlist
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("https://"))
        else {
            return Ok(master.to_string());
        };
        let head = self
            .client
            .get(first)
            .header(reqwest::header::RANGE, "bytes=0-8191")
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .context("VSMov's video host did not answer")?
            .bytes()
            .await?;
        if !head.starts_with(b"\x89PNG") {
            return Ok(master.to_string());
        }
        let offset =
            transport_stream_offset(&head).context("VSMov's segment has no video in it")?;
        let path = crate::paths::cache_dir().join(format!("vsmov-{hash}.m3u8"));
        std::fs::write(&path, unwrap_playlist(&playlist, offset)?)?;
        Ok(path.display().to_string())
    }
}

fn items(detail: &Value) -> impl Iterator<Item = &Value> {
    detail["episodes"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|server| server["server_data"].as_array().into_iter().flatten())
}

fn parse_episodes(slug: &str, detail: &Value) -> Vec<Episode> {
    let mut episodes: Vec<Episode> = items(detail)
        .filter_map(|item| {
            let number = episode_number(item["name"].as_str()?);
            (number > 0).then(|| Episode::new(format!("{slug}:{number}"), number))
        })
        .collect();
    episodes.sort_by_key(|e| e.number);
    episodes.dedup_by_key(|e| e.number);
    episodes
}

/// Vietnamese subtitle files listed by the player page.
fn parse_subtitles(embed: &str, origin: &Url) -> Vec<Subtitle> {
    let tracks: Vec<Value> = Regex::new(r"(?m)^\s*subtitles:\s*(\[.*\]),\s*$")
        .ok()
        .and_then(|pattern| pattern.captures(embed))
        .and_then(|found| serde_json::from_str(&found[1]).ok())
        .unwrap_or_default();
    tracks
        .iter()
        .filter(|track| track["code"] == "vie")
        .filter_map(|track| {
            Some(Subtitle {
                language: "Vietnamese".into(),
                url: origin.join(track["url"].as_str()?).ok()?.to_string(),
            })
        })
        .collect()
}

/// Adds byte ranges that skip the fake PNG header. The first segment needs
/// the exact offset so the format can be probed; later ones only need the
/// signature skipped, since MPEG-TS finds its own sync.
fn unwrap_playlist(playlist: &str, first_offset: usize) -> Result<String> {
    let mut out = String::new();
    let mut segments = 0;
    for line in playlist.lines().map(str::trim) {
        // The file is read locally, so nothing in it may point anywhere else.
        anyhow::ensure!(
            !line.contains("URI="),
            "VSMov's playlist uses an unsupported tag"
        );
        if !line.is_empty() && !line.starts_with('#') {
            anyhow::ensure!(
                line.starts_with("https://"),
                "VSMov's playlist has a non-HTTPS segment"
            );
            let offset = if segments == 0 { first_offset } else { 8 };
            out.push_str(&format!("#EXT-X-BYTERANGE:999999999@{offset}\n"));
            segments += 1;
        }
        out.push_str(line);
        out.push('\n');
    }
    anyhow::ensure!(segments > 0, "VSMov's playlist is empty");
    Ok(out)
}

/// Where MPEG-TS starts: three sync bytes 188 bytes apart.
fn transport_stream_offset(data: &[u8]) -> Option<usize> {
    (0..data.len().saturating_sub(376))
        .find(|&i| data[i] == 0x47 && data[i + 188] == 0x47 && data[i + 376] == 0x47)
}

#[async_trait]
impl Provider for VsMov {
    fn name(&self) -> &'static str {
        NAME
    }

    fn languages(&self) -> &'static [Language] {
        &[Language::Vietnamese]
    }

    async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        let mut url = Url::parse(&format!("{SITE}/api/tim-kiem"))?;
        url.query_pairs_mut()
            .append_pair("keyword", query)
            .append_pair("limit", "40");
        let body = self.page(url.as_str(), SITE).await?;
        let response: Value =
            serde_json::from_str(&body).context("VSMov sent something that is not JSON")?;
        Ok(response["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                let mut anime = Anime::new(NAME, item["slug"].as_str()?, item["name"].as_str()?);
                anime.alt_title = item["origin_name"].as_str().map(str::to_string);
                anime.cover_url = item["thumb_url"].as_str().unwrap_or_default().to_string();
                Some(anime)
            })
            .collect())
    }

    async fn episodes(&self, anime_id: &str) -> Result<Vec<Episode>> {
        Ok(parse_episodes(anime_id, &self.detail(anime_id).await?))
    }

    async fn stream(&self, episode_id: &str, dub: bool) -> Result<StreamInfo> {
        anyhow::ensure!(!dub, "VSMov has no dubs");
        let (slug, number) = episode_id
            .split_once(':')
            .context("VSMov episode id is invalid")?;
        let number: u32 = number.parse().context("VSMov episode id is invalid")?;
        let detail = self.detail(slug).await?;
        let embed = items(&detail)
            .find(|item| {
                item["name"]
                    .as_str()
                    .is_some_and(|name| episode_number(name) == number)
            })
            .and_then(|item| item["link_embed"].as_str())
            .context("VSMov has no player for this episode")?;
        let embed = Url::parse(embed)?;
        anyhow::ensure!(embed.scheme() == "https", "VSMov's player is not HTTPS");
        let hash = embed
            .path()
            .strip_prefix("/video/")
            .filter(|hash| net::is_slug(hash))
            .context("VSMov's player link changed")?
            .to_string();
        let origin = format!("{}/", embed.origin().ascii_serialization());
        let page = self.page(embed.as_str(), SITE).await?;
        let video_url = self
            .playable(
                &format!("{origin}stream/{hash}/master.m3u8"),
                &origin,
                &hash,
            )
            .await?;
        Ok(StreamInfo {
            video_url,
            subtitles: parse_subtitles(&page, &embed),
            headers: HashMap::from([
                ("Referer".to_string(), origin),
                ("User-Agent".to_string(), net::BROWSER.to_string()),
            ]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_episodes_and_vietnamese_subtitles() {
        let detail: Value = serde_json::from_str(
            r#"{"episodes":[{"server_data":[{"name":"2"},{"name":"1"},{"name":"1.5"}]}]}"#,
        )
        .unwrap();
        assert_eq!(
            parse_episodes("x", &detail)
                .iter()
                .map(|e| e.number)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        let embed = "  subtitles: [{\"url\":\"/video/a/subtitle/vie.vtt\",\"code\":\"vie\"},{\"url\":\"/e.vtt\",\"code\":\"eng\"}],\n";
        let subtitles = parse_subtitles(embed, &Url::parse("https://v7.example/video/a").unwrap());
        assert_eq!(subtitles.len(), 1);
        assert_eq!(
            subtitles[0].url,
            "https://v7.example/video/a/subtitle/vie.vtt"
        );
    }

    #[test]
    fn unwraps_disguised_segments_and_refuses_local_references() {
        let playlist = "#EXTM3U\n#EXTINF:6,\nhttps://cdn/1.png\n#EXTINF:6,\nhttps://cdn/2.png\n";
        let output = unwrap_playlist(playlist, 498).unwrap();
        assert!(output.contains("@498\nhttps://cdn/1.png"));
        assert!(output.contains("@8\nhttps://cdn/2.png"));
        assert!(unwrap_playlist("file:///etc/passwd\n", 8).is_err());
        assert!(unwrap_playlist("#EXT-X-KEY:URI=\"x\"\n", 8).is_err());
        let mut data = vec![0u8; 600];
        for offset in [20, 208, 396] {
            data[offset] = 0x47;
        }
        assert_eq!(transport_stream_offset(&data), Some(20));
    }
}
