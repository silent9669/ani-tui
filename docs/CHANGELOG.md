# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [5.4.0] - 2026-12-15
### Added
- MegaPlay (English subtitles and dub, found by AniList id), NguonC and
  AnimeHay (Vietnamese subtitles) sources.
- Subtitle languages show their flag, and every source has its own colour on
  the show page, in the source list and in the player bar.

## [5.3.0] - 2026-12-14
### Changed
- Terminal playback stays sharp on slow terminals. The picture shrinks and
  grows back within a second of the terminal falling behind or catching up,
  downscaled frames keep thin lines and subtitles, Sharp and Native never drop
  below 640x360 when the source allows, and the `i` stats sit below the video.
- The browser player's controls hide three seconds after the last touch,
  click, key or mouse movement, also while paused; a paused episode keeps its
  play button.

### Fixed
- In-app updates on Windows could not unpack the release ZIP.
- Dragging the seek bar on a phone could leave the controls stuck on screen.

## [5.2.0] - 2026-12-13
### Changed
- The browser player is rebuilt as a full-screen player with its own
  controls, the same in every browser: play and pause, ten-second seeks, a
  seek bar that shows what has loaded, volume, subtitles, picture in picture,
  next episode and full screen, plus keyboard shortcuts, tap and double-tap on
  phones, and lock-screen controls. In Safari the controls are Liquid Glass,
  with AirPlay.
- hls.js comes with ani-tui instead of a CDN, so the page plays on networks
  that block it. Safari keeps its own HLS.
- Subtitles move up while the controls show, instead of hiding under them.

### Fixed
- Reloading the page no longer ends the episode, and the reloaded page picks
  up where it was.
- Chrome could show every subtitle language at once.
- On Windows, a broken `ANI_TUI_PLAYER` no longer stops mpv from being found,
  and the installer and diagnostics cope with it.
- Chrome and Edge no longer show a black screen for HLS streams: hls.js plays
  them, with the browser's own HLS as the fallback.

## [5.1.0] - 2026-12-13
### Added
- Watching on a phone or in a browser. A new **Browser** player serves a page
  with the episode, its subtitles and its progress; open the printed link on a
  phone connected over ssh (or on the same network), or let it open here. The
  page resumes, skips openings, reports progress, and follows on to the next
  episode. Streams pass through ani-tui, which adds the headers each source
  needs; ASS and SRT subtitles are converted for the browser.
- iPhone and iPad: a static 32-bit Linux build runs in iSH, the Alpine Linux
  shell from the App Store, and plays episodes in Safari. Install with
  `install-ish.sh`.
- Over ssh or in iSH, the setup suggests the browser player, since a window or
  the terminal player would play sound on the other computer.

### Fixed
- In-app updates on Windows and Linux looked for the wrong release file.

## [5.0.0] - 2026-12-13
### Changed
- Rewritten from the ground up: interface, sources, player and setup.
- A new interface in the style of a streaming service: the focused show large
  at the top of Home with rows of posters below (Continue Watching with
  progress bars, My List, Trending Now and Popular from AniList), a poster
  grid for search, and a show page with details, sources and episodes.
- A new setup: a checklist of what the terminal and mpv can do, live poster
  samples, a video test that reports how many frames reached the screen,
  icons and language.
- All seven sources rewritten on a shared HTTP helper with timeouts and
  readable errors. A show found on Trending is looked up on every source by
  its names.
- When an episode ends, the next one starts after a countdown.

### Fixed
- Lost frames when playing inside the terminal. mpv used to write full-size
  raw frames straight to the terminal and waited, or dropped frames, whenever
  the terminal fell behind. Frames now come back to ani-tui, are sent at the
  size of the window in the smallest form the terminal reads, and a frame the
  terminal has not taken yet is replaced by the newer one. In tests at the
  same bandwidth, mpv alone showed 25 of 120 frames; the new path shows all
  120, and on a terminal ten times slower it still keeps time with the sound.
- Streams are read further ahead and failed segments are retried instead of
  skipped.

