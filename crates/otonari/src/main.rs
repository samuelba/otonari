//! Otonari's desktop app.

mod app;
mod desktop;
mod link;
mod paths;

use std::path::PathBuf;

use anyhow::Context as _;
use clap::{Parser, Subcommand};
use otonari_engine::{Config, Engine, Store, soloist};
use otonari_update::Origin;
use tracing_subscriber::EnvFilter;

pub const APP_ID: &str = "dev.samuelba.Otonari";
/// Graphics drivers warn about things nobody can do anything about.
const DEFAULT_LOG: &str =
    "error,otonari=warn,otonari_engine=warn,otonari_soloist=warn,otonari_sonos=warn";

/// One player for Spotify and Sonos.
#[derive(Debug, Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    task: Option<Job>,
    /// Where settings and logins are kept
    #[arg(long, global = true, value_name = "FOLDER")]
    data: Option<PathBuf>,
    /// Show everything, but change nothing: no music, no volume, no settings
    #[arg(long)]
    look_only: bool,
}

#[derive(Debug, Subcommand)]
enum Job {
    /// Connect an AI agent with the Otonari that is open. Agents start this themselves
    Mcp,
    /// Install the latest release, when Otonari came from its install command
    SelfUpdate,
}

async fn update_itself() -> anyhow::Result<()> {
    let origin = Origin::of(&desktop::program::path()?);
    let Origin::Script { installed } = origin else {
        anyhow::bail!("Otonari did not come from its install command, update it the way it came");
    };
    let Some(release) = otonari_update::newer().await? else {
        println!("Otonari {} is the latest version", otonari_update::CURRENT);
        return Ok(());
    };
    let version = release.version;
    if installed.is_none_or(|installed| installed < version) {
        println!("Installing Otonari {version}…");
        otonari_update::install(&version).await?;
    }
    println!("Otonari {version} is installed. If it is open, restart it to use this version");
    Ok(())
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_LOG)),
        )
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    let cache = match &cli.data {
        Some(folder) => Some(folder.join("cache")),
        None => paths::cache(),
    };
    let folder = cli.data.or_else(paths::data);
    let folder = folder.context("there is no home folder to keep the settings in")?;
    match cli.task {
        Some(Job::Mcp) => return desktop::agent::relay(&folder),
        Some(Job::SelfUpdate) => {
            return tokio::runtime::Runtime::new()?.block_on(update_itself());
        }
        None => {}
    }
    let store = Store::open(&folder).context("cannot open the settings folder")?;
    let runtime = tokio::runtime::Runtime::new()?;
    let Some(_only_one) = store.lock()? else {
        // The window that is open could change things.
        anyhow::ensure!(
            !cli.look_only,
            "Otonari is already running, close it to look only"
        );
        return runtime
            .block_on(desktop::mpris::raise_the_other())
            .context("Otonari is already running, but its window did not come up");
    };
    let _inside = runtime.enter();
    // Starting Soloist would already add a device to somebody's Spotify.
    let local = (!cli.look_only).then(|| soloist::Config::new("Otonari"));
    let config = Config {
        local: local.flatten(),
        cache,
        ..Config::new(store)
    };
    let engine = Engine::start(config).context("cannot start")?;
    let link = if cli.look_only {
        link::Link::only_looking(engine.clone())
    } else {
        link::Link::new(engine.clone())
    };
    let done = app::run(link, &folder);
    runtime.block_on(engine.close());
    if done? == app::Next::StartAgain {
        return Err(desktop::program::start_again()).context("cannot start Otonari again");
    }
    Ok(())
}
