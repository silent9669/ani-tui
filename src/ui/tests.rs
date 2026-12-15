//! Drives the app with fake sources and draws into an in-memory terminal.

use super::app::{App, Card, Msg, Overlay, RowKind, Screen};
use crate::anilist::Info;
use crate::config::{Config, PlayerMode, Posters};
use crate::db::{Database, History};
use crate::player::PlayerEvent;
use crate::providers::{Anime, Episode, Language, Provider, Registry, StreamInfo};
use anyhow::Result;
use async_trait::async_trait;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use std::sync::Arc;

struct Fake {
    name: &'static str,
    languages: &'static [Language],
    title: &'static str,
    streams: bool,
}

#[async_trait]
impl Provider for Fake {
    fn name(&self) -> &'static str {
        self.name
    }

    fn languages(&self) -> &'static [Language] {
        self.languages
    }

    async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        if !query.to_lowercase().contains("frieren") {
            return Ok(Vec::new());
        }
        let mut anime = Anime::new(self.name, "frieren", self.title);
        anime.alt_title = Some("Sousou no Frieren".into());
        anime.total_episodes = Some(28);
        anime.synopsis =
            Some("An elf mage outlives the party that defeated the Demon King.".into());
        Ok(vec![anime])
    }

    async fn episodes(&self, _id: &str) -> Result<Vec<Episode>> {
        Ok((1..=28)
            .map(|n| Episode::new(format!("{}-{n}", self.name), n))
            .collect())
    }

    async fn stream(&self, episode_id: &str, _dub: bool) -> Result<StreamInfo> {
        anyhow::ensure!(self.streams, "offline");
        Ok(StreamInfo {
            video_url: format!("https://video.example/{episode_id}.m3u8"),
            ..Default::default()
        })
    }
}

fn registry(first_streams: bool) -> Registry {
    Registry::from_providers(vec![
        Arc::new(Fake {
            name: "Alpha",
            languages: &[Language::English],
            title: "Frieren: Beyond Journey's End",
            streams: first_streams,
        }),
        Arc::new(Fake {
            name: "Beta",
            languages: &[Language::Vietnamese],
            title: "Frieren: Pháp Sư Tiễn Táng",
            streams: true,
        }),
    ])
}

fn app_with(registry: Registry, configure: impl FnOnce(&mut Config)) -> App {
    let mut config = Config::default();
    config.ui.setup_done = true;
    config.ui.posters = Posters::Off;
    configure(&mut config);
    let db = Arc::new(Database::in_memory().unwrap());
    let mut app = App::new(config, db, registry);
    app.set_config_path(std::env::temp_dir().join(format!(
        "ani-tui-test-{}-{:?}.toml",
        std::process::id(),
        std::thread::current().id()
    )));
    app.splash = None;
    app.ask_terminal = false;
    app.mpv = Some(crate::player::MpvInfo {
        program: "mpv".into(),
        version: "0.42.0".into(),
        outputs: vec!["kitty".into()],
    });
    app
}

fn app() -> App {
    app_with(registry(true), |_| {})
}

fn key(app: &mut App, code: KeyCode) {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        key(app, KeyCode::Char(c));
    }
}

/// Lets background tasks finish and their messages arrive.
async fn settle(app: &mut App) {
    for _ in 0..50 {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        while let Ok(msg) = app.rx_for_tests().try_recv() {
            app.on_msg(msg);
        }
    }
}

