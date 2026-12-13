//! Watching in a browser: on a phone or tablet that can reach this computer
//! (an ssh session from the phone, or the same network), or on this computer.
//!
//! A small HTTP server serves a player page and passes the stream through.
//! Sources want a referer and other headers that a browser will not send on
//! its own, so playlists are rewritten to point back here and every request
//! is made with the episode's headers. Sound and picture play on the device
//! that opened the page.

use super::PlayRequest;
use anyhow::{Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

const PAGE: &str = include_str!("page.html");
/// hls.js 1.5.17 (Apache-2.0, see `hls.js-LICENSE`), served from here so the
/// page plays without reaching a CDN.
const HLS_JS: &str = include_str!("hls.min.js");
/// How long a closed page has to come back before its episode ends. Pages
/// ask every two seconds, and at once after a reload.
const CLOSE_GRACE: Duration = if cfg!(test) {
    Duration::from_millis(300)
} else {
    Duration::from_secs(5)
};
/// Request heads larger than this are refused.
const HEAD_LIMIT: usize = 16 * 1024;

/// What the page reports back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WebEvent {
    Progress {
        position: f64,
        duration: f64,
    },
    /// The episode played to the end.
    Ended,
    /// The page was closed.
    Closed,
    /// The viewer asked for the next episode.
    Next,
}

type Events = Arc<dyn Fn(u64, WebEvent) + Send + Sync>;

/// The episode the page plays.
struct Episode {
    id: u64,
    request: PlayRequest,
}

pub struct Server {
    token: String,
    port: u16,
    episode: Mutex<Option<Episode>>,
    /// When a page last asked what to play.
    polled: Mutex<Instant>,
    /// The last position a page reported, so a reloaded page picks up there.
    position: Mutex<(u64, f64)>,
    client: reqwest::Client,
    events: Events,
}

