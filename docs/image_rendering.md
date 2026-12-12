# Cover art

`src/ui/images.rs` draws covers with [ratatui-image](https://github.com/benjajaja/ratatui-image), centered in their pane.

`posters` under `[ui]` selects how:

| Value | Drawing |
| ----- | ------- |
| `auto` | The protocol the terminal reports at startup, else half blocks |
| `kitty`, `sixel`, `iterm2` | That protocol |
| `blocks` | Colored half blocks |
| `ascii` | Text art, colored when the terminal has 24-bit color |
| `off` | Text only |

- The terminal setup (`--setup`, or Settings) picks a value with a live preview. ASCII art is never chosen for the user.
- The `compact` layout shows no posters.
- Older files with `images = false` mean `off`.
- Warp is detected as iTerm2 because it mangles Kitty graphics.
- Covers must be HTTPS, at most 10 MB, and are cached in the history database.
