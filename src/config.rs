//! Settings, saved as TOML. Files written by older versions still load:
//! renamed values are read under their old names and unknown keys are
//! ignored.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Config {
    #[serde(default)]
    pub sources: Sources,
    #[serde(default)]
    pub player: PlayerConfig,
    #[serde(default)]
    pub ui: UiConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Sources {
    pub miruro: bool,
    pub hianime: bool,
    pub anizone: bool,
    pub animegg: bool,
    pub moviebox: bool,
    pub kkphim: bool,
    pub vsmov: bool,
    pub animehay: bool,
    pub nguonc: bool,
    pub megaplay: bool,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            miruro: true,
            hianime: true,
            anizone: true,
            animegg: true,
            moviebox: true,
            kkphim: true,
            vsmov: true,
            animehay: true,
            nguonc: true,
            megaplay: true,
        }
    }
}

impl Sources {
    pub fn entries(&mut self) -> [(&'static str, &mut bool); 10] {
        [
            ("Miruro", &mut self.miruro),
            ("HiAnime", &mut self.hianime),
            ("AniZone", &mut self.anizone),
            ("AnimeGG", &mut self.animegg),
            ("MovieBox", &mut self.moviebox),
            ("KKPhim", &mut self.kkphim),
            ("VSMov", &mut self.vsmov),
            ("AnimeHay", &mut self.animehay),
            ("NguonC", &mut self.nguonc),
            ("MegaPlay", &mut self.megaplay),
        ]
    }
}

/// Settings that cycle through a fixed list of values.
pub trait Choice: Copy + PartialEq + 'static {
    const ALL: &'static [Self];
    fn label(self) -> &'static str;
    fn next(self) -> Self {
        let at = Self::ALL.iter().position(|v| *v == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }
}

macro_rules! choice {
    ($name:ident { $($variant:ident => $label:literal),+ $(,)? }) => {
        impl Choice for $name {
            const ALL: &'static [Self] = &[$(Self::$variant),+];
            fn label(self) -> &'static str {
                match self { $(Self::$variant => $label),+ }
            }
        }
    };
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum PlayerMode {
    /// A separate mpv (or IINA) window.
    #[default]
    Window,
    /// Video drawn inside this terminal.
    Terminal,
    /// A page in a browser, on a phone or on this computer.
    Browser,
}
choice!(PlayerMode { Window => "Window", Terminal => "Terminal", Browser => "Browser" });

/// How video is drawn inside the terminal.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase", from = "String")]
pub enum TerminalVideo {
    Kitty,
    Sixel,
    Iterm2,
    /// Coloured half blocks: works in any terminal.
    Blocks,
}
choice!(TerminalVideo { Kitty => "Kitty graphics", Sixel => "Sixel", Iterm2 => "iTerm2 images", Blocks => "Text blocks" });

/// Older files say "tct", mpv's name for text output.
impl From<String> for TerminalVideo {
    fn from(value: String) -> Self {
        match value.as_str() {
            "kitty" => Self::Kitty,
            "sixel" => Self::Sixel,
            "iterm2" => Self::Iterm2,
            _ => Self::Blocks,
        }
    }
}

/// The largest picture sent to the terminal. Bigger is sharper and costs
/// frame rate on terminals that draw slowly.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum VideoQuality {
    Smooth,
    #[default]
    Balanced,
    Sharp,
    Native,
}
choice!(VideoQuality { Smooth => "Smooth (640px)", Balanced => "Balanced (960px)", Sharp => "Sharp (1280px)", Native => "Native" });