impl Server {
    /// Listens on every interface, on `port` or any free one when it is
    /// taken. Needs a running tokio runtime.
    pub fn start(
        port: u16,
        events: impl Fn(u64, WebEvent) + Send + Sync + 'static,
    ) -> Result<Arc<Self>> {
        let listener = std::net::TcpListener::bind(("0.0.0.0", port))
            .or_else(|_| std::net::TcpListener::bind(("0.0.0.0", 0)))
            .context("Could not open a port for the browser player")?;
        listener.set_nonblocking(true)?;
        let listener = TcpListener::from_std(listener)?;
        let server = Arc::new(Self {
            token: token(),
            port: listener.local_addr()?.port(),
            episode: Mutex::new(None),
            polled: Mutex::new(Instant::now()),
            position: Mutex::new((0, 0.0)),
            client: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .read_timeout(Duration::from_secs(30))
                .user_agent(crate::net::BROWSER)
                .build()?,
            events: Arc::new(events),
        });
        let serving = server.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let server = serving.clone();
                tokio::spawn(async move {
                    if let Err(error) = server.connection(stream).await {
                        tracing::debug!("Browser player connection: {error:#}");
                    }
                });
            }
        });
        Ok(server)
    }

    /// The page's address as seen from `host`.
    pub fn url(&self, host: &str) -> String {
        format!("http://{host}:{}/{}", self.port, self.token)
    }

    /// Makes the page play this episode; an open page switches to it.
    pub fn play(&self, id: u64, request: PlayRequest) {
        *self.episode.lock().expect("not poisoned") = Some(Episode { id, request });
    }

    /// Stops offering an episode, unless another has replaced it.
    pub fn stop(&self, id: u64) {
        let mut episode = self.episode.lock().expect("not poisoned");
        if episode.as_ref().is_some_and(|e| e.id == id) {
            *episode = None;
        }
    }

    async fn connection(self: Arc<Self>, stream: TcpStream) -> Result<()> {
        let (reader, mut writer) = stream.into_split();
        let mut reader = BufReader::new(reader);
        while let Some(request) = read_request(&mut reader).await? {
            self.respond(request, &mut writer).await?;
        }
        Ok(())
    }

    async fn respond(
        self: &Arc<Self>,
        request: Request,
        out: &mut (impl AsyncWrite + Unpin),
    ) -> Result<()> {
        let prefix = format!("/{}", self.token);
        let Some(route) = request.path.strip_prefix(&prefix) else {
            return send(out, 404, "text/plain", b"Not found").await;
        };
        match (request.method.as_str(), route) {
            ("GET", "" | "/") => send(out, 200, "text/html; charset=utf-8", PAGE.as_bytes()).await,
            ("GET", "/hls.js") => {
                send(
                    out,
                    200,
                    "text/javascript; charset=utf-8",
                    HLS_JS.as_bytes(),
                )
                .await
            }
            ("GET", "/now") => {
                *self.polled.lock().expect("not poisoned") = Instant::now();
                let body = self.now().to_string();
                send(out, 200, "application/json", body.as_bytes()).await
            }
            ("GET", "/video") => {
                let Some(request_of) = self.current() else {
                    return send(out, 404, "text/plain", b"Nothing is playing").await;
                };
                let url = request_of.stream.video_url.clone();
                if url.starts_with("https://") || url.starts_with("http://") {
                    self.proxy(&url, 0, request.range.as_deref(), &request_of, out)
                        .await
                } else {
                    // A playlist a source rewrote and saved locally.
                    let text =
                        std::fs::read_to_string(&url).context("The saved playlist is gone")?;
                    let body = rewrite(&text, &Url::parse("file:///")?, &self.token);
                    send(out, 200, "application/vnd.apple.mpegurl", body.as_bytes()).await
                }
            }
            ("GET", "/p") => {
                let (Some(current), Some(url)) = (
                    self.current(),
                    request.query.get("u").and_then(|u| decode(u)),
                ) else {
                    return send(out, 404, "text/plain", b"Not found").await;
                };
                if !(url.starts_with("https://") || url.starts_with("http://")) {
                    return send(out, 403, "text/plain", b"Not allowed").await;
                }
                let skip = request
                    .query
                    .get("s")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                self.proxy(&url, skip, request.range.as_deref(), &current, out)
                    .await
            }
            ("GET", route) if route.starts_with("/sub/") => {
                let index: usize = route[5..].parse().unwrap_or(usize::MAX);
                let Some(subtitle) = self
                    .current()
                    .and_then(|r| r.stream.subtitles.get(index).cloned().map(|s| (s, r)))
                else {
                    return send(out, 404, "text/plain", b"Not found").await;
                };
                let (subtitle, current) = subtitle;
                let text = self
                    .upstream(&subtitle.url, None, &current)
                    .await?
                    .text()
                    .await?;
                send(
                    out,
                    200,
                    "text/vtt; charset=utf-8",
                    to_vtt(&text).as_bytes(),
                )
                .await
            }
            ("POST", "/event") => {
                if let Ok(event) = serde_json::from_slice::<PageEvent>(&request.body) {
                    match event.kind() {
                        Some(WebEvent::Closed) => self.close_later(event.id),
                        Some(kind @ WebEvent::Progress { position, .. }) => {
                            *self.position.lock().expect("not poisoned") = (event.id, position);
                            (self.events)(event.id, kind)
                        }
                        Some(kind) => (self.events)(event.id, kind),
                        None => {}
                    }
                }
                send(out, 204, "text/plain", b"").await
            }
            _ => send(out, 404, "text/plain", b"Not found").await,
        }
    }

    /// A closed page may only be reloading, so the episode ends only when no
    /// page has asked for it again a moment later.
    fn close_later(self: &Arc<Self>, id: u64) {
        let server = self.clone();
        let closed = Instant::now();
        tokio::spawn(async move {
            tokio::time::sleep(CLOSE_GRACE).await;
            if *server.polled.lock().expect("not poisoned") < closed {
                (server.events)(id, WebEvent::Closed);
            }
        });
    }

    fn resume_at(&self, id: u64, request: &PlayRequest) -> f64 {
        let (seen, position) = *self.position.lock().expect("not poisoned");
        let start = request.start_time.unwrap_or(0) as f64;
        if seen == id {
            position.max(start)
        } else {
            start
        }
    }

    fn current(&self) -> Option<PlayRequest> {
        self.episode
            .lock()
            .expect("not poisoned")
            .as_ref()
            .map(|e| e.request.clone())
    }

    /// The episode the page should be playing, for the page.
    fn now(&self) -> serde_json::Value {
        let episode = self.episode.lock().expect("not poisoned");
        let Some(Episode { id, request }) = episode.as_ref() else {
            return json!(null);
        };
        let subtitles: Vec<_> = request
            .stream
            .subtitles
            .iter()
            .enumerate()
            .map(|(i, s)| json!({ "label": s.language, "lang": language_code(&s.language), "src": format!("/{}/sub/{i}", self.token) }))
            .collect();
        let skips: Vec<_> = request
            .skip_times
            .iter()
            .map(|s| json!([s.start_time, s.end_time]))
            .collect();
        let url = &request.stream.video_url;
        json!({
            "id": id,
            "title": request.title,
            "video": format!("/{}/video?id={id}", self.token),
            "hls": !url.starts_with("http") || url.contains(".m3u8"),
            "start": self.resume_at(*id, request),
            "subtitles": subtitles,
            "skips": skips,
        })
    }

    async fn upstream(
        &self,
        url: &str,
        range: Option<&str>,
        current: &PlayRequest,
    ) -> Result<reqwest::Response> {
        let mut builder = self.client.get(url);
        for (name, value) in &current.stream.headers {
            builder = builder.header(name, value);
        }
        if let Some(range) = range {
            builder = builder.header(reqwest::header::RANGE, range);
        }
        Ok(builder.send().await?)
    }

    /// Fetches `url` with the episode's headers. Playlists are rewritten so
    /// everything they name comes back here; anything else is streamed as
    /// it arrives, less `skip` bytes at the start.
    async fn proxy(
        &self,
        url: &str,
        skip: usize,
        range: Option<&str>,
        current: &PlayRequest,
        out: &mut (impl AsyncWrite + Unpin),
    ) -> Result<()> {
        let range = range.filter(|_| skip == 0);
        let mut response = self.upstream(url, range, current).await?;
        let status = response.status().as_u16();
        let header = |name: reqwest::header::HeaderName| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let kind = header(reqwest::header::CONTENT_TYPE).unwrap_or_default();
        let length = header(reqwest::header::CONTENT_LENGTH).and_then(|v| v.parse::<usize>().ok());
        let content_range = header(reqwest::header::CONTENT_RANGE);
        let base = Url::parse(response.url().as_str())?;
        if is_playlist(url, &kind) {
            let text = response.text().await?;
            let body = rewrite(&text, &base, &self.token);
            return send(
                out,
                status,
                "application/vnd.apple.mpegurl",
                body.as_bytes(),
            )
            .await;
        }
        let kind = if kind.is_empty() || (skip > 0 && kind.starts_with("image/")) {
            "video/mp2t".to_string()
        } else {
            kind
        };
        let mut head = format!("HTTP/1.1 {status} {}\r\nContent-Type: {kind}\r\nAccept-Ranges: bytes\r\nCache-Control: no-store\r\n", reason(status));
        if let Some(content_range) = content_range.filter(|_| skip == 0) {
            head.push_str(&format!("Content-Range: {content_range}\r\n"));
        }
        let chunked = length.is_none();
        match length {
            Some(length) => head.push_str(&format!(
                "Content-Length: {}\r\n",
                length.saturating_sub(skip)
            )),
            None => head.push_str("Transfer-Encoding: chunked\r\n"),
        }
        head.push_str("\r\n");
        out.write_all(head.as_bytes()).await?;
        let mut left = skip;
        while let Some(chunk) = response.chunk().await? {
            let drop = left.min(chunk.len());
            left -= drop;
            let data = &chunk[drop..];
            if data.is_empty() {
                continue;
            }
            if chunked {
                out.write_all(format!("{:x}\r\n", data.len()).as_bytes())
                    .await?;
                out.write_all(data).await?;
                out.write_all(b"\r\n").await?;
            } else {
                out.write_all(data).await?;
            }
        }
        if chunked {
            out.write_all(b"0\r\n\r\n").await?;
        }
        out.flush().await?;
        Ok(())
    }
}

