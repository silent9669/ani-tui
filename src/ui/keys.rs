//! Keys. One table per screen drives both the handling and the `?` help.

use super::app::{App, Overlay, Screen};
use crate::config::{Audio, Choice, PlayerMode};
use crate::providers::Language;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    Open,
    Back,
    Quit,
    Search,
    Settings,
    Help,
    Log,
    Play,
    Favorite,
    Watched,
    Sources,
    Audio,
    Subtitles,
    PlayerMode,
    Remove,
    Refresh,
    Filter,
    Update,
    PageUp,
    PageDown,
}

pub struct Binding {
    pub keys: &'static [KeyCode],
    pub label: &'static str,
    pub help: &'static str,
    pub action: Action,
}

const fn bind(
    keys: &'static [KeyCode],
    label: &'static str,
    help: &'static str,
    action: Action,
) -> Binding {
    Binding {
        keys,
        label,
        help,
        action,
    }
}

use KeyCode::{Char, Down, End, Enter, Esc, Home, Left, PageDown, PageUp, Right, Tab, Up};

const MOVE: Binding = bind(
    &[
        Up,
        Down,
        Left,
        Right,
        Char('k'),
        Char('j'),
        Char('h'),
        Char('l'),
    ],
    "arrows",
    "Move",
    Action::Up,
);

const GLOBAL: &[Binding] = &[
    bind(&[Char('/')], "/", "Search", Action::Search),
    bind(&[Char(',')], ",", "Settings", Action::Settings),
    bind(&[Char('?')], "?", "Keys", Action::Help),
    bind(&[Char('L')], "L", "Log", Action::Log),
    bind(&[Char('U')], "U", "Install the update", Action::Update),
    bind(&[Char('q')], "q", "Quit", Action::Quit),
];

const HOME: &[Binding] = &[
    MOVE,
    bind(&[Enter], "Enter", "Open", Action::Open),
    bind(&[Char('p'), Char(' ')], "p", "Play or resume", Action::Play),
    bind(
        &[Char('f')],
        "f",
        "Add to or remove from My List",
        Action::Favorite,
    ),
    bind(
        &[Char('x'), KeyCode::Delete],
        "x",
        "Remove from Continue Watching",
        Action::Remove,
    ),
    bind(
        &[Char('r')],
        "r",
        "Reload Trending and Popular",
        Action::Refresh,
    ),
];

const SEARCH: &[Binding] = &[
    MOVE,
    bind(&[Enter], "Enter", "Open", Action::Open),
    bind(
        &[Tab],
        "Tab",
        "Language: all, English, Vietnamese",
        Action::Filter,
    ),
    bind(
        &[Char('i'), Char('/')],
        "/",
        "Edit the search",
        Action::Search,
    ),
    bind(&[Esc], "Esc", "Home", Action::Back),
];

const SHOW: &[Binding] = &[
    MOVE,
    bind(&[Enter], "Enter", "Play the selected episode", Action::Open),
    bind(&[Char('p'), Char(' ')], "p", "Play or resume", Action::Play),
    bind(&[Char('s')], "s", "Choose the source", Action::Sources),
    bind(
        &[Char('f')],
        "f",
        "Add to or remove from My List",
        Action::Favorite,
    ),
    bind(&[Char('w')], "w", "Mark watched or not", Action::Watched),
    bind(
        &[Char('a')],
        "a",
        "Audio: Japanese, English dub",
        Action::Audio,
    ),
    bind(
        &[Char('t')],
        "t",
        "Subtitles: English, Vietnamese",
        Action::Subtitles,
    ),
    bind(
        &[Char('m')],
        "m",
        "Watch in a window, the terminal or a browser",
        Action::PlayerMode,
    ),
    bind(&[PageUp, Home], "PgUp", "Earlier episodes", Action::PageUp),
    bind(&[PageDown, End], "PgDn", "Later episodes", Action::PageDown),
    bind(&[Esc, KeyCode::Backspace], "Esc", "Back", Action::Back),
];

