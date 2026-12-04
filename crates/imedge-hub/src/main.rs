//! The program `imedge-hub`: runs the hub, a program of its own beside the edge's program
//! `imedge` (ARC-roles-by-composition §5).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use imedge_adapter_admin::{flags_text, shared_name_ok, tenant_name_ok};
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
    /// Manage the tenants: list them, create one, rename one, or delete one that holds nothing.
    /// The command reaches the running hub over its admin socket.
    Tenant {
        #[command(subcommand)]
        action: TenantAction,
        /// The configuration file of the hub, which names its admin socket.
        #[arg(long, default_value = config::DEFAULT_PATH, global = true)]
        config: PathBuf,
    },
    /// Manage the API tokens of the REST interface: issue one, bound to one tenant and one role,
    /// list them, or revoke one at once. The command reaches the running hub over its admin
    /// socket; the hub keeps a token's hash alone and shows the token once, when it issues it.
    Token {
        #[command(subcommand)]
        action: TokenAction,
        /// The configuration file of the hub, which names its admin socket.
        #[arg(long, default_value = config::DEFAULT_PATH, global = true)]
        config: PathBuf,
    },
    /// Manage the shared lifecycles, which every tenant reads and references and no token writes:
    /// list them, create one, or change one. A name that a lifecycle of any tenant holds,
    /// regardless of case, is refused. The command reaches the running hub over its admin socket.
    Lifecycle {
        #[command(subcommand)]
        action: SharedAction<LifecycleFlags>,
        /// The configuration file of the hub, which names its admin socket.
        #[arg(long, default_value = config::DEFAULT_PATH, global = true)]
        config: PathBuf,
    },
    /// Manage the shared environments, as the shared lifecycles.
    Environment {
        #[command(subcommand)]
        action: SharedAction<EnvironmentFlags>,
        /// The configuration file of the hub, which names its admin socket.
        #[arg(long, default_value = config::DEFAULT_PATH, global = true)]
        config: PathBuf,
    },
    /// Manage the nodes: move one to another tenant. The command reaches the running hub over its
    /// admin socket.
    Node {
        #[command(subcommand)]
        action: NodeAction,
        /// The configuration file of the hub, which names its admin socket.
        #[arg(long, default_value = config::DEFAULT_PATH, global = true)]
        config: PathBuf,
    },
    /// Write a consistent copy of the central inventory into a directory, as inventory.db, and
    /// the token file beside it, as api-tokens:
    /// through the running hub over its admin socket, or from the database while no hub runs.
    /// The copy never holds the key of the credentials; the command prints the key id it needs.
    Backup {
        /// The directory of the copy; it is created where it does not exist.
        directory: PathBuf,
        /// The configuration file of the hub, which names its state directory and admin socket.
        #[arg(long, default_value = config::DEFAULT_PATH)]
        config: PathBuf,
    },
    /// Manage the key of the credentials at rest, the file keys/credential.key of the state
    /// directory.
    CredentialKey {
        #[command(subcommand)]
        action: CredentialKeyAction,
        /// The configuration file of the hub, which names its state directory and admin socket.
        #[arg(long, default_value = config::DEFAULT_PATH, global = true)]
        config: PathBuf,
    },
}

#[derive(Subcommand)]
enum CredentialKeyAction {
    /// Replace the key that seals the credentials at rest while the hub is stopped: seal every
    /// secret anew with a new key and delete the old key; print the old and the new key id. A
    /// backup made before needs the old key, so archive it first where such backups matter.
    Rotate,
}

#[derive(Subcommand)]
enum TenantAction {
    /// List the tenants: UUID and name.
    List,
    /// Create a tenant and print its UUID.
    Create { name: String },
    /// Rename a tenant.
    Rename { tenant: uuid::Uuid, name: String },
    /// Delete a tenant that holds no object and no token.
    Delete { tenant: uuid::Uuid },
}

#[derive(Subcommand)]
enum SharedAction<F: clap::Args + Flags> {
    /// List the shared ones: UUID, flags, and name.
    List,
    /// Create a shared one and print its UUID; a flag it does not name takes its default.
    Create {
        name: String,
        #[command(flatten)]
        flags: F,
    },
    /// Change the flags, and with --name the name, of a shared one.
    Change {
        id: uuid::Uuid,
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        flags: F,
    },
}

