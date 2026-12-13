//! Drives the app with fake sources and draws into an in-memory terminal.

use super::app::{App, Msg, Overlay, Screen};
use super::screens;
use super::setup::Environment;
use crate::config::{
    Config, LayoutStyle, PlayerMode, Posters, SubtitleLanguage, SymbolSet, ThemePreset,
};
use crate::db::{Database, WatchHistory};
use crate::player::PlayerEvent;
use crate::providers::{Anime, AnimeProvider, Episode, Language, ProviderRegistry, StreamInfo};
use anyhow::Result;
use async_trait::async_trait;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{backend::TestBackend, Terminal};
use ratatui_image::picker::ProtocolType;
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

/// What the terminal would have reported, for the setup to explain and
/// recommend from. A normal 10x20 cell, unless a test wants otherwise.
fn measured(protocol: ProtocolType) -> Environment {
    Environment {
        protocol: match protocol {
            ProtocolType::Kitty => Some(Posters::Kitty),
            ProtocolType::Sixel => Some(Posters::Sixel),
            ProtocolType::Iterm2 => Some(Posters::Iterm2),
            ProtocolType::Halfblocks => None,
        },
        cell: Some((10, 20)),
        truecolor: true,
        unicode: true,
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
    assert!(text.contains("30 ep"), "{text}");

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
    assert!(text.contains("Episode 1 / 30"), "{text}");
    assert!(text.contains(" Broken EN  Viet VN "), "{text}");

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
    // The source picker: `s` opens it, the arrows move, Enter takes.
    press(&mut app, KeyCode::Char('s')).await;
    let text = screen_text(&mut app, 80, 24);
    assert!(text.contains(" Source "), "{text}");
    press(&mut app, KeyCode::Down).await;
    press(&mut app, KeyCode::Enter).await;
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
async fn setup_saves_what_the_user_saw() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    let outputs = vec!["kitty".to_string(), "tct".to_string()];
    app.start_setup(
        ProtocolType::Kitty,
        Some(outputs),
        measured(ProtocolType::Kitty),
    );
    assert!(screen_text(&mut app, 80, 24).contains("Are all of these clear?"));

    press(&mut app, KeyCode::Char('y')).await; // symbols
    press(&mut app, KeyCode::Char('n')).await; // no Nerd Font
    press(&mut app, KeyCode::Char('y')).await; // Braille spinner
    press(&mut app, KeyCode::Char('y')).await; // colour

    // Kitty draws with a placeholder character; no other choice may keep it.
    let kitty = '\u{10eeee}';
    let text = screen_text(&mut app, 80, 24);
    assert!(text.contains("Full image (Kitty)") && text.contains(kitty));
    press(&mut app, KeyCode::Right).await;
    let text = screen_text(&mut app, 80, 24);
    assert!(text.contains("Half blocks") && !text.contains(kitty));
    press(&mut app, KeyCode::Left).await;
    press(&mut app, KeyCode::Enter).await;

    assert!(screen_text(&mut app, 100, 30).contains("Layout: Split"));
    press(&mut app, KeyCode::Right).await;
    assert!(screen_text(&mut app, 100, 30).contains("Layout: Poster"));
    press(&mut app, KeyCode::Enter).await;

    // A failed test video says why, on the setup screen.
    app.video_tested(Err("no such output".into()));
    assert!(screen_text(&mut app, 80, 24).contains("no such output"));
    let outputs = vec!["kitty".to_string(), "tct".to_string()];
    app.start_setup(
        ProtocolType::Kitty,
        Some(outputs),
        measured(ProtocolType::Kitty),
    );
    for answer in ['y', 'n', 'y', 'y', 'y', 'y'] {
        press(&mut app, KeyCode::Char(answer)).await;
    }

    // Kitty posters worked, so Kitty video is offered first.
    assert!(screen_text(&mut app, 80, 24).contains("(kitty)"));
    // The first output shows nothing, the second one works.
    for seen in ['n', 'y'] {
        press(&mut app, KeyCode::Char('y')).await;
        assert!(app.video_test.take().is_some());
        app.video_tested(Ok(()));
        press(&mut app, KeyCode::Char(seen)).await;
    }

    assert_eq!(app.screen, Screen::Search);
    let saved = Config::load_from(&dir.join("config.toml")).unwrap();
    assert!(saved.ui.setup_done);
    assert_eq!(saved.ui.symbols, SymbolSet::Unicode);
    assert_eq!(saved.ui.truecolor, Some(true));
    // What was detected is checked again next time rather than pinned.
    assert_eq!(saved.ui.posters, Some(Posters::Auto));
    assert_eq!(saved.ui.layout, LayoutStyle::Poster);
    assert_eq!(saved.player.terminal_video.as_deref(), Some("tct"));
    assert_eq!(saved.player.mode, PlayerMode::Terminal);
}

#[tokio::test]
async fn a_plain_terminal_gets_ascii_only() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    open_frieren(&mut app).await;
    app.start_setup(
        ProtocolType::Halfblocks,
        None,
        measured(ProtocolType::Halfblocks),
    );
    press(&mut app, KeyCode::Char('n')).await; // symbols
    press(&mut app, KeyCode::Char('n')).await; // colour, no spinner question
                                               // Text art is offered, not assumed; half blocks cannot be drawn here.
                                               // No Unicode, so no half blocks: text art is the recommendation, and it
                                               // is still the user's to accept.
    assert!(screen_text(&mut app, 80, 24).contains("Posters: ASCII art"));
    press(&mut app, KeyCode::Right).await;
    assert!(!screen_text(&mut app, 80, 24).contains("Posters: ASCII art"));
    press(&mut app, KeyCode::Left).await;
    press(&mut app, KeyCode::Enter).await;
    assert!(screen_text(&mut app, 80, 24).is_ascii());
    press(&mut app, KeyCode::Enter).await; // layout
    assert!(screen_text(&mut app, 80, 24).contains("needs mpv"));
    press(&mut app, KeyCode::Enter).await;

    assert_eq!(app.screen, Screen::Show);
    assert_eq!(app.config.ui.posters, Some(Posters::Ascii));
    for layout in LayoutStyle::ALL {
        app.config.ui.layout = layout;
        for screen in [Screen::Home, Screen::Search, Screen::Show, Screen::Settings] {
            app.screen = screen;
            let text = screen_text(&mut app, 100, 30);
            assert!(text.is_ascii(), "{text}");
        }
    }
    app.screen = Screen::Show;
    press(&mut app, KeyCode::Char('?')).await;
    assert!(screen_text(&mut app, 100, 40).is_ascii());
}

