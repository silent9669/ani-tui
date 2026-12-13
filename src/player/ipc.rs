//! mpv's JSON IPC: one JSON object per line over a socket (a named pipe on
//! Windows).
//!
//! Events are read on one long-lived connection, and each command goes over
//! a fresh one. A Windows pipe opened for plain blocking I/O cannot be read
//! and written at the same time, so a single shared connection could leave
//! a command waiting behind a read.

use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

#[cfg(unix)]
type Conn = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Conn = std::fs::File;

#[cfg(unix)]
fn open(path: &str) -> std::io::Result<Conn> {
    Conn::connect(path)
}

#[cfg(windows)]
fn open(path: &str) -> std::io::Result<Conn> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
}

/// A new address for one player. Unix sockets live in a directory only this
/// user can write to; macOS's per-user temp directory is short enough for
/// the 104-byte socket path limit.
pub fn new_path() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let name = format!(
        "ani-tui-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    #[cfg(windows)]
    {
        format!(r"\\.\pipe\{name}")
    }
    #[cfg(unix)]
    {
        let directory = if cfg!(target_os = "macos") {
            std::env::temp_dir()
        } else {
            crate::paths::cache_dir()
        };
        directory.join(format!("{name}.sock")).display().to_string()
    }
}

/// Removes the socket file mpv leaves behind.
pub fn cleanup(path: &str) {
    #[cfg(unix)]
    {
        let _ = std::fs::remove_file(path);
    }
    #[cfg(windows)]
    {
        let _ = path;
    }
}

/// Sends one command, such as `["seek", 10, "relative"]`.
pub fn send(path: &str, command: Value) -> bool {
    let Ok(mut conn) = open(path) else {
        return false;
    };
    writeln!(conn, "{}", serde_json::json!({ "command": command })).is_ok()
}

/// Property-change and other events from a running player.
pub struct Events {
    lines: std::io::Lines<BufReader<Conn>>,
}

impl Events {
    /// Connects, retrying while mpv starts, and asks for `properties` to be
    /// reported as they change.
    pub fn connect(path: &str, properties: &[&str], wait: Duration) -> Option<Self> {
        let started = std::time::Instant::now();
        let mut conn = loop {
            match open(path) {
                Ok(conn) => break conn,
                Err(_) if started.elapsed() < wait => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(_) => return None,
            }
        };
        for (id, name) in properties.iter().enumerate() {
            let observe = serde_json::json!({ "command": ["observe_property", id + 1, name] });
            writeln!(conn, "{observe}").ok()?;
        }
        Some(Self {
            lines: BufReader::new(conn).lines(),
        })
    }
}

impl Iterator for Events {
    type Item = Value;

    fn next(&mut self) -> Option<Value> {
        loop {
            let line = self.lines.next()?.ok()?;
            if let Ok(value) = serde_json::from_str::<Value>(&line) {
                if value.get("event").is_some() {
                    return Some(value);
                }
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn observes_then_reads_events_and_sends_commands_separately() {
        let path = new_path();
        let server = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let mpv = std::thread::spawn(move || {
            let (events, _) = server.accept().unwrap();
            let mut lines = BufReader::new(events.try_clone().unwrap()).lines();
            let observed = [lines.next(), lines.next()].map(|line| line.unwrap().unwrap());
            let mut events = events;
            writeln!(events, r#"{{"request_id":0,"error":"success"}}"#).unwrap();
            writeln!(
                events,
                r#"{{"event":"property-change","name":"pause","data":true}}"#
            )
            .unwrap();
            let (command, _) = server.accept().unwrap();
            let command = BufReader::new(command).lines().next().unwrap().unwrap();
            (observed, command)
        });
        let mut events =
            Events::connect(&path, &["time-pos", "pause"], Duration::from_secs(2)).unwrap();
        assert_eq!(events.next().unwrap()["name"], "pause");
        assert!(send(&path, serde_json::json!(["cycle", "pause"])));
        let (observed, command) = mpv.join().unwrap();
        assert!(observed[1].contains(r#"["observe_property",2,"pause"]"#));
        assert_eq!(command, r#"{"command":["cycle","pause"]}"#);
        cleanup(&path);
    }
}

#[cfg(test)]
mod with_mpv {
    use super::*;

    /// Talks to a real mpv: a Unix socket, or a named pipe on Windows.
    #[test]
    #[ignore = "needs mpv; ANI_TUI_PLAYER can name it"]
    fn follows_and_controls_a_real_player() {
        let program = crate::player::resolve(None, false).unwrap();
        let path = new_path();
        let mut child = std::process::Command::new(program)
            .args([
                "--no-config",
                "--idle=no",
                "--vo=null",
                "--ao=null",
                "--keep-open=no",
                "av://lavfi:testsrc2=size=320x180:rate=24:duration=20",
            ])
            .arg(format!("--input-ipc-server={path}"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut events = Events::connect(&path, &["time-pos", "pause"], Duration::from_secs(10))
            .expect("connects to the player");
        let playing = events.by_ref().any(|event| {
            event["name"] == "time-pos" && event["data"].as_f64().is_some_and(|t| t > 0.5)
        });
        assert!(playing);
        assert!(send(
            &path,
            serde_json::json!(["set_property", "pause", true])
        ));
        let paused = events.any(|event| event["name"] == "pause" && event["data"] == true);
        assert!(paused);
        assert!(send(&path, serde_json::json!(["quit"])));
        let _ = child.wait();
        cleanup(&path);
    }
}
