//! The application: its state, the messages background work sends back,
//! and the event loop. Screens only draw what is here.

use super::playback::{self, Job, Resolved};
use super::posters::{self, Covers};
use super::setup::Setup;
use super::theme::Theme;
use crate::anilist::{AniList, Info};
use crate::config::{Config, PlayerMode, Posters};
use crate::db::{self, Database, History};
use crate::library::{self, normalize, Title};
use crate::player::web::{self, WebEvent};
use crate::player::{self, video, PlayRequest, PlayerEvent};
use crate::providers::{Anime, Episode, Language, Registry};
use anyhow::Result;
use image::DynamicImage;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::DefaultTerminal;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

const SEARCH_TIMEOUT: Duration = Duration::from_secs(20);
/// Seconds before the next episode starts by itself.
pub const UP_NEXT_SECONDS: u64 = 8;

pub enum Msg {
    Searched {
        generation: u64,
        provider: String,
        result: Result<Vec<Anime>, String>,
    },
    /// More sources for the show page, found by name.
    Found {
        name: String,
        results: Vec<Anime>,
    },
    FindingDone {
        name: String,
    },
    Episodes {
        key: String,
        result: Result<Vec<Episode>, String>,
    },
    Info {
        name: String,
        info: Option<Info>,
    },
    Catalog {
        kind: RowKind,
        result: Result<Vec<Info>, String>,
    },
    Cover {
        url: String,
        image: Option<DynamicImage>,
    },
    Resolved {
        job: u64,
        result: Result<Resolved, String>,
    },
    WindowFailed {
        job: u64,
        error: String,
    },
    Player {
        job: u64,
        event: PlayerEvent,
    },
    Update(String),
    Installed(Result<String, String>),
    Web {
        job: u64,
        event: WebEvent,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Home,
    Search,
    Show,
    Settings,
    Setup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlay {
    Help,
    Log,
    Sources,
}

pub enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RowKind {
    Continue,
    MyList,
    Trending,
    Popular,
}

impl RowKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Continue => "Continue Watching",
            Self::MyList => "My List",
            Self::Trending => "Trending Now",
            Self::Popular => "Popular on AniList",
        }
    }
}

/// Something on a row of the home screen.
#[derive(Debug, Clone)]
pub enum Card {
    History(History),
    Saved(Anime),
    Catalog(Info),
}

impl Card {
    pub fn name(&self) -> &str {
        match self {
            Self::History(entry) => &entry.title,
            Self::Saved(anime) => &anime.title,
            Self::Catalog(info) => &info.title,
        }
    }

    pub fn cover(&self) -> &str {
        match self {
            Self::History(entry) => &entry.cover_url,
            Self::Saved(anime) => &anime.cover_url,
            Self::Catalog(info) => info.cover.as_deref().unwrap_or_default(),
        }
    }

    pub fn title(&self) -> Title {
        match self {
            Self::History(entry) => Title::single(entry.anime()),
            Self::Saved(anime) => Title::single(anime.clone()),
            Self::Catalog(info) => Title::named(&info.title, info.romaji.iter().cloned().collect()),
        }
    }
}

pub struct Row {
    pub kind: RowKind,
    pub cards: Vec<Card>,
    pub cursor: usize,
    pub loading: bool,
}

#[derive(Default)]
pub struct Home {
    pub rows: Vec<Row>,
    pub row: usize,
    /// The viewer moved between rows; until then the first row is selected.
    pub moved: bool,
}

impl Home {
    /// Rows with something in them, or still loading.
    pub fn visible(&self) -> Vec<usize> {
        (0..self.rows.len())
            .filter(|&i| self.rows[i].loading || !self.rows[i].cards.is_empty())
            .collect()
    }

    pub fn selected(&self) -> Option<&Card> {
        let row = self.rows.get(self.row)?;
        row.cards.get(row.cursor)
    }
}

#[derive(Default)]
pub struct Search {
    pub query: String,
    pub editing: bool,
    /// Only shows with this language; all when unset.
    pub filter: Option<Language>,
    pub titles: Vec<Title>,
    /// Sources still searching.
    pub pending: usize,
    pub generation: u64,
    pub cursor: usize,
    pub failures: Vec<String>,
    /// The query the results are for.
    pub searched: String,
}

pub struct Show {
    pub title: Title,
    /// Index into `title.sources`.
    pub source: usize,
    /// Episode lists by `provider:id`.
    pub episodes: HashMap<String, Load<Vec<Episode>>>,
    pub cursor: usize,
    pub watched: HashSet<u32>,
    pub history: Option<History>,
    pub favorite: bool,
    /// Still looking for the show on other sources.
    pub finding: bool,
    pub play_when_loaded: bool,
}

impl Show {
    pub fn anime(&self) -> Option<&Anime> {
        self.title.sources.get(self.source)
    }

    pub fn list(&self) -> Option<&Load<Vec<Episode>>> {
        self.episodes.get(&db::key(self.anime()?))
    }

    pub fn ready(&self) -> &[Episode] {
        match self.list() {
            Some(Load::Ready(list)) => list,
            _ => &[],
        }
    }