#[tokio::test]
async fn setup_can_be_skipped_and_asked_for_again() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    app.start_setup(
        ProtocolType::Halfblocks,
        None,
        measured(ProtocolType::Halfblocks),
    );
    press(&mut app, KeyCode::Esc).await;
    assert_eq!(app.screen, Screen::Search);
    assert!(app.config.ui.setup_done);
    assert_eq!(app.config.ui.posters, None);

    app.screen = Screen::Settings;
    for _ in 0..10 {
        press(&mut app, KeyCode::Down).await;
    }
    press(&mut app, KeyCode::Enter).await;
    assert!(app.setup_requested);
}

#[tokio::test]
async fn text_art_is_never_picked_unasked() {
    for detected in [ProtocolType::Halfblocks, ProtocolType::Sixel] {
        let dir = scratch();
        let mut app = app_at(&dir).await;
        app.start_setup(detected, None, measured(detected));
        press(&mut app, KeyCode::Char('y')).await; // symbols
                                                   // A stray Enter does not claim to see icons.
        press(&mut app, KeyCode::Enter).await;
        assert!(screen_text(&mut app, 80, 24).contains("Are these four icons?"));
        press(&mut app, KeyCode::Char('n')).await;
        press(&mut app, KeyCode::Char('y')).await; // Braille spinner
        press(&mut app, KeyCode::Char('y')).await; // colour

        // Accept what the pickers start on, then close the mpv notice.
        for _ in 0..3 {
            press(&mut app, KeyCode::Enter).await;
        }
        assert_eq!(app.screen, Screen::Search);
        assert_eq!(app.config.ui.symbols, SymbolSet::Unicode);
        assert_eq!(app.config.ui.posters, Some(Posters::Auto));
        assert_eq!(app.config.ui.layout, LayoutStyle::Split);
    }
}

#[tokio::test]
async fn covers_turned_off_before_the_setup_stay_off() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    app.config.ui.images = false;
    app.start_setup(ProtocolType::Kitty, None, measured(ProtocolType::Kitty));
    for answer in ['y', 'n', 'y', 'y'] {
        press(&mut app, KeyCode::Char(answer)).await;
    }
    assert!(screen_text(&mut app, 80, 24).contains("Posters: No image"));
}

