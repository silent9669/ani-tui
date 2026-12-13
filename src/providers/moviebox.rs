//! MovieBox, through the API its Android app uses. Every request is signed
//! (HMAC-MD5 over the method, body hash and sorted query) and carries a
//! token the first request hands out.

use super::{Anime, Episode, Language, Provider, StreamInfo, Subtitle};
use anyhow::{Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use hmac::{Hmac, Mac};
use md5::{Digest, Md5};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const NAME: &str = "MovieBox";
const HOSTS: [&str; 3] = [
    "https://api4.aoneroom.com",
    "https://api5.aoneroom.com",
    "https://api6.aoneroom.com",
];
/// The app's signing key, base64 of base64.
const KEY: &str = "NzZpUmwwN3MweFNOOWpxbUVXQXQ3OUVCSlp1bElRSXNWNjRGWnIyTw==";
const APP: &str = "com.community.oneroom/50020052 (Linux; U; Android 16; en_IN; sdk_gphone64_x86_64; Build/BP22.250325.006; Cronet/133.0.6876.3)";

/// An episode id: which edition, season and episode.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EpisodeRef {
    subject_id: String,
    season: u32,
    episode: u32,
}

pub struct MovieBox {
    client: reqwest::Client,
    tokens: tokio::sync::Mutex<HashMap<&'static str, String>>,
}

impl Default for MovieBox {
    fn default() -> Self {
        Self::new()
    }
}

impl MovieBox {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .build()
                .unwrap_or_default(),
            tokens: tokio::sync::Mutex::new(HashMap::new()),
        }
    }

    async fn token(&self, host: &'static str) -> Result<String> {
        if let Some(token) = self.tokens.lock().await.get(host) {
            return Ok(token.clone());
        }
        let url =
            Url::parse(host)?.join("/wefeed-mobile-bff/tab-operating?page=1&tabId=0&version=")?;
        let response = self
            .client
            .get(url.clone())
            .headers(signed(&Method::GET, &url, None, None, None)?)
            .send()
            .await
            .context("MovieBox did not answer")?;
        anyhow::ensure!(
            response.status().is_success(),
            "MovieBox refused to sign in (HTTP {})",
            response.status()
        );
        let user: Value = serde_json::from_str(
            response
                .headers()
                .get("x-user")
                .context("MovieBox sent no token")?
                .to_str()?,
        )?;
        let token = user["token"]
            .as_str()
            .context("MovieBox sent no token")?
            .to_string();
        self.tokens.lock().await.insert(host, token.clone());
        Ok(token)
    }

    /// Tries each API host in turn.
    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        play_mode: Option<&str>,
    ) -> Result<Value> {
        let body = body.map(|body| body.to_string());
        let mut failures = Vec::new();
        for host in HOSTS {
            match self
                .call_at(host, &method, path, body.as_deref(), play_mode)
                .await
            {
                Ok(value) => return Ok(value),
                Err(error) => failures.push(format!("{error:#}")),
            }
        }
        anyhow::bail!("MovieBox is unavailable: {}", failures.join("; "))
    }

    async fn call_at(
        &self,
        host: &'static str,
        method: &Method,
        path: &str,
        body: Option<&str>,
        play_mode: Option<&str>,
    ) -> Result<Value> {
        let url = Url::parse(host)?.join(path)?;
        let token = self.token(host).await?;
        let mut request = self
            .client
            .request(method.clone(), url.clone())
            .headers(signed(method, &url, body, play_mode, Some(&token))?);
        if let Some(body) = body {
            request = request.body(body.to_string());
        }
        let response = request.send().await.context("MovieBox did not answer")?;
        let status = response.status();
        let value: Value = serde_json::from_str(&response.text().await?)
            .context("MovieBox sent something that is not JSON")?;
        let code = value["code"].as_i64().unwrap_or_default();
        if !status.is_success() || code != 0 {
            let message = value["message"]
                .as_str()
                .or(value["msg"].as_str())
                .unwrap_or("request failed");
            anyhow::bail!("MovieBox HTTP {status}, code {code}: {message}");
        }
        Ok(value)
    }
}

