//! HTTP for the sources: one client setup, readable errors, and a check for
//! the "checking your browser" pages some sites answer with.

use anyhow::{Context, Result};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use std::time::Duration;

pub const BROWSER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub fn client(timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(BROWSER)
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::limited(8))
        .build()
        .unwrap_or_default()
}

/// A GET with extra headers, as text. One retry on a network failure.
pub async fn text(
    client: &reqwest::Client,
    source: &str,
    url: &str,
    headers: &[(&str, &str)],
) -> Result<String> {
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        if let (Ok(name), Ok(value)) = (HeaderName::try_from(*name), HeaderValue::from_str(value)) {
            map.insert(name, value);
        }
    }
    let mut attempt = 0;
    let response = loop {
        match client.get(url).headers(map.clone()).send().await {
            Ok(response) => break response,
            Err(error) if attempt == 0 && !error.is_timeout() => attempt += 1,
            Err(error) => return Err(error).with_context(|| format!("{source} did not answer")),
        }
    };
    let status = response.status();
    let body = response
        .text()
        .await
        .with_context(|| format!("{source} sent an unreadable page"))?;
    anyhow::ensure!(
        !is_challenge(&body),
        "{source} asked for a browser check; try again later"
    );
    anyhow::ensure!(status.is_success(), "{source} answered HTTP {status}");
    Ok(body)
}

pub async fn json(
    client: &reqwest::Client,
    source: &str,
    url: &str,
    headers: &[(&str, &str)],
) -> Result<serde_json::Value> {
    let body = text(client, source, url, headers).await?;
    serde_json::from_str(&body).with_context(|| format!("{source} sent something that is not JSON"))
}

fn is_challenge(body: &str) -> bool {
    body.len() < 50_000 && (body.contains("<title>Just a moment") || body.contains("cf-chl-"))
}

/// Decodes the few HTML entities that show up in titles.
pub fn unescape(text: &str) -> String {
    text.replace("&#039;", "'")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .trim()
        .to_string()
}

/// Removes tags, collapsing what is left to single spaces.
pub fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut inside = false;
    for character in html.chars() {
        match character {
            '<' => inside = true,
            '>' => {
                inside = false;
                out.push(' ');
            }
            _ if !inside => out.push(character),
            _ => {}
        }
    }
    unescape(&out.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Whether an id from a page is safe to put in a path.
pub fn is_slug(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_text_from_pages() {
        assert_eq!(
            unescape("Frieren: Journey&#039;s End &amp; more"),
            "Frieren: Journey's End & more"
        );
        assert_eq!(strip_tags("<b>One</b>\n  <i>Piece</i>"), "One Piece");
        assert!(is_slug("frieren-481") && !is_slug("../etc") && !is_slug(""));
        assert!(is_challenge("<html><title>Just a moment...</title></html>"));
    }
}
