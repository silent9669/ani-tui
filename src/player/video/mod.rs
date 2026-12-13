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

/// Frame counts, for the `i` overlay and the setup's verdict.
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
    let mut pace = Pace::default();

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
            let (decoded, _) = raw.counts();
            if let Some(scale) = pace.check(decoded, stats.shown) {
                target.lock().unwrap_or_else(|e| e.into_inner()).scale = scale;
            }
            if redraw || last_draw.elapsed() >= Duration::from_millis(200) {
                (stats.decoded, _) = raw.counts();
                stats.elapsed = started.elapsed();
                let snapshot = status.lock().unwrap_or_else(|e| e.into_inner()).clone();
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
                    draw_bar(frame, &title, &snapshot, options.accent);
                    if show_stats {
                        draw_stats(frame, &stats, pace.recent, size, options);
                    }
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
    since: Instant,
    counted: (u64, u64),
    /// Frames a second from mpv and to the screen, over the last second.
    recent: (f64, f64),
    scale: u8,
    /// Seconds in a row with every frame shown.
    steady: u32,
    /// Seconds to wait before trying a larger size; doubles when one fails.
    patience: u32,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            counted: (0, 0),
            recent: (0.0, 0.0),
            scale: 100,
            steady: 0,
            patience: 8,
        }
    }
}

impl Pace {
    const STEPS: [u8; 4] = [100, 80, 64, 50];

    /// Called often; returns a new scale when it should change.
    fn check(&mut self, decoded: u64, shown: u64) -> Option<u8> {
        if self.since.elapsed() < Duration::from_secs(1) {
            return None;
        }
        let (new, seen) = (
            decoded - self.counted.0,
            shown.saturating_sub(self.counted.1),
        );
        let seconds = self.since.elapsed().as_secs_f64();
        self.recent = (new as f64 / seconds, seen as f64 / seconds);
        self.since = Instant::now();
        self.counted = (decoded, shown);
        // Paused or buffering: nothing to judge.
        if new < 8 {
            return None;
        }
        let at = Self::STEPS
            .iter()
            .position(|s| *s == self.scale)
            .unwrap_or(0);
        let ratio = seen as f64 / new as f64;
        if ratio < 0.9 && at + 1 < Self::STEPS.len() {
            if self.steady >= self.patience {
                self.patience = (self.patience * 2).min(120);
            }
            self.steady = 0;
            self.scale = Self::STEPS[at + 1];
            return Some(self.scale);
        }
        if ratio >= 0.98 {
            self.steady += 1;
            if self.steady >= self.patience && at > 0 {
                self.steady = 0;
                self.scale = Self::STEPS[at - 1];
                return Some(self.scale);
            }
        } else {
            self.steady = 0;
        }
        None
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
    let bounds = frame.area();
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

fn draw_bar(frame: &mut Frame, title: &str, status: &Status, accent: Color) {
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
    let right = match (note, status.paused) {
        (Some(note), _) => note,
        (None, true) => {
            "space play  ←→ 10s  ↑↓ volume  s subs  a audio  n next  q back".to_string()
        }
        (None, false) => String::new(),
    };
    let left = Line::from(vec![
        Span::styled(title.to_string(), Style::new().add_modifier(Modifier::BOLD)),
        Span::styled(
            if state.is_empty() {
                state
            } else {
                format!("  {state}")
            },
            Style::new().fg(accent).add_modifier(Modifier::BOLD),
        ),
    ]);
    let room = usize::from(info.width);
    let fits = left.width() + right.chars().count() + 2 <= room;
    frame.render_widget(left, info);
    if fits {
        frame.render_widget(Line::styled(right, dim).right_aligned(), info);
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

fn draw_stats(
    frame: &mut Frame,
    stats: &Stats,
    recent: (f64, f64),
    size: ratatui::layout::Size,
    options: &Options,
) {
    let (input, output) = recent;
    let average = |total: u64| total / stats.shown.max(1);
    let text = format!(
        " {:?} {:?}  mpv {input:.1} fps  shown {output:.1} fps  {:.0}%  {} KB/frame  write {} ms  mpv dropped {} ",
        options.output,
        options.quality,
        stats.delivered() * 100.0,
        average(stats.bytes) / 1024,
        (stats.write_time.as_millis() as u64) / stats.shown.max(1),
        stats.mpv_dropped,
    );
    let width = (text.chars().count() as u16).min(size.width);
    let area = Rect::new(size.width - width, 0, width, 1);
    frame.render_widget(ratatui::widgets::Clear, area);
    frame.render_widget(
        Line::styled(
            text,
            Style::new()
                .fg(Color::Rgb(255, 255, 255))
                .bg(options.accent),
        ),
        area,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn pace_shrinks_when_frames_are_skipped_and_grows_back() {
        let mut pace = Pace::default();
        let tick = |pace: &mut Pace, decoded: u64, shown: u64| {
            pace.since = Instant::now() - Duration::from_secs(2);
            pace.check(decoded, shown)
        };
        assert_eq!(tick(&mut pace, 24, 12), Some(80));
        assert_eq!(tick(&mut pace, 48, 24), Some(64));
        // Paused: nothing changes.
        assert_eq!(tick(&mut pace, 50, 26), None);
        let (mut decoded, mut shown) = (50, 26);
        let mut grown = None;
        for _ in 0..8 {
            decoded += 24;
            shown += 24;
            grown = grown.or(tick(&mut pace, decoded, shown));
        }
        assert_eq!(grown, Some(80));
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
