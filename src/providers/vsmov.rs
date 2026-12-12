use super::{Anime, AnimeProvider, Episode, Language, StreamInfo, Subtitle};
use anyhow::{Context, Result};
use async_trait::async_trait;
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;
use url::Url;

const BASE_URL: &str = "https://vsmov.com";
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

pub struct VsmovProvider {
    client: reqwest::Client,
}

impl Default for VsmovProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl VsmovProvider {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                .user_agent(USER_AGENT)
                .timeout(Duration::from_secs(20))
                .build()
                .expect("failed to build VSMov client"),
        }
    }

    async fn text(&self, url: &str, referer: &str) -> Result<String> {
        self.client
            .get(url)
            .header(reqwest::header::REFERER, referer)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .with_context(|| format!("PROVIDER_UNAVAILABLE: VSMov request failed: {url}"))?
            .text()
            .await
            .context("VSMov returned an unreadable response")
    }

    async fn api(&self, url: Url) -> Result<Value> {
        let body = self.text(url.as_str(), BASE_URL).await?;
        serde_json::from_str(&body).context("VSMov returned invalid JSON")
    }

    async fn detail(&self, slug: &str) -> Result<Value> {
        anyhow::ensure!(
            !slug.is_empty() && slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
            "VSMov anime ID is invalid"
        );
        self.api(Url::parse(&format!("{BASE_URL}/api/phim/{slug}"))?)
            .await
    }

    fn server_items(detail: &Value) -> impl Iterator<Item = &Value> {
        detail["episodes"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|server| server["server_data"].as_array().into_iter().flatten())
    }

    fn parse_episodes(slug: &str, detail: &Value) -> Vec<Episode> {
        let mut episodes: Vec<Episode> = Self::server_items(detail)
            .filter_map(|item| {
                let number = super::parse_episode_number(item["name"].as_str()?);
                (number > 0).then(|| Episode {
                    id: format!("{slug}:{number}"),
                    number,
                    title: None,
                    thumbnail: None,
                    aniskip_episode_number: Some(number),
                })
            })
            .collect();
        episodes.sort_by_key(|episode| episode.number);
        episodes.dedup_by_key(|episode| episode.number);
        episodes
    }

    /// Vietnamese soft subtitles listed by the embed player.
    fn parse_subtitles(embed: &str, origin: &Url) -> Vec<Subtitle> {
        let tracks: Vec<Value> = Regex::new(r"(?m)^\s*subtitles:\s*(\[.*\]),\s*$")
            .ok()
            .and_then(|pattern| pattern.captures(embed))
            .and_then(|capture| serde_json::from_str(&capture[1]).ok())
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

    /// Segments are MPEG-TS hidden behind a PNG header. Skip it with byte ranges:
    /// the first segment needs the exact offset so the player can probe the format,
    /// later ones only need to skip the signature because MPEG-TS resyncs.
    fn unwrap_playlist(playlist: &str, first_offset: usize) -> Result<String> {
        let mut output = String::new();
        let mut segment = 0;
        for line in playlist.lines().map(str::trim) {
            // The playlist is saved as a local file, so nothing in it may point elsewhere.
            anyhow::ensure!(
                !line.contains("URI="),
                "VSMov playlist uses an unsupported tag"
            );
            if !line.is_empty() && !line.starts_with('#') {
                anyhow::ensure!(
                    line.starts_with("https://"),
                    "VSMov playlist has a non-HTTPS segment"
                );
                let offset = if segment == 0 { first_offset } else { 8 };
                output.push_str(&format!("#EXT-X-BYTERANGE:999999999@{offset}\n"));
                segment += 1;
            }
            output.push_str(line);
            output.push('\n');
        }
        anyhow::ensure!(
            segment > 0,
            "STREAM_NOT_FOUND: VSMov playlist has no segments"
        );
        Ok(output)
    }

    fn transport_stream_offset(data: &[u8]) -> Option<usize> {
        (0..data.len().saturating_sub(376))
            .find(|&i| data[i] == 0x47 && data[i + 188] == 0x47 && data[i + 376] == 0x47)
    }

    async fn playable_url(&self, master: &str, origin: &str, hash: &str) -> Result<String> {
        let playlist = self.text(master, origin).await?;
        let Some(first) = playlist.lines().find(|line| line.starts_with("https://")) else {
            return Ok(master.to_string());
        };
        let head = self
            .client
            .get(first.trim())
            .header(reqwest::header::RANGE, "bytes=0-8191")
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .context("PROVIDER_UNAVAILABLE: VSMov segment request failed")?
            .bytes()
            .await?;
        if !head.starts_with(b"\x89PNG") {
            return Ok(master.to_string());
        }
        let offset = Self::transport_stream_offset(&head)
            .context("STREAM_NOT_FOUND: VSMov segment has no video data")?;
        let directory = directories::ProjectDirs::from("", "", "ani-tui")
            .context("No cache directory available")?
            .cache_dir()
            .to_path_buf();
        std::fs::create_dir_all(&directory)?;
        let path = directory.join(format!("vsmov-{hash}.m3u8"));
        std::fs::write(&path, Self::unwrap_playlist(&playlist, offset)?)?;
        Ok(path.to_string_lossy().into_owned())
    }
}