    /// The episode to resume, or the first one not watched.
    pub fn next_up(&self) -> Option<u32> {
        let list = self.ready();
        if let Some(history) = &self.history {
            if history.resumable() {
                return Some(history.episode);
            }
            if let Some(next) = list.iter().find(|e| e.number > history.episode) {
                return Some(next.number);
            }
        }
        list.iter()
            .find(|e| !self.watched.contains(&e.number))
            .or(list.first())
            .map(|e| e.number)
    }
}

pub struct Playing {
    pub job: u64,
    pub title: Title,
    pub anime: Option<Anime>,
    pub episode: u32,
    pub position: f64,
    pub duration: f64,
    pub terminal: bool,
    /// Found a stream; the player is open.
    pub started: bool,
    pub cover: String,
    /// The page playing it, when it plays in a browser.
    pub url: Option<String>,
}

pub struct UpNext {
    pub title: Title,
    pub episode: u32,
    pub at: Instant,
}

pub struct App {
    pub config: Config,
    config_path: Option<PathBuf>,
    pub registry: Registry,
    pub db: Arc<Database>,
    anilist: AniList,
    pub tx: UnboundedSender<Msg>,
    rx: UnboundedReceiver<Msg>,
    pub theme: Theme,
    pub screen: Screen,
    /// Where Esc on the show page returns to.
    pub came_from: Screen,
    pub home: Home,
    pub search: Search,
    pub show: Option<Show>,
    pub settings_cursor: usize,
    /// Cards per row in the search grid and tiles per row of episodes, as
    /// last drawn; moving up and down steps by these.
    pub search_columns: usize,
    pub episode_columns: usize,
    /// Digits typed on the show page, to jump to an episode.
    pub typed: Option<(String, Instant)>,
    pub setup: Option<Setup>,
    pub info: HashMap<String, Option<Info>>,
    info_pending: HashSet<String>,
    pub covers: Covers,
    pub playing: Option<Playing>,
    /// The episode that just ended, for finding the next one.
    last_played: Option<Playing>,
    pub up_next: Option<UpNext>,
    pub toast: Option<Toast>,
    pub overlay: Option<Overlay>,
    pub overlay_cursor: usize,
    pub log: Vec<String>,
    pub update: Option<String>,
    pub tick: u64,
    pub splash: Option<Instant>,
    pub quit: bool,
    next_job: u64,
    /// Work that needs the terminal itself, done between frames.
    pub terminal_play: Option<PlayRequest>,
    pub video_test: bool,
    pub wipe: bool,
    pub mpv: Option<player::MpvInfo>,
    /// The browser player, started the first time it is needed.
    web: Option<Arc<web::Server>>,
    /// The page's address, while a page is open.
    pub web_page: Option<String>,
    /// Ask the terminal what it can draw before the next frame.
    pub ask_terminal: bool,
}

impl App {
    pub fn new(config: Config, db: Arc<Database>, registry: Registry) -> Self {
        let (tx, rx) = unbounded_channel();
        let theme = Theme::new(&config.ui);
        let mut covers = Covers::new(db.clone(), tx.clone());
        covers.set_mode(config.ui.posters);
        let mut app = Self {
            screen: if config.ui.setup_done {
                Screen::Home
            } else {
                Screen::Setup
            },
            config,
            config_path: None,
            registry,
            db,
            anilist: AniList::new(),
            tx,
            rx,
            theme,
            came_from: Screen::Home,
            home: Home::default(),
            search: Search::default(),
            show: None,
            settings_cursor: 0,
            search_columns: 1,
            episode_columns: 1,
            typed: None,
            setup: None,
            info: HashMap::new(),
            info_pending: HashSet::new(),
            covers,
            playing: None,
            last_played: None,
            up_next: None,
            toast: None,
            overlay: None,
            overlay_cursor: 0,
            log: Vec::new(),
            update: None,
            tick: 0,
            splash: Some(Instant::now()),
            quit: false,
            next_job: 0,
            terminal_play: None,
            video_test: false,
            wipe: false,
            mpv: None,
            web: None,
            web_page: None,
            ask_terminal: true,
        };
        if app.screen == Screen::Setup {
            app.setup = Some(Setup::new());
        }
        app.refresh_home();
        app
    }

    #[cfg(test)]
    pub fn rx_for_tests(&mut self) -> &mut UnboundedReceiver<Msg> {
        &mut self.rx
    }

    pub fn set_config_path(&mut self, path: PathBuf) {
        self.config_path = Some(path);
    }

    pub fn save_config(&mut self) {
        let path = self.config_path.clone().or_else(|| Config::path().ok());
        if let Some(path) = path {
            if let Err(error) = self.config.save_to(&path) {
                self.error(format!("Could not save settings: {error:#}"));
            }
        }
        self.theme = Theme::new(&self.config.ui);
    }

    /// Applies new source switches.
    pub fn reload_sources(&mut self) {
        self.registry = Registry::new(&self.config.sources);
    }

    pub fn notify(&mut self, text: impl Into<String>) {
        self.toast = Some(Toast {
            text: text.into(),
            error: false,
            at: Instant::now(),
        });
    }