### Added
- Player bar with pause, seek, volume, subtitle and audio switching, next
  episode, and a frame-rate overlay (`i`).
- `ani-tui --test-video` prints the frames drawn and shown in this terminal.

## [4.3.0] - 2026-12-13
### Added
- A startup splash: the name in FIGlet block letters, the version and a
  tagline, centered for about a second. Any key skips it.
- Auto-update in the app. When a newer release is found on start, the status
  line offers it: `u` downloads and installs it, `d` dismisses it until the
  next start, and the help lists the keys only while an update is waiting.
- Every screen now keeps its main keys on the status line, right-aligned, so
  the way in is visible without opening the help.

### Fixed
- Terminal playback stuttered: every frame of a terminal video output is a
  large write through the terminal, which is slower than a screen. mpv's own
  advice for these outputs now applies — the `sw-fast` profile, full-core
  decode threading and a 10-second network cache, so a slow segment is
  absorbed instead of shown; `tct` also runs quiet, which the mpv manual
  recommends for it.
- The setup test video ran until `q` was pressed, leaving anyone who did not
  know mpv stuck in it. It now plays a 3-second clip and returns to the
  question on its own.
- The setup wizard drew at the top of the terminal; it now sits centered,
  like every other dialog.

### Changed
- The poster column is a third of the show screen wide, so the description
  under the poster reads on one line instead of three.
- Episode numbers sit in a roomier grid, with the watched and resume marks
  separated from the number.

## [4.2.0] - 2026-12-13
### Fixed
- A frozen or garbled picture when playing inside the terminal on Windows, and
  garbled posters there. `mpv --vo=help` lists what that mpv build was compiled
  with, not what the terminal draws, and on Windows the terminal graphics query
  never receives a reply (ConPTY does not deliver it) — so ani-tui trusted the
  wrong answer and drew Kitty graphics where only text works. mpv's answer is
  now trusted only where the query could have been answered.
- The setup wizard no longer forgets a tested `terminal_video` output the
  moment it opens. Skipping the setup with `Esc` keeps the saved answer;
  answering the video question replaces it, as before.
- The Windows installer, diagnostic script and README pointed at
  `%TEMP%\ani-tui-mpv.log`, which is not where the log is written. They now
  point at `%LOCALAPPDATA%\ani-tui\cache\mpv.log`, where it is.

### Added
- A source picker on the show screen. Press `s` to see every source that has
  the show, each with its languages, and pick one directly — instead of
  cycling through them blind. The source bar also names each source's
  languages (`Broken EN  Viet VN`).
- The show's description now sits under its poster, under the name, and every
  pane centers what it draws: the details, the episode list, the search
  preview, and the Settings panel, which floats in the middle of the screen.
- The setup wizard says what it is (`ani-tui setup`) at the top of every
  question, and Settings has a `Run setup again` row.

### Changed
- The Windows installer is one script now: `install.ps1`. The six legacy
  wrappers (`install.bat`, `install-all.bat`, `install-curl.bat`,
  `install-complete.ps1`, `install-easy.ps1`, `installer.rs`) are gone; the
  wizard's mpv hint now matches the installer's (`winget install shinchiro.mpv`).

## [4.1.4] - 2026-12-12
### Changed
- The terminal setup says which question it is on (`3 of 8`), and the count
  reflects the answers: a font without Unicode is asked two fewer questions.
- `Esc` goes back one question instead of abandoning the setup. Press it on the
  first question to leave, as before.
- The setup test video no longer ends after eight seconds. It runs until `q` is
  pressed, so there is time to judge whether the picture is sharp, and the
  prompt says how to stop it.

## [4.1.3] - 2026-12-12
### Fixed
- The home screen's poster was small and its title was plain text. The poster
  now fills its pane and the title is set apart, matching the show screen.
- The terminal progress bar drew over the video every frame and cost about 7 ms
  per frame in testing, close to half of a 60 fps budget. It is no longer drawn;
  the playback position is still shown in the status line.

### Added
- `provider_smoke` reports which request headers a stream carries. A stream
  that loads but stalls is usually one whose CDN wants a `Referer` or
  `User-Agent` on the segments, so this makes that visible.

