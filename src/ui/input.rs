//! Keyboard handling. Each screen has one table that drives both the keys and
//! the help overlay.

use super::app::{App, Filter, HomeTab, Load, Overlay, Screen};
use super::library::Title;
use crate::config::{Audio, PlayerMode, Quality, SubtitleLanguage};
use crate::providers::Language;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use KeyCode::{BackTab, Backspace, Char, Down, End, Enter, Esc, Home, Left, PageDown, PageUp};
use KeyCode::{Right, Tab, Up, F};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    First,
    Last,
    Select,
    Back,
    Quit,
    Help,
    Log,
    Settings,
    Search,
    Switch,
    SwitchBack,
    Remove,
    Open,
    Favorite,
    Subtitles,
    Audio,
    Quality,
    Mode,
    Watched,
    Next,
    Reload,
    No,
    /// Show the choices the setup would otherwise hide.
    Other,
    Confirm,
    Layout,
    /// Open the source picker, with each source's languages.
    Pick,
    /// Download and install the newer release, when one was found.
    Update,
    /// Forget the newer release until the next start.
    Dismiss,
}

/// Keys, how the help names them, what they do, and the action.
pub type Binding = (&'static [KeyCode], &'static str, &'static str, Action);

const EVERYWHERE: &[Binding] = &[
    (&[Char('?'), F(1)], "?  F1", "Keys", Action::Help),
    (&[Char(',')], ",", "Settings", Action::Settings),
    (&[Char('L')], "L", "Log", Action::Log),
    (&[Esc], "Esc", "Back", Action::Back),
    (&[Char('q')], "q", "Quit", Action::Quit),
    // Only shown in the help when an update is waiting; the status line says.
    (&[Char('u')], "u", "Install the update", Action::Update),
    (&[Char('d')], "d", "Dismiss the update", Action::Dismiss),
];

const HOME: &[Binding] = &[
    (&[Up, Char('k')], "↑ k", "Up", Action::Up),
    (&[Down, Char('j')], "↓ j", "Down", Action::Down),
    (&[Home, Char('g')], "g", "First", Action::First),
    (&[End, Char('G')], "G", "Last", Action::Last),
    (&[Enter], "Enter", "Resume", Action::Select),
    (&[Char('o')], "o", "Episodes", Action::Open),
    (&[Char('/'), Char('s')], "/", "Search", Action::Search),
    (
        &[Tab, BackTab],
        "Tab",
        "Continue or favorites",
        Action::Switch,
    ),
    (&[Char('x'), KeyCode::Delete], "x", "Remove", Action::Remove),
    (&[Char('p'), F(2)], "p  F2", "Layout", Action::Layout),
];

// Letters are text while searching, so only other keys act.
const SEARCH: &[Binding] = &[
    (&[Up], "↑  Ctrl+P", "Up", Action::Up),
    (&[Down], "↓  Ctrl+N", "Down", Action::Down),
    (&[PageUp], "PgUp", "Page up", Action::PageUp),
    (&[PageDown], "PgDn", "Page down", Action::PageDown),
    (&[Enter], "Enter", "Open", Action::Select),
    (&[Tab], "Tab", "All, EN or VI", Action::Switch),
    (
        &[BackTab],
        "Shift+Tab",
        "Language, reversed",
        Action::SwitchBack,
    ),
    (&[F(2)], "F2", "Layout", Action::Layout),
    (&[F(1)], "F1", "Keys", Action::Help),
    (&[Esc], "Esc", "Back", Action::Back),
];

const SHOW: &[Binding] = &[
    (&[Up, Char('k')], "↑ k", "Up", Action::Up),
    (&[Down, Char('j')], "↓ j", "Down", Action::Down),
    (&[Left, Char('h')], "← h", "Previous episode", Action::Left),
    (&[Right, Char('l')], "→ l", "Next episode", Action::Right),
    (&[PageUp, Char('[')], "[", "Page up", Action::PageUp),
    (&[PageDown, Char(']')], "]", "Page down", Action::PageDown),
    (&[Home, Char('g')], "g", "First", Action::First),
    (&[End, Char('G')], "G", "Last", Action::Last),
    (&[Enter], "Enter", "Play", Action::Select),
    (&[Char('n')], "n", "Play the next episode", Action::Next),
    // Tab is where people look first for a language switch, and which
    // subtitles an episode has is the choice made most often on this screen.
    (
        &[Tab],
        "Tab",
        "English or Vietnamese subtitles",
        Action::Subtitles,
    ),
    (
        &[BackTab],
        "Shift+Tab",
        "The other subtitle language",
        Action::Subtitles,
    ),
    // `s` opens the picker: which sources have the show, and in what
    // languages, is a choice to see, not a list to cycle blind.
    (&[Char('s'), Char('S')], "s", "Choose source", Action::Pick),
    (&[Char('v')], "v", "Subtitle language", Action::Subtitles),
    (&[Char('a')], "a", "Audio language", Action::Audio),
    (&[Char('z')], "z", "Quality", Action::Quality),
    (
        &[Char('t')],
        "t",
        "Play in window or terminal",
        Action::Mode,
    ),
    (&[Char('w')], "w", "Mark watched", Action::Watched),
    (&[Char('f')], "f", "Favorite", Action::Favorite),
    (&[Char('r')], "r", "Reload episodes", Action::Reload),
    (&[Char('p'), F(2)], "p  F2", "Layout", Action::Layout),
    (&[Char('/')], "/", "Search", Action::Search),
];

const SETTINGS: &[Binding] = &[
    (&[Up, Char('k')], "↑ k", "Up", Action::Up),
    (&[Down, Char('j')], "↓ j", "Down", Action::Down),
    (
        &[Enter, Right, Char('l'), Char(' ')],
        "Enter →",
        "Change",
        Action::Select,
    ),
    (&[Left, Char('h')], "←", "Change back", Action::Left),
];

const SETUP: &[Binding] = &[
    (&[Char('y')], "y", "Yes", Action::Select),
    (&[Enter], "Enter", "Choose", Action::Confirm),
    (&[Char('n')], "n", "No", Action::No),
    (&[Char('a')], "a", "All choices", Action::Other),
    (&[Right, Down, Char('l')], "→", "Next choice", Action::Right),
    (&[Left, Up, Char('h')], "←", "Previous choice", Action::Left),
    (&[Esc], "Esc", "Skip", Action::Back),
    (&[Char('q')], "q", "Quit", Action::Quit),
];

pub fn bindings(screen: Screen) -> impl Iterator<Item = &'static Binding> {
    let (own, shared) = match screen {
        Screen::Home => (HOME, EVERYWHERE),
        Screen::Search => (SEARCH, &[][..]),
        Screen::Show => (SHOW, EVERYWHERE),
        Screen::Settings => (SETTINGS, EVERYWHERE),
        Screen::Setup => (SETUP, &[][..]),
    };
    own.iter().chain(shared)
}

