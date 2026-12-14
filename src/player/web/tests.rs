use super::*;
use crate::config::PlayerConfig;
use crate::providers::{StreamInfo, Subtitle};
use crate::skip::SkipTime;

#[test]
fn playlists_point_back_here_and_fake_byte_ranges_become_skips() {
    let base = Url::parse("https://cdn.example/show/index.m3u8").unwrap();
    let playlist = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n#EXTINF:6,\nseg1.ts\n#EXT-X-BYTERANGE:999999999@498\n#EXTINF:6,\nhttps://other.example/2.png\n";
    let out = rewrite(playlist, &base, "T");
    let lines: Vec<&str> = out.lines().collect();
    let key = format!(
        "URI=\"/T/p?u={}\"",
        URL_SAFE_NO_PAD.encode("https://cdn.example/show/key.bin")
    );
    assert!(lines[1].ends_with(&key), "{}", lines[1]);
    assert_eq!(
        lines[3],
        format!(
            "/T/p?u={}",
            URL_SAFE_NO_PAD.encode("https://cdn.example/show/seg1.ts")
        )
    );
    assert_eq!(
        lines[5],
        format!(
            "/T/p?u={}&s=498",
            URL_SAFE_NO_PAD.encode("https://other.example/2.png")
        )
    );
    assert!(!out.contains("BYTERANGE"));
}

#[test]
fn srt_becomes_webvtt() {
    let srt = "1\n00:00:01,000 --> 00:00:02,500\nHello, there\n";
    assert_eq!(
        to_vtt(srt),
        "WEBVTT\n\n1\n00:00:01.000 --> 00:00:02.500\nHello, there\n"
    );
    assert_eq!(to_vtt("WEBVTT\n\nx"), "WEBVTT\n\nx");
    let ass = "[Script Info]\nTitle: x\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:01:02.34,0:01:04.50,Main,,0,0,0,,{\\i1}Hello,{\\i0} you\\Nthere\nDialogue: 0,0:01:05.00,0:01:06.00,Sign,,0,0,0,,{\\p1}m 0 0 l 10 10\n";
    assert_eq!(
        to_vtt(ass),
        "WEBVTT\n\n00:01:02.340 --> 00:01:04.500\nHello, you\nthere\n\n"
    );
}

#[test]
fn the_phone_reaches_the_address_ssh_came_in_on() {
    assert_eq!(
        ssh_server_ip("100.64.1.2 51234 100.64.1.9 22").as_deref(),
        Some("100.64.1.9")
    );
    assert_eq!(
        ssh_server_ip("fe80::1 5 fd00::9 22").as_deref(),
        Some("[fd00::9]")
    );
    assert_eq!(ssh_server_ip("garbage"), None);
    assert_ne!(token(), token());
}

#[test]
fn the_page_prefers_hls_js_and_keeps_its_fallbacks() {
    // Chrome and Edge answer "maybe" for HLS in `canPlayType` and then show a
    // silent black screen, so hls.js must not wait for `!nativeHls()`: it goes
    // first wherever MediaSource exists, and the browser's own HLS stays the
    // way in on iOS, where MediaSource is missing.
    assert!(PAGE.contains("Hls.isSupported()"));
    assert!(PAGE.contains("window.MediaSource"));
    assert!(PAGE.contains("if (window.MediaSource) return playJs(episode);"));
    assert!(PAGE.contains("if (nativeHls()) return playNative(episode);"));
    assert!(PAGE.contains("window.ManagedMediaSource"));
    // Safari keeps its own HLS, and hls.js comes from ani-tui, not a CDN.
    assert!(PAGE.contains("if (isSafari && nativeHls()) return playNative(episode);"));
    assert!(PAGE.contains("script.src = base + \"/hls.js\";"));
    assert!(!PAGE.contains("https://"));
    // Controls hide three seconds after the last interaction.
    assert!(PAGE.contains("const HIDE_AFTER = 3000;"));
    assert!(!PAGE.contains("!nativeHls()"));
    assert!(!PAGE.contains("addEventListener(\"loadedmetadata\""));
    // The hls.js failure callback is async: it answers only the episode that
    // asked for the script, and native gets its one try instead of a loop.
    assert!(PAGE.contains("const unsupported = () => {"));
    assert!(PAGE.contains("if (!triedNative && nativeHls()) return playNative(episode);"));
    // A fatal hls.js error, a script that will not load and a video error all
    // end in a fallback or a readable message instead of a black screen.
    for expected in [
        "Hls.Events.ERROR",
        "script.onerror",
        "video.onerror",
        "video.onloadedmetadata",
        "video.src = episode.video",
        "idle.textContent = text",
    ] {
        assert!(PAGE.contains(expected), "page.html lost {expected}");
    }
}

/// A stand-in for a source's video host: it wants a referer, serves a
/// playlist, a segment behind a fake header, and subtitles in SRT.
async fn upstream() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let handle = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let (reader, mut writer) = stream.into_split();
                let mut reader = BufReader::new(reader);
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                let path = head
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_string();
                let referred = head
                    .to_lowercase()
                    .contains("referer: https://source.example/");
                let (kind, body): (&str, Vec<u8>) = match (path.as_str(), referred) {
                    (_, false) => ("text/plain", b"no referer".to_vec()),
                    ("/index.m3u8", _) => (
                        "application/vnd.apple.mpegurl",
                        b"#EXTM3U\n#EXTINF:6,\nseg.ts\n".to_vec(),
                    ),
                    ("/seg.ts", _) => ("image/png", [b"PNGHEAD".as_slice(), b"VIDEO"].concat()),
                    _ => (
                        "text/plain",
                        b"1\n00:00:01,000 --> 00:00:02,000\nHi\n".to_vec(),
                    ),
                };
                let status = if referred { "200 OK" } else { "403 Forbidden" };
                let reply = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = writer.write_all(reply.as_bytes()).await;
                let _ = writer.write_all(&body).await;
            });
        }
    });
    (address, handle)
}

