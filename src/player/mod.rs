//! Starting mpv (or IINA) and following playback.
//!
//! Two ways to watch: `open_window` gives the player its own window, and
//! `video::play` draws it inside this terminal.

pub mod ipc;
pub mod video;
pub mod web;

use crate::config::{Audio, PlayerConfig, Quality, SubtitleLanguage};
use crate::providers::StreamInfo;
use crate::skip::SkipTime;
use anyhow::{Context, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Everything needed to play one episode.
#[derive(Clone)]
pub struct PlayRequest {
    pub stream: StreamInfo,
    pub settings: PlayerConfig,
    pub title: String,
    pub start_time: Option<u64>,
    pub skip_times: Vec<SkipTime>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlayerEvent {
    Progress { position: f64, duration: f64 },
    Closed { finished: bool },
}

pub fn log_path() -> PathBuf {
    crate::paths::cache_dir().join("mpv.log")
}

/// The player to run: `ANI_TUI_PLAYER`, then the configured command, then
/// the usual install locations. IINA cannot draw inside a terminal.
pub fn resolve(configured: Option<&str>, in_terminal: bool) -> Result<String> {
    let env_override = std::env::var("ANI_TUI_PLAYER").ok();
    resolve_with(
        env_override.as_deref(),
        configured,
        in_terminal,
        &candidates(),
        exists,
    )
}

fn resolve_with(
    env_override: Option<&str>,
    configured: Option<&str>,
    in_terminal: bool,
    candidates: &[String],
    mut is_usable: impl FnMut(&str) -> bool,
) -> Result<String> {
    for (source, raw) in [
        ("ANI_TUI_PLAYER", env_override),
        ("configured player command", configured),
    ] {
        let Some(command) = raw.map(str::trim).filter(|command| !command.is_empty()) else {
            continue;
        };
        if in_terminal && is_iina(command) {
            continue;
        }
        if is_usable(command) {
            return Ok(command.to_string());
        }
        tracing::warn!("Ignoring unusable {source}: {command:?}");
    }

    candidates
        .iter()
        .filter(|candidate| !(in_terminal && is_iina(candidate)))
        .find(|candidate| is_usable(candidate))
        .cloned()
        .context(if cfg!(windows) {
            "mpv was not found. Install it with `winget install shinchiro.mpv`, or set ANI_TUI_PLAYER to the full path of mpv.exe."
        } else {
            "mpv was not found. Install mpv, or set ANI_TUI_PLAYER to its path."
        })
}

fn candidates() -> Vec<String> {
    let mut list = vec!["mpv".to_string()];
    if cfg!(windows) {
        list.push("mpv.exe".into());
        let beside = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("mpv.exe")));
        let portable = std::env::var_os("LOCALAPPDATA")
            .map(|dir| PathBuf::from(dir).join(r"ani-tui\tools\mpv\mpv.exe"));
        let program_files = std::env::var_os("ProgramFiles")
            .map(|dir| PathBuf::from(dir).join(r"MPV Player\mpv.exe"));
        let program_files_x86 = std::env::var_os("ProgramFiles(x86)")
            .map(|dir| PathBuf::from(dir).join(r"MPV Player\mpv.exe"));
        let winget_link = std::env::var_os("LOCALAPPDATA")
            .map(|dir| PathBuf::from(dir).join(r"Microsoft\WinGet\Links\mpv.exe"));
        let scoop = std::env::var_os("USERPROFILE")
            .map(|dir| PathBuf::from(dir).join(r"scoop\apps\mpv\current\mpv.exe"));
        list.extend(
            [
                beside,
                portable,
                program_files,
                program_files_x86,
                winget_link,
                scoop,
            ]
            .into_iter()
            .flatten()
            .map(|path| path.display().to_string()),
        );
    }
    if cfg!(target_os = "macos") {
        list.extend(
            [
                "/opt/homebrew/bin/mpv",
                "/usr/local/bin/mpv",
                "/Applications/mpv.app/Contents/MacOS/mpv",
                "/Applications/IINA.app/Contents/MacOS/iina-cli",
            ]
            .map(String::from),
        );
    }
    if cfg!(target_os = "linux") {
        list.extend(
            [
                "/usr/bin/mpv",
                "/snap/bin/mpv",
                "/var/lib/flatpak/exports/bin/io.mpv.Mpv",
            ]
            .map(String::from),
        );
    }
    list
}

