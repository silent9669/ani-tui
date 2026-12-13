use crate::config::{Audio, PlayerConfig, PlayerMode, Quality, SubtitleLanguage};
use crate::providers::StreamInfo;
use crate::skip_times::SkipTime;
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// A moving box over a one-pixel grid, at 960x540. The grid is lost when the
/// picture is drawn as text, so a sharp test video means a real graphics
/// output; the movement tells a frozen picture from a live one. It plays for
/// three seconds and quits on its own, then the setup asks what was seen:
/// a clip that waits for a keypress leaves the user stuck in a player they
/// may not know how to leave.
const TEST_PATTERN: &str = "color=c=black:s=960x540:r=30:d=3,\
drawgrid=w=1:h=1:t=1:c=0x808080@0.5,\
drawbox=x='mod(t*180,960)':y='270-40':w=80:h=80:c=0xffb020@1:t=fill";

/// Everything needed to play one episode.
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

#[cfg(unix)]
type Ipc = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Ipc = std::fs::File;

#[cfg(unix)]
fn open_ipc(path: &str) -> std::io::Result<Ipc> {
    Ipc::connect(path)
}

/// A named pipe opens like a file.
#[cfg(windows)]
fn open_ipc(path: &str) -> std::io::Result<Ipc> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
}

/// A directory only this user writes to. In a shared temp directory another
/// account could plant a link where the log is written.
fn private_dir() -> std::path::PathBuf {
    let Some(dirs) = directories::ProjectDirs::from("", "", "ani-tui") else {
        return std::env::temp_dir();
    };
    let _ = std::fs::create_dir_all(dirs.cache_dir());
    dirs.cache_dir().to_path_buf()
}

pub struct Player;

impl Player {
    /// Opens the player in its own window and returns once it has started.
    /// `on_event` keeps being called from a background thread until it closes.
    pub fn open_window(
        request: &PlayRequest,
        on_event: impl Fn(PlayerEvent) + Send + 'static,
    ) -> Result<()> {
        let (mut cmd, ipc_path, log_file) = Self::prepare(request, PlayerMode::Window)?;
        let file = std::fs::File::create(&log_file).context("Failed to open mpv log file")?;
        cmd.stdout(Stdio::from(file.try_clone()?));
        cmd.stderr(Stdio::from(file));
        cmd.stdin(Stdio::null());

        // Detach completely from parent process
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

        let mut child = cmd.spawn().context("Failed to start the video player")?;
        std::thread::sleep(Duration::from_millis(1500));
        if let Some(status) = child.try_wait().context("Failed to check the player")? {
            anyhow::bail!(
                "The player exited before playback started ({status}). Press L for its log."
            );
        }

        let ranges = request.skip_times.clone();
        std::thread::spawn(move || Self::follow(child, &ipc_path, &ranges, on_event));
        Ok(())
    }

    /// Plays inside the current terminal and blocks until the player exits.
    /// The caller must have left the TUI first.
    pub fn play_in_terminal(
        request: &PlayRequest,
        video_output: &str,
        on_event: impl Fn(PlayerEvent) + Send + 'static,
    ) -> Result<()> {
        let (mut cmd, ipc_path, _) = Self::prepare(request, PlayerMode::Terminal)?;
        cmd.arg(format!("--vo={video_output}"));
        cmd.arg("--force-window=no");
        cmd.arg("--msg-level=all=no");
        // No `--term-osd-bar`: redrawing the progress bar over the video cost
        // about 7 ms a frame in testing, close to half the budget at 60 fps.
        // The bar in the status line, which reads from the same IPC, is enough.
        cmd.arg("--osd-level=0");
        Self::smooth_in_terminal(&mut cmd, video_output);
        let child = cmd.spawn().context("Failed to start mpv")?;
        let ranges = request.skip_times.clone();
        let status =
            Self::follow(child, &ipc_path, &ranges, on_event).context("Failed to wait for mpv")?;
        // 4 is mpv's "quit by the user" code.
        anyhow::ensure!(
            status.success() || status.code() == Some(4),
            "mpv could not play this stream ({status}). Press L for its log."
        );
        Ok(())
    }

