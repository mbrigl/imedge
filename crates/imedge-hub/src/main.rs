//! The program `imedge-hub`: runs the hub, a program of its own beside the edge's program
//! `imedge` (ARC-roles-by-composition §5).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use imedge_app::text::printable;
use imedge_hub::composition;
use imedge_hub::config::{self, HubConfig};

#[derive(Parser)]
#[command(name = "imedge-hub", version, about = "The IMEdge hub")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the hub until SIGTERM or SIGINT, reporting readiness to systemd.
    Run {
        /// The configuration file, of the role hub.
        #[arg(long, default_value = config::DEFAULT_PATH)]
        config: PathBuf,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("imedge-hub: {}", printable(&message));
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<(), String> {
    match command {
        Command::Run { config } => run_hub(&config),
    }
}

fn run_hub(path: &Path) -> Result<(), String> {
    let config = HubConfig::load(path).map_err(|e| e.to_string())?;
    eprintln!(
        "imedge-hub: hub {} ({}) starts",
        config.node.name, config.node.uuid
    );
    composition::run(&config).map_err(|e| e.to_string())?;
    eprintln!("imedge-hub: stopped");
    Ok(())
}