fn exists(command: &str) -> bool {
    // iina-cli has no --version, so an installed app is enough.
    if is_iina(command) {
        return Path::new(command).is_file();
    }
    Command::new(command)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub fn is_iina(command: &str) -> bool {
    Path::new(command)
        .file_name()
        .is_some_and(|name| name.to_string_lossy().to_lowercase().starts_with("iina"))
}

/// What the installed mpv is and which video outputs it was built with.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MpvInfo {
    pub program: String,
    pub version: String,
    pub outputs: Vec<String>,
}

impl MpvInfo {
    pub fn detect(configured: Option<&str>) -> Option<Self> {
        let program = resolve(configured, true).ok()?;
        let output = |args: &[&str]| {
            Command::new(&program)
                .args(args)
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()
                .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        };
        let version = output(&["--version"])?
            .split_whitespace()
            .nth(1)
            .unwrap_or_default()
            .to_string();
        let outputs = parse_outputs(&output(&["--vo=help"]).unwrap_or_default());
        Some(Self {
            program,
            version,
            outputs,
        })
    }

    /// Whether frames can be taken from mpv and drawn by ani-tui.
    pub fn draws_frames(&self) -> bool {
        self.outputs.iter().any(|output| output == "kitty")
    }
}

fn parse_outputs(help: &str) -> Vec<String> {
    help.lines()
        .filter_map(|line| {
            let line = line.strip_prefix("  ")?;
            line.split_whitespace().next().map(str::to_string)
        })
        .collect()
}

/// Stream and subtitle addresses come from scraped pages: web addresses and
/// the playlists this app writes itself are allowed, nothing mpv would read
/// from elsewhere on disk or treat as an option.
pub fn is_safe_media(address: &str) -> bool {
    if address.starts_with("https://") || address.starts_with("http://") {
        return true;
    }
    let path = Path::new(address);
    path.is_absolute()
        && path.starts_with(crate::paths::cache_dir())
        && !path
            .components()
            .any(|part| part == std::path::Component::ParentDir)
}

/// The mpv command for a request, before the way it is shown is chosen.
fn command(program: &str, request: &PlayRequest, ipc_path: &str) -> Result<Command> {
    let stream = &request.stream;
    anyhow::ensure!(
        is_safe_media(&stream.video_url),
        "Refusing to play an unsupported stream address"
    );
    let mut cmd = Command::new(program);
    cmd.arg(&stream.video_url);
    // A locally rewritten playlist still loads its segments over HTTPS.
    if Path::new(&stream.video_url).is_file() {
        cmd.arg("--demuxer-lavf-o-append=protocol_whitelist=file,https,tls,tcp,crypto,data");
    }
    if let Some(start) = request.start_time {
        cmd.arg(format!("--start={start}"));
    }
    cmd.arg(format!("--input-ipc-server={ipc_path}"));
    for (key, value) in &stream.headers {
        match key.to_lowercase().as_str() {
            "referer" => cmd.arg(format!("--referrer={value}")),
            "user-agent" => cmd.arg(format!("--user-agent={value}")),
            // One at a time, so a comma in a value cannot start another header.
            _ => cmd.arg(format!("--http-header-fields-append={key}: {value}")),
        };
    }
    let wanted = match request.settings.subtitles {
        SubtitleLanguage::English => "en",
        SubtitleLanguage::Vietnamese => "vi",
    };
    let mut subtitles = stream.subtitles.clone();
    // mpv selects the first subtitle file it is given.
    subtitles.sort_by_key(|subtitle| !subtitle.language.to_lowercase().starts_with(wanted));
    for subtitle in subtitles.iter().filter(|s| is_safe_media(&s.url)) {
        cmd.arg(format!("--sub-file={}", subtitle.url));
    }
    cmd.arg(format!("--force-media-title={}", request.title));
    cmd.arg(match request.settings.audio {
        Audio::Japanese => "--alang=ja,jpn",
        Audio::English => "--alang=en,eng,ja,jpn",
        Audio::Vietnamese => "--alang=vi,vie,ja,jpn",
    });
    cmd.arg(match request.settings.subtitles {
        SubtitleLanguage::English => "--slang=en,eng",
        SubtitleLanguage::Vietnamese => "--slang=vi,vie,en,eng",
    });
    cmd.arg(match request.settings.quality {
        Quality::Best => "--hls-bitrate=max",
        Quality::Low => "--hls-bitrate=min",
    });
    cmd.args(NETWORK);
    cmd.args(["--keep-open=no", "--msg-level=all=v", "--msg-time"]);
    cmd.arg(format!("--log-file={}", log_path().display()));
    Ok(cmd)
}

