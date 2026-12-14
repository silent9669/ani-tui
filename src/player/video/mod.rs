//! Video inside the terminal.
//!
//! mpv decodes, fetches, keeps sound and picture in step and draws the
//! subtitles; its frames come back through a pipe and ani-tui draws them.
//! This way the terminal gets a picture sized for it, compressed for it, and
//! never more frames than it can show: a frame that is still waiting when a
//! newer one is ready is skipped instead of piling up, so a slow terminal
//! costs frame rate, never sync, and nothing it is sent is half-drawn.

mod encode;
mod frames;

pub use encode::fit;

use super::{ipc, PlayRequest, PlayerEvent};
use crate::config::{TerminalVideo, VideoQuality};
use anyhow::{Context, Result};
use encode::{Encoded, Encoder, Target};
use frames::{Mailbox, Parser, RawFrame};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::{DefaultTerminal, Frame};
use serde_json::Value;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Rows under the picture for the title and the progress bar.
const BAR_ROWS: u16 = 2;

/// How the picture is drawn and what the controls look like.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub output: TerminalVideo,
    pub quality: VideoQuality,
    /// One cell in pixels, if the terminal said.
    pub cell: Option<(u16, u16)>,
    pub truecolor: bool,
    pub compress: bool,
    pub accent: Color,
}

/// How a session ended.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Outcome {
    pub finished: bool,
    /// The viewer asked for the next episode.
    pub next: bool,
    pub stats: Stats,
}

/// Frame counts, for the `i` stats and the setup's verdict.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Stats {
    /// Frames mpv drew, and frames that reached the screen.
    pub decoded: u64,
    pub shown: u64,
    pub bytes: u64,
    pub write_time: Duration,
    pub encode_time: Duration,
    pub elapsed: Duration,
    /// Frames mpv itself dropped.
    pub mpv_dropped: u64,
}

impl Stats {
    pub fn fps(&self) -> (f64, f64) {
        let seconds = self.elapsed.as_secs_f64().max(0.001);
        (self.decoded as f64 / seconds, self.shown as f64 / seconds)
    }

    /// The share of frames that reached the screen.
    pub fn delivered(&self) -> f64 {
        if self.decoded == 0 {
            return 0.0;
        }
        self.shown as f64 / (self.decoded + self.mpv_dropped) as f64
    }
}

/// What mpv says while it plays.
#[derive(Default, Clone)]
struct Status {
    position: f64,
    duration: f64,
    paused: bool,
    buffering: Option<i64>,
    volume: f64,
    muted: bool,
    subtitle: String,
    audio: String,
    mpv_dropped: u64,
    note: Option<(String, Instant)>,
}

const WATCHED: &[&str] = &[
    "pause",
    "volume",
    "mute",
    "paused-for-cache",
    "cache-buffering-state",
    "current-tracks/sub/title",
    "current-tracks/sub/lang",
    "current-tracks/audio/lang",
    "frame-drop-count",
];

impl Status {
    fn on(&mut self, event: &Value) {
        let data = &event["data"];
        match event["name"].as_str().unwrap_or_default() {
            "time-pos" => self.position = data.as_f64().unwrap_or(self.position),
            "duration" => self.duration = data.as_f64().unwrap_or(self.duration),
            "pause" => self.paused = data.as_bool().unwrap_or(false),
            "volume" => {
                let volume = data.as_f64().unwrap_or(100.0);
                if self.volume != 0.0 && (volume - self.volume).abs() > 0.1 {
                    self.say(format!("Volume {volume:.0}%"));
                }
                self.volume = volume;
            }
            "mute" => self.muted = data.as_bool().unwrap_or(false),
            "paused-for-cache" if data.as_bool() == Some(false) => self.buffering = None,
            "paused-for-cache" => self.buffering = Some(0),
            "cache-buffering-state" if self.buffering.is_some() => {
                self.buffering = data.as_i64();
            }
            "current-tracks/sub/title" | "current-tracks/sub/lang" => {
                let name = data
                    .as_str()
                    .map(language_name)
                    .unwrap_or("Off")
                    .to_string();
                if !self.subtitle.is_empty() && self.subtitle != name {
                    self.say(format!("Subtitles: {name}"));
                }
                self.subtitle = name;
            }
            "current-tracks/audio/lang" => {
                let name = data
                    .as_str()
                    .map(language_name)
                    .unwrap_or("Default")
                    .to_string();
                if !self.audio.is_empty() && self.audio != name {
                    self.say(format!("Audio: {name}"));
                }
                self.audio = name;
            }
            "frame-drop-count" => self.mpv_dropped = data.as_u64().unwrap_or(0),
            _ => {}
        }
    }

