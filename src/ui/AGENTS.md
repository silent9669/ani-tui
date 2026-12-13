# UI module

ratatui app. Background tokio tasks send `Msg` values to `App`; screens only draw state.

- `app.rs`: state, event loop, messages
- `input.rs`: key tables per screen; they drive both handling and the `?` help
- `library.rs`: merging and ranking results from several sources
- `playback.rs`: resolving a stream, with fallback to other sources
- `images.rs`: cover art, including ASCII art
- `setup.rs`: the first-run terminal questions and their answers
- `theme.rs`: colours, and every non-ASCII character the interface adds
- `screens/`: drawing
- `tests.rs`: drives the app with fake providers and `TestBackend`