#[tokio::test]
async fn serves_the_page_and_passes_the_stream_through_with_the_sources_headers() {
    let (upstream, _host) = upstream().await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let events = seen.clone();
    let server =
        Server::start(0, move |id, event| events.lock().unwrap().push((id, event))).unwrap();
    let mut headers = HashMap::new();
    headers.insert("Referer".to_string(), "https://source.example/".to_string());
    server.play(
        7,
        PlayRequest {
            stream: StreamInfo {
                video_url: format!("{upstream}/index.m3u8"),
                subtitles: vec![Subtitle {
                    language: "English".into(),
                    url: format!("{upstream}/en.srt"),
                }],
                headers,
            },
            settings: PlayerConfig::default(),
            title: "Frieren - Episode 3".into(),
            start_time: Some(90),
            skip_times: vec![SkipTime {
                skip_type: "op".into(),
                start_time: 100.0,
                end_time: 190.0,
            }],
        },
    );
    let page = server.url("127.0.0.1");
    let client = reqwest::Client::new();
    let get = |path: String| {
        let client = client.clone();
        async move { client.get(path).send().await.unwrap() }
    };
    assert!(get(page.clone())
        .await
        .text()
        .await
        .unwrap()
        .contains("<video"));
    let script = get(format!("{page}/hls.js")).await;
    assert_eq!(
        script.headers()["content-type"],
        "text/javascript; charset=utf-8"
    );
    assert!(script.text().await.unwrap().contains("isSupported"));
    // Someone without the token gets nothing.
    let root = page.rsplit_once('/').unwrap().0;
    assert_eq!(get(format!("{root}/wrong/now")).await.status(), 404);

    let now: serde_json::Value = get(format!("{page}/now")).await.json().await.unwrap();
    assert_eq!(
        (
            now["id"].as_u64(),
            now["start"].as_f64(),
            now["hls"].as_bool()
        ),
        (Some(7), Some(90.0), Some(true))
    );
    assert_eq!(now["skips"][0][1], 190.0);

    let playlist = get(format!("{root}{}", now["video"].as_str().unwrap()))
        .await
        .text()
        .await
        .unwrap();
    let segment = playlist.lines().find(|l| l.starts_with('/')).unwrap();
    let segment = get(format!("{root}{segment}")).await.bytes().await.unwrap();
    assert_eq!(&segment[..], b"PNGHEADVIDEO");

    // A skipped header, as VSMov's playlists ask for.
    let skipped = format!(
        "{page}/p?u={}&s=7",
        URL_SAFE_NO_PAD.encode(format!("{upstream}/seg.ts"))
    );
    let response = get(skipped).await;
    assert_eq!(response.headers()["content-type"], "video/mp2t");
    assert_eq!(&response.bytes().await.unwrap()[..], b"VIDEO");

    let subtitles = get(format!(
        "{root}{}",
        now["subtitles"][0]["src"].as_str().unwrap()
    ))
    .await
    .text()
    .await
    .unwrap();
    assert!(subtitles.starts_with("WEBVTT") && subtitles.contains("00:00:01.000"));

    // Only web addresses go through.
    let local = format!(
        "{page}/p?u={}",
        URL_SAFE_NO_PAD.encode("file:///etc/passwd")
    );
    assert_eq!(get(local).await.status(), 403);

    let body = r#"{"id":7,"kind":"progress","position":12.5,"duration":1400}"#;
    assert_eq!(
        client
            .post(format!("{page}/event"))
            .body(body)
            .send()
            .await
            .unwrap()
            .status(),
        204
    );
    assert_eq!(
        seen.lock().unwrap()[0],
        (
            7,
            WebEvent::Progress {
                position: 12.5,
                duration: 1400.0
            }
        )
    );

    // A reloaded page starts where the last one was, not where ani-tui began.
    let later = r#"{"id":7,"kind":"progress","position":700,"duration":1400}"#;
    client
        .post(format!("{page}/event"))
        .body(later)
        .send()
        .await
        .unwrap();
    let now: serde_json::Value = get(format!("{page}/now")).await.json().await.unwrap();
    assert_eq!(now["start"].as_f64(), Some(700.0));

    // A reload closes the page and asks again at once: the episode goes on.
    let closed = r#"{"id":7,"kind":"closed"}"#;
    client
        .post(format!("{page}/event"))
        .body(closed)
        .send()
        .await
        .unwrap();
    get(format!("{page}/now")).await;
    tokio::time::sleep(CLOSE_GRACE * 2).await;
    assert!(!seen
        .lock()
        .unwrap()
        .iter()
        .any(|(_, e)| *e == WebEvent::Closed));
    // Closed for good: nothing asks again.
    client
        .post(format!("{page}/event"))
        .body(closed)
        .send()
        .await
        .unwrap();
    tokio::time::sleep(CLOSE_GRACE * 2).await;
    assert_eq!(seen.lock().unwrap().last(), Some(&(7, WebEvent::Closed)));

    server.stop(7);
    assert!(get(format!("{page}/now"))
        .await
        .json::<serde_json::Value>()
        .await
        .unwrap()
        .is_null());
}
