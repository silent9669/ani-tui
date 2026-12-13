use ani_tui::config::{Config, TerminalVideo};
use ani_tui::db::Database;
use ani_tui::providers::Registry;
use ani_tui::ui::App;
use anyhow::Result;
use clap::Parser;
use std::sync::Arc;

#[derive(Parser)]
#[command(name = "ani-tui", about = "Watch anime from the terminal", version)]
struct Cli {
    /// Start with a search
    #[arg(short, long)]
    query: Option<String>,
    /// Settings file to use
    #[arg(short, long)]
    config: Option<std::path::PathBuf>,
    /// Run the setup again
    #[arg(long)]
    setup: bool,
    /// Install the latest release
    #[arg(long)]
    update: bool,
    /// Say whether a newer release exists
    #[arg(long)]
    check_update: bool,
    /// Play a test picture in the terminal and print how many frames were
    /// shown: kitty, sixel, iterm2 or blocks
    #[arg(long, value_name = "OUTPUT")]
    test_video: Option<Option<String>>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    log_to_file();
    if cli.check_update {
        match ani_tui::update::check().await {
            Ok(Some(version)) => println!(
                "ani-tui {version} is available (this is {})",
                ani_tui::update::VERSION
            ),
            Ok(None) => println!("ani-tui {} is the latest", ani_tui::update::VERSION),
            Err(error) => eprintln!("Could not check for updates: {error:#}"),
        }
        return Ok(());
    }
    if cli.update {
        let version = tokio::task::spawn_blocking(|| ani_tui::update::install(true)).await??;
        println!("Updated to {version}");
        return Ok(());
    }
    let path = match cli.config {
        Some(path) => path,
        None => Config::path()?,
    };
    let mut config = Config::load_from(&path)?;
    if cli.setup {
        config.ui.setup_done = false;
    }
    if let Some(output) = cli.test_video {
        return test_video(&config, output.map(TerminalVideo::from));
    }
    let db = Arc::new(Database::open_default()?);
    let registry = Registry::new(&config.sources);
    let mut app = App::new(config, db, registry);
    app.set_config_path(path);
    if let Some(query) = cli.query {
        app.start_search_with(query);
    }
    let mut terminal = ratatui::init();
    let _ = ratatui::crossterm::execute!(
        std::io::stdout(),
        ratatui::crossterm::event::EnableBracketedPaste
    );
    let result = app.run(&mut terminal).await;
    let _ = ratatui::crossterm::execute!(
        std::io::stdout(),
        ratatui::crossterm::event::DisableBracketedPaste
    );
    ratatui::restore();
    result
}

fn test_video(config: &Config, output: Option<TerminalVideo>) -> Result<()> {
    let options = ani_tui::player::video::Options {
        output: output
            .or(config.player.terminal_video)
            .unwrap_or(TerminalVideo::Kitty),
        quality: config.player.video_quality,
        cell: None,
        truecolor: ani_tui::ui::theme::truecolor(&config.ui),
        compress: config.player.kitty_compress,
        accent: ratatui::style::Color::Red,
    };
    let mut terminal = ratatui::init();
    let result =
        ani_tui::player::video::test(&mut terminal, config.player.command.as_deref(), &options);
    ratatui::restore();
    let stats = result?;
    let (decoded, shown) = stats.fps();
    println!(
        "{:?}: mpv drew {} frames ({decoded:.1}/s), {} reached the screen ({shown:.1}/s, {:.0}%), {} KB a frame",
        options.output,
        stats.decoded,
        stats.shown,
        stats.delivered() * 100.0,
        stats.bytes / stats.shown.max(1) / 1024
    );
    Ok(())
}

/// Warnings go to a file: the screen belongs to the interface.
fn log_to_file() {
    let path = ani_tui::paths::cache_dir().join("ani-tui.log");
    if let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
    {
        let _ = tracing_subscriber::fmt()
            .with_writer(std::sync::Mutex::new(file))
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .try_init();
    }
}
