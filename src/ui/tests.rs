//! Drives the app with fake sources and draws into an in-memory terminal.

use super::app::{App, Msg, Screen};
use super::screens;
use crate::config::{Config, PlayerMode};
use crate::db::{Database, WatchHistory};
use crate::player::PlayerEvent;
use crate::providers::{Anime, AnimeProvider, Episode, Language, ProviderRegistry, StreamInfo};
use anyhow::Result;
use async_trait::async_trait;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{backend::TestBackend, Terminal};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

struct Fake {
    name: &'static str,
    language: Language,
    title: &'static str,
    streams: bool,
}

#[async_trait]
impl AnimeProvider for Fake {
    fn name(&self) -> &str {
        self.name
    }

    fn language(&self) -> Language {
        self.language
    }

    async fn search(&self, _query: &str) -> Result<Vec<Anime>> {
        Ok(vec![Anime {
            id: "show".into(),
            provider: self.name.into(),
            title: self.title.into(),
            alt_title: Some("Frieren".into()),
            cover_url: String::new(),
            language: self.language,
            total_episodes: Some(30),
            synopsis: Some("An elf outlives her party.".into()),
            anilist_id: None,
        }])
    }

    async fn get_episodes(&self, _anime_id: &str) -> Result<Vec<Episode>> {
        Ok((1..=30)
            .map(|number| Episode {
                id: format!("{}-{number}", self.name),
                number,
                title: None,
                thumbnail: None,
                aniskip_episode_number: None,
            })
            .collect())
    }

    async fn get_stream_url(&self, episode_id: &str) -> Result<StreamInfo> {
        anyhow::ensure!(self.streams, "offline");
        Ok(StreamInfo {
            video_url: format!("https://video.example/{episode_id}.m3u8"),
            subtitles: Vec::new(),
            qualities: Vec::new(),
            headers: HashMap::new(),
            use_curl: false,
        })
    }
}

fn scratch() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ani-tui-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn app_at(dir: &std::path::Path) -> App {
    let mut config = Config::default();
    // Terminal mode stops short of launching a player, and nothing goes online.
    config.player.mode = PlayerMode::Terminal;
    config.player.skip_intro = false;
    let db = Arc::new(Database::open(dir.join("data.db")).await.unwrap());
    let mut app = App::new(config, db).await.unwrap();
    app.set_config_path(dir.join("config.toml"));
    app.registry = ProviderRegistry::from_providers(vec![
        Arc::new(Fake {
            name: "Broken",
            language: Language::English,
            title: "Frieren",
            streams: false,
        }),
        Arc::new(Fake {
            name: "Viet",
            language: Language::Vietnamese,
            title: "Pháp Sư Tiễn Táng",
            streams: true,
        }),
    ]);
    app
}

/// Handles messages from background tasks until they stop arriving.
async fn settle(app: &mut App) {
    while app.receive(Duration::from_millis(200)).await {}
}

async fn press(app: &mut App, code: KeyCode) {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE)).await;
}

async fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c)).await;
    }
}

fn screen_text(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| screens::draw(app, frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..height {
        for x in 0..width {
            text.push_str(buffer[(x, y)].symbol());
        }
        text.push('\n');
    }
    text
}

/// Searches and opens the only result.
async fn open_frieren(app: &mut App) {
    type_text(app, "frieren").await;
    press(app, KeyCode::Enter).await;
    settle(app).await;
    press(app, KeyCode::Enter).await;
    settle(app).await;
}

#[tokio::test]
async fn search_merges_sources_and_filters_by_language() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    assert_eq!(app.screen, Screen::Search);
    type_text(&mut app, "frieren").await;
    press(&mut app, KeyCode::Enter).await;
    settle(&mut app).await;

    let text = screen_text(&mut app, 100, 30);
    assert!(text.contains("Frieren"), "{text}");
    assert!(text.contains("EN VN"), "{text}");
    assert!(text.contains("Broken · Viet"), "{text}");

    press(&mut app, KeyCode::Tab).await;
    press(&mut app, KeyCode::Tab).await;
    assert_eq!(app.visible().len(), 1);
}