/// The flags a command names, each with its value.
trait Flags {
    fn named(&self) -> Vec<(&'static str, bool)>;
}

/// The flags of a lifecycle, each y or n.
#[derive(clap::Args)]
struct LifecycleFlags {
    /// Whether a target may be put in it, y or n; a create takes y where not named.
    #[arg(long, value_parser = clap::builder::BoolishValueParser::new())]
    enabled: Option<bool>,
    /// Whether its targets raise alarms; a create takes n where not named.
    #[arg(long, value_parser = clap::builder::BoolishValueParser::new())]
    alarming: Option<bool>,
    /// Whether its targets are polled; a create takes n where not named.
    #[arg(long, value_parser = clap::builder::BoolishValueParser::new())]
    monitoring: Option<bool>,
    /// Whether its targets take part in discovery; a create takes n where not named.
    #[arg(long, value_parser = clap::builder::BoolishValueParser::new())]
    discovery: Option<bool>,
}

impl Flags for LifecycleFlags {
    fn named(&self) -> Vec<(&'static str, bool)> {
        [
            ("enabled", self.enabled),
            ("alarming", self.alarming),
            ("monitoring", self.monitoring),
            ("discovery", self.discovery),
        ]
        .into_iter()
        .filter_map(|(flag, on)| on.map(|on| (flag, on)))
        .collect()
    }
}

/// The flag of an environment, y or n.
#[derive(clap::Args)]
struct EnvironmentFlags {
    /// Whether a target may be put in it, y or n; a create takes y where not named.
    #[arg(long, value_parser = clap::builder::BoolishValueParser::new())]
    enabled: Option<bool>,
}

impl Flags for EnvironmentFlags {
    fn named(&self) -> Vec<(&'static str, bool)> {
        self.enabled.map(|on| ("enabled", on)).into_iter().collect()
    }
}

/// The request of a shared lifecycle or environment, of the kind `kind`.
fn shared_request<F: clap::Args + Flags>(
    kind: &str,
    action: SharedAction<F>,
) -> Result<String, String> {
    Ok(match action {
        SharedAction::List => format!("{kind}s"),
        SharedAction::Create { name, flags } => format!(
            "{kind}-create {} {}",
            flags_text(&flags.named()),
            shared_name_ok(&name)?
        ),
        SharedAction::Change { id, name, flags } => {
            let name = name
                .as_deref()
                .map(shared_name_ok)
                .transpose()?
                .map_or_else(String::new, |n| format!(" {n}"));
            format!("{kind}-change {id} {}{name}", flags_text(&flags.named()))
        }
    })
}

#[derive(Subcommand)]
enum NodeAction {
    /// Move a node to a tenant, its UUID or `default`. The hub refuses while a target or a
    /// discovery candidate of another tenant names the node.
    Move { node: uuid::Uuid, tenant: String },
}

#[derive(Subcommand)]
enum TokenAction {
    /// Issue a token of a tenant, its UUID or `default`, and a role, `read` or `admin`, and print
    /// it once. Without --expires, the token does not expire.
    Issue {
        tenant: String,
        role: String,
        /// The token's lifetime, such as 3600s, 90m, 12h, or 90d; an expired token is refused as
        /// a revoked one is.
        #[arg(long, value_parser = imedge_adapter_admin::tokens::parse_lifetime)]
        expires: Option<std::time::Duration>,
    },
    /// List the tokens: id, tenant, and role, and when a token expires or that it expired.
    List,
    /// Revoke a token by its id, at once.
    Revoke { id: uuid::Uuid },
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
        Command::CredentialKey {
            action: CredentialKeyAction::Rotate,
            config,
        } => {
            let config = HubConfig::load(&config).map_err(|e| e.to_string())?;
            let (old, new) = composition::rotate_credential_key(&config)?;
            println!(
                "imedge-hub: the key of the credentials was {old} and is {new}; the old key is \
                 deleted"
            );
            Ok(())
        }
        Command::Stream {
            node,
            clear,
            config,
        } => stream(&config, node, clear),
        Command::Tenant { action, config } => {
            let request = match action {
                TenantAction::List => "tenants".to_owned(),
                TenantAction::Create { name } => {
                    format!("tenant-create {}", tenant_name_ok(&name)?)
                }
                TenantAction::Rename { tenant, name } => {
                    format!("tenant-rename {tenant} {}", tenant_name_ok(&name)?)
                }
                TenantAction::Delete { tenant } => format!("tenant-delete {tenant}"),
            };
            administer(&config, &request)
        }
        Command::Lifecycle { action, config } => {
            administer(&config, &shared_request("lifecycle", action)?)
        }
        Command::Environment { action, config } => {
            administer(&config, &shared_request("environment", action)?)
        }
        Command::Node {
            action: NodeAction::Move { node, tenant },
            config,
        } => administer(&config, &format!("node-move {node} {tenant}")),
        Command::Token { action, config } => match action {
            TokenAction::Issue {
                tenant,
                role,
                expires,
            } => {
                let lifetime = expires.map_or_else(String::new, |l| format!(" {}", l.as_secs()));
                let answer = ask(&config, &format!("token-issue {tenant} {role}{lifetime}"))?;
                let mut parts = answer.first().map(|a| a.split(' ')).into_iter().flatten();
                let (Some(id), Some(token)) = (parts.next(), parts.next()) else {
                    return Err("the hub answered no token".into());
                };
                let expiry = match parts.next().map(str::parse::<u64>) {
                    None => "does not expire".to_owned(),
                    Some(Ok(at)) => format!("expires {}", imedge_adapter_admin::tokens::utc(at)),
                    Some(Err(_)) => return Err("the hub answered no expiry".into()),
                };
                println!(
                    "token {id} of the tenant {tenant}, role {role}, {expiry}; shown this once:"
                );
                println!("{token}");
                Ok(())
            }
            TokenAction::List => administer(&config, "tokens"),
            TokenAction::Revoke { id } => administer(&config, &format!("token-revoke {id}")),
        },
    }
}

/// Sends a request over the admin socket and prints each line of its answer.
fn administer(path: &Path, request: &str) -> Result<(), String> {
    for line in ask(path, request)? {
        println!("{}", printable(&line));
    }
    Ok(())
}

fn ask(path: &Path, request: &str) -> Result<Vec<String>, String> {
    let config = HubConfig::load(path).map_err(|e| e.to_string())?;
    imedge_adapter_admin::request(&config.hub.admin_socket, request).map_err(|e| e.to_string())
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
    let (way, key) = composition::back_up(&config, directory)?;
    let how = match way {
        composition::BackupWay::ThroughTheHub => "the running hub wrote it",
        composition::BackupWay::WithoutAHub => "no hub runs, so it was copied from the database",
    };
    println!(
        "imedge-hub: the backup is {} with the tokens beside it; {how}",
        directory.join(imedge_adapter_sqlite::DATABASE).display()
    );
    if let Some(key) = key {
        println!(
            "imedge-hub: its credentials need the key {key}, which the backup does not hold; \
             a restore puts back the key file of that key id as keys/{} of the state directory",
            imedge_adapter_sqlite::KEY_FILE
        );
    }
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
