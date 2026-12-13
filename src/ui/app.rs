//! Application state. Background tasks report back through `Msg`.

use super::images::Covers;
use super::intro;
use super::library::{self, Title};
use super::playback::{self, Job, Resolved};
use super::screens;
use super::setup::Setup;
use super::theme::Theme;
use crate::config::{Config, PlayerMode, SubtitleLanguage};
use crate::db::{Database, WatchHistory};
use crate::metadata::{AniListMetadata, MetadataCache};
use crate::player::{PlayRequest, Player, PlayerEvent};
use crate::providers::{Anime, Episode, Language, ProviderRegistry};
use crate::update::UpdateChecker;
use anyhow::Result;
use image::DynamicImage;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{enable_raw_mode, EnterAlternateScreen};
use ratatui::layout::Rect;
use ratatui::DefaultTerminal;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

const SEARCH_PAUSE: Duration = Duration::from_millis(450);
const FOCUS_PAUSE: Duration = Duration::from_millis(300);
const SOURCE_TIMEOUT: Duration = Duration::from_secs(15);
const STATUS_TIME: Duration = Duration::from_secs(6);

pub enum Msg {
    SearchResults {
        generation: u64,
        source: String,
        result: Result<Vec<Anime>, String>,
    },
    /// The same show found on other sources.
    Alternates(Vec<Anime>),
    Episodes {
        anime: Box<Anime>,
        result: Result<Vec<Episode>, String>,
    },
    Cover {
        url: String,
        image: Option<DynamicImage>,
    },
    Info {
        name: String,
        info: Box<Option<AniListMetadata>>,
    },
    Resolved {
        job: u64,
        result: Box<Result<Resolved, String>>,
    },
    Opened {
        job: u64,
        result: Result<(), String>,
    },
    Player {
        job: u64,
        event: PlayerEvent,
    },
    Update(String),
    /// The self-update finished, with the version installed or why it failed.
    Updated(Result<String, String>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Screen {
    Home,
    Search,
    Show,
    Settings,
    Setup,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Overlay {
    Help,
    Log,
    /// The source picker, with each source's languages listed.
    Sources,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HomeTab {
    Continue,
    Favorites,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Filter {
    All,
    Only(Language),
}

pub enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

#[derive(Default)]
pub struct Search {
    pub query: String,
    /// The query the current results belong to.
    pub sent: String,
    pub generation: u64,
    pub waiting: usize,
    pub edited: Option<Instant>,
    pub titles: Vec<Title>,
    pub selected: usize,
}

pub struct Show {
    pub title: Title,
    pub source: usize,
    pub episodes: HashMap<String, Load<Vec<Episode>>>,
    pub cursor: usize,
    /// Digits typed to jump to an episode.
    pub jump: String,
    pub watched: HashSet<u32>,
    pub history: Option<WatchHistory>,
    pub favorite: bool,
    /// Episode to start as soon as its list arrives.
    pub play_when_loaded: Option<u32>,
    /// Set once the cursor has been placed for the current list.
    pub placed: bool,
}

impl Show {
    pub fn anime(&self) -> &Anime {
        &self.title.sources[self.source]
    }

    pub fn list(&self) -> &[Episode] {
        match self.episodes.get(&self.anime().provider) {
            Some(Load::Ready(list)) => list,
            _ => &[],
        }
    }
}

pub struct Playing {
    pub job: u64,
    pub anime: Anime,
    pub episode: Episode,
    pub position: u64,
    pub duration: u64,
    pub started: bool,
    start_time: Option<u64>,
    /// Sources still worth trying if this one does not play.
    remaining: Vec<Anime>,
}

pub struct App {
    pub(super) config: Config,
    config_path: Option<PathBuf>,
    pub(super) db: Arc<Database>,
    pub(super) registry: ProviderRegistry,
    metadata: MetadataCache,
    tx: UnboundedSender<Msg>,
    rx: UnboundedReceiver<Msg>,

    pub(super) theme: Theme,
    pub(super) screen: Screen,
    /// Where leaving a show or the settings returns to.
    pub(super) back: Screen,
    pub(super) overlay: Option<Overlay>,
    pub(super) home_tab: HomeTab,
    pub(super) history: Vec<WatchHistory>,
    pub(super) favorites: Vec<Anime>,
    pub(super) home_selected: usize,
    pub(super) search: Search,
    pub(super) filter: Filter,
    pub(super) show: Option<Show>,
    pub(super) settings_row: usize,
    pub(super) columns: usize,
    pub(super) playing: Option<Playing>,
    pub(super) terminal_request: Option<PlayRequest>,
    job: u64,

    pub(super) setup: Option<Setup>,
    /// Set to open the terminal setup from the event loop.
    pub(super) setup_requested: bool,
    /// mpv output to show a test video with.
    pub(super) video_test: Option<String>,
    /// The row the source picker is on.
    pub(super) source_picked: usize,
    /// The startup splash, while it lasts.
    intro: Option<intro::Intro>,
    /// A newer release found by the startup check.
    pub(super) update: Option<String>,
    /// Set when a new poster style may need the terminal's answer.
    ask_terminal: bool,
    /// Old graphics stay on screen until it is cleared.
    pub(super) clear_screen: bool,

    pub(super) covers: Covers,
    pub(super) info: HashMap<String, Option<AniListMetadata>>,
    focus: (String, Instant),
    pub(super) status: Option<(String, Instant)>,
    pub(super) log: Vec<String>,
    pub(super) quit: bool,
    pub(super) ticks: usize,
}

impl App {
    pub async fn new(config: Config, db: Arc<Database>) -> Result<Self> {
        let (tx, rx) = unbounded_channel();
        let mut app = Self {
            theme: Theme::new(&config.ui),
            registry: ProviderRegistry::new(&config),
            metadata: MetadataCache::new(db.clone()),
            covers: Covers::new(db.clone(), tx.clone()),
            config,
            config_path: Config::get_config_path().ok(),
            db,
            tx,
            rx,
            screen: Screen::Home,
            back: Screen::Home,
            overlay: None,
            home_tab: HomeTab::Continue,
            history: Vec::new(),
            favorites: Vec::new(),
            home_selected: 0,
            search: Search::default(),
            filter: Filter::All,
            show: None,
            settings_row: 0,
            columns: 1,
            playing: None,
            terminal_request: None,
            job: 0,
            setup: None,
            setup_requested: false,
            video_test: None,
            source_picked: 0,
            intro: Some(intro::Intro::new()),
            update: None,
            ask_terminal: false,
            clear_screen: false,
            info: HashMap::new(),
            focus: (String::new(), Instant::now()),
            status: None,
            log: Vec::new(),
            quit: false,
            ticks: 0,
        };
        let (posters, color) = (app.config.ui.posters(), app.theme.truecolor);
        app.covers.set_mode(posters, color, false, None);
        app.load_library().await;
        // With nothing to resume, searching is the only thing to do.
        if app.history.is_empty() && app.favorites.is_empty() {
            app.screen = Screen::Search;
        }
        Ok(app)
    }

    /// Where settings changes are written.
    pub fn set_config_path(&mut self, path: PathBuf) {
        self.config_path = Some(path);
    }

    /// Shows the terminal setup again on start.
    pub fn request_setup(&mut self) {
        self.setup_requested = true;
    }

    /// Downloads and installs the newer release the check found. The result
    /// arrives as a message, and a restart runs the new binary.
    pub(super) fn update_now(&mut self) {
        let Some(version) = self.update.clone() else {
            return;
        };
        self.say(format!("Downloading ani-tui {version}..."));
        let tx = self.tx.clone();
        tokio::task::spawn_blocking(move || {
            let result =
                crate::update::UpdateChecker::self_update().map_err(|error| format!("{error:#}"));
            let _ = tx.send(Msg::Updated(result));
        });
    }

    pub fn set_initial_search(&mut self, query: String) {
        self.screen = Screen::Search;
        self.search.query = query;
        self.start_search();
    }

    pub async fn run(&mut self) -> Result<()> {
        let mut terminal = ratatui::init();
        keep_screen_on_background_panics();
        if !self.config.ui.setup_done {
            self.setup_requested = true;
        }
        if !self.setup_requested {
            let (posters, color) = (self.config.ui.posters(), self.theme.truecolor);
            let outputs = Player::terminal_outputs(self.config.player.command.as_deref());
            self.covers
                .set_mode(posters, color, true, outputs.as_deref());
        }
        self.check_for_update();
        let result = self.event_loop(&mut terminal).await;
        ratatui::restore();
        result
    }

    async fn event_loop(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        while !self.quit {
            self.drain().await;
            self.tick();
            if self.intro.is_some() {
                // The splash: drawn alone, any key ends it, nothing runs while
                // it is up. The setup waits so it is not asked over the logo.
                let version = crate::update::CURRENT_VERSION;
                let (accent, dim) = (self.theme.heading(), self.theme.dim());
                terminal.draw(|frame| intro::draw(accent, dim, version, frame))?;
                let pressed = event::poll(Duration::from_millis(60))?
                    && matches!(
                        event::read()?,
                        Event::Key(key) if key.kind != KeyEventKind::Release
                    );
                let timed_out = !pressed && self.intro.as_mut().is_some_and(|i| !i.tick());
                if pressed || timed_out {
                    self.intro = None;
                    self.clear_screen = true;
                }
                continue;
            }
            if std::mem::take(&mut self.setup_requested) {
                let outputs = Player::terminal_outputs(self.config.player.command.as_deref());
                let detected = self.covers.detect(outputs.as_deref());
                let environment = self.covers.environment();
                self.start_setup(detected, outputs, environment);
            }
            if std::mem::take(&mut self.ask_terminal) {
                let (posters, color) = (self.config.ui.posters(), self.theme.truecolor);
                let outputs = Player::terminal_outputs(self.config.player.command.as_deref());
                self.covers
                    .set_mode(posters, color, true, outputs.as_deref());
            }
            if std::mem::take(&mut self.clear_screen) {
                self.wipe(terminal)?;
            }
            terminal.draw(|frame| screens::draw(self, frame))?;
            if event::poll(Duration::from_millis(60))? {
                match event::read()? {
                    // Windows also reports key releases.
                    Event::Key(key) if key.kind != KeyEventKind::Release => {
                        self.on_key(key).await;
                    }
                    _ => {}
                }
            }
            if let Some(request) = self.terminal_request.take() {
                self.play_in_terminal(terminal, request).await?;
            }
            if let Some(output) = self.video_test.take() {
                let command = self.config.player.command.clone();
                let result =
                    self.hand_over(terminal, || Player::test_video(command.as_deref(), &output))?;
                self.video_tested(result);
            }
        }
        Ok(())
    }

    async fn drain(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            self.on_msg(msg).await;
        }
    }

    /// Waits for one background message; false if none came in time.
    #[cfg(test)]
    pub(super) async fn receive(&mut self, wait: Duration) -> bool {
        match tokio::time::timeout(wait, self.rx.recv()).await {
            Ok(Some(msg)) => {
                self.on_msg(msg).await;
                true
            }
            _ => false,
        }
    }

    /// Hands the screen to mpv and takes it back when it exits.
    async fn play_in_terminal(
        &mut self,
        terminal: &mut DefaultTerminal,
        request: PlayRequest,
    ) -> Result<()> {
        let Some(job) = self.playing.as_ref().map(|playing| playing.job) else {
            return Ok(());
        };
        let tx = self.tx.clone();
        // mpv never falls back from a video output that starts but draws
        // badly, so the only output used is one the setup played and asked
        // about. Guessing here showed some terminals a frozen or blocky video.
        let output = self
            .config
            .player
            .terminal_video
            .clone()
            .unwrap_or_else(|| self.covers.video_output().to_string());
        let result = self.hand_over(terminal, || {
            Player::play_in_terminal(&request, &output, move |event| {
                let _ = tx.send(Msg::Player { job, event });
            })
        })?;
        self.on_msg(Msg::Opened { job, result }).await;
        Ok(())
    }

    /// Lends the screen to another program.
    fn hand_over(
        &mut self,
        terminal: &mut DefaultTerminal,
        program: impl FnOnce() -> Result<()>,
    ) -> Result<Result<(), String>> {
        ratatui::restore();
        let result = program();
        // `ratatui::init` again would stack another panic hook.
        enable_raw_mode()?;
        execute!(std::io::stdout(), EnterAlternateScreen)?;
        self.wipe(terminal)?;
        Ok(result.map_err(|error| format!("{error:#}")))
    }

    /// Clears the screen and draws everything again. `Terminal::clear` is not
    /// used: it asks for the cursor position, and hangs if the image detection
    /// that got no answer is still reading input and takes the reply.
    fn wipe(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        let size = terminal.size()?;
        terminal.resize(Rect::new(0, 0, size.width, size.height))?;
        self.covers.redraw();
        if let Some(setup) = self.setup.as_mut() {
            setup.card.redraw();
        }
        Ok(())
    }

    fn check_for_update(&self) {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            if let Ok(Some(update)) = UpdateChecker::new().check().await {
                if update.has_update {
                    let _ = tx.send(Msg::Update(update.latest_version));
                }
            }
        });
    }

    /// Delayed work: searching while typing and describing the focused show.
    pub(super) fn tick(&mut self) {
        self.ticks = self.ticks.wrapping_add(1);
        if self
            .search
            .edited
            .is_some_and(|edited| edited.elapsed() >= SEARCH_PAUSE)
        {
            self.start_search();
        }
        if self
            .status
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed() >= STATUS_TIME)
        {
            self.status = None;
        }

        let Some(name) = self.focused_title().map(|title| title.name.clone()) else {
            return;
        };
        if self.focus.0 != name {
            self.focus = (name, Instant::now());
        } else if self.focus.1.elapsed() >= FOCUS_PAUSE && !self.info.contains_key(&name) {
            self.info.insert(name.clone(), None);
            let (metadata, tx) = (self.metadata.clone(), self.tx.clone());
            tokio::spawn(async move {
                let wanted = library::normalize(&name);
                let info = metadata
                    .search_and_cache(&name)
                    .await
                    .ok()
                    .and_then(|found| {
                        let exact = found
                            .iter()
                            .position(|info| library::normalize(&info.title) == wanted)
                            .unwrap_or(0);
                        found.into_iter().nth(exact)
                    });
                let _ = tx.send(Msg::Info {
                    name,
                    info: Box::new(info),
                });
            });
        }
    }

    fn focused_title(&self) -> Option<&Title> {
        match self.screen {
            Screen::Search => self.visible().get(self.search.selected).copied(),
            Screen::Show => self.show.as_ref().map(|show| &show.title),
            _ => None,
        }
    }

    pub(super) fn say(&mut self, message: impl Into<String>) {
        self.status = Some((message.into(), Instant::now()));
    }

    pub(super) fn report(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.log.push(format!(
            "{} {message}",
            chrono::Local::now().format("%H:%M:%S")
        ));
        self.say(message);
    }

    // Library

    pub(super) async fn load_library(&mut self) {
        let history = self.db.get_continue_watching(50).await.unwrap_or_default();
        // The same show watched on two sources is listed once, newest first.
        let mut seen = HashSet::new();
        self.history = history
            .into_iter()
            .filter(|entry| seen.insert(library::normalize(&entry.title)))
            .collect();
        self.favorites = self
            .db
            .get_favorites(200)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|(key, provider, title, cover_url)| {
                anime_from_saved(&key, provider, title, cover_url)
            })
            .collect();
        let count = self.home_len();
        self.home_selected = self.home_selected.min(count.saturating_sub(1));
    }

