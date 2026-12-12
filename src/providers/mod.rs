pub mod animegg;
pub mod anizone;
pub mod kkphim;
pub mod miruro;
pub mod moviebox;
pub mod vsmov;

use crate::config::Config;
use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Anime {
    pub id: String,
    pub provider: String,
    pub title: String,
    pub cover_url: String,
    pub language: Language,
    pub total_episodes: Option<u32>,
    pub synopsis: Option<String>,
    #[serde(default)]
    pub anilist_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Episode {
    pub id: String,
    pub number: u32,
    pub title: Option<String>,
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub aniskip_episode_number: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamInfo {
    pub video_url: String,
    pub subtitles: Vec<Subtitle>,
    pub qualities: Vec<String>,
    pub headers: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub use_curl: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Subtitle {
    pub language: String,
    pub url: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub enum Language {
    English,
    Vietnamese,
}

impl std::fmt::Display for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Language::English => write!(f, "EN"),
            Language::Vietnamese => write!(f, "VN"),
        }
    }
}

#[async_trait]
pub trait AnimeProvider: Send + Sync {
    fn name(&self) -> &str;
    fn language(&self) -> Language;
    fn supported_languages(&self) -> Vec<String>;

    async fn search(&self, query: &str) -> Result<Vec<Anime>>;
    async fn get_episodes(&self, anime_id: &str) -> Result<Vec<Episode>>;
    async fn get_stream_url(&self, episode_id: &str) -> Result<StreamInfo>;
}

pub struct ProviderRegistry {
    providers: Vec<Arc<dyn AnimeProvider>>,
}

impl ProviderRegistry {
    pub fn new(config: &Config) -> Self {
        let mut providers: Vec<Arc<dyn AnimeProvider>> = Vec::new();

        // --- English Sources ---
        if config.sources.miruro {
            providers.push(Arc::new(miruro::MiruroProvider::new()));
        }

        if config.sources.anizone {
            providers.push(Arc::new(anizone::AniZoneProvider::new()));
        }

        if config.sources.animegg {
            providers.push(Arc::new(animegg::AnimeGgProvider::new()));
        }

        if config.sources.moviebox {
            providers.push(Arc::new(moviebox::MovieBoxProvider::new()));
        }

        // --- Vietnamese Sources ---
        if config.sources.kkphim {
            providers.push(Arc::new(kkphim::KkphimProvider::new()));
        }

        if config.sources.vsmov {
            providers.push(Arc::new(vsmov::VsmovProvider::new()));
        }

        Self { providers }
    }

    pub async fn search_all(&self, query: &str) -> Result<Vec<Anime>> {
        let mut all_results = Vec::new();

        for provider in &self.providers {
            if let Ok(mut results) = provider.search(query).await {
                all_results.append(&mut results);
            }
        }

        Ok(all_results)
    }

    pub async fn search_filtered(&self, query: &str, languages: &[Language]) -> Result<Vec<Anime>> {
        let mut all_results = Vec::new();

        for provider in &self.providers {
            // Only search providers that match the selected languages
            if languages.contains(&provider.language()) {
                if let Ok(mut results) = provider.search(query).await {
                    all_results.append(&mut results);
                }
            }
        }

        Ok(all_results)
    }

    pub fn get_provider(&self, name: &str) -> Option<&Arc<dyn AnimeProvider>> {
        self.providers.iter().find(|p| p.name() == name)
    }

    pub fn list_providers(&self) -> &[Arc<dyn AnimeProvider>] {
        &self.providers
    }
}

pub fn parse_episode_number(name: &str) -> u32 {
    // "1061.5" is a half episode, not episode 10615.
    if name
        .replace("Tập ", "")
        .replace("Tap ", "")
        .trim()
        .parse::<f64>()
        .is_ok_and(|n| n.fract() != 0.0)
    {
        return 0;
    }

    let mut ep_num = name
        .replace("Tập ", "")
        .replace("Tap ", "")
        .trim()
        .parse::<u32>()
        .unwrap_or_else(|_| {
            name.chars()
                .filter(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<u32>()
                .unwrap_or(0)
        });

    if ep_num == 0 && name.trim().eq_ignore_ascii_case("full") {
        ep_num = 1;
    }
    ep_num
}