fn md5_hex(input: &[u8]) -> String {
    Md5::digest(input)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn canonical(
    method: &Method,
    url: &Url,
    body: Option<&str>,
    timestamp: u64,
    content_type: &str,
) -> String {
    let mut query: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    query.sort();
    let path = if query.is_empty() {
        url.path().to_string()
    } else {
        let pairs: Vec<String> = query.into_iter().map(|(k, v)| format!("{k}={v}")).collect();
        format!("{}?{}", url.path(), pairs.join("&"))
    };
    let (hash, length) = body.map_or((String::new(), String::new()), |body| {
        (md5_hex(body.as_bytes()), body.len().to_string())
    });
    format!(
        "{}\napplication/json\n{content_type}\n{length}\n{timestamp}\n{hash}\n{path}",
        method.as_str()
    )
}

fn signed(
    method: &Method,
    url: &Url,
    body: Option<&str>,
    play_mode: Option<&str>,
    token: Option<&str>,
) -> Result<HeaderMap> {
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let content_type = if method == Method::POST {
        "application/json; charset=utf-8"
    } else {
        "application/json"
    };
    let key = STANDARD.decode(String::from_utf8(STANDARD.decode(KEY)?)?.trim())?;
    let mut mac = Hmac::<Md5>::new_from_slice(&key).context("invalid MovieBox key")?;
    mac.update(canonical(method, url, body, timestamp, content_type).as_bytes());
    let signature = STANDARD.encode(mac.finalize().into_bytes());
    let reversed: String = timestamp.to_string().chars().rev().collect();
    let client_info = json!({
        "package_name": "com.community.oneroom", "version_name": "3.0.05.0711.03", "version_code": 50020052,
        "os": "android", "os_version": "16", "device_id": "da2b99c821e6ea023e4be55b54d5f7d8",
        "install_store": "ps", "gaid": "d7578036d13336cc", "brand": "google", "model": "sdk_gphone64_x86_64",
        "system_language": "en", "net": "NETWORK_WIFI", "region": "IN", "timezone": "Asia/Calcutta", "sp_code": ""
    });
    let mut headers = HeaderMap::new();
    let mut set = |name: &'static str, value: String| -> Result<()> {
        headers.insert(
            HeaderName::from_static(name),
            HeaderValue::from_str(&value)?,
        );
        Ok(())
    };
    set("user-agent", APP.to_string())?;
    set("accept", "application/json".to_string())?;
    set("content-type", content_type.to_string())?;
    set(
        "x-client-token",
        format!("{timestamp},{}", md5_hex(reversed.as_bytes())),
    )?;
    set("x-tr-signature", format!("{timestamp}|2|{signature}"))?;
    set("x-client-info", client_info.to_string())?;
    set("x-client-status", "0".to_string())?;
    if let Some(mode) = play_mode {
        set("x-play-mode", mode.to_string())?;
    }
    if let Some(token) = token {
        set("authorization", format!("Bearer {token}"))?;
    }
    Ok(headers)
}

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_string)
        .or_else(|| value.as_u64().map(|n| n.to_string()))
}

fn number(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .map(|n| n as u32)
        .or_else(|| value.as_str()?.parse().ok())
}

fn parse_search(value: &Value) -> Vec<Anime> {
    let data = &value["data"];
    let grouped = data["results"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|group| group["subjects"].as_array().into_iter().flatten());
    let flat = ["subjectList", "items", "subjects"]
        .into_iter()
        .flat_map(|key| data[key].as_array().into_iter().flatten());
    let mut results: Vec<Anime> = grouped
        .chain(flat)
        .filter_map(|item| {
            let subject = item.get("subject").unwrap_or(item);
            let genres = subject["genre"].as_str().unwrap_or_default().to_lowercase();
            let kind = subject["subjectType"].as_i64().unwrap_or(1);
            if ![1, 2, 100].contains(&kind) || (!genres.is_empty() && !genres.contains("anim")) {
                return None;
            }
            let id = text(&subject["subjectId"]).or_else(|| text(&subject["id"]))?;
            let mut anime = Anime::new(NAME, id, subject["title"].as_str()?.trim());
            anime.cover_url = subject["cover"]["url"]
                .as_str()
                .or(subject["coverUrl"].as_str())
                .unwrap_or_default()
                .to_string();
            anime.total_episodes = number(&subject["resourceDetectors"]["totalEpisode"]);
            anime.synopsis = subject["description"].as_str().map(str::to_string);
            Some(anime)
        })
        .collect();
    results.dedup_by(|a, b| a.id == b.id);
    results
}