impl VideoQuality {
    pub fn max_width(self) -> u32 {
        match self {
            Self::Smooth => 640,
            Self::Balanced => 960,
            Self::Sharp => 1280,
            Self::Native => 3840,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase", from = "String")]
pub enum Quality {
    #[default]
    Best,
    Low,
}
choice!(Quality { Best => "Best", Low => "Data saver" });

/// Older example files suggested values such as "1080p".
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
choice!(Audio { Japanese => "Japanese", English => "English dub", Vietnamese => "Vietnamese dub" });

impl Audio {
    pub fn label_short(self) -> &'static str {
        match self {
            Self::Japanese => "JA audio",
            Self::English => "EN dub",
            Self::Vietnamese => "VI dub",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
pub enum SubtitleLanguage {
    #[default]
    #[serde(rename = "en")]
    English,
    #[serde(rename = "vi")]
    Vietnamese,
}
choice!(SubtitleLanguage { English => "English", Vietnamese => "Vietnamese" });

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PlayerConfig {
    pub mode: PlayerMode,
    /// Player executable, e.g. "mpv" or "/Applications/IINA.app/Contents/MacOS/iina-cli".
    pub command: Option<String>,
    /// How video is drawn in the terminal; unset follows the poster style.
    pub terminal_video: Option<TerminalVideo>,
    pub video_quality: VideoQuality,
    /// Compress Kitty frames. Every Kitty-protocol terminal tested reads
    /// them; the setup turns it off if the test picture stays blank.
    pub kitty_compress: bool,
    pub quality: Quality,
    pub audio: Audio,
    pub subtitles: SubtitleLanguage,
    pub autoplay_next: bool,
    pub skip_intro: bool,
    /// Port of the browser player; another is used when it is taken.
    pub web_port: u16,
}

impl Default for PlayerConfig {
    fn default() -> Self {
        Self {
            mode: PlayerMode::default(),
            command: None,
            terminal_video: None,
            video_quality: VideoQuality::default(),
            kitty_compress: true,
            quality: Quality::default(),
            audio: Audio::default(),
            subtitles: SubtitleLanguage::default(),
            autoplay_next: true,
            skip_intro: true,
            web_port: 8789,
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
    /// Text only.
    Off,
    /// Text art, no longer offered; read as blocks.
    Ascii,
}
impl Choice for Posters {
    const ALL: &'static [Self] = &[
        Self::Auto,
        Self::Kitty,
        Self::Sixel,
        Self::Iterm2,
        Self::Blocks,
        Self::Off,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::Kitty => "Kitty graphics",
            Self::Sixel => "Sixel",
            Self::Iterm2 => "iTerm2 images",
            Self::Blocks | Self::Ascii => "Text blocks",
            Self::Off => "Off",
        }
    }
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
choice!(SymbolSet { Unicode => "Unicode", Nerd => "Nerd Font", Ascii => "ASCII" });

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreset {
    #[default]
    Crimson,
    Ocean,
    Forest,
    Amber,
    Violet,
    Mono,
}
choice!(ThemePreset { Crimson => "Crimson", Ocean => "Ocean", Forest => "Forest", Amber => "Amber", Violet => "Violet", Mono => "Mono" });

impl ThemePreset {
    pub fn accent(self) -> &'static str {
        match self {
            Self::Crimson => "#e50914",
            Self::Ocean => "#2e86de",
            Self::Forest => "#27ae60",
            Self::Amber => "#f39c12",
            Self::Violet => "#8e44ad",
            Self::Mono => "#bdbdbd",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UiConfig {
    pub theme: ThemePreset,
    /// An explicit `#rrggbb` that wins over the theme when not empty.
    pub accent: String,
    /// False until the setup has been finished or skipped.
    pub setup_done: bool,
    pub posters: Posters,
    /// Older files turn posters off with this.
    #[serde(skip_serializing)]
    pub images: Option<bool>,
    pub symbols: SymbolSet,
    /// Unset means guess from the environment.
    pub truecolor: Option<bool>,
    /// Paint a dark canvas; off keeps the terminal's own background.
    pub dark_background: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: ThemePreset::default(),
            accent: String::new(),
            setup_done: false,
            posters: Posters::Auto,
            images: None,
            symbols: SymbolSet::default(),
            truecolor: None,
            dark_background: true,
        }
    }
}

impl Config {
    pub fn path() -> Result<PathBuf> {
        crate::paths::config_file().context("No configuration directory on this system")
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path).context("Could not read the settings file")?;
        let mut config: Self =
            toml::from_str(&text).context("The settings file is not valid TOML")?;
        if config.ui.images == Some(false) {
            config.ui.posters = Posters::Off;
        }
        if config.ui.posters == Posters::Ascii {
            config.ui.posters = Posters::Blocks;
        }
        config.ui.images = None;
        Ok(config)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        let parent = path.parent().context("Invalid settings path")?;
        std::fs::create_dir_all(parent).context("Could not create the settings folder")?;
        let text = toml::to_string_pretty(self).context("Could not write the settings")?;
        // Write then rename, so a crash cannot leave half a file.
        let temporary = path.with_extension("toml.tmp");
        std::fs::write(&temporary, text).context("Could not write the settings file")?;
        std::fs::rename(&temporary, path).context("Could not replace the settings file")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> Config {
        let path = std::env::temp_dir().join(format!(
            "ani-tui-config-{}-{}.toml",
            std::process::id(),
            text.len()
        ));
        std::fs::write(&path, text).unwrap();
        let config = Config::load_from(&path).unwrap();
        let _ = std::fs::remove_file(path);
        config
    }

    #[test]
    fn files_from_older_versions_still_load() {
        let config = load(
            "[sources]\nallanime = true\nkkphim = false\n[player]\nquality = \"1080p\"\nterminal_video = \"tct\"\n[ui]\nimages = false\nlayout = \"split\"\nplain_spinner = true\n",
        );
        assert!(!config.sources.kkphim && config.sources.miruro);
        assert_eq!(config.player.quality, Quality::Best);
        assert_eq!(config.player.terminal_video, Some(TerminalVideo::Blocks));
        assert_eq!(config.ui.posters, Posters::Off);
        assert!(!config.ui.setup_done);
    }

    #[test]
    fn settings_survive_a_round_trip() {
        let mut config = Config::default();
        config.player.mode = PlayerMode::Terminal;
        config.player.terminal_video = Some(TerminalVideo::Kitty);
        config.player.video_quality = VideoQuality::Sharp;
        config.ui.posters = Posters::Blocks;
        config.ui.theme = ThemePreset::Violet;
        config.ui.setup_done = true;
        let path =
            std::env::temp_dir().join(format!("ani-tui-roundtrip-{}.toml", std::process::id()));
        config.save_to(&path).unwrap();
        assert_eq!(Config::load_from(&path).unwrap(), config);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn choices_cycle() {
        assert_eq!(VideoQuality::Native.next(), VideoQuality::Smooth);
        assert_eq!(PlayerMode::Window.next(), PlayerMode::Terminal);
        assert_eq!(Audio::Japanese.label(), "Japanese");
    }
}