    /// The settings that keep a picture drawn as terminal text smooth. Every
    /// frame of a terminal video output is a large write through the terminal
    /// itself, which is far slower than a screen, so the mpv manual's advice
    /// for these outputs applies: the fast software-scaling profile, full
    /// threading on the decode, and a network cache with room to absorb a
    /// slow segment. `tct` also draws out of step with anything else mpv
    /// prints, so it runs quiet.
    fn smooth_in_terminal(cmd: &mut Command, video_output: &str) {
        cmd.arg("--profile=sw-fast");
        // 0 means "one thread per core", the mpv default for this option.
        cmd.arg("--vd-lavc-threads=0");
        cmd.arg("--cache-secs=10");
        if video_output == "tct" {
            cmd.arg("--really-quiet");
        }
    }

    /// The mpv video outputs that draw inside a terminal, or `None` without mpv.
    pub fn terminal_outputs(command: Option<&str>) -> Option<Vec<String>> {
        let program = Self::terminal_program(command).ok()?;
        let help = Command::new(program).arg("--vo=help").output().ok()?;
        Some(Self::parse_outputs(&String::from_utf8_lossy(&help.stdout)))
    }

    /// Best first. `tct` is plain coloured text, so every mpv has it.
    fn parse_outputs(help: &str) -> Vec<String> {
        ["kitty", "sixel", "tct"]
            .into_iter()
            .filter(|wanted| {
                help.lines()
                    .any(|line| line.split_whitespace().next() == Some(wanted))
            })
            .map(str::to_string)
            .collect()
    }

    /// Plays a test clip inside the terminal: a moving box over one-pixel
    /// lines, which only a full-resolution output can show. The clip lasts
    /// three seconds and quits itself, so nothing waits on a keypress.
    pub fn test_video(command: Option<&str>, output: &str) -> Result<()> {
        let mut cmd = Command::new(Self::terminal_program(command)?);
        cmd.arg(format!("--vo={output}"))
            .args(["--ao=null", "--force-window=no", "--msg-level=all=no"])
            .arg(format!("av://lavfi:{TEST_PATTERN}"));
        Self::smooth_in_terminal(&mut cmd, output);
        let status = cmd.status().context("Failed to start mpv")?;
        anyhow::ensure!(
            status.success() || status.code() == Some(4),
            "mpv could not play the test video ({status})"
        );
        Ok(())
    }

    /// The mpv to use inside a terminal; IINA cannot draw there.
    fn terminal_program(command: Option<&str>) -> Result<String> {
        let env_player = std::env::var("ANI_TUI_PLAYER").ok();
        let wanted = env_player
            .as_deref()
            .or(command)
            .filter(|command| !Self::is_iina(command));
        let mut candidates = Self::default_player_candidates();
        candidates.retain(|candidate| !Self::is_iina(candidate));
        Self::resolve_player_command_from_candidates(wanted, candidates, Self::command_exists)
    }

    /// Reports playback until the player exits. Always ends with `Closed`, even
    /// when the control socket never connects.
    fn follow(
        mut child: std::process::Child,
        ipc_path: &str,
        ranges: &[SkipTime],
        on_event: impl Fn(PlayerEvent) + Send + 'static,
    ) -> std::io::Result<std::process::ExitStatus> {
        let (ipc_path, ranges) = (ipc_path.to_string(), ranges.to_vec());
        // Connecting is retried for a while, so watch the process separately.
        let monitor = std::thread::spawn(move || {
            if !Self::monitor(&ipc_path, &ranges, &on_event) {
                on_event(PlayerEvent::Closed { finished: false });
            }
        });
        let status = child.wait();
        let _ = monitor.join();
        status
    }

    pub fn log_path() -> std::path::PathBuf {
        private_dir().join("mpv.log")
    }