/// The edition with English subtitles: the title itself or one of its dubs.
fn english_edition(details: &Value) -> Option<String> {
    let data = &details["data"];
    let subject = if data["subject"].is_object() {
        &data["subject"]
    } else {
        data
    };
    let english = |language: &Value| {
        let language = language.as_str().unwrap_or_default().to_lowercase();
        language.contains("english") && language.contains("sub")
    };
    if english(&subject["lanName"]) {
        return text(&subject["subjectId"]);
    }
    subject["dubs"]
        .as_array()?
        .iter()
        .find(|dub| english(&dub["lanName"]))
        .and_then(|dub| text(&dub["subjectId"]))
}

fn parse_seasons(edition: &str, seasons: &Value) -> Vec<Episode> {
    let list = seasons["data"]["resource"]["seasons"]
        .as_array()
        .or(seasons["data"]["seasons"].as_array())
        .cloned()
        .unwrap_or_default();
    let several = list.len() > 1;
    let mut episodes = Vec::new();
    for season in &list {
        let season_number = number(&season["se"]).unwrap_or(1);
        let mut numbers: Vec<u32> = season["allEp"]
            .as_str()
            .unwrap_or_default()
            .split(',')
            .filter_map(|n| n.trim().parse().ok())
            .collect();
        if numbers.is_empty() {
            numbers = (1..=number(&season["maxEp"]).unwrap_or(1)).collect();
        }
        for episode in numbers {
            let id = json!({"subjectId": edition, "season": season_number, "episode": episode})
                .to_string();
            // Several seasons are numbered straight through; one keeps its own numbers.
            let mut item = Episode::new(
                id,
                if several {
                    episodes.len() as u32 + 1
                } else {
                    episode
                },
            );
            item.title = several.then(|| format!("Season {season_number}, episode {episode}"));
            episodes.push(item);
        }
    }
    if episodes.is_empty() {
        let mut movie = Episode::new(
            json!({"subjectId": edition, "season": 0, "episode": 0}).to_string(),
            1,
        );
        movie.title = Some("Movie".into());
        episodes.push(movie);
    }
    episodes
}