pub fn render(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| super::draw::draw(app, frame))
        .unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn info(title: &str) -> Info {
    Info {
        id: 1,
        mal_id: Some(52991),
        title: title.into(),
        romaji: Some("Sousou no Frieren".into()),
        description: Some("The adventure is over but life goes on for an elf mage.".into()),
        score: Some(91),
        genres: vec!["Adventure".into(), "Drama".into()],
        episodes: Some(28),
        year: Some(2023),
        format: Some("TV".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn search_merges_sources_and_opens_the_show() {
    let mut app = app();
    key(&mut app, KeyCode::Char('/'));
    assert!(app.search.editing);
    type_text(&mut app, "frieren");
    key(&mut app, KeyCode::Enter);
    settle(&mut app).await;
    assert_eq!(app.search.pending, 0);
    // One show from two sources, matched by its other name.
    assert_eq!(app.results().len(), 1);
    assert_eq!(app.results()[0].sources.len(), 2);
    let screen = render(&mut app, 120, 36);
    assert!(screen.contains("1 show"), "{screen}");
    assert!(screen.contains("🇺🇸"), "{screen}");
    assert!(screen.contains("🇻🇳"), "{screen}");
    assert!(screen.contains("28 ep"), "{screen}");

    // The Vietnamese filter keeps it, English too; the grid opens it.
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.results().len(), 1);
    key(&mut app, KeyCode::Enter);
    settle(&mut app).await;
    assert_eq!(app.screen, Screen::Show);
    let show = app.show.as_ref().unwrap();
    assert_eq!(show.ready().len(), 28);
    let screen = render(&mut app, 120, 36);
    assert!(screen.contains("Episodes  28"), "{screen}");
    assert!(screen.contains("Play E1"), "{screen}");
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.screen, Screen::Search);
}

#[tokio::test]
async fn playing_falls_back_to_the_next_source_and_records_progress() {
    let mut app = app_with(registry(false), |config| config.player.skip_intro = false);
    app.start_search_with("frieren".into());
    settle(&mut app).await;
    key(&mut app, KeyCode::Enter);
    settle(&mut app).await;
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Right);
    // Episode 3 from Alpha fails; Beta plays it. Window mode opens mpv,
    // which is not wanted here, so the resolved stream is checked directly.
    app.config.player.mode = PlayerMode::Terminal;
    key(&mut app, KeyCode::Enter);
    settle(&mut app).await;
    let request = app.terminal_play.take().expect("a stream to play");
    assert_eq!(
        request.stream.video_url,
        "https://video.example/Beta-3.m3u8"
    );
    let job = app.playing.as_ref().unwrap().job;
    assert_eq!(
        app.playing
            .as_ref()
            .unwrap()
            .anime
            .as_ref()
            .unwrap()
            .provider,
        "Beta"
    );

    app.on_msg(Msg::Player {
        job,
        event: PlayerEvent::Progress {
            position: 600.0,
            duration: 1400.0,
        },
    });
    app.on_msg(Msg::Player {
        job,
        event: PlayerEvent::Closed { finished: false },
    });
    assert!(app.playing.is_none());
    let history = app.db.history(5).unwrap();
    assert_eq!(
        (
            history[0].episode,
            history[0].position,
            history[0].provider.as_str()
        ),
        (3, 600, "Beta")
    );
    // Home now offers to continue.
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.screen, Screen::Home);
    assert!(matches!(app.home.selected(), Some(Card::History(_))));
    let screen = render(&mut app, 120, 40);
    assert!(screen.contains("Continue Watching"), "{screen}");
    assert!(screen.contains("Resume E3"), "{screen}");
}

#[tokio::test]
async fn finishing_an_episode_counts_down_to_the_next() {
    let mut app = app_with(registry(true), |config| config.player.skip_intro = false);
    app.config.player.mode = PlayerMode::Terminal;
    app.start_search_with("frieren".into());
    settle(&mut app).await;
    key(&mut app, KeyCode::Enter);
    settle(&mut app).await;
    key(&mut app, KeyCode::Enter);
    settle(&mut app).await;
    app.terminal_play.take().unwrap();
    let job = app.playing.as_ref().unwrap().job;
    app.on_msg(Msg::Player {
        job,
        event: PlayerEvent::Progress {
            position: 1390.0,
            duration: 1400.0,
        },
    });
    app.on_msg(Msg::Player {
        job,
        event: PlayerEvent::Closed { finished: true },
    });
    assert!(app.show.as_ref().unwrap().watched.contains(&1));
    assert_eq!(app.up_next.as_ref().map(|u| u.episode), Some(2));
    assert!(render(&mut app, 120, 36).contains("Next: Episode 2"));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.playing.as_ref().map(|p| p.episode), Some(2));
}

