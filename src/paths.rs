//! Where files live. The three locations predate one another and stay where
//! they are so existing settings, history and caches carry over.

use std::path::PathBuf;

use directories::ProjectDirs;

pub fn config_file() -> Option<PathBuf> {
    ProjectDirs::from("com", "silent9669", "ani-tui")
        .map(|dirs| dirs.config_dir().join("config.toml"))
}

pub fn database_file() -> Option<PathBuf> {
    ProjectDirs::from("com", "ani-tui", "ani-tui").map(|dirs| dirs.data_dir().join("history.db"))
}

/// A directory only this user writes to, created on first use.
pub fn cache_dir() -> PathBuf {
    let directory = ProjectDirs::from("", "", "ani-tui")
        .map(|dirs| dirs.cache_dir().to_path_buf())
        .unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&directory);
    directory
}
