//! Miruro. Its pages carry their data as JavaScript object literals (keys
//! without quotes), so fields are read with patterns rather than a JSON
//! parser.

use super::{Anime, Episode, Language, Provider, StreamInfo, Subtitle};
use crate::net;
use anyhow::{Context, Result};
use async_trait::async_trait;
use regex::Regex;
use std::collections::HashMap;
use std::time::Duration;
use url::Url;

const NAME: &str = "Miruro";
const SITE: &str = "https://miruro.cx";
/// A double-quoted JavaScript string, escapes included.
const STRING: &str = r#""((?:\\.|[^"\\])*)""#;

pub struct Miruro {
    client: reqwest::Client,
}

impl Default for Miruro {
    fn default() -> Self {
        Self::new()
    }
}

impl Miruro {
    pub fn new() -> Self {
        Self {
            client: net::client(Duration::from_secs(20)),
        }
    }

    async fn watch_page(&self, anime_id: &str, episode: &str) -> Result<String> {
        anyhow::ensure!(net::is_slug(anime_id), "Miruro show id is invalid");
        let mut url = Url::parse(&format!("{SITE}/watch/{anime_id}/x"))?;
        url.query_pairs_mut().append_pair("ep", episode);
        net::text(&self.client, NAME, url.as_str(), &[]).await
    }

    /// Whether a stream answers with a playlist, with the headers it needs.
    async fn answers(&self, candidate: &Candidate) -> bool {
        let headers: Vec<(&str, &str)> = candidate
            .headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        tokio::time::timeout(
            Duration::from_secs(8),
            net::text(&self.client, NAME, &candidate.url, &headers),
        )
        .await
        .is_ok_and(|body| body.is_ok_and(|body| body.starts_with("#EXTM3U")))
    }
}

/// A JavaScript string field such as `english:"Frieren"`.
fn field(text: &str, name: &str) -> Option<String> {
    let pattern = Regex::new(&format!("[{{,]{name}:{STRING}")).ok()?;
    let raw = pattern.captures(text)?.get(1)?.as_str();
    Some(serde_json::from_str(&format!("\"{raw}\"")).unwrap_or_else(|_| raw.to_string()))
}

