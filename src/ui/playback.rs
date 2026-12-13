//! Turning an episode into something to play, trying the show's other
//! sources when one fails.

use crate::anilist::AniList;
use crate::config::{Audio, PlayerConfig};
use crate::player::PlayRequest;
use crate::providers::{Anime, Episode, Registry, StreamInfo};
use crate::skip::SkipTime;
use anyhow::{Context, Result};
use std::time::Duration;

const PER_SOURCE: Duration = Duration::from_secs(30);

pub struct Job {
    /// Sources to try, best first.
    pub sources: Vec<Anime>,
    pub number: u32,
    /// The episode as listed by the first source; other sources have their own ids.
    pub listed: Option<(String, Episode)>,
    pub settings: PlayerConfig,
    pub start_time: Option<u64>,
    pub show_name: String,
    /// The show's MyAnimeList id, when already known.
    pub mal_id: Option<u64>,
    pub anilist_id: Option<i64>,
}

pub struct Resolved {
    pub anime: Anime,
    pub request: PlayRequest,
}

pub async fn resolve(registry: Registry, job: Job) -> Result<Resolved> {
    let mut failures = Vec::new();
    for anime in &job.sources {
        match tokio::time::timeout(PER_SOURCE, stream(&registry, anime, &job)).await {
            Ok(Ok(stream)) => {
                let skip_times = if job.settings.skip_intro {
                    skip_times(&job).await
                } else {
                    Vec::new()
                };
                return Ok(Resolved {
                    anime: anime.clone(),
                    request: PlayRequest {
                        title: format!("{} - Episode {}", job.show_name, job.number),
                        stream,
                        settings: job.settings.clone(),
                        start_time: job.start_time,
                        skip_times,
                    },
                });
            }
            Ok(Err(error)) => failures.push(format!("{}: {error:#}", anime.provider)),
            Err(_) => failures.push(format!("{}: timed out", anime.provider)),
        }
    }
    anyhow::bail!(if failures.is_empty() {
        "No source has this show".to_string()
    } else {
        failures.join("; ")
    })
}

async fn stream(registry: &Registry, anime: &Anime, job: &Job) -> Result<StreamInfo> {
    let provider = registry
        .get(&anime.provider)
        .context("this source is turned off")?;
    let episode = match &job.listed {
        Some((provider_name, episode)) if *provider_name == anime.provider => episode.clone(),
        _ => provider
            .episodes(&anime.id)
            .await?
            .into_iter()
            .find(|episode| episode.number == job.number)
            .with_context(|| format!("no episode {}", job.number))?,
    };
    let dubbed = if job.settings.audio == Audio::English && provider.has_dub() {
        provider.stream(&episode.id, true).await.ok()
    } else {
        None
    };
    let stream = match dubbed {
        Some(stream) => stream,
        None => provider.stream(&episode.id, false).await?,
    };
    anyhow::ensure!(!stream.video_url.is_empty(), "no stream");
    Ok(stream)
}

/// Opening and ending times; playback goes ahead without them.
async fn skip_times(job: &Job) -> Vec<SkipTime> {
    let lookup = async {
        let mal_id = match job.mal_id {
            Some(id) => Some(id),
            None => {
                let anilist = AniList::new();
                let info = match job.anilist_id {
                    Some(id) => anilist.by_id(id).await?,
                    None => anilist.lookup(&job.show_name).await?,
                };
                info.and_then(|info| info.mal_id)
            }
        };
        match mal_id {
            Some(id) => crate::skip::fetch(id, job.number).await,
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