/// Read far ahead, retry what fails, and wait instead of skipping: a
/// segment that fails is otherwise dropped, and its frames with it.
const NETWORK: &[&str] = &[
    "--cache=yes",
    "--cache-secs=300",
    "--demuxer-max-bytes=256MiB",
    "--demuxer-max-back-bytes=64MiB",
    "--demuxer-readahead-secs=60",
    "--cache-pause-initial=yes",
    "--cache-pause-wait=3",
    "--network-timeout=30",
    "--demuxer-lavf-o-append=seg_max_retry=10",
    "--demuxer-lavf-o-append=reconnect=1",
    "--demuxer-lavf-o-append=reconnect_on_network_error=1",
    "--demuxer-lavf-o-append=reconnect_streamed=1",
    "--demuxer-lavf-o-append=reconnect_delay_max=5",
    "--tls-verify=no",
];

/// IINA takes mpv options with an `--mpv-` prefix.
fn for_iina(mpv: &Command) -> Command {
    let mut cmd = Command::new(mpv.get_program());
    cmd.arg("--no-stdin").arg("--keep-running");
    for arg in mpv.get_args() {
        match arg.to_str().and_then(|arg| arg.strip_prefix("--")) {
            Some(option) => cmd.arg(format!("--mpv-{option}")),
            None => cmd.arg(arg),
        };
    }
    cmd
}

/// Opens the player in its own window and returns once it is running.
/// `on_event` is called from a background thread until it closes.
pub fn open_window(
    request: &PlayRequest,
    on_event: impl Fn(PlayerEvent) + Send + 'static,
) -> Result<()> {
    let program = resolve(request.settings.command.as_deref(), false)?;
    let ipc_path = ipc::new_path();
    let mut cmd = command(&program, request, &ipc_path)?;
    cmd.arg("--force-window=immediate");
    if is_iina(&program) {
        cmd = for_iina(&cmd);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS);
    }
    let mut child = cmd.spawn().context("Could not start the video player")?;
    std::thread::sleep(Duration::from_millis(1200));
    if let Some(status) = child.try_wait()? {
        anyhow::bail!("The player closed before playing ({status}). Press L for its log.");
    }
    let ranges = request.skip_times.clone();
    std::thread::spawn(move || {
        follow(&ipc_path, &ranges, &[], &on_event, |_| {});
        let _ = child.wait();
        ipc::cleanup(&ipc_path);
    });
    Ok(())
}

/// What a player reports while it plays, and what it should be told.
pub struct Tracker {
    ranges: Vec<SkipTime>,
    skipped: Vec<bool>,
    pub position: f64,
    pub duration: f64,
    reported: f64,
    skipped_to_end: bool,
    reached_end: bool,
}

pub enum Step {
    Continue,
    Report(PlayerEvent),
    Seek(f64),
    Stop,
}

impl Tracker {
    pub fn new(ranges: &[SkipTime]) -> Self {
        Self {
            ranges: ranges.to_vec(),
            skipped: vec![false; ranges.len()],
            position: 0.0,
            duration: 0.0,
            reported: f64::NEG_INFINITY,
            skipped_to_end: false,
            reached_end: false,
        }
    }

    pub fn on(&mut self, event: &Value) -> Step {
        match event["event"].as_str() {
            // IINA keeps running after the video ends, so stop here.
            Some("end-file") if event["reason"] != "redirect" => {
                self.reached_end = event["reason"] == "eof";
                return Step::Stop;
            }
            Some("shutdown") => return Step::Stop,
            Some("property-change") => {}
            _ => return Step::Continue,
        }
        let Some(value) = event["data"].as_f64() else {
            return Step::Continue;
        };
        match event["name"].as_str() {
            Some("duration") => self.duration = value,
            Some("time-pos") => {
                self.position = value;
                for (index, range) in self.ranges.iter().enumerate() {
                    if self.skipped[index]
                        || value < range.start_time - 0.3
                        || value >= range.end_time
                    {
                        continue;
                    }
                    self.skipped[index] = true;
                    self.skipped_to_end |=
                        self.duration > 0.0 && range.end_time >= self.duration - 5.0;
                    return Step::Seek(range.end_time + 0.3);
                }
                if (value - self.reported).abs() >= 5.0 {
                    self.reported = value;
                    return Step::Report(self.progress());
                }
            }
            _ => {}
        }
        Step::Continue
    }

    fn progress(&self) -> PlayerEvent {
        PlayerEvent::Progress {
            position: self.position,
            duration: self.duration,
        }
    }

    /// Whether the episode was watched to the end. A dropped connection can
    /// also say "eof", so how far it got counts too.
    pub fn finished(&self) -> bool {
        self.reached_end
            && self.duration > 0.0
            && (self.skipped_to_end || self.position >= self.duration * 0.9)
    }
}

