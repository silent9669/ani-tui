//! Checks every source against the live sites: search, episodes, stream.
//! `cargo run --release --bin provider_smoke -- "frieren" [source]`

use ani_tui::config::Sources;
use ani_tui::providers::Registry;
use std::time::{Duration, Instant};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let query = args.next().unwrap_or_else(|| "frieren".into());
    let only = args.next();
    let registry = Registry::new(&Sources::default());
    let mut failed = 0;
    for provider in registry.all() {
        if only
            .as_deref()
            .is_some_and(|name| !name.eq_ignore_ascii_case(provider.name()))
        {
            continue;
        }
        let started = Instant::now();
        let limit = Duration::from_secs(60);
        let report = tokio::time::timeout(limit, async {
            let results = provider.search(&query).await?;
            let top = results.first().ok_or_else(|| anyhow::anyhow!("no results"))?;
            let episodes = provider.episodes(&top.id).await?;
            let episode = episodes.first().ok_or_else(|| anyhow::anyhow!("no episodes for {}", top.title))?;
            let stream = provider.stream(&episode.id, false).await?;
            let dub = if provider.has_dub() {
                match provider.stream(&episode.id, true).await {
                    Ok(_) => "dub ok".to_string(),
                    Err(error) => format!("dub: {error:#}"),
                }
            } else {
                String::new()
            };
            anyhow::Ok(format!(
                "{} results, \"{}\", {} episodes, stream {} ({} subtitles) {dub}\n    {}\n    headers {:?}",
                results.len(),
                top.title,
                episodes.len(),
                if stream.video_url.starts_with("http") { "url" } else { "local playlist" },
                stream.subtitles.len(),
                stream.video_url,
                stream.headers,
            ))
        })
        .await;
        let line = match report {
            Ok(Ok(line)) => format!("ok    {line}"),
            Ok(Err(error)) => {
                failed += 1;
                format!("FAIL  {error:#}")
            }
            Err(_) => {
                failed += 1;
                "FAIL  timed out".to_string()
            }
        };
        println!(
            "{:<9} {:>5.1}s  {line}",
            provider.name(),
            started.elapsed().as_secs_f64()
        );
    }
    std::process::exit(i32::from(failed > 0));
}
