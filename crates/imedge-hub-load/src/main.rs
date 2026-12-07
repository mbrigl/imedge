//! The program `imedge-hub-load`: the change sources of the hub's benchmark, which
//! `bench/baseline.py` starts and whose figures it reads as one JSON document on standard output.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
use imedge_hub_load::{Hub, LoadPlan, backlog, load, read_pki};
use serde_json::json;

#[derive(Parser)]
#[command(
    name = "imedge-hub-load",
    about = "Change sources for the hub's benchmark"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Where the hub is and the certificates of the sources.
#[derive(Args)]
struct Link {
    /// The hub link of the hub, host:port.
    #[arg(long)]
    hub: String,
    /// A DNS name of the hub's certificate.
    #[arg(long, default_value = "imedge-hub")]
    hub_name: String,
    /// The directory with ca.pem and nodes/<uuid>.pem and .key.
    #[arg(long)]
    pki: PathBuf,
    /// The first node of the directory, in the order of their UUIDs.
    #[arg(long, default_value_t = 0)]
    first: usize,
}

#[derive(Subcommand)]
enum Command {
    /// One node holds a backlog before the hub reads it; times how fast the hub stores it.
    Backlog {
        #[command(flatten)]
        link: Link,
        /// The changes of the backlog.
        #[arg(long, default_value_t = 200_000)]
        changes: u64,
        /// Seconds the hub may take at most.
        #[arg(long, default_value_t = 1800)]
        at_most: u64,
    },
    /// Nodes push changes at a rate; samples how far each node's stored position lags.
    Load {
        #[command(flatten)]
        link: Link,
        #[arg(long, default_value_t = 100)]
        nodes: usize,
        /// Changes per second over all nodes.
        #[arg(long, default_value_t = 1000.0)]
        rate: f64,
        #[arg(long, default_value_t = 600)]
        seconds: u64,
        /// The lag in seconds at or below which a node counts as drained.
        #[arg(long, default_value_t = 2.0)]
        drained_below: f64,
        /// Seconds the drain is watched at most.
        #[arg(long, default_value_t = 120)]
        drain_at_most: u64,
    },
}

fn main() -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("imedge-hub-load: {e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(Cli::parse().command)) {
        Ok(report) => {
            println!("{report}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("imedge-hub-load: {e}");
            ExitCode::FAILURE
        }
    }
}

fn hub(link: &Link, count: usize) -> std::io::Result<(Hub, Vec<imedge_hub_load::Node>)> {
    let (roots, nodes) = read_pki(&link.pki, link.first, count)?;
    let hub = Hub {
        address: link.hub.clone(),
        name: link.hub_name.clone(),
        roots: Arc::new(roots),
    };
    Ok((hub, nodes))
}

async fn run(command: Command) -> std::io::Result<serde_json::Value> {
    match command {
        Command::Backlog {
            link,
            changes,
            at_most,
        } => {
            let (hub, mut nodes) = hub(&link, 1)?;
            let node = nodes.remove(0);
            let run = backlog(&hub, node, changes, Duration::from_secs(at_most)).await?;
            Ok(json!({
                "node": run.node.to_string(),
                "changes": run.changes,
                "seconds": run.seconds,
                "changes_per_s": run.changes as f64 / run.seconds,
                "stored": run.stored.to_string(),
                "newest": run.newest.to_string(),
            }))
        }
        Command::Load {
            link,
            nodes,
            rate,
            seconds,
            drained_below,
            drain_at_most,
        } => {
            let (hub, nodes) = hub(&link, nodes)?;
            let count = nodes.len();
            let plan = LoadPlan {
                rate,
                duration: Duration::from_secs(seconds),
                drained_below_s: drained_below,
                drain_at_most: Duration::from_secs(drain_at_most),
            };
            let run = load(&hub, nodes, plan).await?;
            Ok(json!({
                "nodes": count,
                "rate": rate,
                "pushed": run.pushed,
                "seconds": run.seconds,
                "lag_max_s": run.lag_max_s,
                "lag_max_node": run.lag_max_node.map(|u| u.to_string()),
                "lag_by_second": run.lag_by_second,
                "drained_below_s": drained_below,
                "drain_s": run.drain_s,
                "positions": run.positions.iter().map(|(u, stored, newest)| json!({
                    "node": u.to_string(),
                    "stored": stored.to_string(),
                    "newest": newest.to_string(),
                })).collect::<Vec<_>>(),
            }))
        }
    }
}