    pub fn error(&mut self, text: impl Into<String>) {
        let text = text.into();
        tracing::warn!("{text}");
        self.log.push(format!(
            "{} {text}",
            chrono::Local::now().format("%H:%M:%S")
        ));
        self.toast = Some(Toast {
            text,
            error: true,
            at: Instant::now(),
        });
    }

    pub fn start_search_with(&mut self, query: String) {
        self.screen = Screen::Search;
        self.search.query = query;
        self.submit_search();
    }

    // ----- home -----

    pub fn refresh_home(&mut self) {
        let keep = |home: &Home, kind: RowKind| {
            home.rows
                .iter()
                .find(|r| r.kind == kind)
                .map(|r| (r.cursor, r.cards.clone(), r.loading))
        };
        let mut history = self.db.history(30).unwrap_or_default();
        // One card per show, however many sources were used.
        let mut seen = HashSet::new();
        history.retain(|entry| seen.insert(normalize(&entry.title)));
        let favorites = self.db.favorites(50).unwrap_or_default();
        let catalog = |home: &Home, kind| keep(home, kind).unwrap_or((0, Vec::new(), true));
        let (trending, popular) = (
            catalog(&self.home, RowKind::Trending),
            catalog(&self.home, RowKind::Popular),
        );
        let cursor = |kind| keep(&self.home, kind).map_or(0, |(c, ..)| c);
        let rows = vec![
            Row {
                kind: RowKind::Continue,
                cursor: cursor(RowKind::Continue),
                cards: history.into_iter().map(Card::History).collect(),
                loading: false,
            },
            Row {
                kind: RowKind::MyList,
                cursor: cursor(RowKind::MyList),
                cards: favorites.into_iter().map(Card::Saved).collect(),
                loading: false,
            },
            Row {
                kind: RowKind::Trending,
                cursor: trending.0,
                cards: trending.1,
                loading: trending.2,
            },
            Row {
                kind: RowKind::Popular,
                cursor: popular.0,
                cards: popular.1,
                loading: popular.2,
            },
        ];
        let selected_kind = self
            .home
            .rows
            .get(self.home.row)
            .map(|r| r.kind)
            .filter(|_| self.home.moved);
        self.home.rows = rows;
        for row in &mut self.home.rows {
            row.cursor = row.cursor.min(row.cards.len().saturating_sub(1));
        }
        let visible = self.home.visible();
        self.home.row = selected_kind
            .and_then(|kind| self.home.rows.iter().position(|r| r.kind == kind))
            .filter(|i| visible.contains(i))
            .or(visible.first().copied())
            .unwrap_or(0);
    }

    pub fn load_catalog(&mut self) {
        for kind in [RowKind::Trending, RowKind::Popular] {
            if let Some(row) = self.home.rows.iter_mut().find(|r| r.kind == kind) {
                row.loading = true;
            }
            let (anilist, tx) = (self.anilist.clone(), self.tx.clone());
            tokio::spawn(async move {
                let result = match kind {
                    RowKind::Trending => anilist.trending().await,
                    _ => anilist.popular().await,
                };
                let _ = tx.send(Msg::Catalog {
                    kind,
                    result: result.map_err(|e| format!("{e:#}")),
                });
            });
        }
    }

    // ----- show details -----

    /// AniList details for a show, fetched once and remembered.
    pub fn info_for(&self, name: &str) -> Option<&Info> {
        self.info.get(&normalize(name)).and_then(Option::as_ref)
    }

    pub fn request_info(&mut self, name: &str, anilist_id: Option<i64>) {
        let key = normalize(name);
        if key.is_empty() || self.info.contains_key(&key) || !self.info_pending.insert(key) {
            return;
        }
        let (anilist, tx, name) = (self.anilist.clone(), self.tx.clone(), name.to_string());
        tokio::spawn(async move {
            let found = match anilist_id {
                Some(id) => anilist.by_id(id).await,
                None => anilist.lookup(&name).await,
            };
            let _ = tx.send(Msg::Info {
                name,
                info: found.ok().flatten(),
            });
        });
    }

    /// A show's poster: the source's, or AniList's when the source has none.
    pub fn poster(&self, name: &str, own: &str) -> String {
        if !own.is_empty() {
            return own.to_string();
        }
        self.info_for(name)
            .and_then(|info| info.cover.clone())
            .unwrap_or_default()
    }

    // ----- search -----

    pub fn submit_search(&mut self) {
        let query = self.search.query.trim().to_string();
        self.search.editing = false;
        if query.is_empty() {
            return;
        }
        self.search.generation += 1;
        self.search.titles.clear();
        self.search.failures.clear();
        self.search.cursor = 0;
        self.search.searched = query.clone();
        self.search.pending = self.registry.all().len();
        if self.search.pending == 0 {
            self.error("Every source is turned off; turn some on in Settings");
        }
        for provider in self.registry.all().to_vec() {
            let (tx, query, generation) = (self.tx.clone(), query.clone(), self.search.generation);
            tokio::spawn(async move {
                let result =
                    match tokio::time::timeout(SEARCH_TIMEOUT, provider.search(&query)).await {
                        Ok(result) => result.map_err(|e| format!("{e:#}")),
                        Err(_) => Err("timed out".to_string()),
                    };
                let _ = tx.send(Msg::Searched {
                    generation,
                    provider: provider.name().to_string(),
                    result,
                });
            });
        }
    }

