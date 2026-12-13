//! HiAnime. Lists come as HTML fragments wrapped in JSON; the stream sits in
//! the embed page of its Zoko server as base64 JSON XORed with a fixed key.

use super::{Anime, Episode, Language, Provider, StreamInfo, Subtitle};
use crate::net;
use anyhow::{Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use regex::Regex;
use std::collections::HashMap;
use std::time::Duration;
use url::Url;

const NAME: &str = "HiAnime";
const SITE: &str = "https://hianime.fm";
const EMBED_KEY: &[u8] = b"otaku-embed-v1";

pub struct HiAnime {
    client: reqwest::Client,
}

impl Default for HiAnime {
    fn default() -> Self {
        Self::new()
    }
}

impl HiAnime {
    pub fn new() -> Self {
        Self {
            client: net::client(Duration::from_secs(20)),
        }
    }

    async fn page(&self, url: &str, referer: &str) -> Result<String> {
        net::text(&self.client, NAME, url, &[("Referer", referer)]).await
    }

    /// The markup the site's own scripts load, wrapped in JSON.
    async fn fragment(&self, path: &str) -> Result<String> {
        let body = self.page(&format!("{SITE}{path}"), SITE).await?;
        let json: serde_json::Value =
            serde_json::from_str(&body).context("HiAnime sent something that is not JSON")?;
        json["html"]
            .as_str()
            .map(str::to_string)
            .context("HiAnime sent an empty list")
    }
}

fn parse_search(html: &str) -> Result<Vec<Anime>> {
    // The sidebar repeats result markup for other shows.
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
            let mut anime = Anime::new(NAME, &found["slug"], net::unescape(&found["title"]));
            anime.alt_title = found.name("romaji").map(|m| net::unescape(m.as_str()));
            anime.cover_url = cover
                .captures(item)
                .map(|c| c[1].to_string())
                .unwrap_or_default();
            anime.total_episodes = episodes.captures(item).and_then(|c| c[1].parse().ok());
            Some(anime)
        })
        .collect())
}