#[tokio::test]
async fn layouts_can_be_switched_while_browsing() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    type_text(&mut app, "frieren").await;
    press(&mut app, KeyCode::Enter).await;
    settle(&mut app).await;

    // The column the preview's synopsis starts in, if there is a preview.
    let preview = |app: &mut App| {
        screen_text(app, 100, 30)
            .lines()
            .find_map(|line| line.find("An elf").map(|at| line[..at].chars().count()))
    };
    // Split, Poster, Wide, Stacked, then Compact, which has no preview.
    assert!(preview(&mut app).is_some_and(|column| column > 50));
    press(&mut app, KeyCode::F(2)).await;
    // The poster preview sits on the left half of the screen.
    assert!(preview(&mut app).is_some_and(|column| column < 50));
    press(&mut app, KeyCode::F(2)).await;
    assert_eq!(app.config.ui.layout, LayoutStyle::Wide);
    press(&mut app, KeyCode::F(2)).await;
    assert_eq!(app.config.ui.layout, LayoutStyle::Stacked);
    press(&mut app, KeyCode::F(2)).await;
    assert_eq!(preview(&mut app), None);
    press(&mut app, KeyCode::F(2)).await;
    let saved = Config::load_from(&dir.join("config.toml")).unwrap();
    assert_eq!(saved.ui.layout, LayoutStyle::Split);
}

#[tokio::test]
async fn every_screen_draws_at_any_size() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    open_frieren(&mut app).await;
    for layout in LayoutStyle::ALL {
        app.config.ui.layout = layout;
        for screen in [Screen::Home, Screen::Search, Screen::Show, Screen::Settings] {
            app.screen = screen;
            for (width, height) in [(1, 1), (20, 6), (60, 15), (200, 60)] {
                screen_text(&mut app, width, height);
            }
        }
    }
    app.screen = Screen::Show;
    press(&mut app, KeyCode::Char('?')).await;
    assert!(screen_text(&mut app, 100, 40).contains("Jump to episode"));
    press(&mut app, KeyCode::Esc).await;
    app.start_setup(
        ProtocolType::Kitty,
        Some(vec!["tct".to_string()]),
        measured(ProtocolType::Kitty),
    );
    // Symbols, icons, spinner, colour, posters, layout, then the test video
    // and what the user saw of it.
    for answer in ['y', 'y', 'y', 'y', 'y', 'y', 'y', 'y'] {
        for (width, height) in [(1, 1), (20, 6), (80, 24), (200, 60)] {
            screen_text(&mut app, width, height);
        }
        press(&mut app, KeyCode::Char(answer)).await;
        // The event loop plays the clip and reports back; tests have no mpv,
        // so the request is answered directly.
        if app.video_test.take().is_some() {
            app.video_tested(Ok(()));
        }
    }
    if app.screen != Screen::Show {
        let text = screen_text(&mut app, 80, 24);
        panic!("still in setup, showing:\n{text}");
    }
    press(&mut app, KeyCode::Char('L')).await;
    assert!(screen_text(&mut app, 100, 40).contains(" Log "));
}

#[tokio::test]
async fn the_show_name_is_written_under_its_poster() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    open_frieren(&mut app).await;
    assert_eq!(app.screen, Screen::Show);
    let name = app.show.as_ref().unwrap().title.name.clone();

    // Every layout with a poster captions it; Compact shows no poster at all.
    for layout in [LayoutStyle::Split, LayoutStyle::Poster] {
        app.config.ui.layout = layout;
        let mut terminal = Terminal::new(TestBackend::new(100, 34)).unwrap();
        terminal
            .draw(|frame| screens::draw(&mut app, frame))
            .unwrap();
        let buffer = terminal.backend().buffer();

        // Below the header row, somewhere in the poster column.
        let mut rows = Vec::new();
        for y in 1..34u16 {
            let row: String = (0..60u16)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect();
            if row.contains(&name[..name.len().min(10)]) {
                rows.push(y);
            }
        }
        assert!(
            !rows.is_empty(),
            "{layout:?} never wrote {name:?} below the header"
        );

        // The description sits somewhere below the name, in the poster column.
        let described = rows.iter().any(|&y| {
            (1..6).any(|below| {
                let at = (y + below).min(33);
                let row: String = (0..60u16)
                    .map(|x| buffer[(x, at)].symbol().to_string())
                    .collect();
                row.contains("An elf")
            })
        });
        assert!(
            described,
            "{layout:?} never wrote the description under the name"
        );
    }
}

#[tokio::test]
async fn the_theme_can_be_changed_in_settings() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    app.screen = Screen::Settings;
    // Theme sits directly under Layout, so it is reachable by name.
    let text = screen_text(&mut app, 90, 34);
    assert!(text.contains("Theme"), "no Theme row:\n{text}");
    assert!(text.contains(ThemePreset::default().name()));

    // Move to the Theme row and pick the next preset.
    let rows: Vec<&str> = ["Play in", "Player", "Subtitles", "Audio", "Quality"].to_vec();
    assert!(rows.len() >= 5);
    for _ in 0..8 {
        press(&mut app, KeyCode::Down).await;
    }
    press(&mut app, KeyCode::Enter).await;
    assert_ne!(app.config.ui.theme, ThemePreset::default());

    let saved = Config::load_from(&dir.join("config.toml")).unwrap();
    assert_eq!(saved.ui.theme, app.config.ui.theme);
}