#[async_trait]
impl AnimeProvider for VsmovProvider {
    fn name(&self) -> &str {
        "VSMov"
    }

    fn language(&self) -> Language {
        Language::Vietnamese
    }

    fn supported_languages(&self) -> Vec<String> {
        vec!["🇻🇳".to_string()]
    }

    async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        let mut url = Url::parse(&format!("{BASE_URL}/api/tim-kiem"))?;
        url.query_pairs_mut()
            .append_pair("keyword", query)
            .append_pair("limit", "40");
        let response = self.api(url).await?;
        Ok(response["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                Some(Anime {
                    id: item["slug"].as_str()?.to_string(),
                    provider: "VSMov".into(),
                    title: item["name"].as_str()?.to_string(),
                    cover_url: item["thumb_url"].as_str().unwrap_or_default().to_string(),
                    language: Language::Vietnamese,
                    total_episodes: None,
                    synopsis: None,
                    anilist_id: None,
                })
            })
            .collect())
    }

    async fn get_episodes(&self, anime_id: &str) -> Result<Vec<Episode>> {
        let detail = self.detail(anime_id).await?;
        Ok(Self::parse_episodes(anime_id, &detail))
    }

    async fn get_stream_url(&self, episode_id: &str) -> Result<StreamInfo> {
        let (slug, number) = episode_id
            .split_once(':')
            .context("VSMov episode ID is invalid")?;
        let number: u32 = number.parse().context("VSMov episode ID is invalid")?;
        let detail = self.detail(slug).await?;
        let embed_url = Self::server_items(&detail)
            .find(|item| {
                item["name"]
                    .as_str()
                    .is_some_and(|name| super::parse_episode_number(name) == number)
            })
            .and_then(|item| item["link_embed"].as_str())
            .context("STREAM_NOT_FOUND: VSMov has no player for this episode")?;
        let embed_url = Url::parse(embed_url)?;
        let hash = embed_url
            .path()
            .strip_prefix("/video/")
            .filter(|hash| {
                !hash.is_empty() && hash.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            })
            .context("STREAM_NOT_FOUND: VSMov player link has an unknown format")?;
        anyhow::ensure!(embed_url.scheme() == "https", "VSMov player is not HTTPS");
        let origin = format!("{}/", embed_url.origin().ascii_serialization());
        let embed = self.text(embed_url.as_str(), BASE_URL).await?;
        let video_url = self
            .playable_url(&format!("{origin}stream/{hash}/master.m3u8"), &origin, hash)
            .await?;

        Ok(StreamInfo {
            video_url,
            subtitles: Self::parse_subtitles(&embed, &embed_url),
            qualities: vec!["auto".into()],
            headers: HashMap::from([
                ("Referer".to_string(), origin),
                ("User-Agent".to_string(), USER_AGENT.to_string()),
            ]),
            use_curl: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_episodes_and_vietnamese_subtitle() {
        let detail: Value = serde_json::from_str(
            r#"{"episodes":[{"server_data":[{"name":"2"},{"name":"1"},{"name":"1.5"}]}]}"#,
        )
        .unwrap();
        let numbers: Vec<u32> = VsmovProvider::parse_episodes("x", &detail)
            .iter()
            .map(|episode| episode.number)
            .collect();
        assert_eq!(numbers, vec![1, 2]);

        let embed = "  subtitles: [{\"url\":\"/video/a/subtitle/vie.vtt\",\"code\":\"vie\"},{\"url\":\"/e.vtt\",\"code\":\"eng\"}],\n";
        let origin = Url::parse("https://v7.example/video/a").unwrap();
        let subtitles = VsmovProvider::parse_subtitles(embed, &origin);
        assert_eq!(subtitles.len(), 1);
        assert_eq!(
            subtitles[0].url,
            "https://v7.example/video/a/subtitle/vie.vtt"
        );
    }

    #[test]
    fn unwraps_disguised_segments_and_rejects_local_references() {
        let playlist = "#EXTM3U\n#EXTINF:6,\nhttps://cdn/1.png\n#EXTINF:6,\nhttps://cdn/2.png\n";
        let output = VsmovProvider::unwrap_playlist(playlist, 498).unwrap();
        assert!(output.contains("@498\nhttps://cdn/1.png"));
        assert!(output.contains("@8\nhttps://cdn/2.png"));
        assert!(VsmovProvider::unwrap_playlist("file:///etc/passwd\n", 8).is_err());
        assert!(VsmovProvider::unwrap_playlist("#EXT-X-KEY:URI=\"x\"\n", 8).is_err());

        let mut data = vec![0u8; 600];
        for offset in [20, 208, 396] {
            data[offset] = 0x47;
        }
        assert_eq!(VsmovProvider::transport_stream_offset(&data), Some(20));
    }
}
