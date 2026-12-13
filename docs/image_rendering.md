# Pictures in the terminal

## Posters

`src/ui/posters.rs` draws covers with [ratatui-image](https://github.com/benjajaja/ratatui-image),
cropped to the shape of their card so rows line up.

`posters` under `[ui]` selects how:

| Value | Drawing |
| ----- | ------- |
| `auto` | What the terminal reports at start; known terminals (Rex, Ghostty, WezTerm, iTerm2, Windows Terminal, foot) are recognised when the query is not understood |
| `kitty`, `sixel`, `iterm2` | That protocol |
| `blocks` | Coloured half blocks |
| `off` | Coloured tiles with the name |

Covers must be HTTPS, at most 10 MB, and are cached in the history database.

## Video

`src/player/video/` plays episodes inside the terminal:

1. mpv decodes, fetches, keeps sound in time and draws subtitles. Its Kitty output writes raw
   frames into a pipe, sized to a 16:9 box that fits the window, at most the picture size setting.
2. A reader thread cuts the pipe into frames. An encoder thread turns the newest one into what the
   terminal draws: PNG for Kitty (scaled up by the terminal), JPEG for iTerm2, a fixed 252-colour
   palette for Sixel, half-block cells for text.
3. The main thread writes it, draws the player bar and reads keys.

Between the threads sits a one-frame mailbox: a frame still waiting when a newer one arrives is
replaced. A terminal that draws slowly therefore shows fewer frames, evenly spaced and in time with
the sound, instead of falling behind or stalling mpv. When frames are being skipped the picture is
sent smaller (down to half size) and grows back once the terminal keeps up.

`ani-tui --test-video [kitty|sixel|iterm2|blocks]` plays a test picture and prints how many frames
mpv drew and how many reached the screen. Press `i` while watching for the same numbers live.