    pub(super) fn home_len(&self) -> usize {
        match self.home_tab {
            HomeTab::Continue => self.history.len(),
            HomeTab::Favorites => self.favorites.len(),
        }
    }

    // Search

    pub(super) fn start_search(&mut self) {
        self.search.edited = None;
        let query = self.search.query.trim().to_string();
        if query == self.search.sent || query.chars().count() < 2 {
            return;
        }
        self.search.sent = query.clone();
        self.search.generation += 1;
        self.search.titles.clear();
        self.search.selected = 0;
        let generation = self.search.generation;
        self.search.waiting = self.registry.list_providers().len();
        for provider in self.registry.list_providers().to_vec() {
            let (query, tx) = (query.clone(), self.tx.clone());
            tokio::spawn(async move {
                let result = search_source(provider.as_ref(), &query).await;
                let _ = tx.send(Msg::SearchResults {
                    generation,
                    source: provider.name().to_string(),
                    result,
                });
            });
        }
    }

    pub(super) fn source_names(&self) -> Vec<String> {
        self.registry
            .list_providers()
            .iter()
            .map(|provider| provider.name().to_string())
            .collect()
    }

    pub(super) fn languages(&self, title: &Title) -> Vec<Language> {
        [Language::English, Language::Vietnamese]
            .into_iter()
            .filter(|language| {
                title
                    .sources
                    .iter()
                    .any(|anime| self.speaks(anime, *language))
            })
            .collect()
    }

