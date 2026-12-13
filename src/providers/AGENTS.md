# Providers module

One file per source, each implementing `Provider` from `mod.rs`: `search`, `episodes`,
`stream(episode, dub)`, `languages`, and `has_dub` where the source has dubs.

To add a source: write the file, register it in `Registry::new`, add its switch to
`Sources` (and `entries`) in `config.rs` and to `config.toml.example`.

- Use `crate::net` for requests: it sets a timeout and turns failures into readable errors.
- Return an error, never panic, when a site changes.
- Keep HTML and URL parsing in pure functions with a test.
- Check against live sites with `cargo run --release --bin provider_smoke -- [query] [source]`.