    fn prepare(
        request: &PlayRequest,
        mode: PlayerMode,
    ) -> Result<(Command, String, std::path::PathBuf)> {
        let stream = &request.stream;
        anyhow::ensure!(
            Self::is_safe_media(&stream.video_url),
            "Refusing to play an unsupported stream address"
        );
        // IINA cannot draw into a terminal, so terminal mode always uses mpv.
        let configured = request
            .settings
            .command
            .as_deref()
            .filter(|command| mode == PlayerMode::Window || !Self::is_iina(command));
        let env_player = std::env::var("ANI_TUI_PLAYER").ok();
        let mut candidates = Self::default_player_candidates();
        if mode == PlayerMode::Terminal {
            candidates.retain(|candidate| !Self::is_iina(candidate));
        }
        let program = Self::resolve_player_command_from_candidates(
            env_player.as_deref().or(configured),
            candidates,
            Self::command_exists,
        )?;

        let ipc_path = Self::ipc_path();
        let log_file = Self::log_path();
        let mut subtitles = stream.subtitles.clone();
        let wanted = match request.settings.subtitles {
            SubtitleLanguage::English => "en",
            SubtitleLanguage::Vietnamese => "vi",
        };
        // mpv shows the first subtitle file it is given.
        subtitles.sort_by_key(|subtitle| !subtitle.language.to_lowercase().starts_with(wanted));

        let mut cmd = Self::build_command(
            &program,
            &stream.video_url,
            &subtitles,
            &stream.headers,
            request.start_time,
            Some(&ipc_path),
            (mode == PlayerMode::Window).then_some(log_file.as_path()),
        );
        if mode == PlayerMode::Terminal {
            cmd.arg(format!("--log-file={}", log_file.display()));
        }
        Self::apply_settings(&mut cmd, &request.settings, &request.title);
        if Self::is_iina(&program) {
            cmd = Self::for_iina(&cmd);
        }
        Ok((cmd, ipc_path, log_file))
    }

    fn apply_settings(cmd: &mut Command, settings: &PlayerConfig, title: &str) {
        cmd.arg(format!("--force-media-title={title}"));
        cmd.arg(match settings.audio {
            Audio::Japanese => "--alang=ja,jpn",
            Audio::English => "--alang=en,eng,ja,jpn",
            Audio::Vietnamese => "--alang=vi,vie,ja,jpn",
        });
        cmd.arg(match settings.subtitles {
            SubtitleLanguage::English => "--slang=en,eng",
            SubtitleLanguage::Vietnamese => "--slang=vi,vie,en,eng",
        });
        if settings.quality == Quality::Low {
            cmd.arg("--hls-bitrate=min");
            cmd.arg("--ytdl-format=worst");
        }
    }

    fn is_iina(command: &str) -> bool {
        Path::new(command)
            .file_name()
            .is_some_and(|name| name.to_string_lossy().to_lowercase().starts_with("iina"))
    }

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