const SETTINGS: &[Binding] = &[
    bind(&[Up, Down, Char('k'), Char('j')], "↑↓", "Move", Action::Up),
    bind(
        &[Enter, Right, Left, Char(' '), Char('l'), Char('h')],
        "Enter",
        "Change",
        Action::Open,
    ),
    bind(&[Esc], "Esc", "Back", Action::Back),
];

pub fn bindings(screen: Screen) -> (&'static [Binding], &'static [Binding]) {
    let own = match screen {
        Screen::Home => HOME,
        Screen::Search => SEARCH,
        Screen::Show => SHOW,
        Screen::Settings => SETTINGS,
        Screen::Setup => &[],
    };
    (own, GLOBAL)
}

fn action(screen: Screen, code: KeyCode) -> Option<Action> {
    let (own, global) = bindings(screen);
    let found = own.iter().chain(global).find(|b| b.keys.contains(&code))?;
    Some(match (found.action, code) {
        (Action::Up, Down | Char('j')) => Action::Down,
        (Action::Up, Left | Char('h')) => Action::Left,
        (Action::Up, Right | Char('l')) => Action::Right,
        (action, _) => action,
    })
}

impl App {
    pub fn on_paste(&mut self, text: &str) {
        if self.screen == Screen::Search && self.search.editing {
            self.search
                .query
                .push_str(text.lines().next().unwrap_or_default());
        }
    }

