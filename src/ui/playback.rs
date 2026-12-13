//! Finding a playable stream, falling back to other sources of the same show.

use crate::config::{Audio, PlayerConfig};
use crate::player::PlayRequest;
use crate::providers::{Anime, Episode, ProviderRegistry, StreamInfo};
use crate::skip_times::SkipTime;
use anyhow::{Context, Result};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(30);

pub struct Job {
    /// Sources to try, best first.
    pub sources: Vec<Anime>,
    pub episode: Episode,
    /// The source `episode` was listed by; its id means nothing to the others.
    pub listed_by: String,
    pub settings: PlayerConfig,
    pub start_time: Option<u64>,
}

pub struct Resolved {
    pub anime: Anime,
    pub episode: Episode,
    pub request: PlayRequest,
}

pub async fn resolve(registry: ProviderRegistry, job: Job) -> Result<Resolved> {
    let mut failures = Vec::new();
    for anime in &job.sources {
        match tokio::time::timeout(TIMEOUT, stream(&registry, anime, &job)).await {
            Ok(Ok((episode, stream))) => {
                let skip_times = if job.settings.skip_intro {
                    skip_times(anime, &episode).await
                } else {
                    Vec::new()
                };
                let request = PlayRequest {
                    title: format!("{} - Episode {}", anime.title, episode.number),
                    stream,
                    settings: job.settings.clone(),
                    start_time: job.start_time,
                    skip_times,
                };
                return Ok(Resolved {
                    anime: anime.clone(),
                    episode,
                    request,
                });
            }
            Ok(Err(error)) => failures.push(format!("{}: {error:#}", anime.provider)),
            Err(_) => failures.push(format!("{}: timed out", anime.provider)),
        }
    }
    anyhow::bail!(failures.join("; "))
}

async fn stream(
    registry: &ProviderRegistry,
    anime: &Anime,
    job: &Job,
) -> Result<(Episode, StreamInfo)> {
    let provider = registry
        .get_provider(&anime.provider)
        .context("source is turned off")?;
    let episode = if anime.provider == job.listed_by {
        job.episode.clone()
    } else {
        provider
            .get_episodes(&anime.id)
            .await?
            .into_iter()
            .find(|episode| episode.number == job.episode.number)
            .with_context(|| format!("no episode {}", job.episode.number))?
    };
    let dubbed = if job.settings.audio == Audio::English {
        provider.get_dubbed_stream_url(&episode.id).await.ok()
    } else {
        None
    };
    let stream = match dubbed {
        Some(stream) => stream,
        None => provider.get_stream_url(&episode.id).await?,
    };
    anyhow::ensure!(!stream.video_url.is_empty(), "no stream");
    Ok((episode, stream))
}

/// Intro and ending times from AniSkip. Playback goes ahead without them.
async fn skip_times(anime: &Anime, episode: &Episode) -> Vec<SkipTime> {
    let lookup = async {
        let id = match anime.anilist_id {
            Some(id) => Some(id),
            None => {
                let client = reqwest::Client::new();
                let title = anime.alt_title.as_deref().unwrap_or(&anime.title);
                crate::skip_times::resolve_anilist_id_by_title(&client, title).await?
            }
        };
        let number = episode.aniskip_episode_number.unwrap_or(episode.number);
        match id {
            Some(id) => crate::skip_times::fetch_skip_times(id, number).await,
            None => Ok(Vec::new()),
        }
    };
    match tokio::time::timeout(Duration::from_secs(6), lookup).await {
        Ok(Ok(ranges)) => ranges,
        Ok(Err(error)) => {
            tracing::warn!("AniSkip unavailable: {error:#}");
            Vec::new()
        }
        Err(_) => Vec::new(),
    }
}