    fn say(&mut self, note: String) {
        self.note = Some((note, Instant::now()));
    }
}

fn language_name(code: &str) -> &str {
    match code {
        "en" | "eng" => "English",
        "vi" | "vie" => "Vietnamese",
        "ja" | "jpn" => "Japanese",
        other => other,
    }
}

/// The frame size to ask mpv for: the shape of the area, no larger than the
/// quality allows. Text blocks need only two pixels per cell.
/// A 16:9 frame, the shape nearly every episode has, as large as fits in
/// the area: a frame the shape of a tall window would mostly carry black
/// bars, and every byte of those has to reach the terminal too.
fn frame_size(options: &Options, area: Rect) -> (u32, u32) {
    let (cols, rows) = (u32::from(area.width.max(2)), u32::from(area.height.max(1)));
    let (cell_w, cell_h) = match options.output {
        TerminalVideo::Blocks => (1, 2),
        _ => options
            .cell
            .map_or((8, 16), |(w, h)| (u32::from(w.max(1)), u32::from(h.max(1)))),
    };
    let (area_w, area_h) = (cols * cell_w, rows * cell_h);
    let (box_w, box_h) = if area_w * 9 > area_h * 16 {
        (area_h * 16 / 9, area_h)
    } else {
        (area_w, area_w * 9 / 16)
    };
    if options.output == TerminalVideo::Blocks {
        return (box_w.max(2), (box_h / 2 * 2).max(2));
    }
    let width = box_w.min(options.quality.max_width()).max(16);
    let height = (u64::from(width) * u64::from(box_h) / u64::from(box_w.max(1))) as u32;
    (width & !1, height.max(16) & !1)
}

/// Clears the screen and makes the next draw repaint everything.
/// `Terminal::clear` is avoided: it asks the terminal for the cursor
/// position, and a terminal that never answers stalls it.
pub fn wipe(terminal: &mut DefaultTerminal) -> std::io::Result<()> {
    let size = terminal.size()?;
    terminal.resize(Rect::new(0, 0, size.width, size.height))
}

fn video_area(size: Rect) -> Rect {
    Rect {
        height: size.height.saturating_sub(BAR_ROWS),
        ..size
    }
}

/// A source of frames: mpv playing something into a pipe.
struct Source {
    child: std::process::Child,
    ipc_path: String,
}

