# Cover art

`src/ui/images.rs` draws covers with [ratatui-image](https://github.com/benjajaja/ratatui-image).

- The terminal is asked at startup which protocol it supports: Kitty, iTerm2 or Sixel, else colored half blocks.
- Warp is forced to the iTerm2 protocol because it mangles Kitty graphics.
- Covers must be HTTPS, at most 10 MB, and are cached in the history database.
- Turn covers off in settings (`images` under `[ui]`).