/// Follows a player until it stops, skipping intros and reporting progress.
/// Always ends with `Closed`, even when it never connects.
pub fn follow(
    ipc_path: &str,
    ranges: &[SkipTime],
    extra: &[&str],
    on_event: &impl Fn(PlayerEvent),
    mut on_other: impl FnMut(&Value),
) -> Tracker {
    let mut tracker = Tracker::new(ranges);
    let mut properties = vec!["time-pos", "duration"];
    properties.extend_from_slice(extra);
    let Some(events) = ipc::Events::connect(ipc_path, &properties, Duration::from_secs(15)) else {
        tracing::warn!("Could not connect to the player; progress is not tracked");
        on_event(PlayerEvent::Closed { finished: false });
        return tracker;
    };
    for event in events {
        match tracker.on(&event) {
            Step::Continue => on_other(&event),
            Step::Report(progress) => {
                on_other(&event);
                on_event(progress);
            }
            Step::Seek(to) => {
                on_other(&event);
                ipc::send(ipc_path, serde_json::json!(["seek", to, "absolute"]));
            }
            Step::Stop => break,
        }
    }
    if tracker.duration > 0.0 {
        on_event(tracker.progress());
    }
    on_event(PlayerEvent::Closed {
        finished: tracker.finished(),
    });
    tracker
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn change(name: &str, value: f64) -> Value {
        json!({"event": "property-change", "name": name, "data": value})
    }

    #[test]
    fn skips_the_intro_once_and_knows_the_end() {
        let intro = SkipTime {
            skip_type: "op".into(),
            start_time: 5.0,
            end_time: 30.0,
        };
        let mut tracker = Tracker::new(&[intro]);
        assert!(matches!(
            tracker.on(&change("duration", 100.0)),
            Step::Continue
        ));
        assert!(
            matches!(tracker.on(&change("time-pos", 6.0)), Step::Seek(to) if (to - 30.3).abs() < 1e-9)
        );
        assert!(matches!(
            tracker.on(&change("time-pos", 6.5)),
            Step::Report(_)
        ));
        tracker.on(&change("time-pos", 95.0));
        assert!(matches!(
            tracker.on(&json!({"event": "end-file", "reason": "eof"})),
            Step::Stop
        ));
        assert!(tracker.finished());
    }

    #[test]
    fn stopping_early_is_not_finishing() {
        let mut tracker = Tracker::new(&[]);
        tracker.on(&change("duration", 100.0));
        tracker.on(&change("time-pos", 40.0));
        tracker.on(&json!({"event": "end-file", "reason": "quit"}));
        assert!(!tracker.finished());
    }

    #[test]
    fn reads_video_outputs_from_mpv() {
        let help = "Available video outputs:\n  gpu   Shader\n  tct   true-color terminals\n  kitty Kitty protocol\n";
        assert_eq!(parse_outputs(help), ["gpu", "tct", "kitty"]);
    }

    #[test]
    fn refuses_local_and_option_like_addresses() {
        assert!(is_safe_media("https://cdn.example/sub.vtt"));
        for address in [
            "",
            "/etc/passwd",
            "file:///etc/passwd",
            "--script=x.lua",
            "edl://x",
        ] {
            assert!(!is_safe_media(address), "{address}");
        }
        let inside = crate::paths::cache_dir().join("vsmov-x.m3u8");
        assert!(is_safe_media(&inside.display().to_string()));
        let escape = crate::paths::cache_dir().join("..").join("x.m3u8");
        assert!(!is_safe_media(&escape.display().to_string()));
    }

    #[test]
    fn the_command_carries_headers_subtitles_and_network_retries() {
        let request = PlayRequest {
            stream: StreamInfo {
                video_url: "https://cdn.example/master.m3u8".into(),
                subtitles: vec![
                    crate::providers::Subtitle {
                        language: "Vietnamese".into(),
                        url: "https://s/vi.vtt".into(),
                    },
                    crate::providers::Subtitle {
                        language: "English".into(),
                        url: "https://s/en.vtt".into(),
                    },
                    crate::providers::Subtitle {
                        language: "English".into(),
                        url: "/etc/passwd".into(),
                    },
                ],
                headers: [
                    ("Referer".to_string(), "https://site/".to_string()),
                    ("Origin".to_string(), "https://site".to_string()),
                ]
                .into(),
            },
            settings: PlayerConfig::default(),
            title: "Show - Episode 1".into(),
            start_time: Some(42),
            skip_times: Vec::new(),
        };
        let args: Vec<String> = command("mpv", &request, "/tmp/x.sock")
            .unwrap()
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args[0], "https://cdn.example/master.m3u8");
        for wanted in [
            "--start=42",
            "--referrer=https://site/",
            "--http-header-fields-append=Origin: https://site",
            "--input-ipc-server=/tmp/x.sock",
            "--demuxer-lavf-o-append=seg_max_retry=10",
        ] {
            assert!(
                args.iter().any(|arg| arg == wanted),
                "{wanted} missing from {args:?}"
            );
        }
        let subs: Vec<_> = args
            .iter()
            .filter(|arg| arg.starts_with("--sub-file="))
            .collect();
        assert_eq!(
            subs,
            ["--sub-file=https://s/en.vtt", "--sub-file=https://s/vi.vtt"]
        );
    }

    #[test]
    fn iina_receives_prefixed_mpv_options() {
        let mut mpv = Command::new("/Applications/IINA.app/Contents/MacOS/iina-cli");
        mpv.arg("https://cdn.example/a.m3u8").arg("--start=5");
        let args: Vec<_> = for_iina(&mpv)
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            [
                "--no-stdin",
                "--keep-running",
                "https://cdn.example/a.m3u8",
                "--mpv-start=5"
            ]
        );
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    #[test]
    fn env_override_wins_unless_it_cannot_draw_here() {
        assert!(is_iina("/Applications/IINA.app/Contents/MacOS/iina-cli"));
        assert!(!is_iina("/usr/bin/mpv"));

        let candidates = strings(&["/usr/bin/mpv"]);
        let resolved = resolve_with(
            Some("  /custom/mpv  "),
            Some("/configured/mpv"),
            false,
            &candidates,
            |_| true,
        )
        .unwrap();
        assert_eq!(resolved, "/custom/mpv");
    }

    #[test]
    fn corrupted_env_override_falls_back_to_configured_then_candidates() {
        let winget_output =
            "Found an existing package already installed.\nTrying to upgrade the installed package...";
        let candidates = strings(&["mpv", r"C:\Program Files\MPV Player\mpv.exe"]);

        let resolved = resolve_with(
            Some(winget_output),
            Some(r"D:\tools\mpv.exe"),
            false,
            &candidates,
            |cmd| cmd == r"D:\tools\mpv.exe" || cmd == r"C:\Program Files\MPV Player\mpv.exe",
        )
        .unwrap();
        assert_eq!(resolved, r"D:\tools\mpv.exe");

        let resolved = resolve_with(
            Some(winget_output),
            Some(r"D:\missing\mpv.exe"),
            true,
            &candidates,
            |cmd| cmd == r"C:\Program Files\MPV Player\mpv.exe",
        )
        .unwrap();
        assert_eq!(resolved, r"C:\Program Files\MPV Player\mpv.exe");

        let err = resolve_with(Some(winget_output), None, true, &candidates, |_| false);
        assert!(err.is_err());
    }

    #[test]
    fn iina_override_is_skipped_in_terminal_mode() {
        let iina = "/Applications/IINA.app/Contents/MacOS/iina-cli";
        let mpv = "/opt/homebrew/bin/mpv";
        let candidates = strings(&[iina, mpv]);

        let terminal_player =
            resolve_with(Some(iina), None, true, &candidates, |cmd| cmd != iina).unwrap();
        assert_eq!(terminal_player, mpv);

        let terminal_even_if_usable = resolve_with(Some(iina), None, true, &candidates, |cmd| {
            assert_ne!(cmd, iina, "IINA should be skipped before probing");
            cmd == mpv
        })
        .unwrap();
        assert_eq!(terminal_even_if_usable, mpv);

        let window_player = resolve_with(Some(iina), None, false, &candidates, |_| true).unwrap();
        assert_eq!(window_player, iina);
    }

    #[cfg(windows)]
    #[test]
    fn windows_candidates_include_standard_install_paths() {
        let list = candidates();
        for (var, suffix) in [
            ("ProgramFiles", r"MPV Player\mpv.exe"),
            ("ProgramFiles(x86)", r"MPV Player\mpv.exe"),
            ("LOCALAPPDATA", r"Microsoft\WinGet\Links\mpv.exe"),
            ("USERPROFILE", r"scoop\apps\mpv\current\mpv.exe"),
        ] {
            if let Some(base) = std::env::var_os(var) {
                let expected = PathBuf::from(base).join(suffix).display().to_string();
                assert!(list.contains(&expected), "missing {expected} in {list:?}");
            }
        }
    }
}