    pub fn on_key(&mut self, key: KeyEvent) {
        if key.code == Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit = true;
            return;
        }
        if self.splash.take().is_some() {
            return;
        }
        if self.up_next.is_some() {
            match key.code {
                Enter => self.accept_up_next(),
                _ => self.up_next = None,
            }
            return;
        }
        if let Some(overlay) = self.overlay {
            self.on_overlay_key(overlay, key.code);
            return;
        }
        if self.screen == Screen::Setup {
            self.on_setup_key(key.code);
            return;
        }
        if self.screen == Screen::Search && self.search.editing {
            self.on_search_input(key);
            return;
        }
        // A cancel for a stream still being looked for.
        if key.code == Esc && self.playing.as_ref().is_some_and(|p| !p.started) {
            self.stop_playing();
            return;
        }
        let Some(action) = action(self.screen, key.code) else {
            if let (Screen::Show, Char(digit @ '0'..='9')) = (self.screen, key.code) {
                self.jump_to_digit(digit);
            }
            return;
        };
        match action {
            Action::Quit => self.quit = true,
            Action::Search => {
                self.screen = Screen::Search;
                self.search.editing = true;
            }
            Action::Settings => {
                self.came_from = if self.screen == Screen::Settings {
                    self.came_from
                } else {
                    self.screen
                };
                self.screen = Screen::Settings;
            }
            Action::Help => self.open_overlay(Overlay::Help),
            Action::Log => self.open_overlay(Overlay::Log),
            Action::Update => self.install_update(),
            _ => match self.screen {
                Screen::Home => self.on_home(action),
                Screen::Search => self.on_search(action),
                Screen::Show => self.on_show(action),
                Screen::Settings => self.on_settings(action),
                Screen::Setup => {}
            },
        }
    }

    fn open_overlay(&mut self, overlay: Overlay) {
        self.overlay = Some(overlay);
        self.overlay_cursor = 0;
    }

    fn on_overlay_key(&mut self, overlay: Overlay, code: KeyCode) {
        match (overlay, code) {
            (Overlay::Sources, Up | Char('k')) => {
                self.overlay_cursor = self.overlay_cursor.saturating_sub(1)
            }
            (Overlay::Sources, Down | Char('j')) => {
                let count = self.show.as_ref().map_or(0, |s| s.title.sources.len());
                self.overlay_cursor = (self.overlay_cursor + 1).min(count.saturating_sub(1));
            }
            (Overlay::Sources, Enter) => {
                self.overlay = None;
                self.select_source(self.overlay_cursor);
            }
            _ => self.overlay = None,
        }
    }

    fn on_home(&mut self, action: Action) {
        let visible = self.home.visible();
        let at = visible
            .iter()
            .position(|&i| i == self.home.row)
            .unwrap_or(0);
        if matches!(action, Action::Up | Action::Down) {
            self.home.moved = true;
        }
        match action {
            Action::Up => {
                self.home.row = visible
                    .get(at.saturating_sub(1))
                    .copied()
                    .unwrap_or(self.home.row)
            }
            Action::Down => self.home.row = visible.get(at + 1).copied().unwrap_or(self.home.row),
            Action::Left | Action::Right => {
                if let Some(row) = self.home.rows.get_mut(self.home.row) {
                    let last = row.cards.len().saturating_sub(1);
                    row.cursor = if action == Action::Left {
                        row.cursor.saturating_sub(1)
                    } else {
                        (row.cursor + 1).min(last)
                    };
                }
            }
            Action::Open | Action::Play => {
                let Some(card) = self.home.selected().cloned() else {
                    return;
                };
                self.open(card.title());
                if action == Action::Play {
                    self.play_now();
                }
            }
            Action::Favorite => {
                if let Some(card) = self.home.selected().cloned() {
                    self.open(card.title());
                    self.screen = Screen::Home;
                    self.toggle_favorite();
                }
            }
            Action::Remove => {
                if let Some(super::app::Card::History(entry)) = self.home.selected().cloned() {
                    // Every source's entry for the show.
                    for other in self.db.history(500).unwrap_or_default() {
                        if crate::library::normalize(&other.title)
                            == crate::library::normalize(&entry.title)
                        {
                            let _ = self.db.remove_history(&other.key);
                        }
                    }
                    self.notify(format!("Removed {}", entry.title));
                    self.refresh_home();
                }
            }
            Action::Refresh => self.load_catalog(),
            _ => {}
        }
    }

    /// Plays what the open show would continue with, once its list is in.
    pub fn play_now(&mut self) {
        let Some(show) = self.show.as_mut() else {
            return;
        };
        match show.next_up() {
            Some(next) => self.play_episode(next),
            None => {
                show.play_when_loaded = true;
                self.notify("Loading episodes…");
            }
        }
    }

    fn on_search_input(&mut self, key: KeyEvent) {
        match key.code {
            Enter => self.submit_search(),
            Esc if self.search.titles.is_empty() => {
                self.search.editing = false;
                self.screen = Screen::Home;
            }
            Esc | Down | Tab => self.search.editing = false,
            KeyCode::Backspace => {
                self.search.query.pop();
            }
            Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => self.search.query.clear(),
            Char('w') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                let kept = self.search.query.trim_end().rfind(' ').map_or(0, |i| i + 1);
                self.search.query.truncate(kept);
            }
            Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => self.search.query.push(c),
            _ => {}
        }
    }

    fn on_search(&mut self, action: Action) {
        let count = self.results().len();
        let columns = self.search_columns.max(1);
        let cursor = &mut self.search.cursor;
        match action {
            Action::Left => *cursor = cursor.saturating_sub(1),
            Action::Right => *cursor = (*cursor + 1).min(count.saturating_sub(1)),
            Action::Up if *cursor < columns => self.search.editing = true,
            Action::Up => *cursor -= columns,
            Action::Down => *cursor = (*cursor + columns).min(count.saturating_sub(1)),
            Action::Open => {
                if let Some(title) = self.results().get(self.search.cursor).map(|t| (*t).clone()) {
                    self.open(title);
                }
            }
            Action::Filter => {
                self.search.filter = match self.search.filter {
                    None => Some(Language::English),
                    Some(Language::English) => Some(Language::Vietnamese),
                    Some(Language::Vietnamese) => None,
                };
                self.search.cursor = 0;
            }
            Action::Search => self.search.editing = true,
            Action::Back => self.screen = Screen::Home,
            _ => {}
        }
    }

    fn on_show(&mut self, action: Action) {
        let columns = self.episode_columns.max(1);
        let Some(show) = self.show.as_mut() else {
            return;
        };
        let count = show.ready().len();
        let last = count.saturating_sub(1);
        let page = columns * 4;
        match action {
            Action::Left => show.cursor = show.cursor.saturating_sub(1),
            Action::Right => show.cursor = (show.cursor + 1).min(last),
            Action::Up => show.cursor = show.cursor.saturating_sub(columns),
            Action::Down => show.cursor = (show.cursor + columns).min(last),
            Action::PageUp => show.cursor = show.cursor.saturating_sub(page),
            Action::PageDown => show.cursor = (show.cursor + page).min(last),
            Action::Open => {
                if let Some(number) = show.ready().get(show.cursor).map(|e| e.number) {
                    self.play_episode(number);
                }
            }
            Action::Play => self.play_now(),
            Action::Sources => {
                self.overlay_cursor = show.source;
                self.overlay = Some(Overlay::Sources);
            }
            Action::Favorite => self.toggle_favorite(),
            Action::Watched => self.toggle_watched(),
            Action::Audio => {
                self.config.player.audio = match self.config.player.audio {
                    Audio::Japanese => Audio::English,
                    _ => Audio::Japanese,
                };
                let label = self.config.player.audio.label();
                self.save_config();
                self.notify(format!("Audio: {label}"));
            }
            Action::Subtitles => {
                self.config.player.subtitles = self.config.player.subtitles.next();
                let label = self.config.player.subtitles.label();
                self.save_config();
                self.notify(format!("Subtitles: {label}"));
            }
            Action::PlayerMode => {
                self.config.player.mode = self.config.player.mode.next();
                let label = match self.config.player.mode {
                    PlayerMode::Window => "Watching in a window",
                    PlayerMode::Terminal => "Watching in the terminal",
                    PlayerMode::Browser => "Watching in a browser",
                };
                self.save_config();
                self.notify(label);
            }
            Action::Back => {
                self.screen = self.came_from;
                self.refresh_home();
            }
            _ => {}
        }
    }

    /// Typing an episode number jumps to it; digits typed quickly add up.
    fn jump_to_digit(&mut self, digit: char) {
        let now = std::time::Instant::now();
        let typed = match self.typed.take() {
            Some((text, at)) if now.duration_since(at).as_millis() < 900 => {
                format!("{text}{digit}")
            }
            _ => digit.to_string(),
        };
        if let (Some(show), Ok(number)) = (self.show.as_mut(), typed.parse::<u32>()) {
            if let Some(index) = show.ready().iter().position(|e| e.number == number) {
                show.cursor = index;
            }
        }
        self.typed = Some((typed, now));
    }

    fn on_settings(&mut self, action: Action) {
        let count = super::settings::items(self).len();
        match action {
            Action::Up => self.settings_cursor = self.settings_cursor.saturating_sub(1),
            Action::Down => {
                self.settings_cursor = (self.settings_cursor + 1).min(count.saturating_sub(1))
            }
            Action::Open => super::settings::change(self, self.settings_cursor),
            Action::Back => {
                self.screen = if self.came_from == Screen::Settings {
                    Screen::Home
                } else {
                    self.came_from
                };
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_and_vim_keys_move_and_nothing_is_bound_twice() {
        assert_eq!(action(Screen::Home, Char('j')), Some(Action::Down));
        assert_eq!(action(Screen::Show, Left), Some(Action::Left));
        assert_eq!(action(Screen::Show, Char('s')), Some(Action::Sources));
        for screen in [Screen::Home, Screen::Search, Screen::Show, Screen::Settings] {
            let (own, global) = bindings(screen);
            let mut seen = Vec::new();
            for binding in own {
                for key in binding.keys {
                    assert!(!seen.contains(key), "{key:?} twice on {screen:?}");
                    seen.push(*key);
                }
            }
            // A screen's own key wins over a global one, so that is allowed.
            assert!(!global.is_empty());
        }
    }
}