    fn speaks(&self, anime: &Anime, language: Language) -> bool {
        self.registry
            .get_provider(&anime.provider)
            .is_some_and(|provider| provider.languages().contains(&language))
    }

    /// Every language a source can serve this show in, for the picker to show.
    pub fn speaks_languages(&self, anime: &Anime) -> Vec<Language> {
        [Language::English, Language::Vietnamese]
            .into_iter()
            .filter(|language| self.speaks(anime, *language))
            .collect()
    }

    /// Search results that pass the language filter.
    pub(super) fn visible(&self) -> Vec<&Title> {
        library::relevant(&self.search.titles, &self.search.sent)
            .into_iter()
            .filter(|title| match self.filter {
                Filter::All => true,
                Filter::Only(language) => self.languages(title).contains(&language),
            })
            .collect()
    }

    // Shows

    fn preferred_language(&self) -> Language {
        match (self.filter, self.config.player.subtitles) {
            (Filter::Only(language), _) => language,
            (_, SubtitleLanguage::Vietnamese) => Language::Vietnamese,
            _ => Language::English,
        }
    }

    pub(super) async fn open_show(&mut self, title: Title, source: Option<String>) {
        let preferred = self.preferred_language();
        let source = source
            .and_then(|name| title.sources.iter().position(|a| a.provider == name))
            .or_else(|| {
                title
                    .sources
                    .iter()
                    .position(|anime| self.speaks(anime, preferred))
            })
            .unwrap_or(0);
        if self.screen != Screen::Show {
            self.back = self.screen;
        }
        self.screen = Screen::Show;
        self.show = Some(Show {
            title,
            source,
            episodes: HashMap::new(),
            cursor: 0,
            jump: String::new(),
            watched: HashSet::new(),
            history: None,
            favorite: false,
            play_when_loaded: None,
            placed: false,
        });
        self.load_marks().await;
        self.load_episodes();
    }

