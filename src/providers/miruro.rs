//! Miruro pages embed their data as JavaScript literals, not JSON, so fields are
//! picked out with patterns (same approach as ani-cli).

use super::{Anime, AnimeProvider, Episode, Language, StreamInfo, Subtitle};
use anyhow::{Context, Result};
use async_trait::async_trait;
use regex::Regex;
use std::collections::HashMap;
use std::time::Duration;
use url::Url;

const BASE_URL: &str = "https://miruro.cx";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";
/// A double-quoted JavaScript string, escapes included.
const JS_STRING: &str = r#""((?:\\.|[^"\\])*)""#;

pub struct MiruroProvider {
    client: reqwest::Client,
}

struct Candidate {
    url: String,
    referer: Option<String>,
    origin: Option<String>,
    subtitles: Vec<Subtitle>,
}

impl Default for MiruroProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl MiruroProvider {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                .user_agent(USER_AGENT)
                .timeout(Duration::from_secs(20))
                .build()
                .expect("failed to build Miruro client"),
        }
    }

    async fn page(&self, url: Url) -> Result<String> {
        let body = self
            .client
            .get(url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .context("PROVIDER_UNAVAILABLE: Miruro request failed")?
            .text()
            .await
            .context("Miruro returned an unreadable response")?;
        anyhow::ensure!(
            !body.contains("<title>Just a moment"),
            "PROVIDER_CAPTCHA: Miruro returned a browser challenge"
        );
        Ok(body)
    }

    async fn watch_page(&self, anime_id: &str, episode: &str) -> Result<String> {
        anyhow::ensure!(
            !anime_id.is_empty()
                && anime_id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "Miruro anime ID is invalid"
        );
        let mut url = Url::parse(&format!("{BASE_URL}/watch/{anime_id}/x"))?;
        url.query_pairs_mut().append_pair("ep", episode);
        self.page(url).await
    }

    fn field(text: &str, name: &str) -> Option<String> {
        let pattern = Regex::new(&format!("[{{,]{name}:{JS_STRING}")).ok()?;
        let raw = pattern.captures(text)?.get(1)?.as_str().to_string();
        Some(serde_json::from_str(&format!("\"{raw}\"")).unwrap_or(raw))
    }

    fn parse_search(html: &str) -> Result<Vec<Anime>> {
        let Some((_, list)) = html.split_once("items:[") else {
            anyhow::bail!("PROVIDER_UNAVAILABLE: Miruro search page layout changed");
        };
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
                let title = Self::field(item, "english").or_else(|| Self::field(item, "romaji"))?;
                Some(Anime {
                    id: id.to_string(),
                    provider: "Miruro".into(),
                    title,
                    alt_title: Self::field(item, "romaji"),
                    cover_url: Self::field(item, "cover_url").unwrap_or_default(),
                    language: Language::English,
                    total_episodes: episodes.captures(item).and_then(|c| c[1].parse().ok()),
                    synopsis: Self::field(item, "description"),
                    anilist_id: anilist.captures(item).and_then(|c| c[1].parse().ok()),
                })
            })
            .collect())
    }

    fn parse_episodes(anime_id: &str, html: &str) -> Result<Vec<Episode>> {
        // Fractional episodes (recaps, specials) are skipped: numbers are whole here.
        let pattern = Regex::new(r"(?:[,{;]number:|\.number=)(\d+)([.]\d+)?")?;
        let mut numbers: Vec<u32> = pattern
            .captures_iter(html)
            .filter(|capture| capture.get(2).is_none())
            .filter_map(|capture| capture[1].parse().ok())
            .filter(|&number| number > 0)
            .collect();
        numbers.sort_unstable();
        numbers.dedup();
        Ok(numbers
            .into_iter()
            .map(|number| Episode {
                id: format!("{anime_id}/{number}"),
                number,
                title: None,
                thumbnail: None,
                aniskip_episode_number: Some(number),
            })
            .collect())
    }

    /// Playable HLS streams of the given track kinds, in preference order.
    fn parse_streams(html: &str, kinds: &[&str]) -> Result<Vec<Candidate>> {
        let line = html
            .lines()
            .find(|line| line.contains("tracks:["))
            .context("STREAM_NOT_FOUND: Miruro page has no tracks")?;
        // Subtitle lists can be hoisted into variables declared before the tracks.
        let (hoisted, tracks) = line
            .split_once("tracks:[")
            .context("STREAM_NOT_FOUND: Miruro page has no tracks")?;
        let tracks = tracks.split("],config:").next().unwrap_or(tracks);
        let track = Regex::new(r#"\{language:"(?P<code>en|vi)[^"]*",(?P<rest>[^}]*)\}"#)?;
        let file = Regex::new(r#"file:"(https://[^"]+)""#)?;
        let variable = Regex::new(r"subtitles:([a-z])[,}]")?;
        let server = Regex::new(
            r#"(?s)\{server:"[^"]*",(?:headers:\{(?P<headers>[^}]*)\},)?.*?streams:\[\{url:"(?P<url>https://[^"]+)",format:"hls""#,
        )?;

        let mut candidates = Vec::new();
        for &kind in kinds {
            let Some(start) = tracks.find(&format!("{{track:\"{kind}\"")) else {
                continue;
            };
            let block = &tracks[start + 1..];
            let block = &block[..block.find("{track:\"").unwrap_or(block.len())];
            for provider in block.split("{provider:\"").skip(1) {
                let mut listed = provider.to_string();
                if let Some(name) = variable.captures(provider) {
                    let declared = Regex::new(&format!(r"{}\[\d+\]=(\{{[^;]*)", &name[1]))?;
                    for capture in declared.captures_iter(hoisted) {
                        listed.push_str(&capture[1]);
                    }
                }
                // One track per language; a default track beats signs-only ones.
                let mut tracks: Vec<_> = track
                    .captures_iter(&listed)
                    .filter_map(|found| {
                        let url = file.captures(&found["rest"])?[1].to_string();
                        let language = if &found["code"] == "vi" {
                            "Vietnamese"
                        } else {
                            "English"
                        };
                        let extra = !found["rest"].contains("default:true");
                        Some((extra, language, url))
                    })
                    .collect();
                tracks.sort_by_key(|(extra, language, _)| (*language, *extra));
                tracks.dedup_by_key(|(_, language, _)| *language);
                let subtitles: Vec<Subtitle> = tracks
                    .into_iter()
                    .map(|(_, language, url)| Subtitle {
                        language: language.into(),
                        url,
                    })
                    .collect();
                if kind == "ssub" && subtitles.is_empty() {
                    continue;
                }
                for found in provider.split("{server:\"").skip(1) {
                    let found = format!("{{server:\"{found}");
                    let Some(capture) = server.captures(&found) else {
                        continue;
                    };
                    let headers = capture
                        .name("headers")
                        .map(|m| format!("{{{}", m.as_str()))
                        .unwrap_or_default();
                    candidates.push(Candidate {
                        url: capture["url"].to_string(),
                        referer: Self::field(&headers, "Referer"),
                        origin: Self::field(&headers, "Origin"),
                        subtitles: subtitles.clone(),
                    });
                }
            }
        }
        Ok(candidates)
    }

    async fn is_playlist(&self, candidate: &Candidate) -> bool {
        let mut request = self.client.get(&candidate.url);
        if let Some(referer) = &candidate.referer {
            request = request.header(reqwest::header::REFERER, referer);
        }
        if let Some(origin) = &candidate.origin {
            request = request.header(reqwest::header::ORIGIN, origin);
        }
        match request.timeout(Duration::from_secs(8)).send().await {
            Ok(response) if response.status().is_success() => response
                .text()
                .await
                .is_ok_and(|body| body.starts_with("#EXTM3U")),
            _ => false,
        }
    }
}

#[async_trait]
impl AnimeProvider for MiruroProvider {
    fn name(&self) -> &str {
        "Miruro"
    }

    fn language(&self) -> Language {
        Language::English
    }

    fn languages(&self) -> Vec<Language> {
        vec![Language::English, Language::Vietnamese]
    }

    async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        let mut url = Url::parse(&format!("{BASE_URL}/search"))?;
        url.query_pairs_mut().append_pair("q", query);
        Self::parse_search(&self.page(url).await?)
    }

    async fn get_episodes(&self, anime_id: &str) -> Result<Vec<Episode>> {
        Self::parse_episodes(anime_id, &self.watch_page(anime_id, "1").await?)
    }

    async fn get_stream_url(&self, episode_id: &str) -> Result<StreamInfo> {
        self.stream(episode_id, &["ssub", "sub"]).await
    }

    async fn get_dubbed_stream_url(&self, episode_id: &str) -> Result<StreamInfo> {
        self.stream(episode_id, &["dub"]).await
    }
}

