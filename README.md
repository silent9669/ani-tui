# ani-tui

A Netflix-inspired TUI (Terminal User Interface) for streaming anime.

![Version](https://img.shields.io/badge/version-4.1.1-blue.svg)
![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey.svg)

## Features

- Seven sources searched at once, with results merged by show
  - English: Miruro, HiAnime, AniZone, AnimeGG, MovieBox
  - Vietnamese: KKPhim, VSMov (Miruro also has Vietnamese subtitles)
- Falls back to another source when one cannot play an episode
- Pick subtitle language, audio (Japanese, English dub, Vietnamese) and quality
- Cover art (graphics, half blocks, ASCII art or text only), episode grid, watch history, favorites
- Three layouts, switched with `p`
- A first-run setup that checks what your terminal can show
- Intro and outro skipping, autoplay of the next episode
- Plays in an mpv or IINA window, or inside the terminal

## Installation

### macOS

```bash
brew tap silent9669/tap
brew trust silent9669/tap
brew install ani-tui
```

### Windows

We provide a single PowerShell installer that sets up ani-tui, verifies `mpv`, and configures `ANI_TUI_PLAYER` for reliable playback.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -Command "iwr -useb https://github.com/silent9669/ani-tui/releases/latest/download/install.ps1 -OutFile install.ps1; .\install.ps1"
```

### Linux

```bash
curl -fsSL https://raw.githubusercontent.com/silent9669/ani-tui/master/packaging/linux/install.sh | bash
```

## Prerequisites

- **mpv** - Required for video playback
  - macOS: `brew install mpv`
  - Windows: installed or configured by the PowerShell installer
  - Linux: `sudo apt install mpv`

## Usage

```bash
# Start ani-tui
ani-tui

# Start with a search query
ani-tui -q "Attack on Titan"

# Run the terminal setup again, for example after changing terminals
ani-tui --setup

# Update the app
ani-tui --update

# Show help
ani-tui --help
```

## Keys

Press `?` or `F1` for the keys of the current screen.

| Screen | Key | Action |
| ------ | --- | ------ |
| Any | `,` / `L` / `Esc` / `q` | Settings / log / back / quit |
| Home, Show, Search | `p` or `F2` (`F2` in search) | Next layout |
| Home | `Enter` / `o` | Resume / episodes |
| Home | `/` / `Tab` / `x` | Search / favorites / remove |
| Search | `Tab` | All, English or Vietnamese |
| Show | `hjkl`, `[` `]`, digits | Move, page, jump to episode |
| Show | `Enter` / `n` | Play / play the next episode |
| Show | `Tab` | Next source |
| Show | `v` / `a` / `z` | Subtitles / audio / quality |
| Show | `t` | Window or terminal playback |
| Show | `w` / `f` / `r` | Watched / favorite / reload |

While typing in search, letters are text; use `Ctrl+N`, `Ctrl+P` and `Ctrl+U` to move and clear.

## Layouts

| Layout | Screens |
| ------ | ------- |
| Split | Lists with the poster beside them; episodes under the details |
| Poster | A large poster on the left, lists and episodes on the right |
| Compact | No posters or synopsis on the show screen, the most room for lists and episodes |

## Terminals

The first start walks through a short setup:

1. Whether Unicode symbols, then Nerd Font icons, are readable
2. Whether 24-bit color works
3. How posters should look, with a preview: full image (Kitty, iTerm2 or Sixel), half blocks, ASCII art or no image
4. Which layout to use, with a preview
5. Whether a test video plays inside the terminal, if mpv is installed

Each step says what it measured about the terminal (graphics, cell size, color)
and starts on the choice that suits it, which you can change. The test video is
a moving box over a one-pixel grid: the grid is only visible at full resolution,
so a sharp picture means graphics and a blocky one means colored text.

Run it again from Settings or with `ani-tui --setup`. Press `Esc` to skip.

Playback inside the terminal (`t`) uses the video output you played and agreed
on, falling back to colored text until one is chosen. Full resolution needs a
terminal that draws Kitty or Sixel graphics.

## Documentation

- [Changelog](docs/CHANGELOG.md)
- [Image Rendering](docs/image_rendering.md)

## License

MIT License