fn action(screen: Screen, code: KeyCode) -> Option<Action> {
    bindings(screen)
        .find(|binding| binding.0.contains(&code))
        .map(|binding| binding.3)
}

/// Moves a list cursor, stopping at both ends.
fn step(index: usize, len: usize, by: isize) -> usize {
    index.saturating_add_signed(by).min(len.saturating_sub(1))
}

impl App {
    pub(super) async fn on_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                Char('c') => self.quit = true,
                Char('u') if self.screen == Screen::Search => {
                    self.search.query.clear();
                    self.edited();
                }
                Char('n') if self.screen == Screen::Search => self.on_search(Action::Down).await,
                Char('p') if self.screen == Screen::Search => self.on_search(Action::Up).await,
                _ => {}
            }
            return;
        }
        if self.screen == Screen::Setup {
            if let Some(action) = action(Screen::Setup, key.code) {
                self.on_setup(action);
            }
            return;
        }
        if let Some(overlay) = self.overlay {
            if overlay == Overlay::Sources {
                self.on_source_picker(key).await;
                return;
            }
            if matches!(key.code, Esc | Enter | Char('q') | F(1))
                || (overlay == Overlay::Help && key.code == Char('?'))
                || (overlay == Overlay::Log && key.code == Char('L'))
            {
                self.overlay = None;
            }
            return;
        }
        if self.screen == Screen::Search {
            match key.code {
                Char('?') if self.search.query.is_empty() => self.overlay = Some(Overlay::Help),
                Char(c) => {
                    self.search.query.push(c);
                    self.edited();
                }
                Backspace => {
                    self.search.query.pop();
                    self.edited();
                }
                code => {
                    if let Some(action) = action(Screen::Search, code) {
                        self.on_search(action).await;
                    }
                }
            }
            return;
        }
        if self.screen == Screen::Show && self.jump_key(key.code) {
            return;
        }
        let Some(action) = action(self.screen, key.code) else {
            return;
        };
        match action {
            Action::Quit => self.quit = true,
            Action::Help => self.overlay = Some(Overlay::Help),
            Action::Log => self.overlay = Some(Overlay::Log),
            Action::Update => self.update_now(),
            Action::Dismiss => {
                self.update = None;
                self.status = None;
            }
            Action::Layout => self.next_layout(),
            Action::Settings if self.screen != Screen::Settings => {
                self.back = self.screen;
                self.screen = Screen::Settings;
            }
            _ => match self.screen {
                Screen::Home => self.on_home(action).await,
                Screen::Show => self.on_show(action).await,
                Screen::Settings => self.on_settings(action).await,
                Screen::Search | Screen::Setup => {}
            },
        }
    }

    /// Digits jump straight to an episode number.
    fn jump_key(&mut self, code: KeyCode) -> bool {
        let Some(show) = self.show.as_mut() else {
            return false;
        };
        match code {
            Char(c) if c.is_ascii_digit() && show.jump.len() < 5 => show.jump.push(c),
            Backspace => {
                show.jump.pop();
            }
            Esc if !show.jump.is_empty() => show.jump.clear(),
            _ => {
                show.jump.clear();
                return false;
            }
        }
        if let Ok(number) = show.jump.parse::<u32>() {
            let list = show.list();
            if let Some(index) = list
                .iter()
                .position(|episode| episode.number == number)
                .or_else(|| list.iter().position(|episode| episode.number > number))
            {
                show.cursor = index;
            }
        }
        true
    }

    fn next_layout(&mut self) {
        self.config.ui.layout = self.config.ui.layout.next();
        self.save_config();
        self.say(format!("Layout: {}", self.config.ui.layout.name()));
        // A poster that moves would leave its graphics behind.
        self.clear_screen = true;
    }

    fn edited(&mut self) {
        self.search.edited = Some(std::time::Instant::now());
    }

    async fn on_search(&mut self, action: Action) {
        let len = self.visible().len();
        let selected = self.search.selected;
        match action {
            Action::Up => self.search.selected = step(selected, len, -1),
            Action::Down => self.search.selected = step(selected, len, 1),
            Action::PageUp => self.search.selected = step(selected, len, -10),
            Action::PageDown => self.search.selected = step(selected, len, 10),
            Action::Switch | Action::SwitchBack => {
                const ORDER: [Filter; 3] = [
                    Filter::All,
                    Filter::Only(Language::English),
                    Filter::Only(Language::Vietnamese),
                ];
                let at = ORDER.iter().position(|f| *f == self.filter).unwrap_or(0);
                let by = if action == Action::Switch { 1 } else { 2 };
                self.filter = ORDER[(at + by) % ORDER.len()];
                self.search.selected = 0;
            }
            Action::Select => {
                // Enter straight after typing searches without waiting.
                if self.search.query.trim() != self.search.sent {
                    self.start_search();
                } else if let Some(title) = self.visible().get(selected).map(|t| (*t).clone()) {
                    self.open_show(title, None).await;
                }
            }
            Action::Help => self.overlay = Some(Overlay::Help),
            Action::Layout => self.next_layout(),
            Action::Back => {
                if self.history.is_empty() && self.favorites.is_empty() {
                    if self.search.query.is_empty() {
                        self.quit = true;
                    } else {
                        self.search.query.clear();
                        self.edited();
                    }
                } else {
                    self.screen = Screen::Home;
                }
            }
            _ => {}
        }
    }

    async fn on_home(&mut self, action: Action) {
        let len = self.home_len();
        let selected = self.home_selected;
        match action {
            Action::Up => self.home_selected = step(selected, len, -1),
            Action::Down => self.home_selected = step(selected, len, 1),
            Action::First => self.home_selected = 0,
            Action::Last => self.home_selected = len.saturating_sub(1),
            Action::Switch => {
                self.home_tab = match self.home_tab {
                    HomeTab::Continue => HomeTab::Favorites,
                    HomeTab::Favorites => HomeTab::Continue,
                };
                self.home_selected = 0;
            }
            Action::Search => self.screen = Screen::Search,
            Action::Select => self.open_saved(self.home_tab == HomeTab::Continue).await,
            Action::Open => self.open_saved(false).await,
            Action::Remove => {
                match self.home_tab {
                    HomeTab::Continue => {
                        if let Some(entry) = self.history.get(selected) {
                            // Every source's row for this show, or an older one reappears.
                            let name = super::library::normalize(&entry.title);
                            let all = self.db.get_continue_watching(500).await.unwrap_or_default();
                            for row in all {
                                if super::library::normalize(&row.title) == name {
                                    let _ =
                                        self.db.remove_from_continue_watching(&row.anime_id).await;
                                }
                            }
                        }
                    }
                    HomeTab::Favorites => {
                        if let Some(anime) = self.favorites.get(selected) {
                            let _ = self.db.remove_favorite(&super::app::key_of(anime)).await;
                        }
                    }
                }
                self.load_library().await;
            }
            _ => {}
        }
    }

    /// Opens a history or favorite row, optionally starting where it stopped.
    async fn open_saved(&mut self, resume: bool) {
        let (anime, episode) = match self.home_tab {
            HomeTab::Continue => {
                let Some(entry) = self.history.get(self.home_selected) else {
                    return;
                };
                let done = entry.total_seconds > 0
                    && entry.position_seconds * 10 >= entry.total_seconds * 9;
                (
                    super::app::anime_from_saved(
                        &entry.anime_id,
                        entry.provider.clone(),
                        entry.title.clone(),
                        entry.cover_url.clone(),
                    ),
                    Some(entry.episode_number + u32::from(done)),
                )
            }
            HomeTab::Favorites => {
                let Some(anime) = self.favorites.get(self.home_selected) else {
                    return;
                };
                (anime.clone(), None)
            }
        };
        // Sources that no longer exist: find the show again by name.
        if self.registry.get_provider(&anime.provider).is_none() {
            self.report(format!("{} is not available, searching", anime.provider));
            self.screen = Screen::Search;
            self.search.query = anime.title;
            self.start_search();
            return;
        }
        self.find_alternates(&anime);
        let source = anime.provider.clone();
        self.open_show(Title::single(anime), Some(source)).await;
        if let (true, Some(show)) = (resume, self.show.as_mut()) {
            show.play_when_loaded = episode;
        }
    }

    async fn on_show(&mut self, action: Action) {
        let columns = self.columns.max(1);
        if action == Action::Back {
            self.screen = self.back;
            self.load_library().await;
            return;
        }
        let Some(show) = self.show.as_mut() else {
            return;
        };
        let len = show.list().len();
        let cursor = show.cursor;
        let page = columns as isize * 8;
        match action {
            Action::Up if cursor >= columns => show.cursor = cursor - columns,
            Action::Down => show.cursor = step(cursor, len, columns as isize),
            Action::Left => show.cursor = step(cursor, len, -1),
            Action::Right => show.cursor = step(cursor, len, 1),
            Action::PageUp => show.cursor = step(cursor, len, -page),
            Action::PageDown => show.cursor = step(cursor, len, page),
            Action::First => show.cursor = 0,
            Action::Last => show.cursor = len.saturating_sub(1),
            Action::Select => self.play_selected(),
            Action::Next => {
                if let Some(number) = show.list().get(cursor).map(|episode| episode.number) {
                    let number = self
                        .playing
                        .as_ref()
                        .map_or(number, |playing| playing.episode.number);
                    if !self.play_after(number) {
                        self.say("No next episode");
                    }
                }
            }
            Action::Pick => {
                self.source_picked = self.show.as_ref().map_or(0, |show| show.source);
                self.overlay = Some(Overlay::Sources);
            }
            Action::Reload => {
                let provider = show.anime().provider.clone();
                if !matches!(show.episodes.get(&provider), Some(Load::Loading)) {
                    show.episodes.remove(&provider);
                    self.load_episodes();
                }
            }
            Action::Subtitles => {
                let player = &mut self.config.player;
                player.subtitles = match player.subtitles {
                    SubtitleLanguage::English => SubtitleLanguage::Vietnamese,
                    SubtitleLanguage::Vietnamese => SubtitleLanguage::English,
                };
                self.save_config();
            }
            Action::Audio => {
                let player = &mut self.config.player;
                player.audio = match player.audio {
                    Audio::Japanese => Audio::English,
                    Audio::English => Audio::Vietnamese,
                    Audio::Vietnamese => Audio::Japanese,
                };
                self.save_config();
            }
            Action::Quality => {
                let player = &mut self.config.player;
                player.quality = match player.quality {
                    Quality::Best => Quality::Low,
                    Quality::Low => Quality::Best,
                };
                self.save_config();
            }
            Action::Mode => {
                let player = &mut self.config.player;
                player.mode = match player.mode {
                    PlayerMode::Window => PlayerMode::Terminal,
                    PlayerMode::Terminal => PlayerMode::Window,
                };
                self.save_config();
            }
            Action::Watched => {
                if let Some(number) = show.list().get(cursor).map(|episode| episode.number) {
                    let key = super::app::key_of(show.anime());
                    let keys: Vec<_> = show.title.sources.iter().map(super::app::key_of).collect();
                    let watched = show.watched.contains(&number);
                    if watched {
                        for key in keys {
                            let _ = self.db.unmark_watched(&key, number).await;
                        }
                    } else {
                        let _ = self.db.mark_watched(&key, number).await;
                    }
                    self.load_marks().await;
                }
            }
            Action::Favorite => {
                let anime = show.anime().clone();
                let keys: Vec<_> = show.title.sources.iter().map(super::app::key_of).collect();
                if show.favorite {
                    for key in keys {
                        let _ = self.db.remove_favorite(&key).await;
                    }
                } else {
                    let _ = self
                        .db
                        .save_favorite(
                            &super::app::key_of(&anime),
                            &anime.provider,
                            &anime.title,
                            &anime.cover_url,
                        )
                        .await;
                }
                self.load_marks().await;
                self.load_library().await;
            }
            Action::Search => self.screen = Screen::Search,
            _ => {}
        }
    }

    /// Moves to the source at `source`, keeping the same episode number.
    pub(super) async fn switch_source(&mut self, source: usize) {
        let Some(show) = self.show.as_mut() else {
            return;
        };
        if source >= show.title.sources.len() {
            return;
        }
        let number = show.list().get(show.cursor).map(|episode| episode.number);
        show.source = source;
        // Stay on the same episode number in the other source.
        if let Some(index) = number.and_then(|n| show.list().iter().position(|e| e.number == n)) {
            show.cursor = index;
        } else {
            show.placed = false;
        }
        self.load_episodes();
    }

    /// Keys while the source picker is open.
    async fn on_source_picker(&mut self, key: KeyEvent) {
        let count = self
            .show
            .as_ref()
            .map_or(0, |show| show.title.sources.len());
        match key.code {
            Up | Char('k') => self.source_picked = self.source_picked.saturating_sub(1),
            Down | Char('j') => {
                self.source_picked = (self.source_picked + 1).min(count.saturating_sub(1))
            }
            Home | Char('g') => self.source_picked = 0,
            End | Char('G') => self.source_picked = count.saturating_sub(1),
            Enter | Char('s') | Char('S') => {
                let picked = self.source_picked;
                self.overlay = None;
                // The current source needs nothing; another one loads its list.
                if self.show.as_ref().is_some_and(|show| show.source != picked) {
                    self.switch_source(picked).await;
                }
            }
            Esc | Char('q') | F(1) => self.overlay = None,
            _ => {}
        }
    }
}