impl Source {
    fn start(
        mut cmd: Command,
        size: (u32, u32),
        area: Rect,
        ipc_path: String,
    ) -> Result<(Self, std::process::ChildStdout)> {
        cmd.arg("--vo=kitty")
            .arg(format!("--vo-kitty-width={}", size.0))
            .arg(format!("--vo-kitty-height={}", size.1))
            .arg(format!("--vo-kitty-cols={}", area.width.max(1)))
            .arg(format!("--vo-kitty-rows={}", area.height.max(1)))
            .args([
                "--vo-kitty-config-clear=no",
                "--vo-kitty-alt-screen=no",
                "--vo-kitty-use-shm=no",
                "--terminal=no",
                "--input-terminal=no",
                "--force-window=no",
                "--profile=sw-fast",
                "--hwdec=auto-copy-safe",
                "--osd-level=0",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd.spawn().context("Could not start mpv")?;
        let stdout = child.stdout.take().context("mpv gave no output")?;
        Ok((Self { child, ipc_path }, stdout))
    }

    fn command(&self, command: Value) {
        ipc::send(&self.ipc_path, command);
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            self.command(serde_json::json!(["quit"]));
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline && matches!(self.child.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        ipc::cleanup(&self.ipc_path);
    }
}

/// Plays a request inside the terminal and returns when it ends. The
/// terminal stays in the alternate screen; the caller redraws afterwards.
pub fn play(
    terminal: &mut DefaultTerminal,
    request: &PlayRequest,
    options: &Options,
    on_event: impl Fn(PlayerEvent) + Send + 'static,
) -> Result<Outcome> {
    let program = super::resolve(request.settings.command.as_deref(), true)?;
    let ipc_path = ipc::new_path();
    let cmd = super::command(&program, request, &ipc_path)?;
    let title = request.title.clone();
    let ranges = request.skip_times.clone();
    run(
        terminal,
        cmd,
        ipc_path,
        options,
        title,
        move |path, status, ended| {
            let tracker = super::follow(path, &ranges, WATCHED, &on_event, |event| {
                status.lock().unwrap_or_else(|e| e.into_inner()).on(event)
            });
            if tracker.finished() {
                ended.store(true, Ordering::Relaxed);
            }
        },
    )
}

/// A few seconds of a moving test picture through the same path as an
/// episode, so the setup can show what playback will look like here.
pub fn test(
    terminal: &mut DefaultTerminal,
    command: Option<&str>,
    options: &Options,
) -> Result<Stats> {
    const PATTERN: &str = "av://lavfi:testsrc2=s=1280x720:r=24:d=5";
    let program = super::resolve(command, true)?;
    let ipc_path = ipc::new_path();
    let mut cmd = Command::new(program);
    cmd.arg(PATTERN)
        .arg(format!("--input-ipc-server={ipc_path}"))
        .args(["--ao=null", "--keep-open=no"]);
    run(
        terminal,
        cmd,
        ipc_path,
        options,
        "Test picture".into(),
        |path, status, _| {
            super::follow(path, &[], WATCHED, &|_| {}, |event| {
                status.lock().unwrap_or_else(|e| e.into_inner()).on(event)
            });
        },
    )
    .map(|outcome| outcome.stats)
}

fn run(
    terminal: &mut DefaultTerminal,
    cmd: Command,
    ipc_path: String,
    options: &Options,
    title: String,
    watch: impl FnOnce(&str, &Mutex<Status>, &AtomicBool) + Send + 'static,
) -> Result<Outcome> {
    wipe(terminal)?;
    let area = video_area(terminal.size()?.into());
    let frame_px = frame_size(options, area);
    let (source, mut stdout) = Source::start(cmd, frame_px, area, ipc_path.clone())?;

    let raw: Mailbox<RawFrame> = Mailbox::new();
    let encoded: Mailbox<(Encoded, bool)> = Mailbox::new();
    let status = Arc::new(Mutex::new(Status {
        volume: 0.0,
        ..Status::default()
    }));
    let finished = Arc::new(AtomicBool::new(false));
    let target = Arc::new(Mutex::new(Target {
        area,
        cell: options.cell.unwrap_or((8, 16)),
        truecolor: options.truecolor,
        compress: options.compress,
        scale: 100,
    }));
    let mut pace = Pace::new(frame_px, options.quality);

    let reader = {
        let raw = raw.clone();
        std::thread::spawn(move || {
            let mut parser = Parser::new();
            let mut buffer = vec![0u8; 1 << 18];
            while let Ok(read) = stdout.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                parser.feed(&buffer[..read], |frame| raw.put(frame));
            }
            raw.close();
        })
    };
    let encode_micros = Arc::new(AtomicU64::new(0));
    let encoder = {
        let (raw, encoded, target) = (raw.clone(), encoded.clone(), target.clone());
        let encode_micros = encode_micros.clone();
        let output = options.output;
        std::thread::spawn(move || {
            let mut encoder = Encoder::new(output);
            loop {
                let Some(frame) = raw.take(Duration::from_millis(100)) else {
                    if raw.is_closed() {
                        break;
                    }
                    continue;
                };
                let target = *target.lock().unwrap_or_else(|e| e.into_inner());
                let begun = Instant::now();
                let out = encoder.encode(&frame, &target);
                encode_micros.fetch_add(begun.elapsed().as_micros() as u64, Ordering::Relaxed);
                if let Some(out) = out {
                    encoded.put((out, true));
                }
            }
            let clear = encoder.clear();
            encoded.put((Encoded::Bytes(clear), false));
            encoded.close();
        })
    };
    let watcher = {
        let (status, finished) = (status.clone(), finished.clone());
        std::thread::spawn(move || watch(&ipc_path, &status, &finished))
    };

    let started = Instant::now();
    let mut stats = Stats::default();
    let mut outcome = Outcome::default();
    let mut cells: Option<(Rect, Vec<(Color, Color)>)> = None;
    let mut show_stats = false;
    let mut last_draw = Instant::now() - Duration::from_secs(1);
    let mut screen = terminal.size()?;
    let mut redraw = true;
    let result: Result<()> = (|| {
        loop {
            if let Some((frame, counts)) = encoded.take(Duration::from_millis(10)) {
                match frame {
                    Encoded::Bytes(bytes) => {
                        let begun = Instant::now();
                        let mut out = std::io::stdout().lock();
                        out.write_all(&bytes)?;
                        out.flush()?;
                        stats.write_time += begun.elapsed();
                        stats.bytes += bytes.len() as u64;
                    }
                    Encoded::Cells { area, cells: grid } => {
                        cells = Some((area, grid));
                        redraw = true;
                    }
                }
                stats.shown += u64::from(counts);
            } else if encoded.is_closed() {
                break;
            }
            while event::poll(Duration::ZERO)? {
                match event::read()? {
                    Event::Key(key) if key.kind != KeyEventKind::Release => {
                        if let Some(action) = control(key.code, key.modifiers) {
                            match action {
                                Control::Stop => source.command(serde_json::json!(["quit"])),
                                Control::Next => {
                                    outcome.next = true;
                                    source.command(serde_json::json!(["quit"]));
                                }
                                Control::Stats => {
                                    show_stats = !show_stats;
                                    redraw = true;
                                }
                                Control::Mpv(command) => source.command(command),
                            }
                        }
                    }
                    Event::Resize(..) => redraw = true,
                    _ => {}
                }
            }
            let size = terminal.size()?;
            if size != screen {
                screen = size;
                wipe(terminal)?;
                target.lock().unwrap_or_else(|e| e.into_inner()).area = video_area(size.into());
                redraw = true;
            }
            let (decoded, skipped) = raw.counts();
            stats.decoded = decoded;
            stats.elapsed = started.elapsed();
            stats.encode_time = Duration::from_micros(encode_micros.load(Ordering::Relaxed));
            let skipped = skipped + encoded.counts().1;
            let state = status.lock().unwrap_or_else(|e| e.into_inner());
            let scale = pace.check(&stats, skipped, &state);
            let snapshot = (redraw || last_draw.elapsed() >= Duration::from_millis(200))
                .then(|| state.clone());
            drop(state);
            if let Some(scale) = scale {
                target.lock().unwrap_or_else(|e| e.into_inner()).scale = scale;
            }
            if let Some(snapshot) = snapshot {
                stats.mpv_dropped = snapshot.mpv_dropped;
                let graphics = options.output != TerminalVideo::Blocks;
                terminal.draw(|frame| {
                    let area = video_area(frame.area());
                    // Black around the picture, as in a cinema.
                    let full = frame.area();
                    let black = if options.truecolor {
                        Color::Rgb(0, 0, 0)
                    } else {
                        Color::Indexed(16)
                    };
                    frame
                        .buffer_mut()
                        .set_style(full, Style::new().bg(black).fg(Color::Rgb(235, 235, 235)));
                    if graphics {
                        // Leave the picture's cells alone; it is drawn around ratatui.
                        let cell = options.cell.unwrap_or((8, 16));
                        let picture =
                            fit(frame_px, area, cell, options.output != TerminalVideo::Sixel)
                                .unwrap_or_default();
                        for y in picture.top()..picture.bottom() {
                            for x in picture.left()..picture.right() {
                                frame.buffer_mut()[(x, y)]
                                    .set_diff_option(ratatui::buffer::CellDiffOption::Skip);
                            }
                        }
                    } else if let Some((at, grid)) = &cells {
                        draw_cells(frame, *at, grid);
                    }
                    let details = show_stats.then(|| stats_text(&stats, pace.recent, options));
                    draw_bar(frame, &title, &snapshot, options.accent, details);
                })?;
                last_draw = Instant::now();
                redraw = false;
            }
        }
        Ok(())
    })();
    drop(source);
    let _ = reader.join();
    let _ = encoder.join();
    let _ = watcher.join();
    stats.elapsed = started.elapsed();
    stats.encode_time = Duration::from_micros(encode_micros.load(Ordering::Relaxed));
    (stats.decoded, _) = raw.counts();
    wipe(terminal)?;
    result?;
    outcome.finished = finished.load(Ordering::Relaxed);
    outcome.stats = stats;
    Ok(outcome)
}

/// Sends smaller pictures while the terminal cannot keep up and larger ones
/// once it can, so a slow terminal keeps its frame rate. Terminals that
/// scale pictures show the smaller ones in the same cells.
struct Pace {
    last: Stats,
    skipped: u64,
    observed_shown: u64,
    first_loss: u64,
    recent: (f64, f64),
    scale: u8,
    min_scale: u8,
}

impl Pace {
    fn new((width, height): (u32, u32), quality: VideoQuality) -> Self {
        // Sharp and Native keep at least 640x360, or the whole smaller picture.
        let min_scale = match quality {
            VideoQuality::Sharp | VideoQuality::Native => (640u32 * 100)
                .div_ceil(width.max(1))
                .max((360u32 * 100).div_ceil(height.max(1))),
            _ => (320u32 * 100).div_ceil(width.max(1)),
        };
        Self {
            last: Stats::default(),
            skipped: 0,
            observed_shown: 0,
            first_loss: 0,
            recent: (0.0, 0.0),
            scale: 100,
            min_scale: min_scale.clamp(10, 100) as u8,
        }
    }

    fn check(&mut self, stats: &Stats, skipped: u64, status: &Status) -> Option<u8> {
        let idle = status.paused || status.buffering.is_some();
        // Polling a busy encoder isn't another completed frame.
        if !idle && stats.shown == self.observed_shown {
            return None;
        }
        self.observed_shown = stats.shown;
        let elapsed = stats.elapsed - self.last.elapsed;
        let new = stats.decoded - self.last.decoded;
        let lost = skipped - self.skipped;
        // Several replacements can happen during one blocked write.
        if self.first_loss == 0 {
            self.first_loss = lost;
        }
        let repeated = lost > self.first_loss;
        if !idle && elapsed < Duration::from_secs(1) && (new < 8 || lost < 3 || !repeated) {
            return None;
        }
        let seen = stats.shown - self.last.shown;
        // Encoding and writing run in parallel; the busier stage limits throughput.
        let busy = (stats.write_time - self.last.write_time)
            .max(stats.encode_time - self.last.encode_time);
        self.last = *stats;
        self.skipped = skipped;
        self.first_loss = 0;
        if idle {
            self.recent = (0.0, 0.0);
            return None;
        }
        let seconds = elapsed.as_secs_f64().max(0.001);
        self.recent = (new as f64 / seconds, seen as f64 / seconds);
        if new < 8 {
            return None;
        }
        let load = busy.as_secs_f64() / seconds;
        let next = if repeated && load >= 0.75 {
            // Work scales with pixel area. Leave 20% headroom for busier scenes.
            let kept = new.saturating_sub(lost).max(1) as f64 / new as f64;
            (f64::from(self.scale) * (kept * 0.8).sqrt()).round() as u8
        } else if lost <= 1 && self.scale < 100 && load < 0.6 {
            self.scale + self.scale.div_ceil(8)
        } else {
            return None;
        };
        let next = next.clamp(self.min_scale, 100);
        if next == self.scale {
            return None;
        }
        self.scale = next;
        Some(next)
    }
}

enum Control {
    Stop,
    Next,
    Stats,
    Mpv(Value),
}

fn control(code: KeyCode, modifiers: KeyModifiers) -> Option<Control> {
    use serde_json::json;
    let seek = |seconds: i32| Control::Mpv(json!(["seek", seconds, "relative"]));
    Some(match code {
        KeyCode::Char('q') | KeyCode::Esc => Control::Stop,
        KeyCode::Char('c') if modifiers.contains(KeyModifiers::CONTROL) => Control::Stop,
        KeyCode::Char('n') => Control::Next,
        KeyCode::Char('i') => Control::Stats,
        KeyCode::Char(' ') | KeyCode::Char('p') | KeyCode::Char('k') => {
            Control::Mpv(json!(["cycle", "pause"]))
        }
        KeyCode::Left | KeyCode::Char('h') => seek(-10),
        KeyCode::Right | KeyCode::Char('l') => seek(10),
        KeyCode::Char('j') | KeyCode::PageDown => seek(-60),
        KeyCode::PageUp => seek(60),
        KeyCode::Up | KeyCode::Char('+') | KeyCode::Char('=') => {
            Control::Mpv(json!(["add", "volume", 5]))
        }
        KeyCode::Down | KeyCode::Char('-') => Control::Mpv(json!(["add", "volume", -5])),
        KeyCode::Char('m') => Control::Mpv(json!(["cycle", "mute"])),
        KeyCode::Char('s') => Control::Mpv(json!(["cycle", "sub"])),
        KeyCode::Char('a') => Control::Mpv(json!(["cycle", "audio"])),
        _ => return None,
    })
}

fn draw_cells(frame: &mut Frame, area: Rect, grid: &[(Color, Color)]) {
    let bounds = video_area(frame.area());
    let buffer = frame.buffer_mut();
    for (index, (top, bottom)) in grid.iter().enumerate() {
        let x = area.x + (index % usize::from(area.width.max(1))) as u16;
        let y = area.y + (index / usize::from(area.width.max(1))) as u16;
        if x < bounds.right() && y < bounds.bottom() {
            buffer[(x, y)].set_char('▀').set_fg(*top).set_bg(*bottom);
        }
    }
}

pub fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn draw_bar(
    frame: &mut Frame,
    title: &str,
    status: &Status,
    accent: Color,
    details: Option<String>,
) {
    let area = frame.area();
    if area.height < BAR_ROWS {
        return;
    }
    let info = Rect::new(
        area.x + 1,
        area.bottom() - 2,
        area.width.saturating_sub(2),
        1,
    );
    let progress = Rect::new(
        area.x + 1,
        area.bottom() - 1,
        area.width.saturating_sub(2),
        1,
    );
    let dim = Style::new().add_modifier(Modifier::DIM);
    let state = match (status.buffering, status.paused) {
        (Some(percent), _) => format!("Buffering {percent}%"),
        (None, true) => "Paused".to_string(),
        _ => String::new(),
    };
    let note = status
        .note
        .as_ref()
        .filter(|(_, at)| at.elapsed() < Duration::from_secs(2))
        .map(|(note, _)| note.clone());
    let has_note = note.is_some();
    let right = match (note, status.paused) {
        (Some(note), _) => note,
        (None, true) => {
            "space play  ←→ 10s  ↑↓ volume  s subs  a audio  n next  q back".to_string()
        }
        (None, false) => String::new(),
    };
    let right = Line::styled(right, dim).right_aligned();
    let state = Span::styled(
        if state.is_empty() {
            state
        } else {
            format!("  {state}")
        },
        Style::new().fg(accent).add_modifier(Modifier::BOLD),
    );
    let room = usize::from(info.width);
    let heading = match details {
        Some(mut text) => {
            // Drop whole trailing stats fields before hiding playback feedback.
            let reserved = state.width() + if has_note { right.width() + 2 } else { 0 };
            while text.len() + reserved > room {
                let Some((shorter, _)) = text.rsplit_once("  ") else {
                    break;
                };
                text.truncate(shorter.len());
            }
            Span::styled(text, Style::new().fg(Color::Rgb(255, 255, 255)).bg(accent))
        }
        None => Span::styled(title, Style::new().add_modifier(Modifier::BOLD)),
    };
    let left = Line::from(vec![heading, state]);
    let fits = left.width() + right.width() + 2 <= room;
    frame.render_widget(left, info);
    if fits {
        frame.render_widget(right, info);
    }

    let (now, total) = (clock(status.position), clock(status.duration));
    let width = usize::from(progress.width).saturating_sub(now.len() + total.len() + 2);
    let done = if status.duration > 0.0 {
        ((status.position / status.duration).clamp(0.0, 1.0) * width as f64) as usize
    } else {
        0
    };
    let line = Line::from(vec![
        Span::raw(format!("{now} ")),
        Span::styled("━".repeat(done), Style::new().fg(accent)),
        Span::styled("─".repeat(width - done), dim),
        Span::raw(format!(" {total}")),
    ]);
    frame.render_widget(line, progress);
}

fn stats_text(stats: &Stats, recent: (f64, f64), options: &Options) -> String {
    let (input, output) = recent;
    let shown = stats.shown.max(1);
    format!(
        "{output:.1} fps shown  mpv {input:.1} fps  {:.0}% delivered  {:?} {:?}  {} KB/frame  write {} ms  mpv dropped {}",
        stats.delivered() * 100.0,
        options.output,
        options.quality,
        stats.bytes / shown / 1024,
        stats.write_time.as_millis() / u128::from(shown),
        stats.mpv_dropped,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, Terminal};

    fn options(output: TerminalVideo, quality: VideoQuality) -> Options {
        Options {
            output,
            quality,
            cell: Some((10, 20)),
            truecolor: true,
            compress: true,
            accent: Color::Red,
        }
    }

    #[test]
    fn frames_follow_the_area_and_the_quality_cap() {
        let area = Rect::new(0, 0, 200, 50);
        // 2000x1000 px of cells: a 16:9 box of 1776x1000, capped at 960 wide.
        assert_eq!(
            frame_size(&options(TerminalVideo::Kitty, VideoQuality::Balanced), area),
            (960, 540)
        );
        assert_eq!(
            frame_size(&options(TerminalVideo::Kitty, VideoQuality::Native), area),
            (1776, 1000)
        );
        assert_eq!(
            frame_size(&options(TerminalVideo::Blocks, VideoQuality::Sharp), area),
            (177, 100)
        );
        // A tall window: the width decides.
        assert_eq!(
            frame_size(
                &options(TerminalVideo::Kitty, VideoQuality::Balanced),
                Rect::new(0, 0, 70, 70)
            ),
            (700, 392)
        );
    }

    #[test]
    fn short_stalls_keep_detail() {
        let mut pace = Pace::new((1472, 828), VideoQuality::Native);
        let stats = Stats {
            elapsed: Duration::from_secs(1),
            decoded: 24,
            shown: 21,
            write_time: Duration::from_millis(300),
            ..Default::default()
        };
        assert_eq!(pace.check(&stats, 3, &Status::default()), None);
    }

    #[test]
    fn a_single_blocked_write_does_not_lower_detail() {
        let mut pace = Pace::new((1472, 828), VideoQuality::Native);
        let mut stats = Stats {
            elapsed: Duration::from_millis(320),
            decoded: 8,
            shown: 4,
            write_time: Duration::from_millis(250),
            ..Default::default()
        };
        // Three frames were replaced during just one write.
        assert_eq!(pace.check(&stats, 3, &Status::default()), None);
        stats.elapsed = Duration::from_secs(1);
        stats.decoded = 24;
        stats.shown = 21;
        stats.write_time = Duration::from_millis(800);
        assert_eq!(pace.check(&stats, 3, &Status::default()), None);
    }

    #[test]
    fn polling_a_blocked_encoder_does_not_count_as_repeated_loss() {
        let mut pace = Pace::new((1472, 828), VideoQuality::Native);
        let mut stats = Stats {
            elapsed: Duration::from_millis(160),
            decoded: 4,
            shown: 3,
            encode_time: Duration::from_millis(140),
            ..Default::default()
        };
        assert_eq!(pace.check(&stats, 0, &Status::default()), None);
        for skipped in 1..=3 {
            stats.elapsed += Duration::from_millis(40);
            stats.decoded += 1;
            assert_eq!(pace.check(&stats, skipped, &Status::default()), None);
        }
        stats.elapsed += Duration::from_millis(40);
        stats.decoded += 1;
        stats.shown += 1;
        stats.encode_time = Duration::from_millis(300);
        assert_eq!(pace.check(&stats, 3, &Status::default()), None);
    }

    #[test]
    fn pauses_and_buffering_are_not_spare_capacity() {
        for property in ["pause", "paused-for-cache"] {
            let mut pace = Pace::new((1280, 720), VideoQuality::Sharp);
            pace.scale = 60;
            let mut status = Status::default();
            let mut stats = Stats {
                elapsed: Duration::from_millis(500),
                decoded: 12,
                shown: 12,
                write_time: Duration::from_millis(450),
                ..Default::default()
            };
            assert_eq!(pace.check(&stats, 0, &status), None);
            status.on(&serde_json::json!({"name":property,"data":true}));
            stats.elapsed += Duration::from_millis(500);
            assert_eq!(pace.check(&stats, 0, &status), None, "{property}");
            status.on(&serde_json::json!({"name":property,"data":false}));
            for _ in 0..2 {
                stats.elapsed += Duration::from_millis(500);
                stats.decoded += 12;
                stats.shown += 12;
                stats.write_time += Duration::from_millis(450);
                assert_eq!(pace.check(&stats, 0, &status), None);
            }
        }
    }

    #[test]
    fn sharp_and_native_preserve_detail_under_load() {
        for (width, height, quality) in [
            (1280, 720, VideoQuality::Sharp),
            (1280, 718, VideoQuality::Sharp),
            (1472, 828, VideoQuality::Native),
            (1920, 1080, VideoQuality::Native),
            (512, 288, VideoQuality::Native),
        ] {
            let mut pace = Pace::new((width, height), quality);
            let mut stats = Stats::default();
            for n in 1..=4 {
                stats.elapsed += Duration::from_millis(400);
                stats.write_time += Duration::from_millis(380);
                stats.decoded += 10;
                stats.shown += 2;
                pace.check(&stats, 8 * n, &Status::default());
            }
            let scale = u32::from(pace.scale);
            assert!(
                width * scale / 100 >= width.min(640),
                "{quality:?} at {scale}%"
            );
            assert!(height * scale / 100 >= height.min(360));
            assert_eq!(scale == 100, width < 640);
        }
    }

    #[test]
    fn pace_reacts_to_heavy_loss_in_less_than_a_second() {
        let mut pace = Pace::new((1920, 1080), VideoQuality::Native);
        let first = Stats {
            elapsed: Duration::from_millis(160),
            decoded: 4,
            shown: 1,
            encode_time: Duration::from_millis(150),
            ..Default::default()
        };
        assert_eq!(pace.check(&first, 3, &Status::default()), None);
        let stats = Stats {
            elapsed: Duration::from_millis(400),
            decoded: 10,
            shown: 3,
            encode_time: Duration::from_millis(380),
            ..Default::default()
        };
        assert!(pace.check(&stats, 7, &Status::default()).unwrap_or(100) < 50);
    }

    #[test]
    fn stats_leave_room_for_playback_feedback() {
        let mut terminal = Terminal::new(TestBackend::new(80, 6)).unwrap();
        let opts = options(TerminalVideo::Kitty, VideoQuality::Native);
        for (buffering, state) in [(None, "Paused"), (Some(40), "Buffering 40%")] {
            let status = Status {
                paused: true,
                buffering,
                note: Some(("Subtitles: Vietnamese".into(), Instant::now())),
                ..Default::default()
            };
            terminal
                .draw(|frame| {
                    let text = stats_text(&Stats::default(), (24.0, 21.5), &opts);
                    draw_bar(frame, "Episode", &status, opts.accent, Some(text));
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let row: String = (0..80).map(|x| buffer[(x, 4)].symbol()).collect();
            assert!(row.contains("21.5 fps shown") && row.contains("mpv 24.0 fps"));
            assert!(
                row.contains(state) && row.contains("Subtitles: Vietnamese"),
                "{row}"
            );
        }
    }

    #[test]
    fn stats_replace_the_title_below_the_picture_and_toggle_off() {
        let mut terminal = Terminal::new(TestBackend::new(40, 6)).unwrap();
        let opts = options(TerminalVideo::Kitty, VideoQuality::Native);
        for show in [true, false] {
            terminal
                .draw(|frame| {
                    let details = show.then(|| stats_text(&Stats::default(), (24.0, 21.5), &opts));
                    draw_bar(frame, "Episode", &Status::default(), opts.accent, details);
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let row = |y: u16| {
                (0..40u16)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            };
            assert!((0..4).all(|y| row(y).trim().is_empty()));
            assert_eq!(row(4).contains("21.5"), show);
            assert_eq!(row(4).contains("24.0"), show);
            assert_eq!(row(4).contains("Episode"), !show);
            assert!(row(5).contains("00:00"));
        }
    }

    #[test]
    fn pace_recovers_only_with_spare_capacity() {
        let mut pace = Pace::new((1280, 720), VideoQuality::Sharp);
        let mut stats = Stats {
            decoded: 24,
            shown: 21,
            elapsed: Duration::from_secs(1),
            ..Default::default()
        };
        // The last three frames are in flight, not skipped.
        assert_eq!(pace.check(&stats, 0, &Status::default()), None);
        stats.elapsed += Duration::from_millis(250);
        stats.decoded += 6;
        stats.shown += 2;
        stats.write_time += Duration::from_millis(240);
        assert_eq!(pace.check(&stats, 4, &Status::default()), None);
        stats.elapsed += Duration::from_millis(750);
        stats.decoded += 18;
        stats.shown += 4;
        stats.write_time += Duration::from_millis(710);
        let reduced = pace.check(&stats, 18, &Status::default()).unwrap();
        stats.elapsed += Duration::from_secs(2);
        assert_eq!(
            pace.check(
                &stats,
                18,
                &Status {
                    paused: true,
                    ..Status::default()
                }
            ),
            None
        ); // paused
        for _ in 0..8 {
            stats.elapsed += Duration::from_secs(1);
            stats.decoded += 24;
            stats.shown += 24;
            stats.write_time += Duration::from_millis(900);
            assert_eq!(pace.check(&stats, 18, &Status::default()), None);
        }
        // One isolated skip must not hold detail down for the rest of a scene.
        stats.elapsed += Duration::from_secs(1);
        stats.decoded += 24;
        stats.shown += 23;
        stats.write_time += Duration::from_millis(200);
        pace.check(&stats, 19, &Status::default());
        assert!(pace.scale > reduced);
    }

    #[test]
    fn keys_map_to_player_commands() {
        assert!(matches!(
            control(KeyCode::Char('q'), KeyModifiers::NONE),
            Some(Control::Stop)
        ));
        assert!(matches!(
            control(KeyCode::Char('n'), KeyModifiers::NONE),
            Some(Control::Next)
        ));
        assert!(matches!(
            control(KeyCode::Char('i'), KeyModifiers::NONE),
            Some(Control::Stats)
        ));
        let Some(Control::Mpv(seek)) = control(KeyCode::Right, KeyModifiers::NONE) else {
            panic!("right should seek");
        };
        assert_eq!(seek, serde_json::json!(["seek", 10, "relative"]));
        assert!(control(KeyCode::Char('z'), KeyModifiers::NONE).is_none());
    }

    #[test]
    fn status_follows_mpv() {
        let mut status = Status::default();
        let change = |name: &str, data: Value| serde_json::json!({"event": "property-change", "name": name, "data": data});
        status.on(&change("paused-for-cache", Value::Bool(true)));
        status.on(&change("cache-buffering-state", 40.into()));
        assert_eq!(status.buffering, Some(40));
        status.on(&change("paused-for-cache", Value::Bool(false)));
        assert_eq!(status.buffering, None);
        status.on(&change("current-tracks/sub/lang", "vie".into()));
        assert_eq!(status.subtitle, "Vietnamese");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(clock(65.0), "01:05");
    }
}
