//! AniZone. Search results and the player settings are JSON inside
//! `JSON.parse('…')` calls; older pages put the stream on a `<media-player>`.

use super::{Anime, Episode, Language, Provider, StreamInfo, Subtitle};
use crate::net;
use anyhow::{Context, Result};
use async_trait::async_trait;
use regex::Regex;
use std::collections::HashMap;
use std::time::Duration;
use url::Url;

const NAME: &str = "AniZone";
const SITE: &str = "https://anizone.to";

pub struct AniZone {
    client: reqwest::Client,
}

impl Default for AniZone {
    fn default() -> Self {
        Self::new()
    }
}

impl AniZone {
    pub fn new() -> Self {
        Self {
            client: net::client(Duration::from_secs(30)),
        }
    }

    async fn page(&self, path: &str) -> Result<String> {
        net::text(&self.client, NAME, &format!("{SITE}{path}"), &[]).await
    }
}

/// The JSON inside `JSON.parse('…')`: a JavaScript string holding JSON.
fn decode_payload(payload: &str) -> Result<serde_json::Value> {
    let inner: String = serde_json::from_str(&format!("\"{payload}\""))
        .context("AniZone sent an unreadable player")?;
    serde_json::from_str(&inner).context("AniZone sent an unreadable player")
}

fn parse_search(html: &str) -> Result<Vec<Anime>> {
    let payload = Regex::new(r"(?s)items:\s*JSON\.parse\('(?P<payload>.*?)'\)")?
        .captures(html)
        .and_then(|found| found.name("payload"))
        .context("AniZone's search page changed")?;
    Ok(decode_payload(payload.as_str())?
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let mut anime = Anime::new(NAME, item["slug"].as_str()?, item["main_title"].as_str()?);
            anime.cover_url = item["cover"].as_str().unwrap_or_default().to_string();
            anime.total_episodes = item["episode_count"]
                .as_u64()
                .and_then(|n| n.try_into().ok());
            Some(anime)
        })
        .collect())
}

fn episode_count(html: &str) -> Result<u32> {
    Regex::new(r"(?P<count>[0-9,]+) Episodes?</span>")?
        .captures(html)
        .and_then(|found| found["count"].replace(',', "").parse().ok())
        .context("AniZone shows no episode count")
}

/// Drops the release group some titles start with, such as "[ToonsHub] ".
fn without_group(title: &str) -> String {
    title
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
        .map_or(title, |(_, name)| name.trim_start())
        .to_string()
}