## [4.1.2] - 2026-12-12
### Added
- Two more layouts: **Wide** (poster and details on top, the episode list across
  the full width) and **Stacked** (one column, for narrow terminals and split
  panes). Press `p` to cycle.
- Five themes — Crimson, Ocean, Forest, Amber and Mono — in Settings under
  `Theme`. `accent` in `config.toml` still overrides the colour.
- The show's name is written under its poster, set apart in bold and colour, so
  a poster is never left without its title.

### Fixed
- Posters suggested half blocks on terminals that play sharp video. The setup
  read the raw image query, but the query is only one of two signals: when it
  finds nothing, mpv's answer decides. Both now use the same answer, so a
  terminal that draws sharp video gets full pictures too.

### Changed
- The README lists which terminals get sharp video and full posters, and notes
  that `tmux`, `screen` and `ssh` only forward graphics if the terminal and the
  multiplexer are configured for it.

## [4.1.1] - 2026-12-12
### Fixed
- Video inside the terminal looked blocky on a terminal that draws Kitty graphics but answers the image query in a form the image library does not read. When the query reports no graphics, mpv's own answer now decides, and the setup and the player can no longer disagree about which protocol to use.
- The setup's test video was colour bars, which look the same sharp or blocky. It is now a moving box over a one-pixel grid, so a sharp picture visibly means full resolution.
- The terminal setup now explains each choice and starts on the one that suits the measured terminal, instead of listing every option in a fixed order.