#[tokio::test]
async fn a_browser_page_plays_the_episode_and_reports_back() {
    let mut app = app_with(registry(true), |config| {
        config.player.skip_intro = false;
        config.player.mode = PlayerMode::Browser;
        config.player.web_port = 0;
    });
    // Over ssh nothing is opened on this computer.
    app.web_page = Some("already open".into());
    app.start_search_with("frieren".into());
    settle(&mut app).await;
    key(&mut app, KeyCode::Enter);
    settle(&mut app).await;
    key(&mut app, KeyCode::Enter);
    settle(&mut app).await;
    let url = app
        .playing
        .as_ref()
        .and_then(|p| p.url.clone())
        .expect("a page");
    assert!(render(&mut app, 120, 36).contains(&url));
    let local = format!(
        "http://127.0.0.1:{}",
        url.split_once("//").unwrap().1.split_once(':').unwrap().1
    );
    let client = reqwest::Client::new();
    let now: serde_json::Value = client
        .get(format!("{local}/now"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(now["title"], "Frieren: Beyond Journey's End - Episode 1");
    let job = now["id"].as_u64().unwrap();

    let event =
        |kind: &str| format!(r#"{{"id":{job},"kind":"{kind}","position":700,"duration":1400}}"#);
    client
        .post(format!("{local}/event"))
        .body(event("progress"))
        .send()
        .await
        .unwrap();
    settle(&mut app).await;
    assert_eq!(app.db.history(1).unwrap()[0].position, 700);
    // The page's Next button.
    client
        .post(format!("{local}/event"))
        .body(event("next"))
        .send()
        .await
        .unwrap();
    settle(&mut app).await;
    assert_eq!(app.playing.as_ref().map(|p| p.episode), Some(2));
    let now: serde_json::Value = client
        .get(format!("{local}/now"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(now["title"].as_str().unwrap().ends_with("Episode 2"));
}

#[tokio::test]
async fn home_shows_rows_and_the_focused_show() {
    let mut app = app();
    let anime = Anime::new("Alpha", "frieren", "Frieren: Beyond Journey's End");
    app.db
        .save_history(&History {
            key: crate::db::key(&anime),
            provider: "Alpha".into(),
            title: anime.title.clone(),
            cover_url: String::new(),
            episode: 4,
            position: 300,
            duration: 1400,
            updated_at: chrono::Utc::now(),
        })
        .unwrap();
    app.refresh_home();
    app.on_msg(Msg::Catalog {
        kind: RowKind::Trending,
        result: Ok(vec![
            info("Frieren: Beyond Journey's End"),
            info("Dandadan"),
        ]),
    });
    app.on_msg(Msg::Catalog {
        kind: RowKind::Popular,
        result: Err("offline".into()),
    });
    let screen = render(&mut app, 140, 44);
    for wanted in [
        "ANI-TUI",
        "Continue Watching",
        "Trending Now",
        "91% rating",
        "Adventure",
        "Resume E4",
    ] {
        assert!(screen.contains(wanted), "{wanted} missing:\n{screen}");
    }
    key(&mut app, KeyCode::Down);
    assert_eq!(app.home.rows[app.home.row].kind, RowKind::Trending);
    key(&mut app, KeyCode::Right);
    assert_eq!(
        app.home.selected().map(|c| c.name().to_string()).as_deref(),
        Some("Dandadan")
    );
    // Removing from Continue Watching.
    key(&mut app, KeyCode::Up);
    key(&mut app, KeyCode::Char('x'));
    assert!(app.db.history(5).unwrap().is_empty());
}

#[tokio::test]
async fn a_trending_show_is_found_on_the_sources_by_name() {
    let mut app = app();
    app.on_msg(Msg::Catalog {
        kind: RowKind::Trending,
        result: Ok(vec![info("Frieren: Beyond Journey's End")]),
    });
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.screen, Screen::Show);
    assert!(app.show.as_ref().unwrap().title.sources.is_empty());
    settle(&mut app).await;
    let show = app.show.as_ref().unwrap();
    assert_eq!(show.title.sources.len(), 2);
    assert!(!show.finding);
    assert_eq!(show.ready().len(), 28);
    key(&mut app, KeyCode::Char('s'));
    assert_eq!(app.overlay, Some(Overlay::Sources));
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.show.as_ref().unwrap().anime().unwrap().provider, "Beta");
}

#[tokio::test]
async fn settings_change_and_are_saved() {
    let mut app = app();
    key(&mut app, KeyCode::Char(','));
    assert_eq!(app.screen, Screen::Settings);
    let screen = render(&mut app, 100, 40);
    assert!(
        screen.contains("Watch in") && screen.contains("Window"),
        "{screen}"
    );
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.config.player.mode, PlayerMode::Terminal);
    let saved = Config::load_from(&std::env::temp_dir().join(format!(
        "ani-tui-test-{}-{:?}.toml",
        std::process::id(),
        std::thread::current().id()
    )))
    .unwrap();
    assert_eq!(saved.player.mode, PlayerMode::Terminal);
    // Turning a source off removes it from searches.
    let index = super::settings::items(&mut app)
        .iter()
        .position(|e| e.label == "HiAnime")
        .unwrap();
    app.settings_cursor = index;
    key(&mut app, KeyCode::Enter);
    assert!(!app.config.sources.hianime);
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.screen, Screen::Home);
}

#[tokio::test]
async fn the_setup_walks_through_and_finishes() {
    let mut app = app_with(registry(true), |config| config.ui.setup_done = false);
    assert_eq!(app.screen, Screen::Setup);
    let screen = render(&mut app, 110, 34);
    assert!(
        screen.contains("Set up ani-tui") && screen.contains("Player"),
        "{screen}"
    );
    key(&mut app, KeyCode::Enter); // welcome
    key(&mut app, KeyCode::Enter); // posters: automatic
    key(&mut app, KeyCode::Enter); // window, so no video test
    assert!(render(&mut app, 110, 34).contains("Which icons"));
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter); // ASCII icons
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter); // Vietnamese subtitles
    assert!(render(&mut app, 110, 34).contains("All set"));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.screen, Screen::Home);
    assert!(app.config.ui.setup_done);
    assert_eq!(app.config.ui.symbols, crate::config::SymbolSet::Ascii);
    assert_eq!(
        app.config.player.subtitles,
        crate::config::SubtitleLanguage::Vietnamese
    );
}

