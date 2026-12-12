# ani-tui

A Netflix-inspired TUI (Terminal User Interface) for streaming anime.

![Version](https://img.shields.io/badge/version-4.0.0-blue.svg)
![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey.svg)

## Features

- Seven sources searched at once, with results merged by show
  - English: Miruro, HiAnime, AniZone, AnimeGG, MovieBox
  - Vietnamese: KKPhim, VSMov (Miruro also has Vietnamese subtitles)
- Falls back to another source when one cannot play an episode
- Pick subtitle language, audio (Japanese, English dub, Vietnamese) and quality
- Cover art, episode grid, watch history, favorites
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

## Terminals

Covers use the Kitty, iTerm2 or Sixel protocol when the terminal has it (Kitty, Ghostty, iTerm2, WezTerm, Warp), and colored half blocks elsewhere. Playback inside the terminal (`t`) uses Kitty graphics where available and text cells otherwise.

## Documentation

- [Changelog](docs/CHANGELOG.md)
- [Image Rendering](docs/image_rendering.md)

## License

MIT License