    /// Search results that match the query and the language filter.
    pub fn results(&self) -> Vec<&Title> {
        let filter = self.search.filter;
        library::relevant(&self.search.titles, &self.search.searched)
            .into_iter()
            .filter(|title| {
                filter.is_none_or(|language| {
                    title
                        .sources
                        .iter()
                        .any(|a| self.registry.languages_of(&a.provider).contains(&language))
                })
            })
            .collect()
    }

    // ----- show page -----

    pub fn open(&mut self, title: Title) {
        self.came_from = if self.screen == Screen::Show {
            self.came_from
        } else {
            self.screen
        };
        let mut show = Show {
            title,
            source: 0,
            episodes: HashMap::new(),
            cursor: 0,
            watched: HashSet::new(),
            history: None,
            favorite: false,
            finding: true,
            play_when_loaded: false,
        };
        self.order_sources(&mut show.title);
        // Continue where the show was last watched, on the same source.
        let histories = self.db.history(200).unwrap_or_default();
        show.history = histories.into_iter().find(|h| {
            show.title.sources.iter().any(|a| db::key(a) == h.key)
                || normalize(&h.title) == normalize(&show.title.name)
        });
        if let Some(history) = &show.history {
            if !show.title.sources.iter().any(|a| db::key(a) == history.key) {
                show.title.sources.insert(0, history.anime());
            }
            show.source = show
                .title
                .sources
                .iter()
                .position(|a| db::key(a) == history.key)
                .unwrap_or(0);
        }
        self.request_info(&show.title.name, show.title.anilist_id());
        self.screen = Screen::Show;
        self.overlay = None;
        self.find_more_sources(&show.title);
        self.show = Some(show);
        self.select_source(self.show.as_ref().map_or(0, |s| s.source));
    }

    fn order_sources(&self, title: &mut Title) {
        let order = self.registry.names();
        title.sources.retain(|a| order.contains(&a.provider));
        title
            .sources
            .sort_by_key(|a| order.iter().position(|n| *n == a.provider));
    }

    /// Searches every source that does not have the show yet, by its names.
    fn find_more_sources(&self, title: &Title) {
        let have: HashSet<String> = title.sources.iter().map(|a| a.provider.clone()).collect();
        let mut names = vec![title.name.clone()];
        names.extend(title.aliases.iter().cloned());
        names.extend(title.sources.iter().filter_map(|a| a.alt_title.clone()));
        names.dedup_by_key(|n| normalize(n));
        let probe = title.clone();
        let providers: Vec<_> = self
            .registry
            .all()
            .iter()
            .filter(|p| !have.contains(p.name()))
            .cloned()
            .collect();
        let (tx, show) = (self.tx.clone(), title.name.clone());
        tokio::spawn(async move {
            let searches = providers.into_iter().map(|provider| {
                let (names, probe, tx, show) =
                    (names.clone(), probe.clone(), tx.clone(), show.clone());
                async move {
                    for name in names.iter().take(2) {
                        let Ok(Ok(results)) =
                            tokio::time::timeout(SEARCH_TIMEOUT, provider.search(name)).await
                        else {
                            continue;
                        };
                        let found: Vec<Anime> = results
                            .into_iter()
                            .filter(|a| probe.matches(a))
                            .take(1)
                            .collect();
                        if !found.is_empty() {
                            let _ = tx.send(Msg::Found {
                                name: show.clone(),
                                results: found,
                            });
                            return;
                        }
                    }
                }
            });
            futures_join_all(searches).await;
            let _ = tx.send(Msg::FindingDone { name: show });
        });
    }