#[derive(Deserialize)]
struct PageEvent {
    id: u64,
    kind: String,
    #[serde(default)]
    position: f64,
    #[serde(default)]
    duration: f64,
}

impl PageEvent {
    fn kind(&self) -> Option<WebEvent> {
        Some(match self.kind.as_str() {
            "progress" => WebEvent::Progress {
                position: self.position,
                duration: self.duration,
            },
            "ended" => WebEvent::Ended,
            "closed" => WebEvent::Closed,
            "next" => WebEvent::Next,
            _ => return None,
        })
    }
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    range: Option<String>,
    body: Vec<u8>,
}

/// Reads one request; `None` when the browser closed the connection.
async fn read_request(reader: &mut (impl AsyncBufReadExt + Unpin)) -> Result<Option<Request>> {
    let mut line = String::new();
    if reader.read_line(&mut line).await? == 0 {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let (method, target) = (
        parts.next().unwrap_or_default().to_string(),
        parts.next().unwrap_or_default().to_string(),
    );
    let (mut range, mut length, mut size) = (None, 0usize, line.len());
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            return Ok(None);
        }
        size += line.len();
        anyhow::ensure!(size <= HEAD_LIMIT, "request head too large");
        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "range" => range = Some(value.trim().to_string()),
                "content-length" => length = value.trim().parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    let mut body = vec![0; length.min(64 * 1024)];
    reader.read_exact(&mut body).await?;
    let url = Url::parse(&format!("http://local{target}")).context("bad request target")?;
    Ok(Some(Request {
        method,
        path: url.path().to_string(),
        query: url.query_pairs().into_owned().collect(),
        range,
        body,
    }))
}

