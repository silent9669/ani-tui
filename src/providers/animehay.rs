//! AnimeHay: Vietnamese-subtitled anime. The site moves between numbered
//! domains, which its old address lists; ids are paths, so they outlive a
//! move. Its own "AHS" player names a plain HLS playlist.

use super::{Anime, Episode, Language, Provider, StreamInfo};
use crate::net;
use anyhow::{Context, Result};
use async_trait::async_trait;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;
use url::Url;

const NAME: &str = "AnimeHay";
/// The old address, which lists where the site lives now.
const HOME: &str = "https://animehay.tv";
const FALLBACK: &str = "https://animehay21.site";

pub struct AnimeHay {
    client: reqwest::Client,
    site: OnceLock<String>,
}

impl Default for AnimeHay {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimeHay {
    pub fn new() -> Self {
        Self {
            client: net::client(Duration::from_secs(15)),
            site: OnceLock::new(),
        }
    }

    /// The first listed domain that answers.
    async fn site(&self) -> String {
        if let Some(site) = self.site.get() {
            return site.clone();
        }
        let listed = net::text(&self.client, NAME, HOME, &[])
            .await
            .map(|home| parse_domains(&home))
            .unwrap_or_default();
        let mut site = FALLBACK.to_string();
        for candidate in listed {
            let answers = self
                .client
                .get(&candidate)
                .send()
                .await
                .is_ok_and(|r| r.status().is_success());
            if answers {
                site = candidate;
                break;
            }
        }
        self.site.get_or_init(|| site).clone()
    }