    /// Watched episodes, resume position and favourite state from the database.
    pub(super) async fn load_marks(&mut self) {
        let Some(show) = self.show.as_mut() else {
            return;
        };
        let name = library::normalize(&show.title.name);
        show.watched.clear();
        show.favorite = false;
        for anime in &show.title.sources {
            let key = key_of(anime);
            show.watched
                .extend(self.db.watched_episodes(&key).await.unwrap_or_default());
            show.favorite |= self.db.is_favorite(&key).await.unwrap_or(false);
        }
        show.history = self
            .history
            .iter()
            .find(|entry| {
                library::normalize(&entry.title) == name
                    || show
                        .title
                        .sources
                        .iter()
                        .any(|a| key_of(a) == entry.anime_id)
            })
            .cloned();
    }

    pub(super) fn load_episodes(&mut self) {
        let Some(show) = self.show.as_mut() else {
            return;
        };
        let anime = show.anime().clone();
        if matches!(
            show.episodes.get(&anime.provider),
            Some(Load::Loading | Load::Ready(_))
        ) {
            self.place_cursor();
            return;
        }
        let Some(provider) = self.registry.get_provider(&anime.provider).cloned() else {
            let message = format!("{} is turned off", anime.provider);
            show.episodes.insert(anime.provider, Load::Failed(message));
            return;
        };
        show.episodes.insert(anime.provider.clone(), Load::Loading);
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let result = match tokio::time::timeout(
                SOURCE_TIMEOUT,
                provider.get_episodes(&anime.id),
            )
            .await
            {
                Ok(result) => result.map_err(|error| format!("{error:#}")),
                Err(_) => Err("timed out".to_string()),
            };
            let _ = tx.send(Msg::Episodes {
                anime: Box::new(anime),
                result,
            });
        });
    }

    /// Puts the cursor on the episode to watch next.
    fn place_cursor(&mut self) {
        let Some(show) = self.show.as_mut() else {
            return;
        };
        let wanted = show.history.as_ref().map(|entry| {
            let done = show.watched.contains(&entry.episode_number);
            entry.episode_number + u32::from(done)
        });
        let list = show.list();
        if list.is_empty() {
            return;
        }
        let cursor = wanted
            .and_then(|number| list.iter().position(|episode| episode.number >= number))
            .unwrap_or_else(|| if wanted.is_some() { list.len() - 1 } else { 0 });
        show.cursor = cursor;
        show.placed = true;
    }

    /// Looks for a saved show on the other sources so they can be switched to.
    pub(super) fn find_alternates(&self, anime: &Anime) {
        let wanted = library::normalize(&anime.title);
        for provider in self.registry.list_providers().to_vec() {
            if provider.name() == anime.provider {
                continue;
            }
            let (query, wanted, tx) = (anime.title.clone(), wanted.clone(), self.tx.clone());
            tokio::spawn(async move {
                let found = search_source(provider.as_ref(), &query)
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .find(|found| {
                        [Some(&found.title), found.alt_title.as_ref()]
                            .into_iter()
                            .flatten()
                            .any(|title| library::normalize(title) == wanted)
                    });
                if let Some(found) = found {
                    let _ = tx.send(Msg::Alternates(vec![found]));
                }
            });
        }
    }

    // Playback

    /// Plays the episode under the cursor.
    pub(super) fn play_selected(&mut self) {
        let Some(show) = self.show.as_ref() else {
            return;
        };
        let Some(episode) = show.list().get(show.cursor).cloned() else {
            return;
        };
        let mut sources = vec![show.anime().clone()];
        sources.extend(
            show.title
                .sources
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != show.source)
                .map(|(_, anime)| anime.clone()),
        );
        // Resume a half-watched episode where it stopped.
        let start_time = show.history.as_ref().and_then(|entry| {
            let partly = entry.position_seconds > 30
                && entry.position_seconds * 10 < entry.total_seconds * 9;
            (entry.episode_number == episode.number && partly).then_some(entry.position_seconds)
        });
        let listed_by = show.anime().provider.clone();
        self.play(sources, episode, listed_by, start_time);
    }

    /// Resolves `episode` on the first of `sources` that can stream it.
    /// `listed_by` is the source whose list the episode came from.
    fn play(
        &mut self,
        sources: Vec<Anime>,
        episode: Episode,
        listed_by: String,
        start_time: Option<u64>,
    ) {
        let Some(first) = sources.first().cloned() else {
            return;
        };
        self.job += 1;
        let job = self.job;
        self.playing = Some(Playing {
            job,
            anime: first.clone(),
            episode: episode.clone(),
            position: start_time.unwrap_or(0),
            duration: 0,
            started: false,
            start_time,
            remaining: sources.clone(),
        });
        self.status = None;
        let work = Job {
            sources,
            episode,
            listed_by,
            settings: self.config.player.clone(),
            start_time,
        };
        let (registry, tx) = (self.registry.clone(), self.tx.clone());
        tokio::spawn(async move {
            let result = playback::resolve(registry, work)
                .await
                .map_err(|error| format!("{error:#}"));
            let _ = tx.send(Msg::Resolved {
                job,
                result: Box::new(result),
            });
        });
    }

    fn current(&mut self, job: u64) -> Option<&mut Playing> {
        self.playing.as_mut().filter(|playing| playing.job == job)
    }

    fn launch(&mut self, job: u64, resolved: Resolved) {
        let Some(playing) = self.current(job) else {
            return;
        };
        let fell_back = (playing.anime.provider != resolved.anime.provider).then(|| {
            format!(
                "{} failed, using {}",
                playing.anime.provider, resolved.anime.provider
            )
        });
        playing.anime = resolved.anime;
        playing.episode = resolved.episode;
        let used = playing.anime.provider.clone();
        playing.remaining.retain(|anime| anime.provider != used);
        if let Some(message) = fell_back {
            self.report(message);
        }
        let request = resolved.request;
        if self.config.player.mode == PlayerMode::Terminal {
            self.terminal_request = Some(request);
            return;
        }
        let tx = self.tx.clone();
        tokio::task::spawn_blocking(move || {
            let events = tx.clone();
            let result = Player::open_window(&request, move |event| {
                let _ = events.send(Msg::Player { job, event });
            })
            .map_err(|error| format!("{error:#}"));
            let _ = tx.send(Msg::Opened { job, result });
        });
    }

    async fn save_progress(&mut self) {
        let Some(playing) = self.playing.as_ref() else {
            return;
        };
        let history = WatchHistory {
            anime_id: key_of(&playing.anime),
            provider: playing.anime.provider.clone(),
            title: playing.anime.title.clone(),
            cover_url: playing.anime.cover_url.clone(),
            episode_number: playing.episode.number,
            episode_title: playing.episode.title.clone(),
            position_seconds: playing.position,
            total_seconds: playing.duration,
            updated_at: chrono::Utc::now(),
        };
        if let Err(error) = self.db.save_watch_history(&history).await {
            self.report(format!("Could not save history: {error:#}"));
        }
    }

    async fn on_player(&mut self, job: u64, event: PlayerEvent) {
        let Some(playing) = self.current(job) else {
            return;
        };
        match event {
            PlayerEvent::Progress { position, duration } => {
                playing.position = position as u64;
                playing.duration = duration as u64;
                self.save_progress().await;
            }
            PlayerEvent::Closed { finished } => {
                let done = finished
                    || (playing.duration > 0 && playing.position * 10 >= playing.duration * 9);
                let (key, number) = (key_of(&playing.anime), playing.episode.number);
                self.playing = None;
                if done {
                    let _ = self.db.mark_watched(&key, number).await;
                }
                self.load_library().await;
                self.load_marks().await;
                if finished && self.config.player.autoplay_next {
                    self.play_after(number);
                }
            }
        }
    }

    /// Plays the episode following `number` in the open show.
    pub(super) fn play_after(&mut self, number: u32) -> bool {
        let Some(show) = self.show.as_mut() else {
            return false;
        };
        let Some(next) = show
            .list()
            .iter()
            .position(|episode| episode.number > number)
        else {
            return false;
        };
        show.cursor = next;
        self.play_selected();
        true
    }

    // Messages

    pub(super) async fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::SearchResults {
                generation,
                source,
                result,
            } => {
                if generation != self.search.generation {
                    return;
                }
                self.search.waiting = self.search.waiting.saturating_sub(1);
                match result {
                    Ok(found) => {
                        // Keep the highlighted show highlighted while results arrive.
                        let kept = (self.search.selected > 0)
                            .then(|| {
                                self.visible()
                                    .get(self.search.selected)
                                    .map(|title| title.name.clone())
                            })
                            .flatten();
                        let order = self.source_names();
                        library::merge(&mut self.search.titles, found, &order);
                        library::rank(&mut self.search.titles, &self.search.sent);
                        if let Some(name) = kept {
                            self.search.selected = self
                                .visible()
                                .iter()
                                .position(|title| title.name == name)
                                .unwrap_or(0);
                        }
                    }
                    Err(error) => self.log.push(format!("{source} search: {error}")),
                }
            }
            Msg::Alternates(found) => {
                let order = self.source_names();
                let Some(show) = self.show.as_mut() else {
                    return;
                };
                let name = library::normalize(&show.title.name);
                let current = show.anime().provider.clone();
                for anime in found {
                    let same = [Some(&anime.title), anime.alt_title.as_ref()]
                        .into_iter()
                        .flatten()
                        .any(|title| library::normalize(title) == name);
                    let known = show
                        .title
                        .sources
                        .iter()
                        .any(|a| a.provider == anime.provider);
                    if same && !known {
                        show.title.sources.push(anime);
                    }
                }
                show.title
                    .sources
                    .sort_by_key(|a| order.iter().position(|name| *name == a.provider));
                show.source = show
                    .title
                    .sources
                    .iter()
                    .position(|a| a.provider == current)
                    .unwrap_or(0);
                self.load_marks().await;
            }
            Msg::Episodes { anime, result } => self.on_episodes(*anime, result),
            Msg::Cover { url, image } => self.covers.loaded(url, image),
            Msg::Info { name, info } => {
                self.info.insert(name, *info);
            }
            Msg::Resolved { job, result } => match *result {
                Ok(resolved) => self.launch(job, resolved),
                Err(error) => {
                    if self.current(job).is_some() {
                        self.playing = None;
                        self.report(format!("Cannot play: {error}"));
                    }
                }
            },
            Msg::Opened { job, result } => {
                let Some(playing) = self.current(job) else {
                    return;
                };
                match result {
                    Ok(()) => {
                        playing.started = true;
                        self.save_progress().await;
                        self.load_library().await;
                        self.load_marks().await;
                    }
                    Err(error) => {
                        let (sources, episode, start) = (
                            std::mem::take(&mut playing.remaining),
                            playing.episode.clone(),
                            playing.start_time,
                        );
                        self.playing = None;
                        self.report(error);
                        // Try the same episode number on the next source.
                        if !sources.is_empty() {
                            self.play(sources, episode, String::new(), start);
                        }
                    }
                }
            }
            Msg::Player { job, event } => self.on_player(job, event).await,
            Msg::Update(version) => {
                self.update = Some(version.clone());
                self.say(format!(
                    "ani-tui {version} is available · u updates now · d dismisses"
                ));
            }
            Msg::Updated(result) => match result {
                Ok(version) => {
                    self.update = None;
                    self.say(format!(
                        "ani-tui {version} installed · restart ani-tui to use it"
                    ));
                }
                Err(error) => self.report(format!("Update failed: {error}")),
            },
        }
    }

    fn on_episodes(&mut self, anime: Anime, result: Result<Vec<Episode>, String>) {
        let Some(show) = self.show.as_mut() else {
            return;
        };
        if !show
            .title
            .sources
            .iter()
            .any(|a| a.provider == anime.provider && a.id == anime.id)
        {
            return;
        }
        let current = show.anime().provider == anime.provider;
        let load = match result {
            Ok(mut list) if !list.is_empty() => {
                list.sort_by_key(|episode| episode.number);
                Load::Ready(list)
            }
            Ok(_) => Load::Failed("No episodes".to_string()),
            Err(error) => Load::Failed(error),
        };
        let failure = match &load {
            Load::Failed(error) => Some(error.clone()),
            _ => None,
        };
        show.episodes.insert(anime.provider.clone(), load);
        if !current {
            return;
        }
        if let Some(error) = failure {
            // Move on to a source that has not been tried yet.
            let next = show
                .title
                .sources
                .iter()
                .position(|a| !show.episodes.contains_key(&a.provider));
            if let Some(next) = next {
                show.source = next;
                self.load_episodes();
            }
            self.report(format!("{}: {error}", anime.provider));
            return;
        }
        let wanted = show.play_when_loaded.take();
        self.place_cursor();
        if let (Some(number), Some(show)) = (wanted, self.show.as_mut()) {
            if let Some(index) = show.list().iter().position(|e| e.number == number) {
                show.cursor = index;
                self.play_selected();
            }
        }
    }

    // Settings

    pub(super) fn apply_settings(&mut self) {
        self.registry = ProviderRegistry::new(&self.config);
        self.theme = Theme::new(&self.config.ui);
        let (posters, color) = (self.config.ui.posters(), self.theme.truecolor);
        // Old graphics would stay behind after a change of poster style.
        self.clear_screen |= posters != self.covers.mode();
        self.covers.set_mode(posters, color, false, None);
        // The event loop asks the terminal; tests have none to ask.
        self.ask_terminal = true;
        // Results depend on which sources are on.
        self.search.sent.clear();
        self.save_config();
    }

    pub(super) fn save_config(&mut self) {
        if let Some(path) = self.config_path.clone() {
            if let Err(error) = self.config.save_to(&path) {
                self.report(format!("Could not save settings: {error:#}"));
            }
        }
    }
}

