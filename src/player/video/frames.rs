//! Reads the pictures mpv draws and hands the newest one on.
//!
//! mpv's `kitty` output writes each frame as an escape sequence: a header
//! with the size, then the RGB pixels in base64, in chunks. Here it writes
//! into a pipe instead of the terminal, so this process decides what reaches
//! the screen. When the terminal cannot keep up, older frames are skipped
//! rather than queued: the picture stays in step with the sound.

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// One frame as mpv sent it, pixels still in base64.
pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    pub base64: Vec<u8>,
}

#[derive(PartialEq)]
enum State {
    /// Outside any escape sequence.
    Text,
    /// Just read ESC.
    Escape,
    /// Inside `ESC _ G`, reading the keys before `;`.
    Control,
    /// Reading the payload after `;`.
    Payload,
    /// Read ESC inside a payload; `\` ends the sequence.
    PayloadEscape,
    /// Inside some other sequence that is not ours.
    Other,
}

/// Turns the byte stream of mpv's `kitty` output back into frames.
pub struct Parser {
    state: State,
    control: Vec<u8>,
    payload: Vec<u8>,
    size: (u32, u32),
    /// Whether a frame is being collected, and whether more chunks follow.
    in_frame: bool,
    more: bool,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    pub fn new() -> Self {
        Self {
            state: State::Text,
            control: Vec::new(),
            payload: Vec::new(),
            size: (0, 0),
            in_frame: false,
            more: false,
        }
    }

    /// Feeds bytes in, calling `done` for each frame they complete.
    pub fn feed(&mut self, bytes: &[u8], mut done: impl FnMut(RawFrame)) {
        let mut at = 0;
        while at < bytes.len() {
            match self.state {
                State::Payload => {
                    // The payload is the bulk of the stream; copy it in runs.
                    let rest = &bytes[at..];
                    let end = rest.iter().position(|&b| b == 0x1b).unwrap_or(rest.len());
                    if self.in_frame {
                        self.payload.extend_from_slice(&rest[..end]);
                    }
                    at += end;
                    if end < rest.len() {
                        self.state = State::PayloadEscape;
                        at += 1;
                    }
                    continue;
                }
                State::PayloadEscape => {
                    if bytes[at] == b'\\' {
                        self.state = State::Text;
                        self.end_chunk(&mut done);
                    } else {
                        // Not a terminator: ESC cannot appear in base64.
                        self.state = State::Text;
                        continue;
                    }
                }
                State::Text => {
                    if bytes[at] == 0x1b {
                        self.state = State::Escape;
                    }
                }
                State::Escape => {
                    self.state = match bytes[at] {
                        b'_' => {
                            self.control.clear();
                            State::Control
                        }
                        0x1b => State::Escape,
                        _ => State::Other,
                    };
                }
                State::Control => match bytes[at] {
                    b';' => {
                        if self.start_chunk(&mut done) {
                            self.state = State::Payload;
                        } else {
                            self.state = State::Other;
                        }
                    }
                    0x1b => {
                        // A sequence with no payload, such as a delete.
                        self.state = State::PayloadEscape;
                        self.start_chunk(&mut done);
                    }
                    byte => {
                        if self.control.len() < 256 {
                            self.control.push(byte);
                        }
                    }
                },
                State::Other => {
                    // CSI sequences end at a letter; APC ones at ESC \.
                    match bytes[at] {
                        0x1b => self.state = State::Escape,
                        b'@'..=b'~' if self.control.is_empty() => self.state = State::Text,
                        _ => {}
                    }
                }
            }
            at += 1;
        }
    }

    /// Reads the keys of a graphics command. Returns whether its payload matters.
    fn start_chunk(&mut self, done: &mut impl FnMut(RawFrame)) -> bool {
        let control = std::mem::take(&mut self.control);
        let Some(keys) = control.strip_prefix(b"G") else {
            return false;
        };
        // mpv marks a frame that fits in one chunk as continued and never
        // ends it; the next command shows it was whole.
        if self.in_frame && self.more && !keys.starts_with(b"m=") {
            self.more = false;
            self.end_chunk(done);
        }
        let mut action = None;
        let (mut width, mut height, mut more) = (None, None, false);
        let mut shared_memory = false;
        for pair in keys.split(|&b| b == b',') {
            let Some(split) = pair.iter().position(|&b| b == b'=') else {
                continue;
            };
            let (key, value) = (&pair[..split], &pair[split + 1..]);
            let number = || std::str::from_utf8(value).ok()?.parse::<u32>().ok();
            match key {
                b"a" => action = value.first().copied(),
                b"s" => width = number(),
                b"v" => height = number(),
                b"m" => more = value == b"1",
                b"t" => shared_memory = value != b"d",
                _ => {}
            }
        }
        match action {
            Some(b'T') if !shared_memory => {
                self.size = (width.unwrap_or(0), height.unwrap_or(0));
                self.payload.clear();
                self.in_frame = self.size.0 > 0 && self.size.1 > 0;
            }
            // A continuation chunk carries only `m`.
            None if self.in_frame => {}
            _ => {
                self.in_frame = false;
                self.more = false;
                return false;
            }
        }
        self.more = more;
        true
    }