impl MiruroProvider {
    async fn stream(&self, episode_id: &str, kinds: &[&str]) -> Result<StreamInfo> {
        let (anime_id, number) = episode_id
            .split_once('/')
            .context("Miruro episode ID is invalid")?;
        let html = self.watch_page(anime_id, number).await?;
        for candidate in Self::parse_streams(&html, kinds)? {
            if !self.is_playlist(&candidate).await {
                continue;
            }
            let mut headers = HashMap::from([("User-Agent".to_string(), USER_AGENT.to_string())]);
            if let Some(referer) = candidate.referer {
                headers.insert("Referer".into(), referer);
            }
            if let Some(origin) = candidate.origin {
                headers.insert("Origin".into(), origin);
            }
            return Ok(StreamInfo {
                video_url: candidate.url,
                subtitles: candidate.subtitles,
                qualities: vec!["auto".into()],
                headers,
                use_curl: false,
            });
        }
        anyhow::bail!("STREAM_NOT_FOUND: Miruro has no working stream for this episode")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_search_and_episodes() {
        let html = r#"items:[{id:"a_1",external_ids:{anilist:["154587"]},title:{romaji:"Sousou",english:"Frieren"},episode_count:28,cover_url:"https://x/c.jpg"},{id:"b2",external_ids:{},title:{romaji:"Only Romaji"},episode_count:1}],entityItems:[]"#;
        let results = MiruroProvider::parse_search(html).unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "Frieren");
        assert_eq!(results[0].anilist_id, Some(154587));
        assert_eq!(results[1].id, "b2");
        assert_eq!(results[1].title, "Only Romaji");

        let episodes =
            MiruroProvider::parse_episodes("a_1", r#"a.number=1;{number:2,x:1},{number:2.5}"#)
                .unwrap();
        assert_eq!(episodes.len(), 2);
        assert_eq!(episodes[1].id, "a_1/2");
    }

    #[test]
    fn prefers_soft_subtitled_stream_with_hoisted_track() {
        let html = concat!(
            r#"c[0]={language:"ar",file:"https://s/ar.vtt"};c[1]={language:"en",label:"Signs",file:"https://s/signs.vtt",default:false};c[3]={language:"en",label:"English",file:"https://s/en.vtt",default:true};c[2]={language:"vi",label:"Vietnamese",file:"https://s/vi.vtt"};"#,
            r#"tracks:[{track:"dub",providers:[]},{track:"ssub",providers:[{provider:"p",subtitles:c,servers:[{server:"s",headers:{Origin:"https://o",Referer:"https://o/"},embed:null,streams:[{url:"https://cdn/a.m3u8",format:"hls"}]}]}]}],config:{}"#,
        );
        let streams = MiruroProvider::parse_streams(html, &["ssub", "sub"]).unwrap();
        assert_eq!(streams[0].url, "https://cdn/a.m3u8");
        assert_eq!(streams[0].referer.as_deref(), Some("https://o/"));
        assert_eq!(streams[0].subtitles.len(), 2);
        assert_eq!(streams[0].subtitles[0].url, "https://s/en.vtt");
        assert_eq!(streams[0].subtitles[1].language, "Vietnamese");
    }
}
