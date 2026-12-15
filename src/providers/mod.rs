//! Streaming sources. Each one finds shows, lists their episodes and turns
//! an episode into a playable stream.
//!
//! A site that changes its pages makes its source return an error, never
//! panic; the others keep working.

pub mod animegg;
pub mod animehay;
pub mod anizone;
pub mod hianime;
pub mod kkphim;
pub mod megaplay;
pub mod miruro;
pub mod moviebox;
pub mod nguonc;
pub mod vsmov;

use crate::config::Sources;
use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Anime {
    pub id: String,
    pub provider: String,
    pub title: String,
    /// The original or romaji title, to match the same show across sources.
    pub alt_title: Option<String>,
    pub cover_url: String,
    pub total_episodes: Option<u32>,
    pub synopsis: Option<String>,
    pub anilist_id: Option<i64>,
}

impl Anime {
    pub fn new(provider: &str, id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            provider: provider.to_string(),
            title: title.into(),
            alt_title: None,
            cover_url: String::new(),
            total_episodes: None,
            synopsis: None,
            anilist_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Episode {
    pub id: String,
    pub number: u32,
    pub title: Option<String>,
}

impl Episode {
    pub fn new(id: impl Into<String>, number: u32) -> Self {
        Self {
            id: id.into(),
            number,
            title: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct StreamInfo {
    pub video_url: String,
    pub subtitles: Vec<Subtitle>,
    pub headers: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Subtitle {
    pub language: String,
    pub url: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum Language {
    English,
    Vietnamese,
}

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Self::English => "EN",
            Self::Vietnamese => "VI",
        }
    }
}

#[async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &'static str;
    /// The subtitle or dub languages this source serves.
    fn languages(&self) -> &'static [Language];
    /// Whether `stream(.., dub: true)` can work.
    fn has_dub(&self) -> bool {
        false
    }
    async fn search(&self, query: &str) -> Result<Vec<Anime>>;
    async fn episodes(&self, anime_id: &str) -> Result<Vec<Episode>>;
    async fn stream(&self, episode_id: &str, dub: bool) -> Result<StreamInfo>;
}

#[derive(Clone, Default)]
pub struct Registry {
    providers: Vec<Arc<dyn Provider>>,
}

impl Registry {
    pub fn new(sources: &Sources) -> Self {
        let mut providers: Vec<Arc<dyn Provider>> = Vec::new();
        let mut add = |on: bool, provider: Arc<dyn Provider>| {
            if on {
                providers.push(provider);
            }
        };
        add(sources.miruro, Arc::new(miruro::Miruro::new()));
        add(sources.hianime, Arc::new(hianime::HiAnime::new()));
        add(sources.anizone, Arc::new(anizone::AniZone::new()));
        add(sources.animegg, Arc::new(animegg::AnimeGg::new()));
        add(sources.moviebox, Arc::new(moviebox::MovieBox::new()));
        add(sources.kkphim, Arc::new(kkphim::KkPhim::new()));
        add(sources.vsmov, Arc::new(vsmov::VsMov::new()));
        add(sources.animehay, Arc::new(animehay::AnimeHay::new()));
        add(sources.nguonc, Arc::new(nguonc::NguonC::new()));
        add(sources.megaplay, Arc::new(megaplay::MegaPlay::new()));
        Self { providers }
    }

    pub fn from_providers(providers: Vec<Arc<dyn Provider>>) -> Self {
        Self { providers }
    }

    pub fn get(&self, name: &str) -> Option<&Arc<dyn Provider>> {
        self.providers.iter().find(|p| p.name() == name)
    }

    pub fn all(&self) -> &[Arc<dyn Provider>] {
        &self.providers
    }

    pub fn names(&self) -> Vec<String> {
        self.providers
            .iter()
            .map(|p| p.name().to_string())
            .collect()
    }

    pub fn languages_of(&self, provider: &str) -> &'static [Language] {
        self.get(provider).map_or(&[], |p| p.languages())
    }
}

/// The episode number in a label such as "Tập 07", "Episode 12" or "Full".
/// Half episodes ("12.5") are not numbered episodes and give 0.
pub fn episode_number(label: &str) -> u32 {
    let label = label.trim();
    if label.eq_ignore_ascii_case("full") {
        return 1;
    }
    let digits: String = label
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if digits.contains('.') && !digits.ends_with('.') {
        return 0;
    }
    digits.trim_end_matches('.').parse().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn episode_labels() {
        assert_eq!(episode_number("Tập 07"), 7);
        assert_eq!(episode_number("Episode 1061"), 1061);
        assert_eq!(episode_number("1061.5"), 0);
        assert_eq!(episode_number("Full"), 1);
        assert_eq!(episode_number("Tập 12-END"), 12);
        assert_eq!(episode_number("Trailer"), 0);
    }

    #[test]
    fn every_source_is_registered_when_switched_on() {
        let registry = Registry::new(&Sources::default());
        assert_eq!(
            registry.names(),
            [
                "Miruro", "HiAnime", "AniZone", "AnimeGG", "MovieBox", "KKPhim", "VSMov",
                "AnimeHay", "NguonC", "MegaPlay"
            ]
        );
        let sources = Sources {
            hianime: false,
            ..Sources::default()
        };
        assert!(Registry::new(&sources).get("HiAnime").is_none());
    }
}