#[tokio::test]
async fn failing_source_falls_back_and_progress_is_remembered() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    open_frieren(&mut app).await;
    assert_eq!(app.screen, Screen::Show);
    let text = screen_text(&mut app, 100, 30);
    assert!(
        text.contains("Episode 1") && text.contains("of 30"),
        "{text}"
    );

    type_text(&mut app, "12").await;
    press(&mut app, KeyCode::Enter).await;
    settle(&mut app).await;
    let request = app.terminal_request.take().expect("a stream was resolved");
    assert_eq!(
        request.stream.video_url,
        "https://video.example/Viet-12.m3u8"
    );

    let job = app.playing.as_ref().unwrap().job;
    app.on_msg(Msg::Opened {
        job,
        result: Ok(()),
    })
    .await;
    for event in [
        PlayerEvent::Progress {
            position: 600.0,
            duration: 1400.0,
        },
        PlayerEvent::Closed { finished: false },
    ] {
        app.on_msg(Msg::Player { job, event }).await;
    }
    assert_eq!(app.history[0].episode_number, 12);
    assert_eq!(app.history[0].position_seconds, 600);

    // The next time it resumes where it stopped.
    press(&mut app, KeyCode::Enter).await;
    settle(&mut app).await;
    assert_eq!(app.terminal_request.take().unwrap().start_time, Some(600));
}

#[tokio::test]
async fn finishing_an_episode_marks_it_and_plays_the_next() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    open_frieren(&mut app).await;
    press(&mut app, KeyCode::Tab).await;
    settle(&mut app).await;
    press(&mut app, KeyCode::Enter).await;
    settle(&mut app).await;

    let job = app.playing.as_ref().unwrap().job;
    app.on_msg(Msg::Opened {
        job,
        result: Ok(()),
    })
    .await;
    app.on_msg(Msg::Player {
        job,
        event: PlayerEvent::Closed { finished: true },
    })
    .await;
    assert!(app.show.as_ref().unwrap().watched.contains(&1));
    assert_eq!(app.playing.as_ref().unwrap().episode.number, 2);
}

#[tokio::test]
async fn home_resumes_favorites_and_removes() {
    let dir = scratch();
    {
        let db = Database::open(dir.join("data.db")).await.unwrap();
        // A row written by an older release, for a source that no longer exists.
        db.save_watch_history(&WatchHistory {
            anime_id: "AllAnime:abc".into(),
            provider: "AllAnime".into(),
            title: "Old Show".into(),
            cover_url: String::new(),
            episode_number: 3,
            episode_title: None,
            position_seconds: 50,
            total_seconds: 100,
            updated_at: chrono::Utc::now(),
        })
        .await
        .unwrap();
    }
    let mut app = app_at(&dir).await;
    assert_eq!(app.screen, Screen::Home);
    let text = screen_text(&mut app, 100, 30);
    assert!(
        text.contains("Old Show") && text.contains("Ep 3 · 50%"),
        "{text}"
    );

    // Its source is gone, so opening it searches by name instead.
    press(&mut app, KeyCode::Enter).await;
    assert_eq!(app.screen, Screen::Search);
    assert_eq!(app.search.query, "Old Show");

    press(&mut app, KeyCode::Esc).await;
    press(&mut app, KeyCode::Char('x')).await;
    assert!(app.history.is_empty());
}

#[tokio::test]
async fn favorites_and_settings_are_saved() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    open_frieren(&mut app).await;
    press(&mut app, KeyCode::Char('f')).await;
    assert!(app.show.as_ref().unwrap().favorite);
    assert_eq!(app.favorites.len(), 1);

    press(&mut app, KeyCode::Char(',')).await;
    assert_eq!(app.screen, Screen::Settings);
    press(&mut app, KeyCode::Down).await;
    press(&mut app, KeyCode::Down).await;
    press(&mut app, KeyCode::Enter).await;
    let saved = Config::load_from(&dir.join("config.toml")).unwrap();
    assert_eq!(
        saved.player.subtitles,
        crate::config::SubtitleLanguage::Vietnamese
    );
}

#[tokio::test]
async fn every_screen_draws_at_any_size() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    open_frieren(&mut app).await;
    for screen in [Screen::Home, Screen::Search, Screen::Show, Screen::Settings] {
        app.screen = screen;
        for (width, height) in [(1, 1), (20, 6), (60, 15), (200, 60)] {
            screen_text(&mut app, width, height);
        }
    }
    app.screen = Screen::Show;
    press(&mut app, KeyCode::Char('?')).await;
    assert!(screen_text(&mut app, 100, 40).contains("Jump to episode"));
    press(&mut app, KeyCode::Esc).await;
    press(&mut app, KeyCode::Char('L')).await;
    assert!(screen_text(&mut app, 100, 40).contains(" Log "));
}
