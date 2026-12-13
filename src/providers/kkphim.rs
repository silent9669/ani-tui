//! KKPhim (phimapi.com): a JSON API with Vietnamese-subtitled HLS streams.

use super::{episode_number, Anime, Episode, Language, Provider, StreamInfo};
use crate::net;
use anyhow::{Context, Result};
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;
use url::Url;

const NAME: &str = "KKPhim";
const API: &str = "https://phimapi.com/v1/api";
const REFERER: &str = "https://phimmoiii.net/";

pub struct KkPhim {
    client: reqwest::Client,
}

impl Default for KkPhim {
    fn default() -> Self {
        Self::new()
    }
}

impl KkPhim {
    pub fn new() -> Self {
        Self {
            client: net::client(Duration::from_secs(12)),
        }
    }

    async fn get(&self, url: &str) -> Result<Value> {
        net::json(&self.client, NAME, url, &[("Referer", REFERER)]).await
    }

    async fn detail(&self, slug: &str) -> Result<Value> {
        anyhow::ensure!(net::is_slug(slug), "KKPhim show id is invalid");
        self.get(&format!("{API}/phim/{slug}?embed=false")).await
    }
}

fn parse_search(response: &Value) -> Vec<Anime> {
    let data = &response["data"];
    let cdn = data["APP_DOMAIN_CDN_IMAGE"]
        .as_str()
        .unwrap_or("https://phimimg.com");
    let image = |path: &str| {
        let path = path.trim();
        match path {
            "" => None,
            _ if path.starts_with("http") => Some(path.to_string()),
            _ => Some(format!(
                "{}/{}",
                cdn.trim_end_matches('/'),
                path.trim_start_matches('/')
            )),
        }
    };
    let mut items: Vec<&Value> = data["items"].as_array().into_iter().flatten().collect();
    // Animation first.
    items.sort_by_key(|item| item["type"] != "hoathinh");
    items
        .into_iter()
        .filter_map(|item| {
            let (slug, name) = (item["slug"].as_str()?, item["name"].as_str()?);
            if slug.is_empty() || name.is_empty() {
                return None;
            }
            let mut anime = Anime::new(NAME, slug, name);
            anime.alt_title = item["origin_name"].as_str().map(str::to_string);
            anime.cover_url = image(item["thumb_url"].as_str().unwrap_or_default())
                .or_else(|| image(item["poster_url"].as_str().unwrap_or_default()))
                .unwrap_or_default();
            anime.total_episodes = item["episode_total"]
                .as_str()
                .and_then(|n| n.trim().parse().ok());
            Some(anime)
        })
        .collect()
}

/// Servers in the order to try: Vietnamese subtitles first.
fn servers(detail: &Value) -> Vec<&Value> {
    let mut servers: Vec<&Value> = detail["data"]["item"]["episodes"]
        .as_array()
        .or(detail["episodes"].as_array())
        .into_iter()
        .flatten()
        .collect();
    servers.sort_by_key(|server| {
        let name = server["server_name"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase();
        !(name.contains("vietsub") || name.contains("hà nội"))
    });
    servers
}

fn parse_episodes(slug: &str, detail: &Value) -> Vec<Episode> {
    let mut episodes: Vec<Episode> = servers(detail)
        .into_iter()
        .flat_map(|server| server["server_data"].as_array().into_iter().flatten())
        .filter_map(|item| {
            let number = episode_number(item["name"].as_str()?);
            (number > 0).then(|| Episode::new(format!("{slug}:{number}"), number))
        })
        .collect();
    episodes.sort_by_key(|e| e.number);
    episodes.dedup_by_key(|e| e.number);
    episodes
}

fn find_stream(detail: &Value, number: u32) -> Option<String> {
    servers(detail)
        .into_iter()
        .flat_map(|server| server["server_data"].as_array().into_iter().flatten())
        .filter(|item| {
            item["name"]
                .as_str()
                .is_some_and(|name| episode_number(name) == number)
        })
        .find_map(|item| {
            let direct = item["link_m3u8"].as_str().filter(|link| !link.is_empty());
            let embedded = item["link_embed"]
                .as_str()
                .map(|link| link.rsplit("url=").next().unwrap_or(link));
            direct
                .or(embedded)
                .filter(|link| link.starts_with("https://"))
                .map(str::to_string)
        })
}

#[async_trait]
impl Provider for KkPhim {
    fn name(&self) -> &'static str {
        NAME
    }

    fn languages(&self) -> &'static [Language] {
        &[Language::Vietnamese]
    }

    async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        let mut url = Url::parse(&format!("{API}/tim-kiem"))?;
        url.query_pairs_mut()
            .append_pair("keyword", query)
            .append_pair("limit", "40");
        Ok(parse_search(&self.get(url.as_str()).await?))
    }

    async fn episodes(&self, anime_id: &str) -> Result<Vec<Episode>> {
        Ok(parse_episodes(anime_id, &self.detail(anime_id).await?))
    }

    async fn stream(&self, episode_id: &str, dub: bool) -> Result<StreamInfo> {
        anyhow::ensure!(!dub, "KKPhim has no dubs");
        let (slug, number) = episode_id
            .split_once(':')
            .context("KKPhim episode id is invalid")?;
        let number: u32 = number.parse().context("KKPhim episode id is invalid")?;
        let video_url = find_stream(&self.detail(slug).await?, number)
            .context("KKPhim has no stream for this episode")?;
        // The subtitles are burned into the picture.
        Ok(StreamInfo {
            video_url,
            subtitles: Vec::new(),
            headers: HashMap::from([
                ("User-Agent".to_string(), net::BROWSER.to_string()),
                ("Referer".to_string(), REFERER.to_string()),
                (
                    "Origin".to_string(),
                    REFERER.trim_end_matches('/').to_string(),
                ),
            ]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_results_episodes_and_streams() {
        let search = json!({"data": {"APP_DOMAIN_CDN_IMAGE": "https://img.example", "items": [
            {"slug": "movie", "name": "Movie", "type": "single", "thumb_url": "upload/m.jpg"},
            {"slug": "frieren", "name": "Frieren", "origin_name": "Sousou no Frieren", "type": "hoathinh", "thumb_url": "https://x/f.jpg", "episode_total": "28"}
        ]}});
        let results = parse_search(&search);
        assert_eq!(results[0].id, "frieren");
        assert_eq!(results[0].total_episodes, Some(28));
        assert_eq!(results[1].cover_url, "https://img.example/upload/m.jpg");

        let detail = json!({"data": {"item": {"episodes": [
            {"server_name": "#Thuyết Minh", "server_data": [{"name": "Tập 01", "link_m3u8": "https://tm/1.m3u8"}]},
            {"server_name": "#Hà Nội (Vietsub)", "server_data": [{"name": "Tập 01", "link_m3u8": "https://vs/1.m3u8"}, {"name": "Tập 02", "link_m3u8": "", "link_embed": "https://p/player?url=https://vs/2.m3u8"}]}
        ]}}});
        assert_eq!(
            parse_episodes("f", &detail)
                .iter()
                .map(|e| e.number)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(
            find_stream(&detail, 1).as_deref(),
            Some("https://vs/1.m3u8")
        );
        assert_eq!(
            find_stream(&detail, 2).as_deref(),
            Some("https://vs/2.m3u8")
        );
        assert_eq!(find_stream(&detail, 3), None);
    }
}
