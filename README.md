# ani-tui

Stream anime from your terminal. Seven sources, one search, posters, and video
that plays either in its own window or right inside the terminal.

![Version](https://img.shields.io/badge/version-4.3.0-blue.svg)
![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey.svg)

## Install

**macOS**

```bash
brew tap silent9669/tap
brew trust silent9669/tap
brew install ani-tui
```

**Windows** — installs the app, checks for `mpv`, and sets `ANI_TUI_PLAYER`.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -Command "iwr -useb https://github.com/silent9669/ani-tui/releases/latest/download/install.ps1 -OutFile install.ps1; .\install.ps1"
```

**Linux**

```bash
curl -fsSL https://raw.githubusercontent.com/silent9669/ani-tui/master/packaging/linux/install.sh | bash
```

`mpv` is required for playback: `brew install mpv`, `winget install shinchiro.mpv`,
or `sudo apt install mpv`.

## Use

```bash
ani-tui                       # start
ani-tui -q "Frieren"          # start with a search
ani-tui --setup               # recheck what this terminal can show
ani-tui --update              # update
```

The first start shows a splash, then asks a few questions about your terminal
and saves the answers. Press `Esc` to skip. Everything can be changed later in
Settings (`,`), which also has a `Run setup again` row.

When a newer release is out, the status line offers it: `u` installs it, `d`
dismisses it until the next start.

## Keys

Press `?` or `F1` on any screen for the full list. Every screen also keeps its
main keys on the status line, right-aligned.

| Screen | Keys |
| ------ | ---- |
| Any | `,` settings · `L` log · `Esc` back · `q` quit |
| Home | `Enter` resume · `o` episodes · `/` search · `Tab` favorites · `p` layout |
| Search | `Tab` all / English / Vietnamese · `Enter` open |
| Show | `h` `j` `k` `l` move · `[` `]` page · digits jump to episode |
| Show | `Enter` play · `n` next · `Tab` Eng/Viet subtitles · `s` choose source · `a` audio · `z` quality |
| Show | `t` window or terminal · `w` watched · `f` favorite · `r` reload · `p` layout |

## Layouts

Press `p` (or `F2`) to cycle. Each suits a different window size.

| Layout | Best for |
| ------ | -------- |
| **Split** | Default. Poster with its name and description on the left, details and episodes beside it |
| **Poster** | A large poster column for wide windows |
| **Wide** | Poster and details on top, episode list across the full width |
| **Stacked** | One column, poster first — narrow terminals and split panes |
| **Compact** | No posters at all, the most room for lists |

The show screen centers its details under the header, the description sits
under the poster with the name, and Settings floats its panel in the middle
of the screen. Press `,` then `Run setup again` to redo the terminal questions
any time.

## Themes

Five colour schemes, changed in Settings (`Theme`, just under `Layout`).

| Theme | Accent |
| ----- | ------ |
| **Crimson** | Netflix red, the default |
| **Ocean** | Blue, easier in a dark room |
| **Forest** | Green, good on light backgrounds |
| **Amber** | Warm, for low-contrast displays |
| **Mono** | Greys, for monochrome or colour-blind terminals |

`accent = "#rrggbb"` in `config.toml` overrides the theme's colour.

## Terminals

In-terminal playback (`t`) needs a terminal that can draw pictures. What you
get depends on the terminal, not on ani-tui:

| Terminal | Video in terminal | Posters |
| -------- | ----------------- | ------- |
| **Rex** | Sharp (Kitty graphics) | Full picture |
| Kitty, WezTerm, Ghostty | Sharp (Kitty graphics) | Full picture |
| iTerm2 | Sharp (iTerm2 protocol) | Full picture |
| foot, mlterm, contour | Sharp (Sixel) | Full picture |
| Warp | Window only (graphics mangled) | Full picture (iTerm2) |
| Windows Terminal | Blocky (coloured text) | Half blocks |
| Terminal.app, most others | Blocky (coloured text) | Half blocks |

**Sharp** means the terminal draws the video at real pixel resolution.
**Blocky** means it is drawn with coloured text cells — readable, but not
detailed, and closer to a video "preview" than a viewing experience. Run
`ani-tui --setup` to test yours: the test video is a one-pixel grid under a
moving box, so a sharp picture shows the grid and a blocky one loses it.

Two separate things decide what you see:

- **Posters** use the terminal's answer to an image query. Some terminals (Rex
  among them) answer in a form the image library does not read, so the query
  alone reports nothing.
- **Video** comes from `mpv`, which asks the terminal separately.

When the query finds nothing, ani-tui trusts `mpv`'s answer for **both**, so a
terminal that plays sharp video also gets full pictures. Terminals that draw
neither fall back to half blocks and coloured text, which still work
everywhere.

**tmux, screen and ssh** only forward pictures if both layers are configured
for it — the terminal is, but the multiplexer or the remote host may not be.
Without that, ani-tui detects no graphics and uses half blocks and coloured
text, which always work. Run `ani-tui --setup` inside the session to see what
it finds there.

If playback looks blocky, a saved `terminal_video` in `config.toml` may be
pinning it. Run `ani-tui --setup`, play the test video, and accept it to clear
that.

### Fonts

The interface uses Unicode symbols. Most fonts have them; the **Braille
spinner** (`⠋`) is the exception — far fewer fonts include it, so the setup asks
about it separately. Declining swaps only the spinner for `|/-\` and keeps
everything else. Nerd Font icons are opt-in, since those codepoints only exist
in Nerd Fonts.

## Configuration

`~/.config/ani-tui/config.toml` (Linux), `~/Library/Application Support/com.silent9669.ani-tui/config.toml` (macOS),
`%APPDATA%\silent9669\ani-tui\config\config.toml` (Windows). See
[`config.toml.example`](config.toml.example). Most of it is easier to change in
Settings.

## Documentation

- [Changelog](docs/CHANGELOG.md)
- [Image Rendering](docs/image_rendering.md)

## License

MIT License