async fn send(
    out: &mut (impl AsyncWrite + Unpin),
    status: u16,
    kind: &str,
    body: &[u8],
) -> Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\r\n",
        reason(status),
        body.len()
    );
    out.write_all(head.as_bytes()).await?;
    out.write_all(body).await?;
    out.flush().await?;
    Ok(())
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        206 => "Partial Content",
        403 => "Forbidden",
        404 => "Not Found",
        416 => "Range Not Satisfiable",
        _ => "Status",
    }
}

fn is_playlist(url: &str, kind: &str) -> bool {
    let kind = kind.to_ascii_lowercase();
    kind.contains("mpegurl") || Url::parse(url).is_ok_and(|u| u.path().ends_with(".m3u8"))
}

/// Points every address in a playlist back at this server. A byte range
/// with the made-up length 999999999 is a source's way of saying "skip
/// this many bytes"; it becomes the proxy's `s` parameter.
fn rewrite(playlist: &str, base: &Url, token: &str) -> String {
    let proxied = |target: &str, skip: Option<usize>| {
        let absolute = base
            .join(target)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| target.to_string());
        let mut url = format!("/{token}/p?u={}", URL_SAFE_NO_PAD.encode(absolute));
        if let Some(skip) = skip {
            url.push_str(&format!("&s={skip}"));
        }
        url
    };
    let mut out = String::new();
    let mut skip = None;
    for line in playlist.lines().map(str::trim) {
        if let Some(offset) = line.strip_prefix("#EXT-X-BYTERANGE:999999999@") {
            skip = offset.parse().ok();
            continue;
        }
        if line.starts_with('#') {
            out.push_str(&rewrite_uri_attribute(line, |uri| proxied(uri, None)));
        } else if !line.is_empty() {
            out.push_str(&proxied(line, skip.take()));
        }
        out.push('\n');
    }
    out
}

/// `URI="..."` in a tag, such as a key or an audio rendition.
fn rewrite_uri_attribute(line: &str, map: impl Fn(&str) -> String) -> String {
    let Some(start) = line.find("URI=\"") else {
        return line.to_string();
    };
    let value_start = start + 5;
    let Some(length) = line[value_start..].find('"') else {
        return line.to_string();
    };
    let value = &line[value_start..value_start + length];
    format!(
        "{}{}{}",
        &line[..value_start],
        map(value),
        &line[value_start + length..]
    )
}

fn decode(value: &str) -> Option<String> {
    String::from_utf8(URL_SAFE_NO_PAD.decode(value).ok()?).ok()
}