/// Only a panic on the UI thread should restore the terminal; one in a
/// background task must not wipe the screen.
fn keep_screen_on_background_panics() {
    let ui = std::thread::current().id();
    let restore = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().id() == ui {
            restore(info);
        } else {
            tracing::error!("{info}");
        }
    }));
}

async fn search_source(
    provider: &dyn crate::providers::AnimeProvider,
    query: &str,
) -> Result<Vec<Anime>, String> {
    match tokio::time::timeout(SOURCE_TIMEOUT, provider.search(query)).await {
        Ok(result) => result.map_err(|error| format!("{error:#}")),
        Err(_) => Err("timed out".to_string()),
    }
}

/// The database key for a show on one source.
pub(super) fn key_of(anime: &Anime) -> String {
    format!("{}:{}", anime.provider, anime.id)
}

/// Rebuilds a show from a history or favourite row.
pub(super) fn anime_from_saved(
    key: &str,
    provider: String,
    title: String,
    cover_url: String,
) -> Anime {
    let id = key
        .strip_prefix(&format!("{provider}:"))
        .unwrap_or(key)
        .to_string();
    Anime {
        id,
        provider,
        title,
        alt_title: None,
        cover_url,
        language: Language::English,
        total_episodes: None,
        synopsis: None,
        anilist_id: None,
    }
}
