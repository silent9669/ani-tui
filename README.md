# ani-tui

Stream anime from your terminal. Seven sources, one search, posters, and video
that plays in its own window, right inside the terminal, or on your phone.

![Version](https://img.shields.io/badge/version-5.3.0-blue.svg)
![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux%20%7C%20iOS-lightgrey.svg)

![Home: the show you are on, with rows of posters](docs/screenshots/home.jpg)

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/search.jpg" alt="Search across every source" /><br /><sub>Search across every source</sub></td>
    <td width="50%"><img src="docs/screenshots/show.jpg" alt="A show with its episodes" /><br /><sub>A show and its episodes</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/screenshots/play.jpg" alt="Video playing inside the terminal" /><br /><sub>Video inside the terminal</sub></td>
    <td width="50%"><img src="docs/screenshots/browser-safari.jpg" alt="The browser player in Safari, with Liquid Glass controls" /><br /><sub>The browser player in Safari</sub></td>
  </tr>
</table>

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

**iPhone and iPad** — in [iSH](https://ish.app), the Alpine Linux shell from the App Store:

```sh
apk add curl && curl -fsSL https://github.com/silent9669/ani-tui/releases/latest/download/install-ish.sh | sh
```

`mpv` is required for playback in a window or the terminal: `brew install mpv`, `winget install shinchiro.mpv`,
or `sudo apt install mpv`.

## Use

```bash
ani-tui                       # start
ani-tui -q "Frieren"          # start with a search
ani-tui --setup               # run the setup again
ani-tui --test-video          # check how smoothly this terminal shows video
ani-tui --update              # update
```

The first start runs a short setup: it checks what the terminal can draw,
shows sample posters, plays a test video if you want to watch in the terminal,
and asks about icons and language. `Esc` skips it; Settings (`,`) changes any
of it later.

Home shows the show you are on at the top, with rows for Continue Watching,
My List, Trending Now and Popular below. Search looks on every source at once
and merges the same show from different sources into one card. A show page
has its details, episodes and the sources that carry it; if one source fails,
the next one plays the episode.

## Keys

Press `?` on any screen for the full list.

| Screen | Keys |
| ------ | ---- |
| Any | `/` search · `,` settings · `L` log · `q` quit |
| Home | arrows move · `Enter` open · `p` play · `f` My List · `x` remove from Continue Watching |
| Search | type, `Enter` search · arrows move · `Tab` all / English / Vietnamese |
| Show | `Enter` play episode · `p` play or resume · `s` source · `f` My List · `w` watched · `a` audio · `t` subtitles · `m` window, terminal or browser · digits jump |
| Playing in the terminal | `Space` pause · `←` `→` 10 s · `PgUp` `PgDn` 1 min · `↑` `↓` volume · `s` subtitles · `a` audio · `n` next · `i` frame stats · `q` back |

When an episode ends, the next one starts after a short countdown (`Enter` now, `Esc` cancels).

## Watching on a phone or in a browser

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/browser-safari.jpg" alt="Safari: Liquid Glass controls" /><br /><sub>Safari on a Mac, iPhone or iPad: Liquid Glass controls</sub></td>
    <td width="50%"><img src="docs/screenshots/browser-chrome.jpg" alt="Chrome, Edge, Firefox: the same player" /><br /><sub>Chrome, Edge, Firefox and others</sub></td>
  </tr>
</table>

Choose **Browser** in the setup or Settings (or press `m` on a show). Each
episode then opens a page with picture and sound on whatever device opens it,
and ani-tui prints its address under the player bar. The page resumes where
you stopped, skips openings, shows subtitles, reports progress back and moves
on to the next episode; its **Next episode** button does the same.

- **From a phone over ssh** (Rex, Blink, Termius…): run ani-tui on your
  computer and open the printed link on the phone. The address is the one your
  ssh session reached, so it works on the same Wi-Fi or over Tailscale.
- **In iSH on the phone itself**: the link points at the phone, so it opens in
  Safari. iOS pauses iSH in the background, which would stop the video: run
  `cat /dev/location > /dev/null &` first and allow location access.
- **On this computer**: the page opens in the default browser.

On the page, Space or `k` plays and pauses, the arrow keys (or `j` and `l`)
seek ten seconds and change the volume, `c` switches subtitles, `f` goes full
screen and `n` plays the next episode. On a phone, tap to show the controls and
double-tap either side to seek. Safari adds AirPlay, and picture in picture
works wherever the browser has it. A reloaded page carries on where it was.

The page is only reachable with the random part of its address, and only while
ani-tui runs. macOS asks once whether ani-tui may accept incoming connections;
allow it for other devices to reach the page.

## Video in the terminal

mpv decodes the episode and hands its frames to ani-tui, which sends each one
to the terminal in the smallest form the terminal reads (PNG for Kitty
graphics, JPEG for iTerm2, a fixed palette for Sixel, coloured half blocks
anywhere). A frame the terminal has not taken yet is replaced by the newer one
instead of queueing, so a slow terminal shows fewer frames but stays in time
with the sound and never freezes; while frames are skipped the picture is sent
smaller until the terminal keeps up again. Press `i` while watching to see the
frame rate from mpv against the frame rate on screen.

| Terminal | Video and posters |
| -------- | ----------------- |
| Rex, Kitty, Ghostty, WezTerm, Konsole | Kitty graphics |
| iTerm2, Warp | iTerm2 images |
| Windows Terminal, foot, mlterm | Sixel |
| Terminal.app and others | Coloured half blocks |

Terminal video needs mpv 0.36 or newer; older versions play in a window.
Picture size (Settings) trades sharpness for frame rate on slow terminals.
tmux and ssh only pass pictures through when they are set up to.

## Themes

Crimson (the default), Ocean, Forest, Amber, Violet and Mono, in Settings.
`accent = "#rrggbb"` in `config.toml` overrides the colour, and
`dark_background = false` keeps the terminal's own background.

## Configuration

`~/.config/ani-tui/config.toml` (Linux), `~/Library/Application Support/com.silent9669.ani-tui/config.toml` (macOS),
`%APPDATA%\silent9669\ani-tui\config\config.toml` (Windows). See
[`config.toml.example`](config.toml.example). Most of it is easier to change in
Settings.

## Documentation

- [Changelog](docs/CHANGELOG.md)
- [Pictures in the terminal](docs/image_rendering.md)

## License

MIT License