/// Browsers read only WebVTT. SRT differs in its header and decimal
/// commas; ASS, which several sources use, is a different format.
fn to_vtt(text: &str) -> String {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim_start().starts_with("WEBVTT") {
        return text.to_string();
    }
    if text.trim_start().starts_with("[Script Info]") {
        return ass_to_vtt(text);
    }
    let mut out = String::from("WEBVTT\n\n");
    for line in text.lines() {
        if line.contains("-->") {
            out.push_str(&line.replace(',', "."));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

fn ass_to_vtt(text: &str) -> String {
    let mut out = String::from("WEBVTT\n\n");
    let mut fields: Vec<String> = Vec::new();
    for line in text.lines() {
        if let Some(format) = line.strip_prefix("Format:") {
            fields = format.split(',').map(|f| f.trim().to_lowercase()).collect();
            continue;
        }
        let Some(dialogue) = line.strip_prefix("Dialogue:") else {
            continue;
        };
        let at = |name: &str| fields.iter().position(|f| f == name);
        let (Some(start), Some(end), Some(text_at)) = (at("start"), at("end"), at("text")) else {
            continue;
        };
        // The text is last and may itself hold commas.
        let parts: Vec<&str> = dialogue.splitn(fields.len(), ',').map(str::trim).collect();
        let (Some(from), Some(to), Some(words)) =
            (parts.get(start), parts.get(end), parts.get(text_at))
        else {
            continue;
        };
        let words = ass_text(words);
        if words.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "{} --> {}\n{words}\n\n",
            ass_time(from),
            ass_time(to)
        ));
    }
    out
}

/// `0:01:02.34` as `00:01:02.340`.
fn ass_time(time: &str) -> String {
    let (clock, hundredths) = time.split_once('.').unwrap_or((time, "0"));
    let mut parts = clock.split(':').map(|p| p.parse::<u32>().unwrap_or(0));
    let (h, m, s) = (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    );
    let millis = format!("{hundredths:0<3}");
    format!("{h:02}:{m:02}:{s:02}.{}", &millis[..3])
}

/// Dialogue without styling: `{...}` overrides go, `\N` breaks lines. A
/// drawing (`\p1`) is a shape, not words.
fn ass_text(text: &str) -> String {
    if text.contains("\\p1") {
        return String::new();
    }
    let mut out = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ")
        .trim()
        .to_string()
}

fn language_code(language: &str) -> &'static str {
    match language.to_lowercase().as_str() {
        l if l.starts_with("viet") || l == "vi" => "vi",
        _ => "en",
    }
}

/// A hard-to-guess path, so others on the network cannot open the page.
/// `RandomState` is seeded by the operating system's random source.
fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut bytes = Vec::with_capacity(16);
    for _ in 0..2 {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        );
        bytes.extend_from_slice(&hasher.finish().to_le_bytes());
    }
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Where a phone finds this computer: the address an ssh session came in
/// on, the network address, or this device itself inside iSH on iOS.
pub fn host() -> String {
    if let Some(ip) = std::env::var("SSH_CONNECTION")
        .ok()
        .as_deref()
        .and_then(ssh_server_ip)
    {
        return ip;
    }
    if in_ish() {
        return "127.0.0.1".into();
    }
    local_ip().unwrap_or_else(|| "127.0.0.1".into())
}

/// Runs under ssh: the picture and sound of a window or the terminal
/// player would stay on this computer.
pub fn over_ssh() -> bool {
    std::env::var_os("SSH_CONNECTION").is_some() || std::env::var_os("SSH_TTY").is_some()
}

/// Runs inside iSH, the Alpine Linux shell for iOS.
pub fn in_ish() -> bool {
    std::path::Path::new("/proc/ish").exists()
}

fn ssh_server_ip(connection: &str) -> Option<String> {
    let ip: std::net::IpAddr = connection.split_whitespace().nth(2)?.parse().ok()?;
    Some(match ip {
        std::net::IpAddr::V6(v6) => format!("[{v6}]"),
        std::net::IpAddr::V4(v4) => v4.to_string(),
    })
}

/// The address used to reach the internet; nothing is sent.
fn local_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}

/// Opens the page in this computer's browser.
pub fn open_here(url: &str) {
    let mut command = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "start", ""]);
        // `start` gives the browser its own console unless it is told not to,
        // which flashes a black window over the interface.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command
    } else {
        std::process::Command::new("xdg-open")
    };
    let _ = command
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests;