#[tokio::test]
async fn small_and_ascii_terminals_still_draw() {
    let mut app = app_with(registry(true), |config| {
        config.ui.symbols = crate::config::SymbolSet::Ascii;
        config.ui.dark_background = false;
    });
    app.start_search_with("frieren".into());
    settle(&mut app).await;
    for (width, height) in [(40, 12), (60, 20), (80, 24), (200, 60)] {
        for screen in [Screen::Home, Screen::Search, Screen::Settings] {
            app.screen = screen;
            let text = render(&mut app, width, height);
            assert!(
                text.is_ascii() || text.contains('…') || text.contains('“'),
                "{screen:?} {width}x{height}:\n{text}"
            );
        }
    }
    assert!(render(&mut app, 30, 8).contains("larger"));
}

#[tokio::test]
#[ignore = "prints screens for looking at"]
async fn print_screens() {
    let mut app = app();
    app.on_msg(Msg::Catalog {
        kind: RowKind::Trending,
        result: Ok(vec![
            info("Frieren: Beyond Journey's End"),
            info("Dandadan"),
            info("Solo Leveling"),
        ]),
    });
    println!("{}\n", render(&mut app, 130, 40));
    app.start_search_with("frieren".into());
    settle(&mut app).await;
    println!("{}\n", render(&mut app, 130, 40));
    key(&mut app, KeyCode::Enter);
    settle(&mut app).await;
    app.info.insert(
        crate::library::normalize("Frieren: Beyond Journey's End"),
        Some(info("Frieren: Beyond Journey's End")),
    );
    println!("{}\n", render(&mut app, 130, 40));
    app.screen = Screen::Settings;
    println!("{}\n", render(&mut app, 130, 40));
}