    /// Follows playback over mpv's IPC socket (one JSON object per line):
    /// skips intros, reports progress and notices the end.
    /// Returns false, having reported nothing, if it could not connect.
    fn monitor(ipc_path: &str, ranges: &[SkipTime], on_event: &impl Fn(PlayerEvent)) -> bool {
        let mut pipe = None;
        for _ in 0..30 {
            if let Ok(opened) = open_ipc(ipc_path) {
                pipe = Some(opened);
                break;
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        let Some((pipe, mut commands)) =
            pipe.and_then(|pipe| pipe.try_clone().ok().map(|writer| (pipe, writer)))
        else {
            tracing::warn!("Could not connect to the player; progress is not tracked");
            return false;
        };
        let mut send = move |command: serde_json::Value| {
            writeln!(commands, "{}", serde_json::json!({ "command": command })).is_ok()
        };
        if !send(serde_json::json!(["observe_property", 1, "time-pos"]))
            || !send(serde_json::json!(["observe_property", 2, "duration"]))
        {
            return false;
        }

        let (mut position, mut duration, mut reported) = (0.0_f64, 0.0_f64, 0.0_f64);
        let mut skipped = vec![false; ranges.len()];
        let (mut skipped_to_end, mut reached_end) = (false, false);
        for line in BufReader::new(pipe).lines() {
            let Ok(line) = line else { break };
            let Ok(message) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            match message["event"].as_str() {
                // IINA keeps running after the video ends, so stop here.
                Some("end-file") if message["reason"] != "redirect" => {
                    reached_end = message["reason"] == "eof";
                    break;
                }
                Some("property-change") => {}
                Some("shutdown") => break,
                _ => continue,
            }
            let Some(value) = message["data"].as_f64() else {
                continue;
            };
            if message["name"] == "duration" {
                duration = value;
                continue;
            }
            position = value;
            if (position - reported).abs() >= 5.0 {
                reported = position;
                on_event(PlayerEvent::Progress { position, duration });
            }
            for (index, range) in ranges.iter().enumerate() {
                if skipped[index] || position < range.start_time - 0.3 || position >= range.end_time
                {
                    continue;
                }
                skipped[index] = true;
                skipped_to_end |= duration > 0.0 && range.end_time >= duration - 5.0;
                send(serde_json::json!([
                    "seek",
                    range.end_time + 0.3,
                    "absolute"
                ]));
            }
        }

        // A dropped connection can also report "eof", so check how far it got.
        let finished =
            reached_end && duration > 0.0 && (skipped_to_end || position >= duration * 0.9);
        if duration > 0.0 {
            on_event(PlayerEvent::Progress { position, duration });
        }
        on_event(PlayerEvent::Closed { finished });
        #[cfg(unix)]
        {
            let _ = std::fs::remove_file(ipc_path);
        }
        true
    }

    fn ipc_path() -> String {
        static SESSION: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "ani-tui-mpv-{}-{}",
            std::process::id(),
            SESSION.fetch_add(1, Ordering::Relaxed)
        );
        #[cfg(unix)]
        {
            // macOS temp is per user and short enough for a socket path.
            let directory = if cfg!(target_os = "macos") {
                std::env::temp_dir()
            } else {
                private_dir()
            };
            directory.join(format!("{name}.sock")).display().to_string()
        }
        #[cfg(windows)]
        {
            format!(r"\\.\pipe\{name}")
        }
    }

    /// Stream and subtitle addresses come from scraped pages: allow web URLs and
    /// the playlists this app writes itself, nothing that mpv would read locally.
    fn is_safe_media(address: &str) -> bool {
        if address.starts_with("https://") || address.starts_with("http://") {
            return true;
        }
        let path = std::path::Path::new(address);
        directories::ProjectDirs::from("", "", "ani-tui")
            .is_some_and(|dirs| path.starts_with(dirs.cache_dir()))
            && !path
                .components()
                .any(|part| part == std::path::Component::ParentDir)
    }

    fn build_command(
        player_command: &str,
        video_url: &str,
        subtitles: &[crate::providers::Subtitle],
        headers: &HashMap<String, String>,
        start_time: Option<u64>,
        ipc_path: Option<&str>,
        log_file: Option<&std::path::Path>,
    ) -> Command {
        let mut cmd = Command::new(player_command);

        cmd.arg(video_url);
        // A locally rewritten playlist (VSMov) still loads its segments over HTTPS.
        if std::path::Path::new(video_url).is_file() {
            cmd.arg("--demuxer-lavf-o=protocol_whitelist=[file,https,tls,tcp,crypto,data]");
        }

        if let Some(start) = start_time {
            cmd.arg(format!("--start={}", start));
        }

        if let Some(ipc_path) = ipc_path {
            cmd.arg(format!("--input-ipc-server={}", ipc_path));
        }

        for (key, value) in headers {
            match key.to_lowercase().as_str() {
                "referer" => {
                    cmd.arg(format!("--referrer={}", value));
                }
                "user-agent" => {
                    cmd.arg(format!("--user-agent={}", value));
                }
                // Appended one at a time so a comma cannot split into a second header.
                _ => {
                    cmd.arg(format!("--http-header-fields-append={}: {}", key, value));
                }
            }
        }

        for subtitle in subtitles {
            if Self::is_safe_media(&subtitle.url) {
                cmd.arg(format!("--sub-file={}", subtitle.url));
            }
        }

        cmd.arg("--force-window=immediate");
        cmd.arg("--tls-verify=no");
        cmd.arg("--keep-open=no");
        cmd.arg("--msg-level=all=v");
        cmd.arg("--msg-time");
        cmd.arg("--ytdl-format=bestvideo+bestaudio/best");
        cmd.arg("--hls-bitrate=max");

        if let Some(log_file) = log_file {
            cmd.arg(format!("--log-file={}", log_file.display()));
        }

        cmd
    }

    #[cfg(test)]
    fn resolve_player_command_with(
        env_player: Option<&str>,
        command_exists: impl Fn(&str) -> bool,
    ) -> Result<String> {
        Self::resolve_player_command_from_candidates(
            env_player,
            Self::player_candidates_for(None, None),
            command_exists,
        )
    }

    fn resolve_player_command_from_candidates(
        env_player: Option<&str>,
        candidates: Vec<String>,
        command_exists: impl Fn(&str) -> bool,
    ) -> Result<String> {
        if let Some(command) = env_player
            .map(str::trim)
            .filter(|command| !command.is_empty())
        {
            return Ok(command.to_string());
        }
        for command in candidates {
            if command_exists(&command) {
                return Ok(command);
            }
        }

        #[cfg(windows)]
        anyhow::bail!(
            "mpv was not found. Install it with the ani-tui Windows installer, `winget install --id shinchiro.mpv --exact`, or set ANI_TUI_PLAYER to the full mpv.exe path."
        );

        #[cfg(not(windows))]
        anyhow::bail!("mpv was not found. Install mpv or set ANI_TUI_PLAYER to the player path.");
    }

    fn default_player_candidates() -> Vec<String> {
        #[cfg(windows)]
        {
            let current_exe_dir = std::env::current_exe()
                .ok()
                .and_then(|path| path.parent().map(|parent| parent.display().to_string()));
            let local_app_data = std::env::var("LOCALAPPDATA").ok();
            Self::player_candidates_for(current_exe_dir.as_deref(), local_app_data.as_deref())
        }

        #[cfg(not(windows))]
        {
            let mut candidates = Self::player_candidates_for(None, None);
            if cfg!(target_os = "macos") {
                for path in [
                    "/opt/homebrew/bin/mpv",
                    "/usr/local/bin/mpv",
                    "/Applications/IINA.app/Contents/MacOS/iina-cli",
                ] {
                    Self::push_unique_candidate(&mut candidates, path.to_string());
                }
            }
            candidates
        }
    }

    fn player_candidates_for(
        current_exe_dir: Option<&str>,
        local_app_data: Option<&str>,
    ) -> Vec<String> {
        let mut candidates = vec!["mpv".to_string(), "mpv.exe".to_string()];

        if let Some(dir) = current_exe_dir.map(str::trim).filter(|dir| !dir.is_empty()) {
            Self::push_unique_candidate(&mut candidates, Self::join_windows_path(dir, "mpv.exe"));
        }

        if let Some(local_app_data) = local_app_data
            .map(str::trim)
            .filter(|path| !path.is_empty())
        {
            Self::push_unique_candidate(
                &mut candidates,
                Self::join_windows_path(local_app_data, "ani-tui\\tools\\mpv\\mpv.exe"),
            );
        }

        candidates
    }

    fn push_unique_candidate(candidates: &mut Vec<String>, candidate: String) {
        if !candidates.iter().any(|existing| existing == &candidate) {
            candidates.push(candidate);
        }
    }

    fn join_windows_path(base: &str, child: &str) -> String {
        format!(
            "{}\\{}",
            base.trim_end_matches(['\\', '/']),
            child.trim_start_matches(['\\', '/'])
        )
    }

    fn command_exists(command: &str) -> bool {
        // iina-cli has no --version, so an installed app is enough.
        if Self::is_iina(command) {
            return Path::new(command).is_file();
        }
        Command::new(command)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_video_outputs_are_read_from_mpv() {
        let help = "Available video outputs:\n  gpu   Shader\n  tct   true-color terminals\n  kitty Kitty protocol\n";
        assert_eq!(Player::parse_outputs(help), ["kitty", "tct"]);
    }

    #[test]
    fn resolve_player_prefers_env_override() {
        let command = Player::resolve_player_command_with(Some("C:\\tools\\mpv.exe"), |_| false)
            .expect("env override should be accepted");

        assert_eq!(command, "C:\\tools\\mpv.exe");
    }

    #[test]
    fn resolve_player_falls_back_to_mpv_exe() {
        let command = Player::resolve_player_command_with(None, |candidate| candidate == "mpv.exe")
            .expect("mpv.exe fallback should be accepted");

        assert_eq!(command, "mpv.exe");
    }

    #[test]
    fn resolve_player_errors_when_missing() {
        let error = Player::resolve_player_command_with(None, |_| false)
            .expect_err("missing player should error")
            .to_string();

        assert!(error.contains("mpv was not found"));
    }

    #[test]
    fn build_command_allows_https_segments_only_for_local_playlists() {
        let whitelisted = |url: &str| {
            Player::build_command("mpv", url, &[], &HashMap::new(), None, None, None)
                .get_args()
                .any(|arg| arg.to_string_lossy().contains("protocol_whitelist"))
        };

        assert!(whitelisted(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/Cargo.toml"
        )));
        assert!(!whitelisted("https://cdn.example/master.m3u8"));
    }

    #[test]
    fn rejects_local_and_protocol_addresses_from_providers() {
        assert!(Player::is_safe_media("https://cdn.example/sub.vtt"));
        for address in [
            "",
            "/etc/passwd",
            "file:///etc/passwd",
            "--script=x.lua",
            "edl://x",
        ] {
            assert!(!Player::is_safe_media(address), "{address}");
        }
    }

    #[test]
    fn build_command_disables_tls_verification_for_upstream_provider_parity() {
        let cmd = Player::build_command(
            "mpv",
            "https://cdn.example/video.m3u8",
            &[],
            &HashMap::new(),
            None,
            Some("/tmp/ani-tui-mpv.sock"),
            None,
        );
        let args: Vec<_> = cmd
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();

        assert!(args.contains(&"--tls-verify=no".to_string()));
        assert!(args.contains(&"--force-window=immediate".to_string()));
        assert!(args.contains(&"--input-ipc-server=/tmp/ani-tui-mpv.sock".to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn monitor_skips_the_intro_and_reports_the_end() {
        let path = std::env::temp_dir().join(format!("ani-tui-test-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let server = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let mpv = std::thread::spawn(move || {
            let (stream, _) = server.accept().unwrap();
            let mut requests = BufReader::new(stream.try_clone().unwrap()).lines();
            let mut stream = stream;
            requests.next();
            requests.next();
            for line in [
                r#"{"request_id":0,"error":"success"}"#,
                r#"{"event":"property-change","id":2,"name":"duration","data":100.0}"#,
                r#"{"event":"property-change","id":1,"name":"time-pos","data":10.0}"#,
            ] {
                writeln!(stream, "{line}").unwrap();
            }
            let seek = requests.next().unwrap().unwrap();
            for line in [
                r#"{"event":"property-change","id":1,"name":"time-pos","data":99.0}"#,
                r#"{"event":"end-file","reason":"eof"}"#,
            ] {
                writeln!(stream, "{line}").unwrap();
            }
            seek
        });
        let intro = SkipTime {
            skip_type: "op".into(),
            start_time: 5.0,
            end_time: 30.0,
            episode_length: None,
        };
        let events = std::cell::RefCell::new(Vec::new());
        assert!(Player::monitor(
            path.to_str().unwrap(),
            &[intro],
            &|event| events.borrow_mut().push(event)
        ));
        assert_eq!(
            mpv.join().unwrap(),
            r#"{"command":["seek",30.3,"absolute"]}"#
        );
        assert_eq!(
            events.borrow().last(),
            Some(&PlayerEvent::Closed { finished: true })
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_player_without_a_control_socket_still_reports_closing() {
        let child = Command::new("true").spawn().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        Player::follow(child, "/nonexistent/ani-tui.sock", &[], move |event| {
            tx.send(event).unwrap()
        })
        .unwrap();
        assert_eq!(rx.recv(), Ok(PlayerEvent::Closed { finished: false }));
    }

    #[test]
    fn iina_receives_prefixed_mpv_options() {
        let mut mpv = Command::new("/Applications/IINA.app/Contents/MacOS/iina-cli");
        mpv.arg("https://cdn.example/a.m3u8").arg("--start=5");
        let args: Vec<_> = Player::for_iina(&mpv)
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

    #[test]
    fn resolve_player_checks_app_adjacent_and_portable_windows_candidates() {
        let candidates = Player::player_candidates_for(
            Some("C:\\Users\\dev\\AppData\\Local\\ani-tui"),
            Some("C:\\Users\\dev\\AppData\\Local"),
        );

        assert!(candidates.contains(&"mpv".to_string()));
        assert!(candidates.contains(&"mpv.exe".to_string()));
        assert!(
            candidates.contains(&"C:\\Users\\dev\\AppData\\Local\\ani-tui\\mpv.exe".to_string())
        );
        assert!(candidates
            .contains(&"C:\\Users\\dev\\AppData\\Local\\ani-tui\\tools\\mpv\\mpv.exe".to_string()));

        let command =
            Player::resolve_player_command_from_candidates(None, candidates, |candidate| {
                candidate == "C:\\Users\\dev\\AppData\\Local\\ani-tui\\tools\\mpv\\mpv.exe"
            })
            .expect("portable mpv candidate should be accepted");

        assert_eq!(
            command,
            "C:\\Users\\dev\\AppData\\Local\\ani-tui\\tools\\mpv\\mpv.exe"
        );
    }
}
