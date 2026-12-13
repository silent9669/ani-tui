use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Config {
    #[serde(default)]
    pub sources: SourcesConfig,
    #[serde(default)]
    pub player: PlayerConfig,
    #[serde(default)]
    pub ui: UiConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SourcesConfig {
    pub miruro: bool,
    pub hianime: bool,
    pub anizone: bool,
    pub animegg: bool,
    pub moviebox: bool,
    pub kkphim: bool,
    pub vsmov: bool,
}

impl Default for SourcesConfig {
    fn default() -> Self {
        Self {
            miruro: true,
            hianime: true,
            anizone: true,
            animegg: true,
            moviebox: true,
            kkphim: true,
            vsmov: true,
        }
    }
}

impl SourcesConfig {
    pub fn entries(&mut self) -> [(&'static str, &mut bool); 7] {
        [
            ("Miruro", &mut self.miruro),
            ("HiAnime", &mut self.hianime),
            ("AniZone", &mut self.anizone),
            ("AnimeGG", &mut self.animegg),
            ("MovieBox", &mut self.moviebox),
            ("KKPhim", &mut self.kkphim),
            ("VSMov", &mut self.vsmov),
        ]
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum PlayerMode {
    /// A separate mpv (or IINA) window.
    #[default]
    Window,
    /// Video drawn inside this terminal.
    Terminal,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase", from = "String")]
pub enum Quality {
    #[default]
    Best,
    Low,
}

/// Older example files suggested values such as "1080p", which must not stop
/// the app from starting.
impl From<String> for Quality {
    fn from(value: String) -> Self {
        if value == "low" {
            Self::Low
        } else {
            Self::Best
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
pub enum Audio {
    #[default]
    #[serde(rename = "ja")]
    Japanese,
    #[serde(rename = "en")]
    English,
    #[serde(rename = "vi")]
    Vietnamese,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
pub enum SubtitleLanguage {
    #[default]
    #[serde(rename = "en")]
    English,
    #[serde(rename = "vi")]
    Vietnamese,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PlayerConfig {
    pub mode: PlayerMode,
    /// Player executable, e.g. "mpv" or "/Applications/IINA.app/Contents/MacOS/iina-cli".
    pub command: Option<String>,
    /// mpv `--vo` for playing inside the terminal, chosen during setup.
    pub terminal_video: Option<String>,
    pub quality: Quality,
    pub audio: Audio,
    pub subtitles: SubtitleLanguage,
    pub autoplay_next: bool,
    pub skip_intro: bool,
}

impl Default for PlayerConfig {
    fn default() -> Self {
        Self {
            mode: PlayerMode::default(),
            command: None,
            terminal_video: None,
            quality: Quality::default(),
            audio: Audio::default(),
            subtitles: SubtitleLanguage::default(),
            autoplay_next: true,
            skip_intro: true,
        }
    }
}

/// How posters are drawn.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Posters {
    /// Whatever the terminal reports, checked at each start.
    #[default]
    Auto,
    Kitty,
    Sixel,
    Iterm2,
    /// Coloured half blocks.
    Blocks,
    /// Text art.
    Ascii,
    /// Text only.
    Off,
}

/// Which characters the interface draws with.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum SymbolSet {
    #[default]
    Unicode,
    /// Icons from a Nerd Font.
    Nerd,
    Ascii,
}

/// Where lists, posters and episodes go.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum LayoutStyle {
    /// Lists with the poster beside them.
    #[default]
    Split,
    /// A large poster on the left.
    Poster,
    /// Poster and details on top, episodes across the full width below.
    Wide,
    /// Everything in one column, for narrow terminals.
    Stacked,
    /// Text only panes, the most room for lists and episodes.
    Compact,
}

impl LayoutStyle {
    pub const ALL: [Self; 5] = [
        Self::Split,
        Self::Poster,
        Self::Wide,
        Self::Stacked,
        Self::Compact,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Split => "Split",
            Self::Poster => "Poster",
            Self::Wide => "Wide",
            Self::Stacked => "Stacked",
            Self::Compact => "Compact",
        }
    }

    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }
}

/// The colour of the interface. `accent` overrides the hue when set.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreset {
    /// The Netflix red the interface started with.
    #[default]
    Crimson,
    /// Cool blue, easier on the eyes in a dark room.
    Ocean,
    /// Green, for terminals on a light background.
    Forest,
    /// Amber, for low-contrast displays.
    Amber,
    /// Greys only, for monochrome or colour-blind terminals.
    Mono,
}

impl ThemePreset {
    pub const ALL: [Self; 5] = [
        Self::Crimson,
        Self::Ocean,
        Self::Forest,
        Self::Amber,
        Self::Mono,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Crimson => "Crimson",
            Self::Ocean => "Ocean",
            Self::Forest => "Forest",
            Self::Amber => "Amber",
            Self::Mono => "Mono",
        }
    }

    /// The accent colour, which `accent` replaces when it is set.
    pub fn accent(self) -> &'static str {
        match self {
            Self::Crimson => "#e50914",
            Self::Ocean => "#2e86de",
            Self::Forest => "#27ae60",
            Self::Amber => "#e67e22",
            Self::Mono => "#9e9e9e",
        }
    }

    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UiConfig {
    /// Older files turn posters off with this; `posters` wins when present.
    pub images: bool,
    /// The colour scheme. `accent` overrides its hue when set.
    pub theme: ThemePreset,
    /// An explicit colour, which wins over the theme when not empty.
    pub accent: String,
    /// False until the terminal setup has been finished or skipped.
    pub setup_done: bool,
    pub posters: Option<Posters>,
    pub symbols: SymbolSet,
    pub layout: LayoutStyle,
    /// Unset means guess from the environment.
    pub truecolor: Option<bool>,
    /// The font had no Braille patterns, so loading uses `|/-\.`
    pub plain_spinner: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            images: true,
            theme: ThemePreset::default(),
            accent: String::new(),
            setup_done: false,
            posters: None,
            symbols: SymbolSet::default(),
            layout: LayoutStyle::default(),
            truecolor: None,
            plain_spinner: false,
        }
    }
}

impl UiConfig {
    pub fn posters(&self) -> Posters {
        self.posters.unwrap_or(if self.images {
            Posters::Auto
        } else {
            Posters::Off
        })
    }
}

impl Config {
    pub fn load() -> Result<Self> {
        Self::load_from(&Self::get_config_path()?)
    }

    pub fn load_from(path: &std::path::Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = std::fs::read_to_string(path).context("Failed to read config file")?;
        toml::from_str(&content).context("Failed to parse config file")
    }

    pub fn save_to(&self, path: &std::path::Path) -> Result<()> {
        let parent = path.parent().context("Invalid config path")?;
        std::fs::create_dir_all(parent).context("Failed to create config directory")?;
        let content = toml::to_string_pretty(self).context("Failed to serialize config")?;
        std::fs::write(path, content).context("Failed to write config file")
    }

    pub fn get_config_path() -> Result<PathBuf> {
        let dirs = ProjectDirs::from("com", "silent9669", "ani-tui")
            .context("Failed to get config directory")?;
        Ok(dirs.config_dir().join("config.toml"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_config_files_still_load() {
        let config: Config = toml::from_str(
            "[sources]\nallanime = true\nkkphim = false\n[theme]\nprimary_color = \"#fff\"\nsecondary_color = \"#000\"\n[player]\ndefault = \"mpv\"\n",
        )
        .unwrap();
        assert!(!config.sources.kkphim);
        assert!(config.sources.miruro);
        assert_eq!(config.player, PlayerConfig::default());
    }

    #[test]
    fn an_old_quality_value_does_not_stop_startup() {
        let config: Config = toml::from_str("[player]\nquality = \"1080p\"\n").unwrap();
        assert_eq!(config.player.quality, Quality::Best);
    }

    #[test]
    fn the_old_images_switch_still_counts() {
        let posters = |text: &str| toml::from_str::<Config>(text).unwrap().ui.posters();
        assert_eq!(posters("[ui]\nimages = false\n"), Posters::Off);
        assert_eq!(posters("[ui]\nimages = true\n"), Posters::Auto);
        assert_eq!(
            posters("[ui]\nimages = false\nposters = \"ascii\"\n"),
            Posters::Ascii
        );
        assert!(!Config::default().ui.setup_done);
    }

    #[test]
    fn a_config_from_before_the_spinner_setting_still_loads() {
        // Files written by 4.1.0 and earlier have no `plain_spinner`.
        let old = "[ui]\nsetup_done = true\nsymbols = \"nerd\"\n";
        let config: Config = toml::from_str(old).expect("old config should load");
        assert!(!config.ui.plain_spinner);
        assert_eq!(config.ui.symbols, SymbolSet::Nerd);
    }

    #[test]
    fn settings_survive_a_round_trip() {
        let mut config = Config::default();
        config.player.mode = PlayerMode::Terminal;
        config.player.audio = Audio::Vietnamese;
        config.player.terminal_video = Some("tct".into());
        config.ui.setup_done = true;
        config.ui.posters = Some(Posters::Blocks);
        config.ui.symbols = SymbolSet::Nerd;
        config.ui.layout = LayoutStyle::Compact;
        config.ui.truecolor = Some(false);
        let text = toml::to_string_pretty(&config).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
    }
}
