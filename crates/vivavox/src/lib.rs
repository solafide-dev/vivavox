//! The VivaVox command-line program: runs headless, lists devices, shows the config.
//! Used by the `vivavox` program and by the desktop app when it runs headless.

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use vivavox_core::{build, config, init_logging, SourceKind};

#[derive(Parser)]
#[command(
    name = "vivavox",
    version,
    about = "VivaVox: a simple audio recorder with an HTTP API"
)]
struct Cli {
    /// Run without a window.
    #[arg(long)]
    headless: bool,
    /// Use this config file instead of the one in the OS config folder.
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// Use a generated tone instead of a real input, for testing without a sound card.
    #[arg(long, global = true)]
    fake_audio: bool,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the recorder and API (the default).
    Run,
    /// List input devices.
    Devices,
    /// Print the config file path.
    ConfigPath,
    /// Print the config, creating it with defaults if missing.
    ShowConfig,
}

/// Parses the command line and runs it.
pub fn run_cli() -> Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run())
}

async fn run() -> Result<()> {
    init_logging();
    let cli = Cli::parse();
    let kind = if cli.fake_audio || std::env::var("VIVAVOX_FAKE_AUDIO").is_ok() {
        SourceKind::Fake
    } else {
        SourceKind::Device
    };
    match cli.command.unwrap_or(Cmd::Run) {
        Cmd::Run => {
            let (rec, path) = build(cli.config, kind)?;
            eprintln!("config: {}", path.display());
            vivavox_core::api::serve(rec).await
        }
        Cmd::Devices => {
            let (rec, _) = build(cli.config, kind)?;
            for d in rec.devices()? {
                println!(
                    "{}{}",
                    d.name,
                    if d.is_default { "  (default)" } else { "" }
                );
            }
            Ok(())
        }
        Cmd::ConfigPath => {
            println!(
                "{}",
                cli.config
                    .unwrap_or_else(config::default_config_path)
                    .display()
            );
            Ok(())
        }
        Cmd::ShowConfig => {
            let path = cli.config.unwrap_or_else(config::default_config_path);
            let c = config::load_or_create(&path)?;
            print!("{}", toml::to_string_pretty(&c)?);
            Ok(())
        }
    }
}