#[tokio::test]
async fn tab_switches_english_and_vietnamese_subtitles_on_the_show_screen() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    open_frieren(&mut app).await;
    assert_eq!(app.screen, Screen::Show);

    app.config.player.subtitles = SubtitleLanguage::English;
    press(&mut app, KeyCode::Tab).await;
    assert_eq!(app.config.player.subtitles, SubtitleLanguage::Vietnamese);
    press(&mut app, KeyCode::Tab).await;
    assert_eq!(app.config.player.subtitles, SubtitleLanguage::English);
    // The choice is saved, not just held for this run.
    let saved = Config::load_from(&dir.join("config.toml")).unwrap();
    assert_eq!(saved.player.subtitles, SubtitleLanguage::English);

    // The screen says which one is on, next to the key that changes it.
    let text = screen_text(&mut app, 100, 30);
    assert!(text.contains("Tab to switch"), "{text}");
}

#[tokio::test]
async fn the_source_still_switches_with_its_own_key() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    open_frieren(&mut app).await;
    let before = app.show.as_ref().unwrap().source;
    // `s` opens the picker; Enter on another row switches to it.
    press(&mut app, KeyCode::Char('s')).await;
    assert_eq!(app.overlay, Some(Overlay::Sources));
    press(&mut app, KeyCode::Down).await;
    press(&mut app, KeyCode::Enter).await;
    settle(&mut app).await;
    let after = app.show.as_ref().unwrap().source;
    assert_ne!(before, after, "choosing a row should switch source");
    assert_eq!(app.overlay, None);
}

#[tokio::test]
async fn the_source_picker_lists_languages_and_esc_keeps_the_source() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    open_frieren(&mut app).await;
    press(&mut app, KeyCode::Char('s')).await;
    let text = screen_text(&mut app, 80, 24);
    assert!(text.contains("Broken EN"), "{text}");
    assert!(text.contains("Viet VN"), "{text}");

    // Esc closes the picker without changing anything.
    press(&mut app, KeyCode::Down).await;
    press(&mut app, KeyCode::Esc).await;
    assert_eq!(app.overlay, None);
    assert_eq!(app.show.as_ref().unwrap().source, 0);
}

#[tokio::test]
async fn the_setup_says_how_many_questions_are_left() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    app.start_setup(
        ProtocolType::Kitty,
        Some(vec!["tct".into()]),
        measured(ProtocolType::Kitty),
    );
    assert!(screen_text(&mut app, 80, 30).contains("1 of 8"));

    for _ in 0..3 {
        press(&mut app, KeyCode::Char('y')).await;
    }
    // Colour is the fourth question when the Unicode ones were shown.
    assert!(screen_text(&mut app, 80, 30).contains("4 of 8"));
}

#[tokio::test]
async fn escape_steps_back_one_question_instead_of_abandoning_the_setup() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    app.start_setup(
        ProtocolType::Kitty,
        Some(vec!["tct".into()]),
        measured(ProtocolType::Kitty),
    );

    press(&mut app, KeyCode::Char('y')).await; // symbols
    assert!(screen_text(&mut app, 80, 30).contains("Are these four icons?"));
    press(&mut app, KeyCode::Esc).await;
    // Back on the first question, and still in the setup.
    assert_eq!(app.screen, Screen::Setup);
    assert!(screen_text(&mut app, 80, 30).contains("1 of 8"));
    assert!(!app.config.ui.setup_done);

    // Esc from the first question leaves the setup, as it always did.
    press(&mut app, KeyCode::Esc).await;
    assert_eq!(app.screen, Screen::Search);
}

#[tokio::test]
async fn a_font_without_unicode_is_asked_two_fewer_questions() {
    let dir = scratch();
    let mut app = app_at(&dir).await;
    app.start_setup(
        ProtocolType::Halfblocks,
        None,
        measured(ProtocolType::Halfblocks),
    );
    press(&mut app, KeyCode::Char('n')).await; // no Unicode
                                               // The icon and spinner questions are skipped, so colour comes next.
    let text = screen_text(&mut app, 80, 30);
    assert!(text.contains("Is this a smooth fade?"), "{text}");
    assert!(text.contains("2 of 6"), "{text}");
}