fn parse_episodes(html: &str) -> Result<Vec<Episode>> {
    let item = Regex::new(r#"<a\s[^>]*ep-item[^>]*>"#)?;
    let attribute = |name: &str| Regex::new(&format!(r#"{name}="([^"]*)""#));
    let (number, id, title) = (
        attribute("data-number")?,
        attribute("data-id")?,
        attribute("title")?,
    );
    Ok(item
        .find_iter(html)
        .filter_map(|tag| {
            let tag = tag.as_str();
            let mut episode = Episode::new(
                &id.captures(tag)?[1],
                number.captures(tag)?[1].parse().ok()?,
            );
            episode.title = title.captures(tag).map(|c| net::unescape(&c[1]));
            Some(episode)
        })
        .collect())
}

/// Embed pages for a track ("sub" or "dub") on the servers that can be read.
fn parse_servers(html: &str, track: &str) -> Result<Vec<String>> {
    let server = Regex::new(
        r#"data-type="(?P<track>\w+)"[^>]*?data-server-name="Zoko\w+"[^>]*?data-hash="(?P<hash>[^"]+)""#,
    )?;
    Ok(server
        .captures_iter(html)
        .filter(|found| &found["track"] == track)
        .filter_map(|found| String::from_utf8(STANDARD.decode(&found["hash"]).ok()?).ok())
        .filter(|url| url.starts_with("https://"))
        .collect())
}

fn decode_embed(page: &str) -> Result<serde_json::Value> {
    let blob = Regex::new(r#"window\.__P="([^"]+)""#)?
        .captures(page)
        .context("HiAnime's player page changed")?[1]
        .to_string();
    let bytes: Vec<u8> = STANDARD
        .decode(blob)
        .context("HiAnime's player data is not base64")?
        .iter()
        .zip(EMBED_KEY.iter().cycle())
        .map(|(byte, key)| byte ^ key)
        .collect();
    serde_json::from_slice(&bytes).context("HiAnime's player data is unreadable")
}

/// One track per language. Every track says `lang: "en"`, so the label decides.
fn parse_subtitles(data: &serde_json::Value) -> Vec<Subtitle> {
    let mut tracks: Vec<(&str, bool, String)> = data["subtitles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|track| {
            let label = track["label"].as_str()?;
            let language = ["English", "Vietnamese"]
                .into_iter()
                .find(|l| label.starts_with(l))?;
            Some((
                language,
                track["default"].as_bool() != Some(true),
                track["src"].as_str()?.to_string(),
            ))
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

#[async_trait]
impl Provider for HiAnime {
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
        let mut url = Url::parse(&format!("{SITE}/search"))?;
        url.query_pairs_mut().append_pair("keyword", query);
        parse_search(&self.page(url.as_str(), SITE).await?)
    }

    async fn episodes(&self, anime_id: &str) -> Result<Vec<Episode>> {
        let number = anime_id.rsplit('-').next().unwrap_or_default();
        anyhow::ensure!(
            !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()),
            "HiAnime show id is invalid"
        );
        parse_episodes(
            &self
                .fragment(&format!("/api/theme/episode/list/{number}"))
                .await?,
        )
    }

    async fn stream(&self, episode_id: &str, dub: bool) -> Result<StreamInfo> {
        anyhow::ensure!(
            !episode_id.is_empty() && episode_id.bytes().all(|b| b.is_ascii_digit()),
            "HiAnime episode id is invalid"
        );
        let track = if dub { "dub" } else { "sub" };
        let servers = self
            .fragment(&format!(
                "/api/theme/episode/servers?episodeId={episode_id}"
            ))
            .await?;
        for embed in parse_servers(&servers, track)? {
            // The stream host only answers requests that come from the embed site.
            let referer = format!("{}/", Url::parse(&embed)?.origin().ascii_serialization());
            let Ok(data) = self
                .page(&embed, SITE)
                .await
                .and_then(|page| decode_embed(&page))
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
                .page(video_url, &referer)
                .await
                .is_ok_and(|body| body.starts_with("#EXTM3U"))
            {
                continue;
            }
            return Ok(StreamInfo {
                video_url: video_url.to_string(),
                subtitles: parse_subtitles(&data),
                headers: HashMap::from([
                    ("User-Agent".to_string(), net::BROWSER.to_string()),
                    ("Referer".to_string(), referer),
                ]),
            });
        }
        anyhow::bail!("HiAnime has no working {track} stream for this episode")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_results_but_not_the_sidebar() {
        let html = r#"<div class="flw-item flw-item-big"><img src="https://cdn/a.jpg" class="p"><div class="tick-item tick-eps">28</div>
            <h3 class="film-name"> <a href="https://hianime.fm/frieren-481" title="Frieren: Journey&#039;s End" class="d" data-jname="Sousou no Frieren"> x </a></h3></div>
            <div id="main-sidebar"><div class="flw-item"><h3 class="film-name"><a href="/other-1" title="Other">x</a></h3></div>"#;
        let results = parse_search(html).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, "frieren-481");
        assert_eq!(results[0].title, "Frieren: Journey's End");
        assert_eq!(results[0].alt_title.as_deref(), Some("Sousou no Frieren"));
        assert_eq!(results[0].total_episodes, Some(28));
    }

    #[test]
    fn reads_episodes_and_servers() {
        let html = r#"<a title="The Start" class="ssl-item ep-item" data-number="1" data-id="107257" href="/watch/x?ep=107257">1</a>"#;
        let episodes = parse_episodes(html).unwrap();
        assert_eq!(episodes[0].id, "107257");
        assert_eq!(episodes[0].title.as_deref(), Some("The Start"));

        let embed = STANDARD.encode("https://host.example/stream/1/dub");
        let other = STANDARD.encode("https://other.example/x");
        let html = format!(
            r#"<div data-type="dub" data-server-name="HD-1" data-hash="{other}"></div><div data-type="dub" data-server-name="ZokoAnime" data-hash="{embed}"></div>"#
        );
        assert_eq!(
            parse_servers(&html, "dub").unwrap(),
            ["https://host.example/stream/1/dub"]
        );
        assert!(parse_servers(&html, "sub").unwrap().is_empty());
    }

    #[test]
    fn picks_subtitles_by_label_and_unscrambles() {
        let data = serde_json::json!({"subtitles": [
            {"lang": "en", "label": "Arabic", "src": "https://s/ar.vtt"},
            {"lang": "en", "label": "English", "src": "https://s/signs.vtt"},
            {"lang": "en", "label": "English", "src": "https://s/full.vtt", "default": true},
            {"lang": "en", "label": "Vietnamese", "src": "https://s/vi.vtt"},
        ]});
        let urls: Vec<_> = parse_subtitles(&data).into_iter().map(|t| t.url).collect();
        assert_eq!(urls, ["https://s/full.vtt", "https://s/vi.vtt"]);

        let scrambled: Vec<u8> = br#"{"src":"https://a/master.m3u8"}"#
            .iter()
            .zip(EMBED_KEY.iter().cycle())
            .map(|(byte, key)| byte ^ key)
            .collect();
        let page = format!(
            r#"<script>window.__P="{}";</script>"#,
            STANDARD.encode(scrambled)
        );
        assert_eq!(decode_embed(&page).unwrap()["src"], "https://a/master.m3u8");
    }
}
