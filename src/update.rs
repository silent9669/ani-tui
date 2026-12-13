//! New releases on GitHub, and installing them over this binary.

use anyhow::{Context, Result};
use semver::Version;
use std::time::Duration;

const OWNER: &str = "silent9669";
const REPO: &str = "ani-tui";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Install {
    Homebrew,
    Scoop,
    Binary,
}

impl Install {
    pub fn detect() -> Self {
        let Ok(exe) = std::env::current_exe() else {
            return Self::Binary;
        };
        let path = exe.display().to_string().replace('\\', "/").to_lowercase();
        let brew = std::env::var("HOMEBREW_PREFIX")
            .ok()
            .map(|p| p.to_lowercase());
        if path.contains("/cellar/")
            || path.contains("/homebrew/")
            || path.contains("linuxbrew")
            || brew.is_some_and(|p| path.starts_with(&p))
        {
            Self::Homebrew
        } else if path.contains("/scoop/") {
            Self::Scoop
        } else {
            Self::Binary
        }
    }

    /// What to run instead of updating in place.
    pub fn command(self) -> Option<&'static str> {
        match self {
            Self::Homebrew => Some("brew upgrade ani-tui"),
            Self::Scoop => Some("scoop update ani-tui"),
            Self::Binary => None,
        }
    }
}

/// The newer version on GitHub, if there is one.
pub async fn check() -> Result<Option<String>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .user_agent(concat!("ani-tui/", env!("CARGO_PKG_VERSION")))
        .build()?;
    let release: serde_json::Value = client
        .get(format!(
            "https://api.github.com/repos/{OWNER}/{REPO}/releases/latest"
        ))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let latest = release["tag_name"]
        .as_str()
        .unwrap_or_default()
        .trim_start_matches('v');
    Ok(newer(latest, VERSION).then(|| latest.to_string()))
}

fn newer(latest: &str, current: &str) -> bool {
    matches!((Version::parse(latest), Version::parse(current)), (Ok(latest), Ok(current)) if latest > current)
}

/// Downloads the latest release over this binary. Blocks.
pub fn install(progress: bool) -> Result<String> {
    if let Some(command) = Install::detect().command() {
        anyhow::bail!("This copy is managed by a package manager. Run: {command}");
    }
    let status = self_update::backends::github::Update::configure()
        .repo_owner(OWNER)
        .repo_name(REPO)
        .bin_name("ani-tui")
        .target(asset_name())
        .bin_path_in_archive(if cfg!(windows) {
            "ani-tui.exe"
        } else {
            "ani-tui"
        })
        .show_download_progress(progress)
        .no_confirm(true)
        .current_version(VERSION)
        .build()
        .context("Could not prepare the update")?
        .update()
        .context("The update failed")?;
    Ok(status.version().to_string())
}

/// The part of the release file name that says which build it is.
fn asset_name() -> &'static str {
    if cfg!(windows) {
        "windows-x86_64"
    } else if cfg!(all(target_os = "linux", target_arch = "x86")) {
        "linux-i686"
    } else if cfg!(target_os = "linux") {
        "linux-x86_64"
    } else {
        self_update::get_target()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(newer("5.0.1", "5.0.0"));
        assert!(!newer("5.0.0", "5.0.0"));
        assert!(!newer("garbage", "5.0.0"));
    }
}
