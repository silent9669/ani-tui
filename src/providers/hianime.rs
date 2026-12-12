//! HiAnime lists shows; its ZokoAnime server hides the stream in the embed page
//! as XOR-scrambled JSON (same approach as earlier ani-cli releases).

use super::{Anime, AnimeProvider, Episode, Language, StreamInfo, Subtitle};
use anyhow::{Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use regex::Regex;
use std::collections::HashMap;
use std::time::Duration;
use url::Url;

const BASE_URL: &str = "https://hianime.fm";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";
const EMBED_KEY: &[u8] = b"otaku-embed-v1";

pub struct HiAnimeProvider {
    client: reqwest::Client,
}

impl Default for HiAnimeProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl HiAnimeProvider {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                .user_agent(USER_AGENT)
                .timeout(Duration::from_secs(20))
                .build()
                .expect("failed to build HiAnime client"),
        }
    }

    async fn text(&self, url: &str, referer: &str) -> Result<String> {
        let body = self
            .client
            .get(url)
            .header(reqwest::header::REFERER, referer)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .context("PROVIDER_UNAVAILABLE: HiAnime request failed")?
            .text()
            .await
            .context("HiAnime returned an unreadable response")?;
        anyhow::ensure!(
            !body.contains("<title>Just a moment"),
            "PROVIDER_CAPTCHA: HiAnime returned a browser challenge"
        );
        Ok(body)
    }

    /// The markup the site's own scripts load, wrapped in JSON.
    async fn fragment(&self, path: &str) -> Result<String> {
        let body = self.text(&format!("{BASE_URL}{path}"), BASE_URL).await?;
        let json: serde_json::Value =
            serde_json::from_str(&body).context("HiAnime returned invalid JSON")?;
        Ok(json["html"]
            .as_str()
            .context("HiAnime response has no content")?
            .to_string())
    }

    fn parse_search(html: &str) -> Result<Vec<Anime>> {
        // The sidebar repeats the result markup.
        let results = html.split(r#"id="main-sidebar""#).next().unwrap_or(html);
        let link = Regex::new(
            r#"<h3 class="film-name">\s*<a href="[^"]*/(?P<slug>[^"/?]+)"\s+title="(?P<title>[^"]*)"[^>]*?(?:data-jname="(?P<romaji>[^"]*)")?\s*>"#,
        )?;
        let cover = Regex::new(r#"<img[^>]+?(?:data-src|src)="(https://[^"]+)""#)?;
        let episodes = Regex::new(r#"tick-eps[^>]*>\s*(\d+)"#)?;
        Ok(results
            .split(r#"class="flw-item"#)
            .skip(1)
            .filter_map(|item| {
                let found = link.captures(item)?;
                Some(Anime {
                    id: found["slug"].to_string(),
                    provider: "HiAnime".into(),
                    title: unescape(&found["title"]),
                    alt_title: found.name("romaji").map(|name| unescape(name.as_str())),
                    cover_url: cover
                        .captures(item)
                        .map(|c| c[1].to_string())
                        .unwrap_or_default(),
                    language: Language::English,
                    total_episodes: episodes.captures(item).and_then(|c| c[1].parse().ok()),
                    synopsis: None,
                    anilist_id: None,
                })
            })
            .collect())
    }

    fn parse_episodes(html: &str) -> Result<Vec<Episode>> {
        let item = Regex::new(r#"<a\s[^>]*ep-item[^>]*>"#)?;
        let number = Regex::new(r#"data-number="(\d+)""#)?;
        let id = Regex::new(r#"data-id="(\d+)""#)?;
        let title = Regex::new(r#"title="([^"]*)""#)?;
        Ok(item
            .find_iter(html)
            .filter_map(|found| {
                let tag = found.as_str();
                let number: u32 = number.captures(tag)?[1].parse().ok()?;
                Some(Episode {
                    id: id.captures(tag)?[1].to_string(),
                    number,
                    title: title.captures(tag).map(|c| unescape(&c[1])),
                    thumbnail: None,
                    aniskip_episode_number: Some(number),
                })
            })
            .collect())
    }

    /// Embed pages for the wanted track, on the server we can read.
    fn parse_servers(html: &str, track: &str) -> Result<Vec<String>> {
        let server = Regex::new(
            r#"data-type="(?P<track>\w+)"[^>]*?data-server-name="Zoko\w+"[^>]*?data-hash="(?P<hash>[^"]+)""#,
        )?;
        Ok(server
            .captures_iter(html)
            .filter(|found| &found["track"] == track)
            .filter_map(|found| {
                let decoded = STANDARD.decode(&found["hash"]).ok()?;
                String::from_utf8(decoded).ok()
            })
            .filter(|url| url.starts_with("https://"))
            .collect())
    }

    fn decode_embed(page: &str) -> Result<serde_json::Value> {
        let blob = Regex::new(r#"window\.__P="([^"]+)""#)?
            .captures(page)
            .context("STREAM_NOT_FOUND: HiAnime embed layout changed")?[1]
            .to_string();
        let bytes: Vec<u8> = STANDARD
            .decode(blob)
            .context("HiAnime embed data is not base64")?
            .iter()
            .zip(EMBED_KEY.iter().cycle())
            .map(|(byte, key)| byte ^ key)
            .collect();
        serde_json::from_slice(&bytes).context("HiAnime embed data is unreadable")
    }

    /// One track per language. The `lang` field says "en" for every track, so
    /// the label decides.
    fn parse_subtitles(data: &serde_json::Value) -> Vec<Subtitle> {
        let mut tracks: Vec<_> = data["subtitles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|track| {
                let label = track["label"].as_str()?;
                let language = ["English", "Vietnamese"]
                    .into_iter()
                    .find(|language| label.starts_with(language))?;
                let extra = track["default"].as_bool() != Some(true);
                Some((language, extra, track["src"].as_str()?.to_string()))
            })
            .collect();
        tracks.sort();
        tracks.dedup_by_key(|(language, ..)| *language);
        tracks
            .into_iter()
            .map(|(language, _, url)| Subtitle {
                language: language.into(),
                url,
            })
            .collect()
    }

    async fn stream(&self, episode_id: &str, track: &str) -> Result<StreamInfo> {
        anyhow::ensure!(
            !episode_id.is_empty() && episode_id.chars().all(|c| c.is_ascii_digit()),
            "HiAnime episode ID is invalid"
        );
        let servers = self
            .fragment(&format!(
                "/api/theme/episode/servers?episodeId={episode_id}"
            ))
            .await?;
        for embed in Self::parse_servers(&servers, track)? {
            // The stream host checks that requests come from the embed site.
            let referer = format!("{}/", Url::parse(&embed)?.origin().ascii_serialization());
            let Ok(data) = self
                .text(&embed, BASE_URL)
                .await
                .and_then(|page| Self::decode_embed(&page))
            else {
                continue;
            };
            let Some(video_url) = data["src"]
                .as_str()
                .filter(|url| url.starts_with("https://"))
            else {
                continue;
            };
            if !self
                .text(video_url, &referer)
                .await
                .is_ok_and(|playlist| playlist.starts_with("#EXTM3U"))
            {
                continue;
            }
            let subtitles = Self::parse_subtitles(&data);
            return Ok(StreamInfo {
                video_url: video_url.to_string(),
                subtitles,
                qualities: vec!["auto".into()],
                headers: HashMap::from([
                    ("User-Agent".to_string(), USER_AGENT.to_string()),
                    ("Referer".to_string(), referer),
                ]),
                use_curl: false,
            });
        }
        anyhow::bail!("STREAM_NOT_FOUND: HiAnime has no working {track} stream for this episode")
    }
}

fn unescape(text: &str) -> String {
    text.replace("&#039;", "'")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

#[async_trait]
impl AnimeProvider for HiAnimeProvider {
    fn name(&self) -> &str {
        "HiAnime"
    }

    fn language(&self) -> Language {
        Language::English
    }

    async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        let mut url = Url::parse(&format!("{BASE_URL}/search"))?;
        url.query_pairs_mut().append_pair("keyword", query);
        Self::parse_search(&self.text(url.as_str(), BASE_URL).await?)
    }

    async fn get_episodes(&self, anime_id: &str) -> Result<Vec<Episode>> {
        let number = anime_id.rsplit('-').next().unwrap_or(anime_id);
        anyhow::ensure!(
            !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()),
            "HiAnime anime ID is invalid"
        );
        let html = self
            .fragment(&format!("/api/theme/episode/list/{number}"))
            .await?;
        Self::parse_episodes(&html)
    }

    async fn get_stream_url(&self, episode_id: &str) -> Result<StreamInfo> {
        self.stream(episode_id, "sub").await
    }

    async fn get_dubbed_stream_url(&self, episode_id: &str) -> Result<StreamInfo> {
        self.stream(episode_id, "dub").await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_search_results_without_the_sidebar() {
        let html = r#"<div class="flw-item flw-item-big"><img src="https://cdn/a.jpg" class="p"><div class="tick-item tick-eps">28</div>
            <h3 class="film-name"> <a href="https://hianime.fm/frieren-481" title="Frieren: Journey&#039;s End" class="d" data-jname="Sousou no Frieren"> x </a></h3></div>
            <div id="main-sidebar"><div class="flw-item"><h3 class="film-name"><a href="/other-1" title="Other">x</a></h3></div>"#;
        let results = HiAnimeProvider::parse_search(html).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, "frieren-481");
        assert_eq!(results[0].title, "Frieren: Journey's End");
        assert_eq!(results[0].alt_title.as_deref(), Some("Sousou no Frieren"));
        assert_eq!(results[0].total_episodes, Some(28));
    }

    #[test]
    fn parses_episodes_and_servers() {
        let html = r#"<a title="The Start" class="ssl-item ep-item" data-number="1" data-id="107257" href="/watch/x?ep=107257">1</a>"#;
        let episodes = HiAnimeProvider::parse_episodes(html).unwrap();
        assert_eq!(episodes[0].id, "107257");
        assert_eq!(episodes[0].title.as_deref(), Some("The Start"));

        let embed = STANDARD.encode("https://host.example/stream/1/dub");
        let other = STANDARD.encode("https://other.example/x");
        let html = format!(
            r#"<div data-type="dub" data-server-name="HD-1" data-hash="{other}"></div><div data-type="dub" data-server-name="ZokoAnime" data-hash="{embed}"></div>"#
        );
        assert_eq!(
            HiAnimeProvider::parse_servers(&html, "dub").unwrap(),
            ["https://host.example/stream/1/dub"]
        );
        assert!(HiAnimeProvider::parse_servers(&html, "sub")
            .unwrap()
            .is_empty());
    }

    #[test]
    fn picks_subtitles_by_label() {
        let data = serde_json::json!({"subtitles": [
            {"lang": "en", "label": "Arabic", "src": "https://s/ar.vtt"},
            {"lang": "en", "label": "English", "src": "https://s/signs.vtt"},
            {"lang": "en", "label": "English", "src": "https://s/full.vtt", "default": true},
            {"lang": "en", "label": "Vietnamese", "src": "https://s/vi.vtt"},
        ]});
        let urls: Vec<_> = HiAnimeProvider::parse_subtitles(&data)
            .into_iter()
            .map(|track| track.url)
            .collect();
        assert_eq!(urls, ["https://s/full.vtt", "https://s/vi.vtt"]);
    }

    #[test]
    fn unscrambles_the_embed_data() {
        let scrambled: Vec<u8> = br#"{"src":"https://a/master.m3u8"}"#
            .iter()
            .zip(EMBED_KEY.iter().cycle())
            .map(|(byte, key)| byte ^ key)
            .collect();
        let page = format!(
            r#"<script>window.__P="{}";</script>"#,
            STANDARD.encode(scrambled)
        );
        let data = HiAnimeProvider::decode_embed(&page).unwrap();
        assert_eq!(data["src"], "https://a/master.m3u8");
    }
}
