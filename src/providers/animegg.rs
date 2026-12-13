//! AnimeGG: plain HTML pages, and an embed page listing MP4 files by quality.

use super::{Anime, Episode, Language, Provider, StreamInfo};
use crate::net;
use anyhow::{Context, Result};
use async_trait::async_trait;
use regex::Regex;
use std::collections::HashMap;
use std::time::Duration;
use url::Url;

const NAME: &str = "AnimeGG";
const SITE: &str = "https://www.animegg.org";

pub struct AnimeGg {
    client: reqwest::Client,
}

impl Default for AnimeGg {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimeGg {
    pub fn new() -> Self {
        Self {
            client: net::client(Duration::from_secs(20)),
        }
    }

    /// Pages on the site only; ids are site paths.
    async fn page(&self, path: &str) -> Result<String> {
        let url = absolute(path)?;
        anyhow::ensure!(url.starts_with(SITE), "AnimeGG link points elsewhere");
        net::text(&self.client, NAME, &url, &[]).await
    }
}

fn absolute(path: &str) -> Result<String> {
    if path.starts_with("https://") || path.starts_with("http://") {
        return Ok(path.to_string());
    }
    Ok(Url::parse(SITE)?.join(path)?.to_string())
}

fn parse_search(html: &str) -> Result<Vec<Anime>> {
    let card = Regex::new(
        r#"(?s)<a\s+href=["'](?P<id>/series/[^"']+)["'][^>]*class=["'][^"']*mse[^"']*["'][^>]*>.*?<img[^>]+src=["'](?P<cover>[^"']+)["'].*?<h2[^>]*>(?P<title>.*?)</h2>.*?Episodes:\s*(?P<episodes>\d+)"#,
    )?;
    card.captures_iter(html)
        .map(|found| {
            let mut anime = Anime::new(NAME, &found["id"], net::strip_tags(&found["title"]));
            anime.cover_url = absolute(&found["cover"])?;
            anime.total_episodes = found["episodes"].parse().ok();
            Ok(anime)
        })
        .collect()
}

fn parse_episodes(html: &str) -> Result<Vec<Episode>> {
    let item = Regex::new(
        r#"(?s)<a\s+href=["'](?P<id>[^"']+)["'][^>]*class=["'][^"']*anm_det_pop[^"']*["'][^>]*>\s*<strong>(?P<label>.*?)</strong>\s*</a>\s*<i[^>]*class=["'][^"']*anititle[^"']*["'][^>]*>(?P<title>.*?)</i>"#,
    )?;
    let number = Regex::new(r"(?i)(\d+)\D*$")?;
    let mut episodes: Vec<Episode> = item
        .captures_iter(html)
        .filter_map(|found| {
            let label = net::strip_tags(&found["label"]);
            let mut episode = Episode::new(&found["id"], number.captures(&label)?[1].parse().ok()?);
            episode.title = Some(net::strip_tags(&found["title"])).filter(|t| !t.is_empty());
            Some(episode)
        })
        .collect();
    episodes.sort_by_key(|e| e.number);
    episodes.dedup_by_key(|e| e.number);
    Ok(episodes)
}

fn parse_embed(html: &str) -> Result<String> {
    let subbed =
        Regex::new(r#"(?s)id=["']subbed-Animegg["'].*?<iframe[^>]+src=["'](?P<url>[^"']+)["']"#)?;
    absolute(
        &subbed
            .captures(html)
            .context("AnimeGG has no subbed player for this episode")?["url"],
    )
}

/// The best quality listed in the embed page.
fn parse_sources(html: &str, embed: &str) -> Result<StreamInfo> {
    let source = Regex::new(
        r#"\{\s*file\s*:\s*["'](?P<url>[^"']+)["']\s*,\s*label\s*:\s*["'](?P<label>[^"']+)["']"#,
    )?;
    let best = source
        .captures_iter(html)
        .filter_map(|found| {
            let quality: u32 = found["label"]
                .chars()
                .filter(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .unwrap_or(0);
            Some((quality, absolute(&found["url"]).ok()?))
        })
        .max_by_key(|(quality, _)| *quality)
        .context("AnimeGG's player lists no video")?;
    Ok(StreamInfo {
        video_url: best.1,
        subtitles: Vec::new(),
        headers: HashMap::from([("Referer".to_string(), embed.to_string())]),
    })
}

#[async_trait]
impl Provider for AnimeGg {
    fn name(&self) -> &'static str {
        NAME
    }

    fn languages(&self) -> &'static [Language] {
        &[Language::English]
    }

    async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        let mut url = Url::parse(&format!("{SITE}/search/"))?;
        url.query_pairs_mut().append_pair("q", query);
        parse_search(&self.page(url.as_str()).await?)
    }

    async fn episodes(&self, anime_id: &str) -> Result<Vec<Episode>> {
        parse_episodes(&self.page(anime_id).await?)
    }

    async fn stream(&self, episode_id: &str, dub: bool) -> Result<StreamInfo> {
        anyhow::ensure!(!dub, "AnimeGG dubs are not supported");
        let embed = parse_embed(&self.page(episode_id).await?)?;
        parse_sources(&self.page(&embed).await?, &embed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_series_episodes_and_the_best_source() {
        let search = r#"<a href="/series/one-piece" class="mse"><img src="/images/op.jpg"><h2>One Piece</h2><div>Episodes: 1167</div></a>"#;
        let items = parse_search(search).unwrap();
        assert_eq!(items[0].title, "One Piece");
        assert_eq!(items[0].cover_url, "https://www.animegg.org/images/op.jpg");
        assert_eq!(items[0].total_episodes, Some(1167));

        let list = r#"<a href="/one-piece-episode-2" class="anm_det_pop"><strong>One Piece Episode 2</strong></a> <i class="anititle">The Great Swordsman</i>"#;
        let episodes = parse_episodes(list).unwrap();
        assert_eq!(
            (episodes[0].number, episodes[0].title.as_deref()),
            (2, Some("The Great Swordsman"))
        );

        let embed = r#"var videoSources = [{file: "/play/op-360/video.mp4", label: "360p"},{file: "/play/op-720/video.mp4", label: "720p"}];"#;
        let stream = parse_sources(embed, "https://www.animegg.org/embed/op").unwrap();
        assert!(stream.video_url.contains("op-720"));
    }
}