fn parse_search(html: &str) -> Result<Vec<Anime>> {
    let (_, list) = html
        .split_once("items:[")
        .context("Miruro's search page changed")?;
    let list = list.split("],entityItems:").next().unwrap_or(list);
    let anilist = Regex::new(r#"anilist:\["(\d+)"\]"#)?;
    let episodes = Regex::new(r"episode_count:(\d+)")?;
    Ok(list
        .split("},{id:")
        .filter_map(|item| {
            let id = item
                .trim_start_matches("{id:")
                .strip_prefix('"')?
                .split('"')
                .next()?;
            let romaji = field(item, "romaji");
            let mut anime =
                Anime::new(NAME, id, field(item, "english").or_else(|| romaji.clone())?);
            anime.alt_title = romaji;
            anime.cover_url = field(item, "cover_url").unwrap_or_default();
            anime.total_episodes = episodes.captures(item).and_then(|c| c[1].parse().ok());
            anime.synopsis = field(item, "description");
            anime.anilist_id = anilist.captures(item).and_then(|c| c[1].parse().ok());
            Some(anime)
        })
        .collect())
}

/// Whole episode numbers mentioned on a watch page; specials such as 12.5
/// are left out.
fn parse_episodes(anime_id: &str, html: &str) -> Result<Vec<Episode>> {
    let pattern = Regex::new(r"(?:[,{;]number:|\.number=)(\d+)([.]\d+)?")?;
    let mut numbers: Vec<u32> = pattern
        .captures_iter(html)
        .filter(|found| found.get(2).is_none())
        .filter_map(|found| found[1].parse().ok())
        .filter(|&number| number > 0)
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    Ok(numbers
        .into_iter()
        .map(|number| Episode::new(format!("{anime_id}/{number}"), number))
        .collect())
}

struct Candidate {
    url: String,
    headers: HashMap<String, String>,
    subtitles: Vec<Subtitle>,
}

/// HLS streams of the given track kinds ("ssub", "sub", "dub"), best first.
fn parse_streams(html: &str, kinds: &[&str]) -> Result<Vec<Candidate>> {
    let line = html
        .lines()
        .find(|line| line.contains("tracks:["))
        .context("Miruro's page has no streams")?;
    // Subtitle lists may be declared as variables before the tracks.
    let (declared, tracks) = line
        .split_once("tracks:[")
        .context("Miruro's page has no streams")?;
    let tracks = tracks.split("],config:").next().unwrap_or(tracks);
    let track = Regex::new(r#"\{language:"(?P<code>en|vi)[^"]*",(?P<rest>[^}]*)\}"#)?;
    let file = Regex::new(r#"file:"(https://[^"]+)""#)?;
    let variable = Regex::new(r"subtitles:([a-z])[,}]")?;
    let server = Regex::new(
        r#"(?s)\{server:"[^"]*",(?:headers:\{(?P<headers>[^}]*)\},)?.*?streams:\[\{url:"(?P<url>https://[^"]+)",format:"hls""#,
    )?;

    let mut found = Vec::new();
    for kind in kinds {
        let Some(start) = tracks.find(&format!("{{track:\"{kind}\"")) else {
            continue;
        };
        let block = &tracks[start + 1..];
        let block = &block[..block.find("{track:\"").unwrap_or(block.len())];
        for provider in block.split("{provider:\"").skip(1) {
            let mut listed = provider.to_string();
            if let Some(name) = variable.captures(provider) {
                let assigned = Regex::new(&format!(r"{}\[\d+\]=(\{{[^;]*)", &name[1]))?;
                for item in assigned.captures_iter(declared) {
                    listed.push_str(&item[1]);
                }
            }
            // One track per language; the default track beats signs-only ones.
            let mut languages: Vec<(&str, bool, String)> = track
                .captures_iter(&listed)
                .filter_map(|item| {
                    let url = file.captures(&item["rest"])?[1].to_string();
                    let language = if &item["code"] == "vi" {
                        "Vietnamese"
                    } else {
                        "English"
                    };
                    Some((language, !item["rest"].contains("default:true"), url))
                })
                .collect();
            languages.sort();
            languages.dedup_by_key(|(language, ..)| *language);
            let subtitles: Vec<Subtitle> = languages
                .into_iter()
                .map(|(language, _, url)| Subtitle {
                    language: language.into(),
                    url,
                })
                .collect();
            if *kind == "ssub" && subtitles.is_empty() {
                continue;
            }
            for entry in provider.split("{server:\"").skip(1) {
                let entry = format!("{{server:\"{entry}");
                let Some(stream) = server.captures(&entry) else {
                    continue;
                };
                let listed_headers = stream
                    .name("headers")
                    .map(|m| format!("{{{}", m.as_str()))
                    .unwrap_or_default();
                let mut headers =
                    HashMap::from([("User-Agent".to_string(), net::BROWSER.to_string())]);
                for name in ["Referer", "Origin"] {
                    if let Some(value) = field(&listed_headers, name) {
                        headers.insert(name.to_string(), value);
                    }
                }
                found.push(Candidate {
                    url: stream["url"].to_string(),
                    headers,
                    subtitles: subtitles.clone(),
                });
            }
        }
    }
    Ok(found)
}

#[async_trait]
impl Provider for Miruro {
    fn name(&self) -> &'static str {
        NAME
    }

    fn languages(&self) -> &'static [Language] {
        &[Language::English, Language::Vietnamese]
    }

    fn has_dub(&self) -> bool {
        true
    }

    async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        let mut url = Url::parse(&format!("{SITE}/search"))?;
        url.query_pairs_mut().append_pair("q", query);
        parse_search(&net::text(&self.client, NAME, url.as_str(), &[]).await?)
    }

    async fn episodes(&self, anime_id: &str) -> Result<Vec<Episode>> {
        parse_episodes(anime_id, &self.watch_page(anime_id, "1").await?)
    }

    async fn stream(&self, episode_id: &str, dub: bool) -> Result<StreamInfo> {
        let (anime_id, number) = episode_id
            .split_once('/')
            .context("Miruro episode id is invalid")?;
        let html = self.watch_page(anime_id, number).await?;
        let kinds: &[&str] = if dub { &["dub"] } else { &["ssub", "sub"] };
        for candidate in parse_streams(&html, kinds)? {
            if self.answers(&candidate).await {
                return Ok(StreamInfo {
                    video_url: candidate.url,
                    subtitles: candidate.subtitles,
                    headers: candidate.headers,
                });
            }
        }
        anyhow::bail!("Miruro has no working stream for this episode")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_search_and_episodes() {
        let html = r#"items:[{id:"a_1",external_ids:{anilist:["154587"]},title:{romaji:"Sousou",english:"Frieren"},episode_count:28,cover_url:"https://x/c.jpg"},{id:"b2",external_ids:{},title:{romaji:"Only Romaji"},episode_count:1}],entityItems:[]"#;
        let results = parse_search(html).unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "Frieren");
        assert_eq!(results[0].anilist_id, Some(154587));
        assert_eq!(results[1].title, "Only Romaji");

        let episodes = parse_episodes("a_1", r#"a.number=1;{number:2,x:1},{number:2.5}"#).unwrap();
        assert_eq!(
            episodes.iter().map(|e| e.number).collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(episodes[1].id, "a_1/2");
    }

    #[test]
    fn prefers_soft_subtitles_and_reads_declared_tracks() {
        let html = concat!(
            r#"c[0]={language:"ar",file:"https://s/ar.vtt"};c[1]={language:"en",label:"Signs",file:"https://s/signs.vtt",default:false};c[3]={language:"en",label:"English",file:"https://s/en.vtt",default:true};c[2]={language:"vi",label:"Vietnamese",file:"https://s/vi.vtt"};"#,
            r#"tracks:[{track:"dub",providers:[]},{track:"ssub",providers:[{provider:"p",subtitles:c,servers:[{server:"s",headers:{Origin:"https://o",Referer:"https://o/"},embed:null,streams:[{url:"https://cdn/a.m3u8",format:"hls"}]}]}]}],config:{}"#,
        );
        let streams = parse_streams(html, &["ssub", "sub"]).unwrap();
        assert_eq!(streams[0].url, "https://cdn/a.m3u8");
        assert_eq!(streams[0].headers["Referer"], "https://o/");
        assert_eq!(streams[0].subtitles.len(), 2);
        assert_eq!(streams[0].subtitles[0].url, "https://s/en.vtt");
        assert_eq!(streams[0].subtitles[1].language, "Vietnamese");
    }
}