    pub fn select_source(&mut self, index: usize) {
        let Some(show) = self.show.as_mut() else {
            return;
        };
        let Some(anime) = show.title.sources.get(index).cloned() else {
            return;
        };
        show.source = index;
        let key = db::key(&anime);
        show.watched = self
            .db
            .watched(&key)
            .unwrap_or_default()
            .into_iter()
            .collect();
        show.favorite = show
            .title
            .sources
            .iter()
            .any(|a| self.db.is_favorite(&db::key(a)).unwrap_or(false));
        if show.episodes.contains_key(&key) {
            self.place_cursor();
            return;
        }
        show.episodes.insert(key.clone(), Load::Loading);
        let Some(provider) = self.registry.get(&anime.provider).cloned() else {
            show.episodes
                .insert(key, Load::Failed("This source is turned off".into()));
            return;
        };
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let result =
                match tokio::time::timeout(SEARCH_TIMEOUT, provider.episodes(&anime.id)).await {
                    Ok(result) => result.map_err(|e| format!("{e:#}")),
                    Err(_) => Err("timed out".to_string()),
                };
            let _ = tx.send(Msg::Episodes { key, result });
        });
    }

    /// Puts the episode cursor on the episode to watch next.
    fn place_cursor(&mut self) {
        if let Some(show) = self.show.as_mut() {
            if let Some(next) = show.next_up() {
                show.cursor = show
                    .ready()
                    .iter()
                    .position(|e| e.number == next)
                    .unwrap_or(0);
            }
        }
    }

    pub fn toggle_favorite(&mut self) {
        let Some(show) = self.show.as_mut() else {
            return;
        };
        let Some(anime) = show.anime().cloned() else {
            return;
        };
        show.favorite = !show.favorite;
        let favorite = show.favorite;
        if !favorite {
            for source in &show.title.sources {
                let _ = self.db.set_favorite(source, false);
            }
        }
        let mut saved = anime;
        saved.cover_url = self.poster(&saved.title.clone(), &saved.cover_url);
        if let Err(error) = self.db.set_favorite(&saved, favorite) {
            self.error(format!("{error:#}"));
        }
        self.notify(if favorite {
            "Added to My List"
        } else {
            "Removed from My List"
        });
        self.refresh_home();
    }

    pub fn toggle_watched(&mut self) {
        let Some(show) = self.show.as_mut() else {
            return;
        };
        let (Some(anime), Some(episode)) = (
            show.anime().cloned(),
            show.ready().get(show.cursor).map(|e| e.number),
        ) else {
            return;
        };
        let watched = !show.watched.remove(&episode);
        if watched {
            show.watched.insert(episode);
        }
        let _ = self.db.set_watched(&db::key(&anime), episode, watched);
    }

    // ----- playback -----

    /// Plays an episode of the open show.
    pub fn play_episode(&mut self, number: u32) {
        let Some(show) = self.show.as_ref() else {
            return;
        };
        let title = show.title.clone();
        let listed = show.anime().and_then(|anime| {
            show.ready()
                .iter()
                .find(|e| e.number == number)
                .map(|e| (anime.provider.clone(), e.clone()))
        });
        let resume = show
            .history
            .as_ref()
            .filter(|h| h.episode == number && h.resumable())
            .map(|h| h.position);
        let sources = rotate(&title.sources, show.source);
        self.play(title, sources, number, listed, resume);
    }

    pub fn play(
        &mut self,
        title: Title,
        sources: Vec<Anime>,
        number: u32,
        listed: Option<(String, Episode)>,
        start_time: Option<u64>,
    ) {
        if sources.is_empty() {
            self.error("No source has this show yet");
            return;
        }
        self.up_next = None;
        self.next_job += 1;
        let job = self.next_job;
        let terminal = self.config.player.mode == PlayerMode::Terminal;
        let info = self.info_for(&title.name).cloned();
        self.playing = Some(Playing {
            job,
            title: title.clone(),
            anime: None,
            episode: number,
            position: start_time.unwrap_or(0) as f64,
            duration: 0.0,
            terminal,
            started: false,
            cover: self.poster(&title.name, title.cover_url()),
            url: None,
        });
        let work = Job {
            sources,
            number,
            listed,
            settings: self.config.player.clone(),
            start_time,
            show_name: title.name.clone(),
            mal_id: info.as_ref().and_then(|i| i.mal_id),
            anilist_id: info.map(|i| i.id).or(title.anilist_id()),
        };
        let (registry, tx) = (self.registry.clone(), self.tx.clone());
        tokio::spawn(async move {
            let result = playback::resolve(registry, work)
                .await
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Resolved { job, result });
        });
    }

    fn on_resolved(&mut self, job: u64, result: Result<Resolved, String>) {
        let Some(playing) = self.playing.as_mut().filter(|p| p.job == job) else {
            return;
        };
        let resolved = match result {
            Ok(resolved) => resolved,
            Err(error) => {
                self.playing = None;
                self.error(format!("Could not play: {error}"));
                return;
            }
        };
        playing.anime = Some(resolved.anime.clone());
        playing.started = true;
        // An mpv older than 0.36 has no frames to give; a window still works.
        let can_draw = self.mpv.as_ref().is_none_or(|mpv| mpv.draws_frames());
        let terminal = playing.terminal && can_draw;
        playing.terminal = terminal;
        self.save_progress();
        if !can_draw && self.config.player.mode == PlayerMode::Terminal {
            self.notify(
                "This mpv cannot draw in the terminal (0.36 or newer can); opening a window",
            );
        }
        if terminal {
            self.terminal_play = Some(resolved.request);
            return;
        }
        if self.config.player.mode == PlayerMode::Browser {
            return self.play_in_browser(job, resolved.request);
        }
        let tx = self.tx.clone();
        tokio::task::spawn_blocking(move || {
            let events = tx.clone();
            if let Err(error) = player::open_window(&resolved.request, move |event| {
                let _ = events.send(Msg::Player { job, event });
            }) {
                let _ = tx.send(Msg::WindowFailed {
                    job,
                    error: format!("{error:#}"),
                });
            }
        });
    }

    /// Hands the episode to the browser page, starting its server once.
    fn play_in_browser(&mut self, job: u64, request: PlayRequest) {
        if self.web.is_none() {
            let tx = self.tx.clone();
            match web::Server::start(self.config.player.web_port, move |job, event| {
                let _ = tx.send(Msg::Web { job, event });
            }) {
                Ok(server) => self.web = Some(server),
                Err(error) => {
                    self.playing = None;
                    return self.error(format!("{error:#}"));
                }
            }
        }
        let Some(server) = self.web.as_ref() else {
            return;
        };
        server.play(job, request);
        let url = server.url(&web::host());
        // A page left open picks the episode up by itself; otherwise open
        // one here, unless the viewer is on another device.
        if self.web_page.is_none() && !web::over_ssh() && !web::in_ish() {
            web::open_here(&url);
        }
        self.web_page = Some(url.clone());
        if let Some(playing) = self.playing.as_mut() {
            playing.url = Some(url);
        }
    }

    fn on_web(&mut self, job: u64, event: WebEvent) {
        match event {
            WebEvent::Progress { position, duration } => {
                self.on_player(job, PlayerEvent::Progress { position, duration })
            }
            WebEvent::Ended => self.on_player(job, PlayerEvent::Closed { finished: true }),
            WebEvent::Closed => {
                if let Some(server) = &self.web {
                    server.stop(job);
                }
                self.web_page = None;
                self.on_player(job, PlayerEvent::Closed { finished: false });
            }
            WebEvent::Next => {
                if self.playing.as_ref().is_some_and(|p| p.job == job) {
                    self.finish_playing(false);
                    self.play_next(false);
                }
            }
        }
    }

    /// Plays in the terminal; returns once playback ends.
    pub fn play_in_terminal(
        &mut self,
        terminal: &mut DefaultTerminal,
        request: PlayRequest,
    ) -> Result<()> {
        let Some(job) = self.playing.as_ref().map(|p| p.job) else {
            return Ok(());
        };
        let options = self.video_options();
        let tx = self.tx.clone();
        let result = video::play(terminal, &request, &options, move |event| {
            let _ = tx.send(Msg::Player { job, event });
        });
        self.covers.redraw();
        self.wipe = true;
        match result {
            Ok(outcome) => {
                let (decoded, shown) = (outcome.stats.decoded, outcome.stats.shown);
                tracing::info!(
                    "Terminal playback: {decoded} frames decoded, {shown} shown, {:?}",
                    outcome.stats
                );
                if outcome.next {
                    self.drain_now();
                    self.finish_playing(false);
                    self.play_next(false);
                }
            }
            Err(error) => {
                self.playing = None;
                self.error(format!("Playback failed: {error:#}"));
            }
        }
        Ok(())
    }

    pub fn video_options(&self) -> video::Options {
        let output = self
            .config
            .player
            .terminal_video
            .unwrap_or_else(|| posters::video_for(self.covers.protocol()));
        video::Options {
            output,
            quality: self.config.player.video_quality,
            cell: self.covers.cell(),
            truecolor: self.theme.truecolor,
            compress: self.config.player.kitty_compress,
            accent: self.theme.accent,
        }
    }

    fn on_player(&mut self, job: u64, event: PlayerEvent) {
        if self.playing.as_ref().is_none_or(|p| p.job != job) {
            return;
        }
        match event {
            PlayerEvent::Progress { position, duration } => {
                if let Some(playing) = self.playing.as_mut() {
                    (playing.position, playing.duration) = (position, duration);
                }
                self.save_progress();
            }
            PlayerEvent::Closed { finished } => {
                self.finish_playing(finished);
                if finished && self.config.player.autoplay_next {
                    self.play_next(true);
                }
            }
        }
    }

    fn save_progress(&mut self) {
        let Some(playing) = self.playing.as_ref() else {
            return;
        };
        let Some(anime) = playing.anime.as_ref() else {
            return;
        };
        let entry = History {
            key: db::key(anime),
            provider: anime.provider.clone(),
            title: playing.title.name.clone(),
            cover_url: playing.cover.clone(),
            episode: playing.episode,
            position: playing.position as u64,
            duration: playing.duration as u64,
            updated_at: chrono::Utc::now(),
        };
        if let Err(error) = self.db.save_history(&entry) {
            tracing::warn!("Could not save progress: {error:#}");
        }
    }

    /// Records how far the episode got and forgets it is playing.
    fn finish_playing(&mut self, finished: bool) {
        let Some(playing) = self.playing.as_ref() else {
            return;
        };
        let watched =
            finished || (playing.duration > 0.0 && playing.position >= playing.duration * 0.9);
        if let (true, Some(anime)) = (watched, playing.anime.as_ref()) {
            let _ = self.db.set_watched(&db::key(anime), playing.episode, true);
        }
        self.save_progress();
        let playing = self.playing.take();
        if let (Some(show), Some(playing)) = (self.show.as_mut(), playing.as_ref()) {
            if watched {
                show.watched.insert(playing.episode);
            }
            show.history = self
                .db
                .history(200)
                .unwrap_or_default()
                .into_iter()
                .find(|h| playing.anime.as_ref().is_some_and(|a| db::key(a) == h.key));
        }
        self.last_played = playing;
        self.refresh_home();
        self.place_cursor();
    }

    /// The episode after the one that just played: now, or after a countdown.
    fn play_next(&mut self, countdown: bool) {
        let Some(last) = self.last_played.take() else {
            return;
        };
        let episodes = self
            .show
            .as_ref()
            .filter(|s| s.title.name == last.title.name)
            .map(|s| s.ready().to_vec())
            .unwrap_or_default();
        let next = episodes
            .iter()
            .find(|e| e.number > last.episode)
            .map(|e| e.number);
        let next = match (next, episodes.is_empty()) {
            (Some(next), _) => next,
            // The list is not open; trust the source to have the next one.
            (None, true) => last.episode + 1,
            (None, false) => {
                self.notify("That was the last episode");
                return;
            }
        };
        if countdown {
            self.up_next = Some(UpNext {
                title: last.title,
                episode: next,
                at: Instant::now(),
            });
        } else {
            self.start_up_next(last.title, next, last.anime);
        }
    }

    pub fn start_up_next(&mut self, title: Title, episode: u32, used: Option<Anime>) {
        let mut sources = title.sources.clone();
        if let Some(used) = used {
            sources.retain(|a| a.provider != used.provider);
            sources.insert(0, used);
        }
        self.play(title, sources, episode, None, None);
    }

    pub fn accept_up_next(&mut self) {
        if let Some(up) = self.up_next.take() {
            let used = self.show.as_ref().and_then(|s| s.anime().cloned());
            self.start_up_next(up.title, up.episode, used);
        }
    }

    pub fn stop_playing(&mut self) {
        if self.playing.as_ref().is_some_and(|p| !p.started) {
            self.playing = None;
            self.notify("Cancelled");
        }
    }

    // ----- updates -----

    fn check_for_update(&self) {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            if let Ok(Some(version)) = crate::update::check().await {
                let _ = tx.send(Msg::Update(version));
            }
        });
    }

    pub fn install_update(&mut self) {
        if self.update.is_none() {
            return;
        }
        if let Some(command) = crate::update::Install::detect().command() {
            self.notify(format!("Run: {command}"));
            return;
        }
        self.notify("Downloading the update…");
        let tx = self.tx.clone();
        tokio::task::spawn_blocking(move || {
            let _ = tx.send(Msg::Installed(
                crate::update::install(false).map_err(|e| format!("{e:#}")),
            ));
        });
    }

    // ----- messages -----

    fn drain_now(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            self.on_msg(msg);
        }
    }

    pub fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Searched {
                generation,
                provider,
                result,
            } => {
                if generation != self.search.generation {
                    return;
                }
                self.search.pending = self.search.pending.saturating_sub(1);
                match result {
                    Ok(results) => {
                        library::merge(&mut self.search.titles, results, &self.registry.names());
                        library::rank(&mut self.search.titles, &self.search.searched);
                    }
                    Err(error) => {
                        tracing::warn!("{provider}: {error}");
                        self.search.failures.push(format!("{provider}: {error}"));
                    }
                }
            }
            Msg::Found { name, results } => {
                let order = self.registry.names();
                if let Some(show) = self.show.as_mut().filter(|s| s.title.name == name) {
                    let current = show.anime().map(db::key);
                    for anime in results {
                        if !show
                            .title
                            .sources
                            .iter()
                            .any(|a| a.provider == anime.provider)
                        {
                            show.title.sources.push(anime);
                        }
                    }
                    let history_key = show.history.as_ref().map(|h| h.key.clone());
                    show.title.sources.sort_by_key(|a| {
                        (
                            Some(db::key(a)) != history_key,
                            order.iter().position(|n| *n == a.provider),
                        )
                    });
                    match current {
                        Some(current) => {
                            show.source = show
                                .title
                                .sources
                                .iter()
                                .position(|a| db::key(a) == current)
                                .unwrap_or(0)
                        }
                        None => {
                            self.select_source(0);
                        }
                    }
                }
            }
            Msg::FindingDone { name } => {
                if let Some(show) = self.show.as_mut().filter(|s| s.title.name == name) {
                    show.finding = false;
                }
            }
            Msg::Episodes { key, result } => {
                let Some(show) = self.show.as_mut() else {
                    return;
                };
                let failed = result.is_err();
                show.episodes.insert(
                    key.clone(),
                    match result {
                        Ok(list) if list.is_empty() => Load::Failed("No episodes".into()),
                        Ok(list) => Load::Ready(list),
                        Err(error) => Load::Failed(error),
                    },
                );
                let current = show.anime().map(db::key) == Some(key);
                if !current {
                    return;
                }
                // Try the next source when this one cannot list episodes.
                if failed || show.ready().is_empty() {
                    if let Some(next) = (show.source + 1..show.title.sources.len()).find(|i| {
                        !show
                            .episodes
                            .contains_key(&db::key(&show.title.sources[*i]))
                    }) {
                        self.select_source(next);
                        return;
                    }
                }
                self.place_cursor();
                if let Some(show) = self
                    .show
                    .as_mut()
                    .filter(|s| s.play_when_loaded && !s.ready().is_empty())
                {
                    show.play_when_loaded = false;
                    if let Some(next) = show.next_up() {
                        self.play_episode(next);
                    }
                }
            }
            Msg::Info { name, info } => {
                let key = normalize(&name);
                self.info_pending.remove(&key);
                if let Some(info) = &info {
                    // The same details under the show's other names.
                    for alias in std::iter::once(&info.title).chain(info.romaji.iter()) {
                        self.info
                            .entry(normalize(alias))
                            .or_insert_with(|| Some(info.clone()));
                    }
                }
                self.info.insert(key, info);
            }
            Msg::Catalog { kind, result } => {
                let error = result.as_ref().err().cloned();
                if let Some(row) = self.home.rows.iter_mut().find(|r| r.kind == kind) {
                    row.loading = false;
                    if let Ok(list) = result {
                        for info in &list {
                            self.info.insert(normalize(&info.title), Some(info.clone()));
                        }
                        row.cards = list.into_iter().map(Card::Catalog).collect();
                        row.cursor = row.cursor.min(row.cards.len().saturating_sub(1));
                    }
                }
                if let Some(error) = error {
                    tracing::warn!("AniList: {error}");
                }
                let visible = self.home.visible();
                if !visible.is_empty() && (!self.home.moved || !visible.contains(&self.home.row)) {
                    self.home.row = visible[0];
                }
            }
            Msg::Cover { url, image } => self.covers.loaded(url, image),
            Msg::Resolved { job, result } => self.on_resolved(job, result),
            Msg::WindowFailed { job, error } => {
                if self.playing.as_ref().is_some_and(|p| p.job == job) {
                    self.playing = None;
                    self.error(error);
                }
            }
            Msg::Player { job, event } => self.on_player(job, event),
            Msg::Web { job, event } => self.on_web(job, event),
            Msg::Update(version) => self.update = Some(version),
            Msg::Installed(result) => match result {
                Ok(version) => {
                    self.update = None;
                    self.notify(format!("Updated to {version}; restart ani-tui to use it"));
                }
                Err(error) => self.error(error),
            },
        }
    }

    pub fn on_tick(&mut self) {
        self.tick = self.tick.wrapping_add(1);
        if self
            .toast
            .as_ref()
            .is_some_and(|t| t.at.elapsed() > Duration::from_secs(if t.error { 6 } else { 3 }))
        {
            self.toast = None;
        }
        if self
            .up_next
            .as_ref()
            .is_some_and(|u| u.at.elapsed() >= Duration::from_secs(UP_NEXT_SECONDS))
        {
            self.accept_up_next();
        }
        // Details for whatever is focused.
        let focused = match self.screen {
            Screen::Home => self.home.selected().map(|card| {
                (
                    card.name().to_string(),
                    match card {
                        Card::History(_) | Card::Saved(_) => None,
                        Card::Catalog(info) => Some(info.id),
                    },
                )
            }),
            Screen::Search => self
                .results()
                .get(self.search.cursor)
                .map(|t| (t.name.clone(), t.anilist_id())),
            _ => None,
        };
        if let Some((name, id)) = focused {
            self.request_info(&name, id);
        }
    }

    // ----- loop -----

    pub async fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        self.check_for_update();
        self.load_catalog();
        while !self.quit {
            self.step(terminal)?;
            tokio::task::yield_now().await;
        }
        Ok(())
    }

    fn step(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        self.drain_now();
        if std::mem::take(&mut self.ask_terminal) && self.config.ui.posters != Posters::Off {
            self.covers.detect();
            self.covers.set_mode(self.config.ui.posters);
        }
        if std::mem::take(&mut self.wipe) {
            video::wipe(terminal)?;
        }
        terminal.draw(|frame| super::draw::draw(self, frame))?;
        if self.mpv.is_none() {
            self.mpv = Some(
                player::MpvInfo::detect(self.config.player.command.as_deref()).unwrap_or_default(),
            );
        }
        if event::poll(Duration::from_millis(50))? {
            match event::read()? {
                // Windows also reports key releases.
                Event::Key(key) if key.kind != KeyEventKind::Release => self.on_key(key),
                Event::Resize(..) => self.covers.redraw(),
                Event::Paste(text) => self.on_paste(&text),
                _ => {}
            }
        }
        self.on_tick();
        if let Some(request) = self.terminal_play.take() {
            self.play_in_terminal(terminal, request)?;
        }
        if std::mem::take(&mut self.video_test) {
            self.run_video_test(terminal);
        }
        Ok(())
    }
}

/// `list` starting at `first`, then the rest in order.
fn rotate(list: &[Anime], first: usize) -> Vec<Anime> {
    let mut out: Vec<Anime> = list.get(first).cloned().into_iter().collect();
    out.extend(
        list.iter()
            .enumerate()
            .filter(|(i, _)| *i != first)
            .map(|(_, a)| a.clone()),
    );
    out
}

async fn futures_join_all<F: std::future::Future<Output = ()> + Send + 'static>(
    futures: impl IntoIterator<Item = F>,
) {
    let handles: Vec<_> = futures.into_iter().map(tokio::spawn).collect();
    for handle in handles {
        let _ = handle.await;
    }
}