    /// The base64 length of a frame's pixels, padding included.
    fn expected(width: u32, height: u32) -> usize {
        (width as usize * height as usize * 3).div_ceil(3) * 4
    }

    fn end_chunk(&mut self, done: &mut impl FnMut(RawFrame)) {
        if !self.in_frame || self.more {
            return;
        }
        self.in_frame = false;
        let (width, height) = self.size;
        let expected = Self::expected(width, height);
        if self.payload.len() >= expected {
            let mut base64 = std::mem::take(&mut self.payload);
            base64.truncate(expected);
            done(RawFrame {
                width,
                height,
                base64,
            });
        }
    }
}

/// Holds only the newest item; putting one in replaces the one not taken yet.
pub struct Mailbox<T> {
    inner: Arc<(Mutex<Slot<T>>, Condvar)>,
}

struct Slot<T> {
    item: Option<T>,
    put: u64,
    replaced: u64,
    closed: bool,
}

impl<T> Clone for Mailbox<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Mailbox<T> {
    pub fn new() -> Self {
        Self {
            inner: Arc::new((
                Mutex::new(Slot {
                    item: None,
                    put: 0,
                    replaced: 0,
                    closed: false,
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn put(&self, item: T) {
        let (lock, ready) = &*self.inner;
        let mut slot = lock.lock().unwrap_or_else(|e| e.into_inner());
        slot.put += 1;
        if slot.item.replace(item).is_some() {
            slot.replaced += 1;
        }
        ready.notify_all();
    }

    /// Waits up to `wait` for an item. `None` on timeout or once closed and empty.
    pub fn take(&self, wait: Duration) -> Option<T> {
        let (lock, ready) = &*self.inner;
        let slot = lock.lock().unwrap_or_else(|e| e.into_inner());
        let (mut slot, _) = ready
            .wait_timeout_while(slot, wait, |slot| slot.item.is_none() && !slot.closed)
            .unwrap_or_else(|e| e.into_inner());
        slot.item.take()
    }

    pub fn close(&self) {
        let (lock, ready) = &*self.inner;
        lock.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
        ready.notify_all();
    }

    pub fn is_closed(&self) -> bool {
        self.inner
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .closed
    }

    /// Items put in, and items replaced before anyone took them.
    pub fn counts(&self) -> (u64, u64) {
        let slot = self.inner.0.lock().unwrap_or_else(|e| e.into_inner());
        (slot.put, slot.replaced)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};

    fn frame_bytes(width: u32, height: u32, fill: u8, chunk: usize) -> Vec<u8> {
        let pixels = vec![fill; (width * height * 3) as usize];
        let encoded = STANDARD.encode(pixels);
        let mut out =
            format!("\x1b[0;0f\x1b_Ga=T,f=24,s={width},v={height},C=1,q=2,m=1;").into_bytes();
        let chunks: Vec<&[u8]> = encoded.as_bytes().chunks(chunk).collect();
        for (index, part) in chunks.iter().enumerate() {
            if index > 0 {
                let more = u8::from(index + 1 < chunks.len());
                out.extend_from_slice(format!("\x1b_Gm={more};").as_bytes());
            }
            out.extend_from_slice(part);
            out.extend_from_slice(b"\x1b\\");
        }
        out
    }

    #[test]
    fn reads_frames_split_anywhere() {
        let mut stream = b"\x1b[?25l\x1b[?1003h\x1b_Ga=d;\x1b\\".to_vec();
        stream.extend(frame_bytes(4, 2, 7, 8));
        // One chunk: mpv leaves it marked as continued; the next command ends it.
        stream.extend(frame_bytes(2, 2, 9, 4096));
        stream.extend_from_slice(b"\x1b[?1003l\x1b_Ga=d;\x1b\\\x1b[?25h");
        for split in [1, 3, 7, 64, stream.len()] {
            let mut parser = Parser::new();
            let mut frames = Vec::new();
            for part in stream.chunks(split) {
                parser.feed(part, |frame| frames.push(frame));
            }
            assert_eq!(frames.len(), 2, "split {split}");
            assert_eq!((frames[0].width, frames[0].height), (4, 2));
            assert_eq!(STANDARD.decode(&frames[0].base64).unwrap(), vec![7; 24]);
            assert_eq!(STANDARD.decode(&frames[1].base64).unwrap(), vec![9; 12]);
        }
    }

    #[test]
    fn a_cut_off_frame_is_not_delivered() {
        let mut stream = frame_bytes(8, 8, 1, 16);
        stream.truncate(stream.len() / 2);
        let mut parser = Parser::new();
        let mut count = 0;
        parser.feed(&stream, |_| count += 1);
        assert_eq!(count, 0);
        parser.feed(&frame_bytes(2, 2, 3, 8), |_| count += 1);
        assert_eq!(count, 1);
    }

    #[test]
    fn the_mailbox_keeps_only_the_newest() {
        let mailbox = Mailbox::new();
        mailbox.put(1);
        mailbox.put(2);
        mailbox.put(3);
        assert_eq!(mailbox.take(Duration::ZERO), Some(3));
        assert_eq!(mailbox.take(Duration::from_millis(1)), None);
        assert_eq!(mailbox.counts(), (3, 2));
        mailbox.close();
        assert_eq!(mailbox.take(Duration::from_secs(5)), None);
    }
}
