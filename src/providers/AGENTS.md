# Providers module

One file per source, each implementing `AnimeProvider` from `mod.rs`: `search`, `get_episodes`,
`get_stream_url`, and `get_dubbed_stream_url` / `languages` where the source has more.

To add a source: write the file, register it in `ProviderRegistry::new`, add its switch to
`SourcesConfig` (and `entries`) and to `config.toml.example`.

- Return an error, never panic, when a site changes.
- Give requests a timeout.
- Keep HTML and URL parsing in pure functions with a test.
- Check against live sites with `cargo run --release --bin provider_smoke [query]`.