fn parse_stream(html: &str) -> Result<StreamInfo> {
    let player = Regex::new(r#"(?s)vidstackPlayer\(JSON\.parse\('(?P<payload>.*?)'\)\)"#)?
        .captures(html)
        .and_then(|found| found.name("payload"))
        .map(|payload| decode_payload(payload.as_str()))
        .transpose()?;
    let video_url = match &player {
        Some(player) => player["src"].as_str().map(str::to_string),
        None => Regex::new(r#"<media-player[^>]+src="(?P<url>https?://[^"]+)""#)?
            .captures(html)
            .map(|found| found["url"].to_string()),
    }
    .context("AniZone has no player for this episode")?;

    let mut subtitles: Vec<Subtitle> = match &player {
        Some(player) => player["subtitles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|track| {
                Some(Subtitle {
                    language: without_group(track["title"].as_str()?),
                    url: track["file"].as_str()?.to_string(),
                })
            })
            .collect(),
        None => Regex::new(
            r#"<track\s+src=(?:"(?P<quoted>https?://[^"]+)"|(?P<plain>https?://[^\s>]+))[^>]*data-type="ass"[^>]*label="(?P<label>[^"]+)""#,
        )?
        .captures_iter(html)
        .filter_map(|found| {
            let url = found.name("quoted").or_else(|| found.name("plain"))?.as_str().to_string();
            Some(Subtitle { language: net::unescape(&found["label"]), url })
        })
        .collect(),
    };
    subtitles.retain(|track| track.language.to_ascii_lowercase().starts_with("english"));
    // Full dialogue first; signs-only tracks last.
    subtitles.sort_by_key(|track| {
        let label = track.language.to_ascii_lowercase();
        match () {
            _ if label.contains("full subtitles") => 0,
            _ if label.contains("signs") || label.contains("songs") => 3,
            _ if label.contains("(cc)") => 2,
            _ => 1,
        }
    });
    anyhow::ensure!(
        !subtitles.is_empty(),
        "AniZone has no English subtitles for this episode"
    );
    Ok(StreamInfo {
        video_url,
        subtitles,
        headers: HashMap::from([
            ("Referer".to_string(), format!("{SITE}/")),
            ("User-Agent".to_string(), net::BROWSER.to_string()),
        ]),
    })
}

#[async_trait]
impl Provider for AniZone {
    fn name(&self) -> &'static str {
        NAME
    }

    fn languages(&self) -> &'static [Language] {
        &[Language::English]
    }

    async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        let mut url = Url::parse(&format!("{SITE}/anime"))?;
        url.query_pairs_mut().append_pair("search", query);
        parse_search(&net::text(&self.client, NAME, url.as_str(), &[]).await?)
    }

    async fn episodes(&self, anime_id: &str) -> Result<Vec<Episode>> {
        anyhow::ensure!(net::is_slug(anime_id), "AniZone show id is invalid");
        let count = episode_count(&self.page(&format!("/anime/{anime_id}")).await?)?;
        Ok((1..=count)
            .map(|number| Episode::new(format!("{anime_id}/{number}"), number))
            .collect())
    }

    async fn stream(&self, episode_id: &str, dub: bool) -> Result<StreamInfo> {
        anyhow::ensure!(!dub, "AniZone has no dubs");
        let (anime_id, number) = episode_id
            .split_once('/')
            .context("AniZone episode id is invalid")?;
        anyhow::ensure!(
            net::is_slug(anime_id)
                && !number.is_empty()
                && number.bytes().all(|b| b.is_ascii_digit()),
            "AniZone episode id is invalid"
        );
        parse_stream(&self.page(&format!("/anime/{anime_id}/{number}")).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_search_and_episode_count() {
        let search = r#"items: JSON.parse('[{\u0022slug\u0022:\u0022uyyyn4kf\u0022,\u0022main_title\u0022:\u0022One Piece\u0022,\u0022cover\u0022:\u0022https://anizone.to/c.jpg\u0022,\u0022episode_count\u0022:1184}]'),"#;
        let results = parse_search(search).unwrap();
        assert_eq!(
            (results[0].id.as_str(), results[0].title.as_str()),
            ("uyyyn4kf", "One Piece")
        );
        assert_eq!(results[0].total_episodes, Some(1184));
        assert_eq!(
            episode_count(r#"<span class="inline-block">1,173 Episodes</span>"#).unwrap(),
            1173
        );
        assert_eq!(
            without_group("[ToonsHub] English (United States)"),
            "English (United States)"
        );
    }

    #[test]
    fn reads_both_player_layouts() {
        let old = r#"<media-player src="https://cdn.example/master.m3u8"><track src=https://cdn.example/subtitles/signs_en.ass data-type="ass" kind="subtitles" label="English - Signs/Songs" srclang="en" /><track src=https://cdn.example/subtitles/full_en.ass data-type="ass" kind="subtitles" label="English - Full Subtitles" srclang="en" default />"#;
        let stream = parse_stream(old).unwrap();
        assert_eq!(stream.video_url, "https://cdn.example/master.m3u8");
        assert_eq!(stream.subtitles[0].language, "English - Full Subtitles");

        let new = r#"<div x-data="vidstackPlayer(JSON.parse('{\u0022src\u0022:\u0022https:\\/\\/cdn.example\\/master.m3u8\u0022,\u0022subtitles\u0022:[{\u0022title\u0022:\u0022English\u0022,\u0022format\u0022:\u0022ass\u0022,\u0022file\u0022:\u0022https:\\/\\/cdn.example\\/sub.ass\u0022}]}'))"></div>"#;
        let stream = parse_stream(new).unwrap();
        assert_eq!(stream.subtitles[0].url, "https://cdn.example/sub.ass");
    }
}