    /// A show ("thong-tin-phim") or episode ("xem-phim") page.
    async fn page(&self, kind: &str, path: &str) -> Result<String> {
        anyhow::ensure!(net::is_slug(path), "AnimeHay id is invalid");
        let site = self.site().await;
        net::text(
            &self.client,
            NAME,
            &format!("{site}/{kind}/{path}.html"),
            &[("Referer", &format!("{site}/"))],
        )
        .await
    }
}

fn parse_domains(home: &str) -> Vec<String> {
    let Some(data) = Regex::new(r"var D = (\{.*?\});")
        .ok()
        .and_then(|pattern| pattern.captures(home))
        .and_then(|found| serde_json::from_str::<Value>(&found[1]).ok())
    else {
        return Vec::new();
    };
    std::iter::once(&data["main"])
        .chain(data["alts"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .filter(|site| {
            Url::parse(site).is_ok_and(|url| {
                url.scheme() == "https"
                    && url.host_str().is_some_and(|host| host.contains("animehay"))
            })
        })
        .map(|site| site.trim_end_matches('/').to_string())
        .collect()
}

/// The last path part without ".html": "sousou-no-frieren-3888".
fn path_id(url: &str) -> Option<String> {
    let id = url.rsplit('/').next()?.strip_suffix(".html")?;
    net::is_slug(id).then(|| id.to_string())
}

fn parse_search(response: &Value) -> Vec<Anime> {
    response["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = path_id(item["url"].as_str()?)?;
            let mut anime = Anime::new(NAME, id, net::unescape(item["name"].as_str()?));
            anime.cover_url = item["poster"].as_str().unwrap_or_default().to_string();
            // "5/12": five out so far.
            anime.total_episodes = item["label"]
                .as_str()
                .and_then(|label| label.split('/').next())
                .and_then(|n| n.trim().parse().ok());
            Some(anime)
        })
        .collect()
}

fn parse_episodes(html: &str) -> Result<Vec<Episode>> {
    let link = Regex::new(r#"/xem-phim/([a-z0-9\-]+-tap-(\d+)-\d+)\.html""#)?;
    let mut episodes: Vec<Episode> = link
        .captures_iter(html)
        .filter_map(|found| Some(Episode::new(&found[1], found[2].parse().ok()?)))
        .filter(|episode| episode.number > 0)
        .collect();
    episodes.sort_by_key(|e| e.number);
    episodes.dedup_by_key(|e| e.number);
    Ok(episodes)
}

/// The site's own player, the one with a plain playlist.
fn parse_player(html: &str) -> Option<String> {
    let server = Regex::new(r#"'AHS'\s*:\s*'(https://[^']+)'"#).ok()?;
    Some(server.captures(html)?[1].to_string())
}

fn parse_playlist(embed: &str) -> Option<String> {
    let playlist = Regex::new(r#"M3U8_URL\s*=\s*"(https://[^"]+)""#).ok()?;
    Some(playlist.captures(embed)?[1].to_string())
}

#[async_trait]
impl Provider for AnimeHay {
    fn name(&self) -> &'static str {
        NAME
    }

    fn languages(&self) -> &'static [Language] {
        &[Language::Vietnamese]
    }

    async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        let site = self.site().await;
        let response = self
            .client
            .post(format!("{site}/api"))
            .header("Referer", format!("{site}/"))
            .json(&json!({ "action": "live_search", "keyword": query }))
            .send()
            .await
            .context("AnimeHay did not answer")?;
        let status = response.status();
        anyhow::ensure!(status.is_success(), "AnimeHay answered HTTP {status}");
        let response: Value = response
            .json()
            .await
            .context("AnimeHay sent something that is not JSON")?;
        Ok(parse_search(&response))
    }

    async fn episodes(&self, anime_id: &str) -> Result<Vec<Episode>> {
        parse_episodes(&self.page("thong-tin-phim", anime_id).await?)
    }

    async fn stream(&self, episode_id: &str, dub: bool) -> Result<StreamInfo> {
        anyhow::ensure!(!dub, "AnimeHay has no English dubs");
        anyhow::ensure!(
            episode_id.contains("-tap-"),
            "AnimeHay episode id is invalid"
        );
        let player = parse_player(&self.page("xem-phim", episode_id).await?)
            .context("AnimeHay has no player of its own for this episode")?;
        let site = self.site().await;
        let embed = net::text(
            &self.client,
            NAME,
            &player,
            &[("Referer", &format!("{site}/"))],
        )
        .await?;
        let video_url = parse_playlist(&embed).context("AnimeHay's player changed")?;
        let referer = format!("{}/", Url::parse(&player)?.origin().ascii_serialization());
        // The subtitles are burned into the picture.
        Ok(StreamInfo {
            video_url,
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

    #[test]
    fn finds_where_the_site_lives() {
        let home = r#"<script> var D = {"main":"https://animehay17.site","alts":["https://animehay18.site/","http://plain.site","https://evil.example"],"tail":"/"}; </script>"#;
        assert_eq!(
            parse_domains(home),
            ["https://animehay17.site", "https://animehay18.site"]
        );
        assert!(parse_domains("<html></html>").is_empty());
    }

    #[test]
    fn reads_search_episodes_and_player() {
        let search = json!({"ok": true, "items": [
            {"id": 3888, "name": "Sousou no Frieren", "url": "https://animehay21.site/thong-tin-phim/sousou-no-frieren-3888.html",
             "poster": "https://animehay21.site/upload/poster/3888.jpg", "label": "28/28"},
            {"id": 1, "name": "Bad", "url": "https://animehay21.site/thong-tin-phim/x", "label": "1/1"}
        ]});
        let results = parse_search(&search);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, "sousou-no-frieren-3888");
        assert_eq!(results[0].total_episodes, Some(28));

        let show = r#"<a href="https://animehay21.site/xem-phim/sousou-no-frieren-tap-2-59300.html">02</a>
            <a href="https://animehay21.site/xem-phim/sousou-no-frieren-tap-1-59246.html">01</a>
            <a href="https://animehay21.site/xem-phim/sousou-no-frieren-tap-1-59246.html" class="aim-btn-first">
            <a href="https://animehay21.site/xem-phim/sousou-no-frieren-tap-12-5-59999.html">12.5</a>"#;
        let episodes = parse_episodes(show).unwrap();
        assert_eq!(
            episodes.iter().map(|e| e.number).collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(episodes[0].id, "sousou-no-frieren-tap-1-59246");

        let watch = "var $wp_servers = {\n 'AHS': 'https://main.vipah06.xyz/embed/60425',\n 'HY': 'https://abyss.ahay.stream/x',\n};";
        assert_eq!(
            parse_player(watch).as_deref(),
            Some("https://main.vipah06.xyz/embed/60425")
        );
        assert_eq!(
            parse_playlist(r#"var M3U8_URL = "https://s5.vipah06.xyz/hls/60425/master.m3u8";"#)
                .as_deref(),
            Some("https://s5.vipah06.xyz/hls/60425/master.m3u8")
        );
    }
}
