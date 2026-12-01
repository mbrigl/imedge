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
    /// Show how far the hub wrote the change stream of a node, and the error that stopped it;
    /// with --clear, clear that error first, so that the hub reads the stream on within 12
    /// seconds. The command reaches the running hub over its admin socket.
    Stream {
        /// The node's UUID.
        node: uuid::Uuid,
        /// Clear the error that stopped the stream.
        #[arg(long)]
        clear: bool,
        /// The configuration file of the hub, which names its admin socket.
        #[arg(long, default_value = config::DEFAULT_PATH)]
        config: PathBuf,
    },
    /// Write a consistent copy of the central inventory into a directory, as inventory.db:
    /// through the running hub over its admin socket, or from the database while no hub runs.
    Backup {
        /// The directory of the copy; it is created where it does not exist.
        directory: PathBuf,
        /// The configuration file of the hub, which names its state directory and admin socket.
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
        Command::Backup { directory, config } => back_up(&config, &directory),
        Command::Stream {
            node,
            clear,
            config,
        } => stream(&config, node, clear),
    }
}

fn stream(path: &Path, node: uuid::Uuid, clear: bool) -> Result<(), String> {
    let config = HubConfig::load(path).map_err(|e| e.to_string())?;
    let state = imedge_adapter_admin::request_stream(&config.hub.admin_socket, node, clear)
        .map_err(|e| e.to_string())?;
    match state.error {
        None => println!("{node}: written up to {}, flowing", state.position),
        Some(error) => println!("{node}: written up to {}, stopped: {error}", state.position),
    }
    Ok(())
}

fn back_up(path: &Path, directory: &Path) -> Result<(), String> {
    let config = HubConfig::load(path).map_err(|e| e.to_string())?;
    let way = composition::back_up(&config, directory)?;
    let how = match way {
        composition::BackupWay::ThroughTheHub => "the running hub wrote it",
        composition::BackupWay::WithoutAHub => "no hub runs, so it was copied from the database",
    };
    println!(
        "imedge-hub: the backup is {}; {how}",
        directory.join(imedge_adapter_sqlite::DATABASE).display()
    );
    Ok(())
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
