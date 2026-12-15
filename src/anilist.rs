//! Show details and what is trending, from AniList's public GraphQL API.

use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::time::Duration;

const API: &str = "https://graphql.anilist.co";
const FIELDS: &str = "id idMal title { romaji english } description(asHtml: false) averageScore \
    coverImage { extraLarge large color } bannerImage genres episodes seasonYear format status nextAiringEpisode { episode }";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    pub id: i64,
    pub mal_id: Option<u64>,
    pub title: String,
    pub romaji: Option<String>,
    pub description: Option<String>,
    /// Out of 100.
    pub score: Option<u32>,
    pub cover: Option<String>,
    /// The cover's main colour, as `#rrggbb`.
    pub color: Option<String>,
    pub genres: Vec<String>,
    pub episodes: Option<u32>,
    /// Episodes out so far, while it airs.
    pub aired: Option<u32>,
    pub year: Option<u32>,
    pub format: Option<String>,
    pub airing: bool,
}

#[derive(Clone)]
pub struct AniList {
    client: reqwest::Client,
}

impl Default for AniList {
    fn default() -> Self {
        Self::new()
    }
}

impl AniList {
    pub fn new() -> Self {
        Self {
            client: crate::net::client(Duration::from_secs(10)),
        }
    }

    async fn query(&self, query: &str, variables: Value) -> Result<Value> {
        let response = self
            .client
            .post(API)
            .json(&json!({ "query": query, "variables": variables }))
            .send()
            .await
            .context("AniList did not answer")?;
        let status = response.status();
        anyhow::ensure!(status.is_success(), "AniList answered HTTP {status}");
        response
            .json()
            .await
            .context("AniList sent something that is not JSON")
    }

    pub async fn search(&self, title: &str) -> Result<Vec<Info>> {
        let query = format!("query ($search: String) {{ Page(perPage: 8) {{ media(search: $search, type: ANIME) {{ {FIELDS} }} }} }}");
        let data = self.query(&query, json!({ "search": title })).await?;
        Ok(media_list(&data["data"]["Page"]["media"]))
    }

    /// The best match for a show's name, preferring an exact title.
    pub async fn lookup(&self, title: &str) -> Result<Option<Info>> {
        let wanted = crate::library::normalize(title);
        let found = self.search(title).await?;
        let exact = found.iter().position(|info| {
            crate::library::normalize(&info.title) == wanted
                || info
                    .romaji
                    .as_deref()
                    .is_some_and(|romaji| crate::library::normalize(romaji) == wanted)
        });
        Ok(found.into_iter().nth(exact.unwrap_or(0)))
    }

    pub async fn by_id(&self, id: i64) -> Result<Option<Info>> {
        let query = format!("query ($id: Int) {{ Media(id: $id, type: ANIME) {{ {FIELDS} }} }}");
        let data = self.query(&query, json!({ "id": id })).await?;
        Ok(parse(&data["data"]["Media"]))
    }

    /// What people are watching now.
    pub async fn trending(&self) -> Result<Vec<Info>> {
        let query = format!("{{ Page(perPage: 20) {{ media(type: ANIME, sort: TRENDING_DESC, isAdult: false) {{ {FIELDS} }} }} }}");
        let data = self.query(&query, json!({})).await?;
        Ok(media_list(&data["data"]["Page"]["media"]))
    }

    /// The most popular shows of all time.
    pub async fn popular(&self) -> Result<Vec<Info>> {
        let query = format!("{{ Page(perPage: 20) {{ media(type: ANIME, sort: POPULARITY_DESC, isAdult: false) {{ {FIELDS} }} }} }}");
        let data = self.query(&query, json!({})).await?;
        Ok(media_list(&data["data"]["Page"]["media"]))
    }
}

fn media_list(list: &Value) -> Vec<Info> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(parse)
        .collect()
}

fn parse(media: &Value) -> Option<Info> {
    let id = media["id"].as_i64()?;
    let romaji = media["title"]["romaji"].as_str().map(str::to_string);
    let title = media["title"]["english"]
        .as_str()
        .map(str::to_string)
        .or_else(|| romaji.clone())?;
    Some(Info {
        id,
        mal_id: media["idMal"].as_u64(),
        title,
        romaji,
        description: media["description"]
            .as_str()
            .map(clean_description)
            .filter(|d| !d.is_empty()),
        score: media["averageScore"].as_u64().map(|s| s as u32),
        cover: media["coverImage"]["extraLarge"]
            .as_str()
            .or(media["coverImage"]["large"].as_str())
            .map(str::to_string),
        color: media["coverImage"]["color"].as_str().map(str::to_string),
        genres: media["genres"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|g| g.as_str().map(str::to_string))
            .collect(),
        episodes: media["episodes"].as_u64().map(|n| n as u32),
        aired: media["nextAiringEpisode"]["episode"]
            .as_u64()
            .map(|n| n.saturating_sub(1) as u32),
        year: media["seasonYear"].as_u64().map(|n| n as u32),
        format: media["format"].as_str().map(format_name),
        airing: media["status"] == "RELEASING",
    })
}

fn format_name(format: &str) -> String {
    match format {
        "TV" => "TV".into(),
        "TV_SHORT" => "TV short".into(),
        "MOVIE" => "Movie".into(),
        "SPECIAL" => "Special".into(),
        "OVA" | "ONA" => format.into(),
        "MUSIC" => "Music".into(),
        other => other.to_lowercase(),
    }
}

/// AniList descriptions carry `<br>` and `<i>` tags and a source note.
fn clean_description(text: &str) -> String {
    let text = text
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n");
    let text = crate::net::strip_tags(&text.replace('\n', " \u{1} "));
    let text = text.replace(" \u{1} ", "\n").replace('\u{1}', "\n");
    let mut paragraphs: Vec<&str> = text
        .split('\n')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    paragraphs.retain(|p| !p.starts_with("(Source:") && !p.starts_with("[Written by"));
    paragraphs.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_media() {
        let media = json!({
            "id": 154587, "idMal": 52991,
            "title": {"romaji": "Sousou no Frieren", "english": "Frieren: Beyond Journey's End"},
            "description": "The adventure is over.<br><br>But life goes on.<br><br>(Source: Crunchyroll)",
            "averageScore": 91, "coverImage": {"large": "https://c/l.jpg", "color": "#e4bb6b"},
            "genres": ["Adventure", "Drama"], "episodes": 28, "seasonYear": 2023, "format": "TV", "status": "FINISHED"
        });
        let info = parse(&media).unwrap();
        assert_eq!(info.title, "Frieren: Beyond Journey's End");
        assert_eq!(
            info.description.as_deref(),
            Some("The adventure is over.\nBut life goes on.")
        );
        assert_eq!(
            (info.score, info.episodes, info.year),
            (Some(91), Some(28), Some(2023))
        );
        assert_eq!(info.cover.as_deref(), Some("https://c/l.jpg"));
        assert!(!info.airing);
        assert!(parse(&json!({"id": 1, "title": {}})).is_none());
    }
}
