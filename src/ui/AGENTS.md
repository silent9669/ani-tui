# UI module

ratatui app. Background tokio tasks send `Msg` values to `App`; drawing only reads state
(and records grid widths for moving up and down).

- `app.rs`: state, the event loop, messages, playback bookkeeping
- `keys.rs`: one key table per screen; it drives both handling and the `?` help
- `playback.rs`: finding a stream, falling back to the show's other sources
- `posters.rs`: cover art and detecting what the terminal draws
- `setup.rs`: the first-run setup steps
- `settings.rs`: the settings list and changing entries
- `theme.rs`: colours, and every non-ASCII character the interface draws
- `draw/`: one file per screen, `widgets.rs` for shared pieces
- `tests.rs`: drives the app with fake providers and `TestBackend`

Video inside the terminal lives in `crate::player::video`: mpv decodes into a pipe, ani-tui
draws the frames, and frames the terminal cannot keep up with are skipped, never queued.