#[async_trait]
impl Provider for MovieBox {
    fn name(&self) -> &'static str {
        NAME
    }

    fn languages(&self) -> &'static [Language] {
        &[Language::English]
    }

    async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        let body = json!({"page": 1, "perPage": 20, "keyword": query});
        Ok(parse_search(
            &self
                .call(
                    Method::POST,
                    "/wefeed-mobile-bff/subject-api/search/v2",
                    Some(body),
                    None,
                )
                .await?,
        ))
    }

    async fn episodes(&self, anime_id: &str) -> Result<Vec<Episode>> {
        anyhow::ensure!(
            anime_id.bytes().all(|b| b.is_ascii_digit()),
            "MovieBox show id is invalid"
        );
        let details = self
            .call(
                Method::GET,
                &format!("/wefeed-mobile-bff/subject-api/get?subjectId={anime_id}"),
                None,
                Some("2"),
            )
            .await?;
        let edition = english_edition(&details)
            .context("MovieBox has no English-subtitled edition of this show")?;
        let seasons = self
            .call(
                Method::GET,
                &format!("/wefeed-mobile-bff/subject-api/season-info?subjectId={edition}"),
                None,
                Some("2"),
            )
            .await?;
        Ok(parse_seasons(&edition, &seasons))
    }

    async fn stream(&self, episode_id: &str, dub: bool) -> Result<StreamInfo> {
        anyhow::ensure!(!dub, "MovieBox dubs are separate shows");
        let episode: EpisodeRef =
            serde_json::from_str(episode_id).context("MovieBox episode id is invalid")?;
        let path = format!(
            "/wefeed-mobile-bff/subject-api/play-info?subjectId={}&se={}&ep={}",
            episode.subject_id, episode.season, episode.episode
        );
        let info = self.call(Method::GET, &path, None, Some("1")).await?;
        let rank = |url: &str| {
            let url = url.to_lowercase();
            u8::from(url.contains(".mpd")) + 2 * u8::from(url.contains(".m3u8"))
        };
        let stream = info["data"]["streams"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| s["url"].as_str().is_some_and(|url| !url.is_empty()))
            .max_by_key(|s| rank(s["url"].as_str().unwrap_or_default()))
            .context("MovieBox has no stream for this episode")?;
        let video_url = stream["url"].as_str().unwrap_or_default().to_string();
        let mut subtitles = Vec::new();
        if let Some(id) = text(&stream["id"]) {
            let path = format!(
                "/wefeed-mobile-bff/subject-api/get-stream-captions?subjectId={}&streamId={id}",
                episode.subject_id
            );
            if let Ok(captions) = self.call(Method::GET, &path, None, Some("1")).await {
                subtitles.extend(
                    captions["data"]["extCaptions"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|caption| {
                            Some(Subtitle {
                                language: caption["lanName"]
                                    .as_str()
                                    .or(caption["language"].as_str())
                                    .unwrap_or("English")
                                    .to_string(),
                                url: caption["url"].as_str()?.to_string(),
                            })
                        }),
                );
            }
        }
        let mut headers = HashMap::new();
        if video_url.to_lowercase().contains(".mpd") {
            // DASH manifests want the web player's headers.
            headers.insert("Referer".into(), "https://h5.aoneroom.com/".into());
            headers.insert("User-Agent".into(), crate::net::BROWSER.into());
        } else {
            // MP4 links are signed for the app and refuse a Referer.
            headers.insert("User-Agent".into(), APP.into());
        }
        if let Some(cookie) = stream["signCookie"].as_str().filter(|c| !c.is_empty()) {
            headers.insert("Cookie".into(), cookie.to_string());
        }
        Ok(StreamInfo {
            video_url,
            subtitles,
            headers,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signed_query_is_sorted() {
        let url = Url::parse("https://api3.aoneroom.com/play?subjectId=123&se=1&ep=2").unwrap();
        assert!(canonical(&Method::GET, &url, None, 100, "application/json")
            .ends_with("/play?ep=2&se=1&subjectId=123"));
        let headers = signed(&Method::GET, &url, None, Some("1"), Some("t")).unwrap();
        assert_eq!(headers["authorization"], "Bearer t");
        assert!(headers["x-tr-signature"].to_str().unwrap().contains("|2|"));
    }

    #[test]
    fn reads_results_editions_and_seasons() {
        let value = json!({"data": {"results": [{"subjects": [
            {"subjectId": "42", "title": "Your Name", "genre": "Anime, Romance", "subjectType": 1, "cover": {"url": "https://example.com/c.jpg"}},
            {"subjectId": "7", "title": "A Drama", "genre": "Drama", "subjectType": 2}
        ]}]}});
        let results = parse_search(&value);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].cover_url, "https://example.com/c.jpg");

        let details = json!({"data": {"subject": {"subjectId": 1, "lanName": "Japanese", "dubs": [{"subjectId": 9, "lanName": "English sub"}]}}});
        assert_eq!(english_edition(&details).as_deref(), Some("9"));

        let seasons =
            json!({"data": {"seasons": [{"se": 1, "allEp": "1,2"}, {"se": 2, "maxEp": 1}]}});
        let episodes = parse_seasons("9", &seasons);
        assert_eq!(
            episodes.iter().map(|e| e.number).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert_eq!(episodes[2].title.as_deref(), Some("Season 2, episode 1"));
        assert!(episodes[2].id.contains("\"season\":2"));
    }
}
