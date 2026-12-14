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
the sound, instead of falling behind or stalling mpv. When encoding or writing cannot keep up,
Kitty and iTerm2 get fewer pixels in the same cells. A Catmull-Rom filter keeps thin lines and
subtitles from disappearing as the picture shrinks. Sharp and Native keep at least 640x360 when
the original is that large. Detail returns gradually as soon as both stages have time to spare.

`ani-tui --test-video [kitty|sixel|iterm2|blocks]` plays a test picture and prints how many frames
mpv drew and how many reached the screen. Press `i` to swap the title below the video for live frame
rates; press it again to restore the title.