### Added
- The setup asks about the Braille spinner on its own, because far fewer fonts have it than the other marks. Saying no keeps the rest of the interface and swaps only the spinner for `|/-\`, rather than dropping every symbol for plain text.

## [4.1.0] - 2026-12-12
### Added
- Terminal setup on first start, or with `--setup` and from Settings: symbols, Nerd Font icons, color, poster style and in-terminal video.
- Poster styles: full image, half blocks, ASCII art or no image.
- Three layouts (Split, Poster, Compact), picked in setup and switched with `p` or `F2`.
- An ASCII-only interface for terminals without Unicode.

### Changed
- Posters are centered, and the screens carry less text.

### Fixed
- Keys were lost after startup when the terminal did not answer the image query, as in tmux.
- Turning cover images off still drew them.

## [4.0.0] - 2026-12-12
### Added
- New interface: one search across all sources with results merged by show, an episode grid, cover art, settings and key help screens.
- HiAnime (English), Miruro (English and Vietnamese subtitles) and VSMov (Vietnamese) sources.
- English dub playback from Miruro and HiAnime.
- Automatic fallback to another source when one cannot play an episode.
- Watched marks, favorites, subtitle, audio and quality choices.
- Playback inside the terminal, and IINA support on macOS.

### Changed
- Settings moved into the app and `config.toml` has a new layout (see `config.toml.example`). Watch history is kept.
- `chafa` is no longer needed.

### Fixed
- AniZone search, episode list and subtitles after the site changed.
- MovieBox episode numbers for single-season titles with missing episodes. Resume points saved before this may be off for those titles.
- Half episodes such as 1061.5 are no longer read as episode 10615.
- A player that closed its connection could crash the progress tracker.
- Security: the player log no longer goes to the shared temp directory, and cover downloads are limited in size.

### Removed
- AllAnime, AniDB, OPhim and Niniyo, whose services are gone. Watch history entries from them are played from another source when the title is found.

## [3.9.0] - 2026-08-14
### Added
- 5 new providers: AniDB, AnimeGG, AniZone, MovieBox, and Niniyo — bringing the total to 8 streaming sources.
- AniSkip integration: intro/outro (op/ed) skip times are fetched for the playing episode and skipped automatically during playback.
- `provider_smoke` binary for end-to-end verification of every provider against live services.

### Fixed
- MovieBox playback: per-format request headers are now sent (mobile user agent for MP4 streams, desktop user agent with Referer and CDN cookie for DASH streams), fixing 428/429 rejections.
- Skip-watcher log lines were being overwritten by mpv's own log file rewrites; skip events now go to a dedicated log file so auto-skip is reliably reported and acted upon.
- AllAnime stream resolution cleanup (removed debug hooks, reverted to the canonical API host).

### Changed
- Upgraded `reqwest` to 0.12 and `self_update` to 1.0.0-rc.6, clearing all `cargo audit` security advisories.
- Updated the splash screen tagline for the new provider lineup.

## [3.8.4] - 2026-06-06
### Fixed
- Hardened Windows playback by adding mpv TLS compatibility flags, detached process launch, and fallback player discovery through `ANI_TUI_PLAYER` and portable mpv paths.
- Updated AllAnime stream resolution to match latest upstream ani-cli provider behavior, including mp4upload referrer handling and stale source deprioritization.

### Changed
- Consolidated Windows installation around one PowerShell installer that verifies mpv, configures `ANI_TUI_PLAYER`, and keeps legacy installer entrypoints as wrappers.
- Added Windows installer syntax checks to CI and published only the supported Windows installer in release assets.

## [3.8.2] - 2026-04-27
- **AllAnime Decryption Fix**: Implemented a GraphQL GET request bypass using persisted queries to circumvent Cloudflare TLS fingerprinting issues.
- **Homebrew Detection Refinement**: Improved `is_homebrew_install` logic to provide more accurate installation detection on macOS and avoid false positives in development environments.
- **Project Configuration**: Cleaned up `.gitignore` and consolidated build settings.

## [3.8.1] - 2026-04-23
### Fixed
- Updated AllAnime `tobeparsed` decryption key and byte offsets for `_m: b7`.
- Mapped KKPhim and OPhim movie entries named `Full` to episode 1.

## [3.8.0] - 2026-04-19
### Added
- Global `Shift+R` shortcut to access activity logs for easier debugging.

### Improved
- **Flicker-Free Image Rendering**: Optimized iTerm2/Warp protocol with hash-based change detection.
- Unified provider registry with stable English and Vietnamese sources.

### Removed
- AniWatch source.
- Unstable NguonC (VN) source.

## [3.7.9] - 2026-04-18

### Added
- **Real-time Log Tailing**: Optimized the Report screen to efficiently display the last 500 lines of system and player activity.
- **AES Decryption for AllAnime**: Restored AllAnime playback by implementing AES-256-CTR decryption for `tobeparsed` GraphQL responses.
- **Smart Windows Installer**: New Rust-based installer for automated environment setup on Windows.

### Fixed
- **Vietnamese Source Stability**: Fixed 403 "hmmm!" errors on KKPhim and OPhim by optimizing Referer and User-Agent headers.
- **Player Log Flushing**: Ensured `mpv` logs are correctly appended and flushed with high verbosity for the Report screen.
- **UI Performance**: Implemented 150ms selection debouncing and non-blocking asynchronous background searches.
- **Image Performance**: Optimized line-caching for Halfblock rendering on Windows and macOS Terminal.app.
- **Search Pagination**: Implemented 10 items per page with Left/Right or PgUp/PgDn navigation.

### Changed
- **Default Source Configuration**: Enabled AllAnime, KKPhim, and OPhim by default.
- **UI Aesthetics**: Standardized language flags (🇺🇸/🇻🇳); removed brackets and text labels for a cleaner, modern look.
- **Config Refactor**: Simplified `Config::load` and centralized source management.

## [3.7.8] - 2026-04-07

### Fixed
- Fixed AllAnime API by updating referrer URL to allmanga.to (matching ani-cli)

### Changed
- Improved search responsiveness by reducing debounce from 500ms to 200ms

## [3.7.7] - 2026-03-15

### Fixed
- Fixed partial image corruption on first dashboard load by detecting first render and forcing cache clear
- Fixed `is_first_render` detection in ImageRenderer to ensure clean terminal state on initial render

## [3.7.6] - 2026-03-15

### Fixed
- Fixed image rendering on first dashboard load - images now display correctly immediately on app startup
- Fixed state inconsistency between `current_image_data` and `current_anime_id` during initialization
