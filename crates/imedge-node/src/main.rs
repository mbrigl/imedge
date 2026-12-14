//! The program `imedge`: runs the node, creates a configuration, imports one of a PHP node,
//! switches a PHP edge node to this node, keeps the PHP node's certificate commands for the
//! node's own key and certificates, changes the hub the node follows and accepts the Rust hub
//! (`hub follow`, `hub accept`), and calls a method of a running node over its local socket, as
//! the PHP node's `rpc` command does. The commands of the PHP mesh, `migrate-php`, `csr`,
//! `certificate`, and `trust`, need the Cargo feature `php-hub`.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
#[cfg(feature = "php-hub")]
use imedge_adapter_php_hub::hub_db::HubDatabase;
use imedge_app::text::printable;
#[cfg(feature = "php-hub")]
use imedge_domain::StreamPosition;
use imedge_domain::{NodeIdentity, NodeRole};
use imedge_node::config::{self, Config};
use imedge_node::service_user::{AsRoot, ServiceUser, given_as};
use imedge_node::{certificates, composition, hub_command, import_php, output};
#[cfg(feature = "php-hub")]
use imedge_node::{migrate_php, peer_links};

#[derive(Parser)]
#[command(name = "imedge", version, about = "The IMEdge node")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the node until SIGTERM or SIGINT, reporting readiness to systemd.
    Run {
        /// The configuration file.
        #[arg(long, default_value = config::DEFAULT_PATH)]
        config: PathBuf,
    },
    /// Write the configuration of a new node, with a new UUID.
    Init {
        /// The name of the node; the host name by default.
        #[arg(long)]
        name: Option<String>,
        /// The node role: edge, the one role imedge runs; the hub runs as imedge-hub.
        #[arg(long, default_value = "edge")]
        role: NodeRole,
        #[command(flatten)]
        output: Output,
    },
    /// Translate the configuration of a PHP node into the TOML file.
    ImportPhp {
        /// The home directory of the PHP node's user.
        #[arg(long, default_value = import_php::DEFAULT_HOME)]
        home: PathBuf,
        /// An environment file of the PHP node's unit, read for IMEDGE_SOCKET; repeatable. By
        /// default /etc/default/imedge and /etc/sysconfig/imedge.
        #[arg(long = "env-file")]
        env_files: Vec<PathBuf>,
        /// The node role: edge, the one role imedge runs. A PHP node with the duties of a hub is
        /// refused; imedge-hub imports it, and --beside-hub the edge part of an all-in-one node.
        #[arg(long)]
        role: Option<NodeRole>,
        /// The edge part of a PHP node of the role all-in-one, whose hub part
        /// `imedge-hub migrate-php` imports: leave out the hub-only features, and bind
        /// /run/imedge-edge/node.sock beside the hub's socket.
        #[arg(long = "beside-hub")]
        beside_hub: bool,
        #[command(flatten)]
        output: Output,
    },
    #[cfg(feature = "php-hub")]
    /// Switch a stopped PHP edge node to this node: import its configuration and certificate,
    /// take over the RRD files of its metric stores, and start the change stream above the
    /// last position the hub stored for the node, which must not lie below the PHP node's last
    /// position. The PHP node's files stay as they are.
    MigratePhp {
        /// The home directory of the PHP node's user.
        #[arg(long, default_value = import_php::DEFAULT_HOME)]
        home: PathBuf,
        /// An environment file of the PHP node's unit, read for IMEDGE_SOCKET; repeatable. By
        /// default /etc/default/imedge and /etc/sysconfig/imedge.
        #[arg(long = "env-file")]
        env_files: Vec<PathBuf>,
        /// The node role: edge, the one role imedge runs. A PHP node with the duties of a hub is
        /// refused; imedge-hub imports it, and --beside-hub the edge part of an all-in-one node.
        #[arg(long)]
        role: Option<NodeRole>,
        /// The edge part of a PHP node of the role all-in-one, whose hub part
        /// `imedge-hub migrate-php` imports: leave out the hub-only features, and bind
        /// /run/imedge-edge/node.sock beside the hub's socket.
        #[arg(long = "beside-hub")]
        beside_hub: bool,
        /// The node UUID of the hub at an address the PHP node connects to, as ADDRESS=UUID;
        /// one for each address.
        #[arg(long = "peer", value_parser = parse_peer)]
        peers: Vec<(String, uuid::Uuid)>,
        /// Where the node's key, certificate, and the hub's CA certificate go; `pki` in the
        /// home directory by default, the node's default with the PHP node's home.
        #[arg(long)]
        pki: Option<PathBuf>,
        /// The program that loads the PHP node's Redis dumps.
        #[arg(long = "redis-server", default_value = "redis-server")]
        redis_server: PathBuf,
        /// The position the hub stored for the node, as <ms>-<seq>, read at the hub once the
        /// PHP node has stopped; or the migration reads it with the client of --hub-mysql.
        #[arg(long = "hub-position", value_parser = parse_position)]
        hub_position: Option<StreamPosition>,
        /// The `mysql` client that reads the position the hub stored for the node from the
        /// hub's database; `mysql` where only --hub-mysql-option or --hub-database is given.
        #[arg(long = "hub-mysql")]
        hub_mysql: Option<String>,
        /// An argument of that client before its own, such as
        /// --hub-mysql-option=--defaults-file=/etc/imedge/compare.cnf; repeatable.
        #[arg(long = "hub-mysql-option", allow_hyphen_values = true)]
        hub_mysql_options: Vec<String>,
        /// The hub's database; `imedge` by default.
        #[arg(long = "hub-database")]
        hub_database: Option<String>,
        /// Migrate although the hub's position lies below the PHP node's last position, is not
        /// given, or cannot be read; the hub then misses the PHP node's entries in between.
        #[arg(long)]
        force: bool,
        /// The service user, by name or uid, which gets the files the migration writes, with the
        /// group of --group.
        #[arg(long, default_value = SERVICE_USER)]
        owner: String,
        #[command(flatten)]
        output: Output,
    },
    /// Print the node's certificate signing request, making its key first where it has none.
    Csr {
        /// The request of the key of [hub-link], for a certificate of the Rust hub's CA, in place
        /// of the key of the peer links of the PHP mesh.
        #[arg(long)]
        hub_link: bool,
        /// The configuration file.
        #[arg(long, default_value = config::DEFAULT_PATH)]
        config: PathBuf,
    },
    /// Store the node's certificate, signed by the CA, e.g. by `imedge sign` of a PHP hub.
    Certificate {
        /// The signed certificate, e.g. --cert "-----BEGIN CERTIFICATE-----...".
        #[arg(long, allow_hyphen_values = true)]
        cert: String,
        /// Store it as the certificate of [hub-link], a certificate of the Rust hub's CA, beside
        /// the certificate of the PHP mesh.
        #[arg(long)]
        hub_link: bool,
        /// The configuration file.
        #[arg(long, default_value = config::DEFAULT_PATH)]
        config: PathBuf,
    },
    /// Enroll the node at the Rust hub's CA with a one-time token, which `imedge-hub enrollment
    /// issue` printed, read from standard input: make a new key, receive the node's certificate
    /// of the hub's CA, and keep it with the CA certificate as those of [hub-link]. The node
    /// trusts the CA of the token's fingerprint and the hub of the token's UUID alone. Without
    /// [hub-link], the command adds the section with the hub's address and UUID. The certificate
    /// of the PHP hub's CA stays. The new key waits in <key>.pending until the certificate is
    /// written, so that a run after a lost answer sends it again with the same token. Run as
    /// root, the command gives the files it writes to the service user imedge, which renews them.
    Enroll {
        /// The hub's address, host:port, where the configuration has no [hub-link].
        #[arg(long)]
        address: Option<String>,
        /// The directory of the key and the certificates where the configuration has no
        /// [hub-link]; /var/lib/imedge/pki by default.
        #[arg(long)]
        pki: Option<PathBuf>,
        /// The configuration file.
        #[arg(long, default_value = config::DEFAULT_PATH)]
        config: PathBuf,
    },
    /// Change the hub the node follows, or accept the Rust hub it follows, in its configuration
    /// file; a running node takes the change into effect at once.
    Hub {
        #[command(subcommand)]
        command: HubCommand,
    },
    /// Call a method of the running node, or through it of another node, over its local socket.
    Rpc {
        /// The method, e.g. node.getConnections.
        #[arg(long)]
        command: String,
        /// The UUID of another node to call through this one.
        #[arg(long)]
        target: Option<uuid::Uuid>,
        /// The parameters as JSON, e.g. '["a.rrd"]' or '{"file": "a.rrd"}'.
        #[arg(long)]
        params: Option<String>,
        /// The local socket, which a member of its group may call without reading the
        /// configuration; by default the socket the configuration names.
        #[arg(long)]
        socket: Option<PathBuf>,
        /// The configuration file, which names the local socket.
        #[arg(long, default_value = config::DEFAULT_PATH)]
        config: PathBuf,
    },
    /// Trust a CA certificate for the peer links, and print the SHA-256 fingerprint of each.
    Trust {
        /// The CA certificate, e.g. --ca-cert "-----BEGIN CERTIFICATE-----...".
        #[arg(long = "ca-cert", alias = "caCert", allow_hyphen_values = true)]
        ca_cert: String,
        /// Make it the one CA of [hub-link], the Rust hub's, in place of a CA of the peer links of
        /// the PHP mesh.
        #[arg(long)]
        hub_link: bool,
        /// The configuration file.
        #[arg(long, default_value = config::DEFAULT_PATH)]
        config: PathBuf,
    },
}

/// The commands of the hubs the node follows.
#[derive(Subcommand)]
enum HubCommand {
    /// Follow the hub of the UUID: the Rust hub of [hub-link], or the PHP hub of [mesh.peers].
    /// The node takes the hub's assignment and refuses the other hub's calls that change it. The
    /// command refuses the PHP hub where an entry above the position it stored is gone.
    Follow {
        /// The node UUID of the hub.
        hub: uuid::Uuid,
        /// The configuration file.
        #[arg(long, default_value = config::DEFAULT_PATH)]
        config: PathBuf,
    },
    /// Accept the Rust hub the node follows: the node leaves out the PHP-hub adapter, its peer
    /// link to the PHP hub, and the PHP hub's floor of its change stream. Refused while the node
    /// follows the PHP hub.
    Accept {
        /// The configuration file.
        #[arg(long, default_value = config::DEFAULT_PATH)]
        config: PathBuf,
    },
}

/// Where a configuration goes.
#[derive(clap::Args)]
struct Output {
    /// The file to write; standard output by default. An existing file is never replaced.
    #[arg(long)]
    output: Option<PathBuf>,
    /// The group that may read the written file, the group the service runs as, by name or gid.
    #[arg(long, default_value = SERVICE_GROUP, requires = "output")]
    group: String,
}

/// The group of the service user of the unit `imedge`.
const SERVICE_GROUP: &str = "imedge";

/// The service user of the unit `imedge`.
const SERVICE_USER: &str = "imedge";

/// The result of `$run` on the peer links of the PHP mesh, which a build without the feature
/// `php-hub` does not have.
macro_rules! mesh {
    ($run:expr) => {{
        #[cfg(feature = "php-hub")]
        let ran = $run;
        #[cfg(not(feature = "php-hub"))]
        let ran = Err::<_, String>(
            "this build has no peer links of the PHP mesh; name --hub-link".into(),
        );
        ran
    }};
}

/// The commands `csr`, `certificate`, and `trust`, for the peer links of the PHP mesh or, with
/// `--hub-link`, for the hub link, whose files they give to the service user where they run as
/// root, their effective uid `euid` being 0, as `enroll` does. Each reads `--config` through the
/// walk first, trusting that user beside root, as `read` reads /etc/passwd and /etc/group
/// (SEC-root-walks-to-the-configuration §1, §2). Without `--hub-link`, run as root, each refuses
/// before it reads anything (SEC-mesh-commands-refuse-root).
fn certificate_command(
    command: Command,
    euid: u32,
    read: &dyn Fn(&str) -> std::io::Result<String>,
) -> Result<(), String> {
    refuse_mesh_as_root(&command, euid)?;
    let owner = owner_as(euid, read)?;
    let load = |config: &Path| Config::load_named(config, euid, owner);
    match command {
        Command::Csr { hub_link, config } => {
            let config = load(&config)?;
            let request = if hub_link {
                certificates::hub_link_csr(&config, euid, owner)?
            } else {
                mesh!(peer_links::csr(&config))?
            };
            print!("{request}");
            Ok(())
        }
        Command::Certificate {
            cert,
            hub_link,
            config,
        } => {
            let config = load(&config)?;
            if hub_link {
                certificates::store_hub_link_certificate(&config, &cert, euid, owner)?;
            } else {
                mesh!(peer_links::store_certificate(&config, &cert))?;
            }
            eprintln!("imedge: the certificate has been stored");
            Ok(())
        }
        Command::Trust {
            ca_cert,
            hub_link,
            config,
        } => {
            let config = load(&config)?;
            let fingerprints = if hub_link {
                vec![certificates::trust_hub_ca(&config, &ca_cert, euid, owner)?]
            } else {
                mesh!(peer_links::trust(&config, &ca_cert))?
            };
            eprintln!("imedge: the CA certificate is trusted");
            for fingerprint in fingerprints {
                println!("SHA-256 fingerprint of the CA: {fingerprint}");
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Refuses `csr`, `certificate`, and `trust` without `--hub-link` where they run as root, their
/// effective uid `euid` being 0 ([`given_as`]): they write the files of `[mesh]` by path, so the
/// operator runs them as the service user (SEC-mesh-commands-refuse-root).
fn refuse_mesh_as_root(command: &Command, euid: u32) -> Result<(), String> {
    let name = match command {
        Command::Csr { hub_link, .. } if !hub_link => "csr",
        Command::Certificate { hub_link, .. } if !hub_link => "certificate",
        Command::Trust { hub_link, .. } if !hub_link => "trust",
        _ => return Ok(()),
    };
    match given_as(euid, || Ok::<_, String>(()))? {
        Some(()) => Err(format!(
            "imedge {name} without --hub-link writes the files of [mesh] by path and does not run \
             as root: run it as the service user, as `runuser -u {SERVICE_USER} -- imedge {name}` \
             with the same options"
        )),
        None => Ok(()),
    }
}

/// The command `enroll`: reads the token from standard input, never from the command line, so
/// that no list of processes and no shell history holds it. Run as root, its effective uid `euid`
/// being 0, it gives its files to the service user, as `read` reads /etc/passwd and /etc/group,
/// and trusts that user beside root on the way to `--config`
/// (SEC-root-walks-to-the-configuration §2).
fn enroll(
    config: &std::path::Path,
    address: Option<&str>,
    pki: Option<&std::path::Path>,
    euid: u32,
    read: &dyn Fn(&str) -> std::io::Result<String>,
) -> Result<(), String> {
    let mut token = String::new();
    std::io::stdin()
        .read_line(&mut token)
        .map_err(|e| format!("cannot read the token from standard input: {e}"))?;
    let enrolled = enroll_with(config, address, pki, euid, read, &token);
    token.clear();
    let enrolled = enrolled?;
    if enrolled.repeated {
        eprintln!("imedge: sent the pending key of an earlier run again");
    }
    eprintln!(
        "imedge: enrolled at the hub {} with the roles {}; its CA has the SHA-256 fingerprint {}",
        enrolled.hub, enrolled.roles, enrolled.fingerprint
    );
    if enrolled.added_section {
        eprintln!(
            "imedge: added the section [hub-link] to {}",
            config.display()
        );
    }
    eprintln!("imedge: the node links to the hub with its new certificate from its next start");
    Ok(())
}

/// The enrollment of `enroll` with the token of the text `token`: run as root, its effective uid
/// `euid` being 0, it trusts the service user beside root on the way to `--config` and gives it its
/// files, as `read` reads /etc/passwd and /etc/group (SEC-root-walks-to-the-configuration §2).
fn enroll_with(
    config: &std::path::Path,
    address: Option<&str>,
    pki: Option<&std::path::Path>,
    euid: u32,
    read: &dyn Fn(&str) -> std::io::Result<String>,
    token: &str,
) -> Result<imedge_node::enrollment::Enrolled, String> {
    let destination = imedge_node::enrollment::Destination {
        address,
        pki,
        root: euid,
        owner: owner_as(euid, read)?,
    };
    imedge_node::enrollment::enroll(config, token, &destination)
}

/// The service user imedge of the group imedge, which gets the files a command writes where it
/// runs as root (`euid` 0, [`given_as`]), as `read` reads /etc/passwd and /etc/group; none
/// otherwise, where the files stay the command's user's and neither table is read.
fn owner_as(
    euid: u32,
    read: &dyn Fn(&str) -> std::io::Result<String>,
) -> Result<Option<ServiceUser>, String> {
    given_as(euid, || service_user(read))
}

/// Reads the table `path`, /etc/passwd or /etc/group.
fn read_table(path: &str) -> std::io::Result<String> {
    std::fs::read_to_string(path)
}

/// Whom `init` run as root, its effective uid `euid` being 0, trusts beside root on the way to
/// `--output`: the service user imedge, as `read` reads /etc/passwd and /etc/group, and only where
/// `--output` names a file; none otherwise (SEC-root-walks-named-paths §2).
fn init_trusts(
    output: &Output,
    euid: u32,
    read: &dyn Fn(&str) -> std::io::Result<String>,
) -> Result<Option<AsRoot>, String> {
    match output.output {
        Some(_) => Ok(owner_as(euid, read)?.map(AsRoot::Service)),
        None => Ok(None),
    }
}

/// The service user imedge of the group imedge, as `read` reads /etc/passwd and /etc/group.
fn service_user(read: &dyn Fn(&str) -> std::io::Result<String>) -> Result<ServiceUser, String> {
    let table = |path: &str| read(path).map_err(|e| format!("cannot read {path}: {e}"));
    let missing = |what: &str| {
        format!(
            "the {what} {SERVICE_USER} does not exist; run as root, the command trusts the \
             service user beside root on the way to --config or --output, and gives it the files \
             it writes for the node: make it with packaging/install.sh"
        )
    };
    let uid = id_of(&table("/etc/passwd")?, SERVICE_USER).ok_or_else(|| missing("user"))?;
    let gid = id_of(&table("/etc/group")?, SERVICE_GROUP).ok_or_else(|| missing("group"))?;
    Ok(ServiceUser { uid, gid })
}

/// The commands `hub follow` and `hub accept`, which trust the service user imedge beside root
/// where they run as root, their effective uid `euid` being 0, as `read` reads /etc/passwd and
/// /etc/group (SEC-root-walks-named-paths §2).
fn hub_command(
    command: HubCommand,
    euid: u32,
    read: &dyn Fn(&str) -> std::io::Result<String>,
) -> Result<(), String> {
    let service = || owner_as(euid, read);
    let (done, what) = match command {
        HubCommand::Follow { hub, config } => (
            hub_command::follow(&config, hub, euid, service()?)?,
            format!("follows the hub {hub}"),
        ),
        HubCommand::Accept { config } => (
            hub_command::accept(&config, euid, service()?)?,
            "has the Rust hub it follows accepted".to_owned(),
        ),
    };
    let when = if done.reloaded {
        "now"
    } else {
        "from its next start"
    };
    if done.written {
        eprintln!("imedge: the node {what} {when}");
    } else {
        eprintln!("imedge: the configuration held the setting already; the node {what} {when}");
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("imedge: {}", printable(&message));
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<(), String> {
    // The one read of the effective uid; a command run as root gives its files to the service
    // user (SEC-root-gives-what-it-made §2).
    let euid = nix::unistd::geteuid().as_raw();
    match command {
        Command::Run { config } => run_node(&config),
        Command::Init { name, role, output } => {
            config::runs_here(role).map_err(|e| e.to_string())?;
            let name = match name {
                Some(name) => name,
                None => read_trimmed("/proc/sys/kernel/hostname")?,
            };
            let uuid = read_trimmed("/proc/sys/kernel/random/uuid")?
                .parse()
                .map_err(|e| format!("the kernel gave no UUID: {e}"))?;
            let config = Config::new(NodeIdentity { uuid, name }, role);
            let as_root = init_trusts(&output, euid, &read_table)?;
            write_output(&output, &config.to_toml(), euid, as_root)
        }
        Command::ImportPhp {
            home,
            env_files,
            role,
            beside_hub,
            output,
        } => {
            let options = import_php::ImportOptions {
                env_files: env_files_or_default(env_files),
                role,
                beside_hub,
            };
            import_node(&home, &options, &output, euid)
        }
        #[cfg(feature = "php-hub")]
        Command::MigratePhp {
            home,
            env_files,
            role,
            beside_hub,
            peers,
            pki,
            redis_server,
            hub_position,
            hub_mysql,
            hub_mysql_options,
            hub_database,
            force,
            owner,
            output,
        } => {
            let options = migrate_php::MigrateOptions {
                import: import_php::ImportOptions {
                    env_files: env_files_or_default(env_files),
                    role,
                    beside_hub,
                },
                peers: peers.into_iter().collect(),
                pki: pki.unwrap_or_else(|| home.join("pki")),
                redis_server,
                hub: migrate_php::HubSource::of(
                    hub_database_client(hub_mysql, hub_mysql_options, hub_database),
                    hub_position,
                )?,
                force,
            };
            migrate(&home, &options, &owner, &output, euid)
        }
        Command::Enroll {
            address,
            pki,
            config,
        } => enroll(
            &config,
            address.as_deref(),
            pki.as_deref(),
            euid,
            &read_table,
        ),
        command @ (Command::Csr { .. } | Command::Certificate { .. } | Command::Trust { .. }) => {
            certificate_command(command, euid, &read_table)
        }
        Command::Hub { command } => hub_command(command, euid, &read_table),
        Command::Rpc {
            command,
            target,
            params,
            socket,
            config,
        } => {
            let socket = rpc_socket(socket, &config, euid, &read_table)?;
            rpc(&socket, &command, target, params.as_deref())
        }
    }
}

fn env_files_or_default(env_files: Vec<PathBuf>) -> Vec<PathBuf> {
    if env_files.is_empty() {
        import_php::DEFAULT_ENV_FILES
            .iter()
            .map(PathBuf::from)
            .collect()
    } else {
        env_files
    }
}

#[cfg(feature = "php-hub")]
/// The client of the hub's database the flags name, where any of them is given.
fn hub_database_client(
    program: Option<String>,
    options: Vec<String>,
    database: Option<String>,
) -> Option<HubDatabase> {
    if program.is_none() && options.is_empty() && database.is_none() {
        return None;
    }
    let default = HubDatabase::default();
    Some(HubDatabase {
        program: program.unwrap_or(default.program),
        options,
        database: database.unwrap_or(default.database),
    })
}

#[cfg(feature = "php-hub")]
/// A stream position from <ms>-<seq>, or <ms> alone.
fn parse_position(text: &str) -> Result<StreamPosition, String> {
    text.parse()
        .map_err(|_| format!("'{text}' is no stream position <ms>-<seq>"))
}

#[cfg(feature = "php-hub")]
/// An address and the node UUID of the hub there, from ADDRESS=UUID.
fn parse_peer(text: &str) -> Result<(String, uuid::Uuid), String> {
    let (address, uuid) = text
        .rsplit_once('=')
        .ok_or_else(|| format!("'{text}' is not ADDRESS=UUID"))?;
    let uuid = uuid
        .parse()
        .map_err(|e| format!("'{uuid}' is no UUID: {e}"))?;
    Ok((address.to_owned(), uuid))
}

/// Imports the PHP node under `home` and writes its configuration to `output`. Run as root, its
/// effective uid `euid` being 0, the import refuses a directory on the way to a file it reads
/// that every user may write to without the sticky bit, or that a user owns other than root and,
/// from the home down, the owner of `home`, which already controls its files ([`given_as`],
/// SEC-root-refuses-world-writable-directories §6, SEC-root-refuses-third-user-directories §4).
/// Each directory above `home` must be root's. The import gives nothing.
fn import_node(
    home: &Path,
    options: &import_php::ImportOptions,
    output: &Output,
    euid: u32,
) -> Result<(), String> {
    let as_root = given_as(euid, || import_php::home_of(home))?;
    let as_root = as_root.map(AsRoot::Home);
    let config = import_php::import(home, options, euid, as_root).map_err(|e| e.to_string())?;
    write_output(output, &config.to_toml(), euid, as_root)
}

#[cfg(feature = "php-hub")]
/// Migrates the PHP node under `home`, checking the configuration before anything is written
/// and writing it last, once its key, certificate, CA, state store, and RRD files are in place.
/// Run as root, its effective uid `euid` being 0, it gives what its walk made to the service user
/// `owner` and the group of `output` ([`migration_gives_to`]); run as another user, it gives
/// nothing, and still refuses a directory that user cannot enter or write to.
fn migrate(
    home: &Path,
    options: &migrate_php::MigrateOptions,
    owner: &str,
    output: &Output,
    euid: u32,
) -> Result<(), String> {
    let service = ServiceUser {
        uid: user_id(owner)?,
        gid: group_id(&output.group)?,
    };
    let given = migration_gives_to(euid, service);
    let owners = migrate_php::Owners {
        root: euid,
        service,
        given,
        helpers: given.map(|ServiceUser { uid, gid }| imedge_adapter_rrd::RunAs { uid, gid }),
    };
    let config = migrate_php::configuration(home, options, owners)?;
    let text = config.to_toml();
    let named = output
        .output
        .clone()
        .unwrap_or_else(|| PathBuf::from("<standard output>"));
    let as_root = given.map(AsRoot::Service);
    if let Some(path) = &output.output {
        imedge_node::output::check(path, euid, as_root)?;
    }
    Config::parse(&text, &named).map_err(|e| e.to_string())?;
    let migrated = migrate_php::migrate(home, &config, options, owners)?;
    write_output(output, &text, euid, as_root)?;
    for warning in &migrated.warnings {
        eprintln!("<4>imedge: {}", printable(warning));
    }
    match migrated.stream_above {
        Some(position) => eprintln!("imedge: the change stream starts above {position}"),
        None => eprintln!("imedge: the change stream starts above the position the hub asks from"),
    }
    eprintln!(
        "imedge: {} rows the PHP node wrote to the hub are held until the first complete poll \
         of their targets",
        migrated.rows
    );
    for (store, files) in &migrated.files {
        eprintln!(
            "imedge: the metric store {} keeps {files} RRD files of the PHP node",
            printable(&store.display().to_string())
        );
    }
    match given {
        Some(_) => eprintln!(
            "imedge: what the migration made belongs to {owner}:{}",
            output.group
        ),
        None => eprintln!(
            "imedge: run as another user than root, the migration gave nothing to {owner}:{}; \
             what it made stays yours",
            output.group
        ),
    }
    Ok(())
}

#[cfg(feature = "php-hub")]
/// The service user the migration gives what it made to: `service`, where it runs as root, its
/// effective uid `euid` being 0; none otherwise ([`given_as`]).
fn migration_gives_to(euid: u32, service: ServiceUser) -> Option<ServiceUser> {
    let Ok(given) = given_as(euid, || Ok::<_, std::convert::Infallible>(service));
    given
}

#[cfg(feature = "php-hub")]
/// The id of a user, read from /etc/passwd, or the uid `name` is, for a user /etc/passwd does
/// not list, as chown takes it.
fn user_id(name: &str) -> Result<u32, String> {
    let users = std::fs::read_to_string("/etc/passwd")
        .map_err(|e| format!("cannot read /etc/passwd: {e}"))?;
    id_of(&users, name).ok_or_else(|| {
        format!("the user '{name}' does not exist; give one with --owner, by name or uid")
    })
}

/// The id of the entry `name` of `table`, lines of fields split by `:` with the id third, as
/// /etc/passwd and /etc/group have them, or the number `name` is where no entry has that name.
fn id_of(table: &str, name: &str) -> Option<u32> {
    table
        .lines()
        .find_map(|line| {
            let mut fields = line.split(':');
            (fields.next() == Some(name)).then(|| fields.nth(1)?.parse().ok())?
        })
        .or_else(|| name.parse().ok())
}

/// The local socket `rpc` calls: `socket` where the operator named one, read from nothing;
/// otherwise the socket of the configuration `config`, read through the walk, which trusts the
/// service user beside root where the command runs as root, its effective uid `euid` being 0, as
/// `read` reads /etc/passwd and /etc/group (SEC-root-walks-to-the-configuration §1, §2).
fn rpc_socket(
    socket: Option<PathBuf>,
    config: &Path,
    euid: u32,
    read: &dyn Fn(&str) -> std::io::Result<String>,
) -> Result<PathBuf, String> {
    match socket {
        Some(socket) => Ok(socket),
        None => Ok(Config::load_named(config, euid, owner_as(euid, read)?)?
            .node
            .socket),
    }
}

fn load(path: &Path) -> Result<Config, String> {
    Config::load(path).map_err(|e| e.to_string())
}

fn run_node(path: &Path) -> Result<(), String> {
    let config = load(path)?;
    eprintln!(
        "imedge: node {} ({}) starts as {}",
        config.node.name, config.node.uuid, config.node.role
    );
    composition::run(&config, path).map_err(|e| e.to_string())?;
    eprintln!("imedge: stopped");
    Ok(())
}

/// Calls `method` over the local socket and prints the result as the PHP node's `rpc` command
/// does: a string as it is, true, false, and null in brackets, anything else as JSON.
fn rpc(
    socket: &Path,
    method: &str,
    target: Option<uuid::Uuid>,
    params: Option<&str>,
) -> Result<(), String> {
    let params = match params {
        Some(text) => serde_json::from_str(text).map_err(|e| format!("--params: {e}"))?,
        None => serde_json::Value::Null,
    };
    let answer = imedge_adapter_compat::client::call(socket, method, params, target)
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{method}: {} ({})", e.message, e.code))?;
    match answer {
        serde_json::Value::String(text) => println!("{text}"),
        serde_json::Value::Bool(true) => println!("(true)"),
        serde_json::Value::Bool(false) => println!("(false)"),
        serde_json::Value::Null => println!("(null)"),
        other => println!(
            "{}",
            serde_json::to_string_pretty(&other).map_err(|e| e.to_string())?
        ),
    }
    Ok(())
}

fn read_trimmed(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path)
        .map(|s| s.trim().to_owned())
        .map_err(|e| format!("cannot read {path}: {e}"))
}

/// Writes the configuration to standard output, or to a new file readable by its owner and the
/// group of the service only, since it may hold credentials. The file is written through the
/// walk, which follows no link; run as root, its effective uid `euid` being 0, the command
/// refuses a directory on the way that a user it does not trust, as `as_root` names, could
/// replace the file in (SEC-root-walks-named-paths).
fn write_output(
    output: &Output,
    text: &str,
    euid: u32,
    as_root: Option<AsRoot>,
) -> Result<(), String> {
    let Some(path) = &output.output else {
        return std::io::stdout()
            .write_all(text.as_bytes())
            .map_err(|e| format!("cannot write the configuration: {e}"));
    };
    let gid = group_id(&output.group)?;
    output::write(path, text, gid, euid, as_root)
}

/// The id of a group, read from /etc/group, or the gid `name` is, for a group /etc/group does
/// not list.
fn group_id(name: &str) -> Result<u32, String> {
    let groups = std::fs::read_to_string("/etc/group")
        .map_err(|e| format!("cannot read /etc/group: {e}"))?;
    id_of(&groups, name).ok_or_else(|| {
        format!("the group '{name}' does not exist; give one with --group, by name or gid")
    })
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use std::path::PathBuf;

    use imedge_node::import_php;

    use super::{AsRoot, Cli, Output, ServiceUser, id_of, import_node, owner_as, write_output};

    // The review of 2026-11-29: a user or group the files of /etc do not list, such as one of
    // LDAP alone, is named by its number, as chown takes it; a name the files list wins.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn a_user_or_group_is_named_by_name_or_number() {
        let table = "root:x:0:0::/root:/bin/sh\nimedge:x:981:981::/var/lib/imedge:/sbin/nologin\n\
                     1000:x:1001:1001::/:/bin/sh\n";
        assert_eq!(id_of(table, "imedge"), Some(981));
        assert_eq!(id_of(table, "4242"), Some(4242));
        assert_eq!(id_of(table, "1000"), Some(1001));
        assert_eq!(id_of(table, "nobody-here"), None);
    }

    // Decision 43 of the hub's pull request: run as root, `imedge enroll` gives its files to
    // the service user imedge of the group imedge, and refuses where either does not exist; run
    // as another user, it gives them to nobody and reads neither file. SEC-root-gives-what-it-made
    // §2: `migrate-php` gives what it made to the user of `--owner` where the uid is 0 alone.
    // Verifies: API-node-renews-over-hub-link, SEC-root-gives-what-it-made
    #[test]
    fn the_files_of_a_command_run_as_root_go_to_the_service_user() {
        let tables = |passwd: &'static str, group: &'static str| {
            move |path: &str| match path {
                "/etc/passwd" => Ok(passwd.to_owned()),
                "/etc/group" => Ok(group.to_owned()),
                _ => Err(std::io::Error::other("no such table")),
            }
        };
        let users = "root:x:0:0::/root:/bin/sh\nimedge:x:981:981::/var/lib/imedge:/sbin/nologin\n";
        let groups = "root:x:0:\nwheel:x:10:\nimedge:x:975:\n";
        assert_eq!(
            owner_as(0, &tables(users, groups)),
            Ok(Some(ServiceUser { uid: 981, gid: 975 }))
        );
        let unread = |_: &str| -> std::io::Result<String> { panic!("read as another user") };
        assert_eq!(owner_as(1000, &unread), Ok(None));
        let no_user = owner_as(0, &tables("root:x:0:0::/root:/bin/sh\n", groups)).unwrap_err();
        assert_eq!(
            no_user,
            "the user imedge does not exist; run as root, the command trusts the service user \
             beside root on the way to --config or --output, and gives it the files it writes for \
             the node: make it with packaging/install.sh"
        );
        let no_group = owner_as(0, &tables(users, "root:x:0:\n")).unwrap_err();
        assert_eq!(
            no_group,
            "the group imedge does not exist; run as root, the command trusts the service user \
             beside root on the way to --config or --output, and gives it the files it writes for \
             the node: make it with packaging/install.sh"
        );
        #[cfg(feature = "php-hub")]
        {
            let service = ServiceUser { uid: 981, gid: 975 };
            assert_eq!(super::migration_gives_to(0, service), Some(service));
            for euid in [981, 1000] {
                assert_eq!(super::migration_gives_to(euid, service), None, "{euid}");
            }
        }
    }

    /// A PHP node's home at `home`, its parent being the system's temporary directory, which
    /// the owner of `/` owns, and the options and the output, `<home>.toml`, of its import.
    fn php_home(home: &std::path::Path) -> (import_php::ImportOptions, Output, PathBuf) {
        let _ = std::fs::remove_dir_all(home);
        std::fs::create_dir_all(home.join(".imedge/feature")).unwrap();
        std::fs::write(
            home.join(".imedge/node.json"),
            r#"{"config-type": "IMEdge/Node", "config-version": "v1",
                "uuid": "8d3b1f60-2c4e-4b7a-a1d9-5e6f7a8b9c0d", "name": "n1",
                "connections": {}, "listeners": {}}"#,
        )
        .unwrap();
        let options = import_php::ImportOptions {
            env_files: Vec::new(),
            role: None,
            beside_hub: false,
        };
        let written = home.with_extension("toml");
        let _ = std::fs::remove_file(&written);
        let output = Output {
            output: Some(written.clone()),
            group: nix::unistd::getegid().as_raw().to_string(),
        };
        (options, output, written)
    }

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("imedge-import-{name}-{}", std::process::id()))
    }

    // SEC-root-refuses-world-writable-directories §2, §6, and the maintainer's decision D36 of
    // 2026-12-13: `import-php` run as root, its effective uid 0 passed as an argument, refuses a
    // directory of the PHP node of mode 0777, here `.imedge/feature`, and writes no
    // configuration. Run as another user, it reads through it and writes the configuration. The
    // home lies right in the temporary directory, which root owns, since a directory above it of
    // the test's user would be refused first (SEC-root-refuses-third-user-directories §4).
    // Verifies: SEC-root-refuses-world-writable-directories
    #[test]
    fn import_php_as_root_refuses_a_directory_every_user_may_write_to_and_writes_nothing() {
        use std::os::unix::fs::PermissionsExt as _;
        let home = temp("every-user");
        let (options, output, written) = php_home(&home);
        let feature = home.join(".imedge/feature");
        std::fs::set_permissions(&feature, std::fs::Permissions::from_mode(0o777)).unwrap();
        let own = nix::unistd::geteuid().as_raw();
        let why = import_node(&home, &options, &output, 0).unwrap_err();
        assert!(
            why.contains(&format!("{} has the mode 777", feature.display()))
                && why.contains(&format!("`chmod o-w {}`", feature.display())),
            "{why}"
        );
        assert!(!written.exists(), "no configuration was written");
        import_node(&home, &options, &output, own).unwrap();
        assert!(written.exists());
        std::fs::remove_dir_all(&home).unwrap();
        std::fs::remove_file(&written).unwrap();
    }

    // SEC-root-refuses-third-user-directories §4, and the maintainer's decisions D42 and D43 of
    // 2026-12-13: `import-php` run as root, its effective uid 0 passed as an argument, trusts the
    // owner of `--home` from the home down, as `/var/lib/imedge` is `imedge`'s below the
    // directories of root. Here the home is the test's user's, right in the temporary directory,
    // which root owns: the import reads it and writes the configuration. Where the migration's
    // service user, another uid, is trusted instead, the test's user is a third user, and the
    // import refuses the home.
    // Verifies: SEC-root-refuses-third-user-directories
    #[test]
    fn import_php_as_root_reads_a_home_of_its_owner_and_refuses_a_directory_of_a_third_user() {
        let home = temp("third-user");
        let (options, output, written) = php_home(&home);
        let own = nix::unistd::geteuid().as_raw();
        assert_ne!(own, 0, "the test runs as another user than root");
        import_node(&home, &options, &output, 0).unwrap();
        assert!(written.exists(), "the configuration was written");

        let other = import_php::AsRoot::Service(ServiceUser {
            uid: own + 1,
            gid: nix::unistd::getegid().as_raw(),
        });
        let why = import_php::import(&home, &options, 0, Some(other))
            .unwrap_err()
            .to_string();
        assert!(
            why.contains(&format!(
                "{} is owned by the user {own}, neither by root, which runs the command, nor by \
                 the service user ({})",
                home.display(),
                own + 1
            )),
            "{why}"
        );
        std::fs::remove_dir_all(&home).unwrap();
        std::fs::remove_file(&written).unwrap();
    }

    // SEC-root-refuses-third-user-directories §4, and the maintainer's decision D43 of
    // 2026-12-13: the owner of `--home` is trusted from the home down alone. A user who owns a
    // directory above the home could otherwise replace the home with one of their own and so
    // become its owner. Here the test's user owns the home and the directory above it, and
    // `import-php` run as root refuses that directory, naming it, and writes nothing.
    // Verifies: SEC-root-refuses-third-user-directories
    #[test]
    fn import_php_as_root_refuses_a_home_below_a_directory_root_does_not_own() {
        let above = temp("above");
        let home = above.join("home");
        let (options, output, written) = php_home(&home);
        let why = import_node(&home, &options, &output, 0).unwrap_err();
        assert_eq!(
            why,
            format!(
                "cannot read {node}: {}",
                outside_home(&above),
                node = home.join(".imedge/node.json").display(),
            )
        );
        assert!(!written.exists(), "no configuration was written");
        std::fs::remove_dir_all(&above).unwrap();
    }

    /// The refusal of the directory `path` of the test's user outside `--home` by `import-php`
    /// run as root (SEC-root-refuses-third-user-directories §5).
    fn outside_home(path: &std::path::Path) -> String {
        format!(
            "{path} is owned by the user {own}, not by root, which runs the command, and lies \
             outside --home, where the import run as root trusts root alone, so that user could \
             replace what the import reads below it: name a --home whose directories above it \
             root owns, and keep what the import reads outside --home in directories of root's",
            path = path.display(),
            own = nix::unistd::geteuid().as_raw(),
        )
    }

    // SEC-root-refuses-third-user-directories §4, §5, the maintainer's decision D43 of
    // 2026-12-13, and lesser finding 1 of review round 2 of item B: a directory the import reads
    // outside `--home` and not above it, here a registered metric store, is trusted to root
    // alone, even where the owner of `--home` owns it. `import-php` run as root refuses the store
    // of the test's user, which owns the home too, naming it as lying outside `--home`, and
    // writes nothing. Run as another user, it reads the store.
    // Verifies: SEC-root-refuses-third-user-directories
    #[test]
    fn import_php_as_root_refuses_a_metric_store_outside_the_home_root_does_not_own() {
        let home = temp("store-home");
        let store = temp("store");
        let (options, output, written) = php_home(&home);
        std::fs::write(
            home.join(".imedge/feature/metrics.json"),
            format!(r#"{{"registered-metric-stores": ["{}"]}}"#, store.display()),
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&store);
        std::fs::create_dir_all(store.join(".icinga-metrics")).unwrap();
        std::fs::write(
            store.join(".icinga-metrics/metric-store.json"),
            r#"{"config-type": "Metrics/Store", "config-version": "v1"}"#,
        )
        .unwrap();
        let why = import_node(&home, &options, &output, 0).unwrap_err();
        assert_eq!(
            why,
            format!(
                "cannot read {file}: {}",
                outside_home(&store),
                file = store.join(".icinga-metrics/metric-store.json").display(),
            )
        );
        assert!(!written.exists(), "no configuration was written");
        let own = nix::unistd::geteuid().as_raw();
        import_node(&home, &options, &output, own).unwrap();
        assert!(written.exists());
        std::fs::remove_dir_all(&home).unwrap();
        std::fs::remove_dir_all(&store).unwrap();
        std::fs::remove_file(&written).unwrap();
    }

    /// The refusal of the directory `path` of mode 0777 by a command run as root
    /// (SEC-root-refuses-world-writable-directories §5).
    fn every_user(path: &std::path::Path) -> String {
        format!(
            "{path} has the mode 777, which lets every user write to it without the sticky bit, \
             so any local user could replace what a command run as root writes below it: run \
             `chmod o-w {path}`, or `chmod +t {path}` where every user must write to it",
            path = path.display()
        )
    }

    // SEC-root-walks-named-paths §1, §2, and the backlog entry
    // root-writes-by-path-outside-the-walk: `import-php` reads the environment files of
    // `--env-file` through the walk. It refuses a link in place of the file, whoever runs it. Run
    // as root, it refuses a directory of the test's user outside `--home`, where it trusts root
    // alone, and a directory every user may write to without the sticky bit, and writes no
    // configuration. Run as another user, it reads the socket the file names.
    // Verifies: SEC-root-walks-named-paths
    #[test]
    fn import_php_reads_no_env_file_through_a_link_or_a_directory_it_does_not_trust() {
        use std::os::unix::fs::PermissionsExt as _;
        let home = temp("env-home");
        let env = temp("env");
        let (mut options, output, written) = php_home(&home);
        let _ = std::fs::remove_dir_all(&env);
        std::fs::create_dir(&env).unwrap();
        std::fs::write(
            env.join("imedge"),
            "IMEDGE_SOCKET=/run/imedge-test/node.sock\n",
        )
        .unwrap();
        options.env_files = vec![env.join("imedge")];
        let why = import_node(&home, &options, &output, 0).unwrap_err();
        assert_eq!(
            why,
            format!(
                "cannot read {}: {}",
                env.join("imedge").display(),
                outside_home(&env)
            )
        );
        assert!(!written.exists(), "no configuration was written");

        std::fs::set_permissions(&env, std::fs::Permissions::from_mode(0o777)).unwrap();
        let why = import_node(&home, &options, &output, 0).unwrap_err();
        assert_eq!(
            why,
            format!(
                "cannot read {}: {}",
                env.join("imedge").display(),
                every_user(&env)
            )
        );
        assert!(!written.exists(), "no configuration was written");
        std::fs::set_permissions(&env, std::fs::Permissions::from_mode(0o755)).unwrap();

        let own = nix::unistd::geteuid().as_raw();
        std::os::unix::fs::symlink(env.join("imedge"), env.join("link")).unwrap();
        options.env_files = vec![env.join("link")];
        let why = import_node(&home, &options, &output, own).unwrap_err();
        assert!(
            why.contains("is a symbolic link or no regular file"),
            "{why}"
        );
        assert!(!written.exists(), "no configuration was written");

        options.env_files = vec![env.join("imedge")];
        import_node(&home, &options, &output, own).unwrap();
        let text = std::fs::read_to_string(&written).unwrap();
        assert!(text.contains("/run/imedge-test/node.sock"), "{text}");
        std::fs::remove_dir_all(&home).unwrap();
        std::fs::remove_dir_all(&env).unwrap();
        std::fs::remove_file(&written).unwrap();
    }

    // SEC-root-walks-named-paths §1, §2, §3, and the backlog entry
    // root-writes-by-path-outside-the-walk: `--output` is written new through the walk. Run as
    // root, `init` and `migrate-php` trust root and their service user, and `import-php` root
    // and, from `--home` down, the owner of `--home`: each refuses a directory of the test's user
    // where another uid stands for that user, or that lies outside `--home`, and a directory
    // every user may write to without the sticky bit. A link on the way is refused whoever runs
    // the command, and an existing file is never replaced.
    // Verifies: SEC-root-walks-named-paths
    #[test]
    fn the_output_is_written_through_the_walk_and_refused_where_root_does_not_trust_it() {
        use std::os::unix::fs::PermissionsExt as _;
        let own = nix::unistd::geteuid().as_raw();
        let gid = nix::unistd::getegid().as_raw();
        let dir = temp("output");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("node.toml");
        let output = Output {
            output: Some(file.clone()),
            group: gid.to_string(),
        };
        let other = Some(AsRoot::Service(ServiceUser { uid: own + 2, gid }));
        let why = write_output(&output, "x", 0, other).unwrap_err();
        assert_eq!(
            why,
            format!(
                "{path} is owned by the user {own}, neither by root, which runs the command, nor \
                 by the service user ({service}), so that user could replace what a command run \
                 as root reads or writes below it: name a path whose directories root or the \
                 service user owns, or, where this directory serves the command alone, give it to \
                 the service user, as `chown {service} {path}`",
                path = dir.display(),
                service = own + 2
            )
        );
        assert!(!file.exists(), "nothing was written");

        let home = temp("output-home");
        let (options, _, _) = php_home(&home);
        let why = import_node(&home, &options, &output, 0).unwrap_err();
        assert_eq!(why, outside_home(&dir));
        assert!(!file.exists(), "nothing was written");

        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        let mine = Some(AsRoot::Service(ServiceUser { uid: own, gid }));
        let why = write_output(&output, "x", 0, mine).unwrap_err();
        assert_eq!(why, every_user(&dir));
        assert!(!file.exists(), "nothing was written");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        std::os::unix::fs::symlink(&dir, dir.join("etc")).unwrap();
        let through = Output {
            output: Some(dir.join("etc/node.toml")),
            group: gid.to_string(),
        };
        let why = write_output(&through, "x", own, None).unwrap_err();
        assert!(why.contains(" is a symbolic link"), "{why}");
        assert!(!file.exists(), "nothing was written");

        // Review round 1 of item A, finding 1 and nit M3: the file gets the group of `--group`,
        // here a group of the test's user besides its own, and the mode 0640 alone.
        let group = other_group().unwrap_or(gid);
        let grouped = Output {
            output: Some(file.clone()),
            group: group.to_string(),
        };
        write_output(&grouped, "written", 0, mine).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "written");
        let meta = std::fs::metadata(&file).unwrap();
        assert_eq!(meta.permissions().mode() & 0o7777, 0o640);
        assert_eq!(std::os::unix::fs::MetadataExt::gid(&meta), group);
        let why = write_output(&output, "again", own, None).unwrap_err();
        assert!(why.contains("exists"), "{why}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "written");
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A group of the test's user besides its own and root's, which it may give a file of its own
    /// to without root; `None`, and a notice, where it has none, which CI's user must have.
    fn other_group() -> Option<u32> {
        let own = nix::unistd::getegid().as_raw();
        let found = nix::unistd::getgroups()
            .unwrap()
            .into_iter()
            .map(nix::unistd::Gid::as_raw)
            .find(|group| *group != own && *group != 0);
        if found.is_none() {
            assert!(
                std::env::var_os("CI").is_none(),
                "the user of CI must have a group besides its own"
            );
            eprintln!("the user of the test has no group besides its own: the group is not told");
        }
        found
    }

    /// /etc/passwd and /etc/group as `passwd` and `group` hold them, for `owner_as`.
    fn tables(passwd: String, group: String) -> impl Fn(&str) -> std::io::Result<String> {
        move |path: &str| match path {
            "/etc/passwd" => Ok(passwd.clone()),
            "/etc/group" => Ok(group.clone()),
            _ => Err(std::io::Error::other("no such table")),
        }
    }

    // SEC-root-walks-named-paths §2, the maintainer's decision D46 of 2026-12-13, and review
    // round 1 of item A, S4: `init` run as root trusts the service user imedge, which it reads
    // from /etc/passwd and /etc/group, on the way to `--output`, and reads neither table where it
    // writes to standard output or runs as another user.
    // Verifies: SEC-root-walks-named-paths
    #[test]
    fn init_as_root_trusts_the_service_user_on_the_way_to_its_output() {
        let read = tables(
            "root:x:0:0::/root:/bin/sh\nimedge:x:981:981::/var/lib/imedge:/sbin/nologin\n".into(),
            "root:x:0:\nimedge:x:975:\n".into(),
        );
        let file = Output {
            output: Some(PathBuf::from("/etc/imedge/node.toml")),
            group: "imedge".into(),
        };
        assert_eq!(
            super::init_trusts(&file, 0, &read),
            Ok(Some(AsRoot::Service(ServiceUser { uid: 981, gid: 975 })))
        );
        let unread = |_: &str| -> std::io::Result<String> { panic!("a table was read") };
        assert_eq!(super::init_trusts(&file, 1000, &unread), Ok(None));
        let standard = Output {
            output: None,
            group: "imedge".into(),
        };
        assert_eq!(super::init_trusts(&standard, 0, &unread), Ok(None));
    }

    // SEC-root-walks-named-paths §2, the maintainer's decisions D45 and D48 of 2026-12-13, and
    // review round 1 of item A, S4: `hub follow` and `hub accept` run as root trust the service
    // user imedge, read from /etc/passwd, beside root. Here another uid is imedge, so the
    // directory of the test's user that holds `--config` is a third user's: both commands refuse
    // it before they read the file.
    // Verifies: SEC-root-walks-named-paths
    #[test]
    fn hub_follow_and_accept_as_root_trust_the_service_user_imedge() {
        let own = nix::unistd::geteuid().as_raw();
        let gid = nix::unistd::getegid().as_raw();
        let imedge = own + 2;
        let read = tables(
            format!("root:x:0:0::/root:/bin/sh\nimedge:x:{imedge}:{gid}::/:/sbin/nologin\n"),
            format!("root:x:0:\nimedge:x:{gid}:\n"),
        );
        let dir = temp("hub-command");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let config = dir.join("node.toml");
        let third = format!(
            "{path} is owned by the user {own}, neither by root, which runs the command, nor by \
             the service user ({imedge}), so that user could replace what a command run as root \
             reads or writes below it: name a path whose directories root or the service user \
             owns, or, where this directory serves the command alone, give it to the service \
             user, as `chown {imedge} {path}`",
            path = dir.display()
        );
        let commands = [
            super::HubCommand::Follow {
                hub: uuid::Uuid::from_u128(1),
                config: config.clone(),
            },
            super::HubCommand::Accept {
                config: config.clone(),
            },
        ];
        for command in commands {
            assert_eq!(super::hub_command(command, 0, &read), Err(third.clone()));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `csr`, `certificate`, and `trust` of the configuration `config`, each with `--hub-link`
    /// where `hub_links` holds true, and without it where it holds false.
    fn config_commands(config: &std::path::Path, hub_links: &[bool]) -> Vec<super::Command> {
        let config = config.to_owned();
        hub_links
            .iter()
            .flat_map(|&hub_link| {
                [
                    super::Command::Csr {
                        hub_link,
                        config: config.clone(),
                    },
                    super::Command::Certificate {
                        cert: "not read".into(),
                        hub_link,
                        config: config.clone(),
                    },
                    super::Command::Trust {
                        ca_cert: "not read".into(),
                        hub_link,
                        config: config.clone(),
                    },
                ]
            })
            .collect()
    }

    // SEC-mesh-commands-refuse-root and the maintainer's decision D58 of 2026-12-14: `csr`,
    // `certificate`, and `trust` without `--hub-link` refuse to run as root, the effective uid 0
    // passed down, before they read anything: a reader of /etc/passwd that panics and a link at
    // `--config` would fail the test where a command read either. Run as another uid, they go on
    // and read the configuration, whose link the walk refuses. With `--hub-link`, run as root,
    // they go on to look up the service user.
    // Verifies: SEC-mesh-commands-refuse-root
    #[test]
    fn the_commands_of_the_php_mesh_refuse_to_run_as_root() {
        let own = nix::unistd::geteuid().as_raw();
        let dir = temp("mesh-as-root");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let link = dir.join("link.toml");
        std::os::unix::fs::symlink(dir.join("node.toml"), &link).unwrap();
        let unread = |_: &str| -> std::io::Result<String> { panic!("a table was read") };
        let runuser = |name: &str| {
            format!(
                "imedge {name} without --hub-link writes the files of [mesh] by path and does not \
                 run as root: run it as the service user, as `runuser -u imedge -- imedge {name}` \
                 with the same options"
            )
        };
        for (command, name) in
            config_commands(&link, &[false])
                .into_iter()
                .zip(["csr", "certificate", "trust"])
        {
            assert_eq!(
                super::certificate_command(command, 0, &unread),
                Err(runuser(name))
            );
        }
        let refused = format!(
            "{} is a symbolic link; the command follows no link in place of the file it reads: \
             name the file it leads to",
            link.display()
        );
        for command in config_commands(&link, &[false]) {
            assert_eq!(
                super::certificate_command(command, own + 1, &unread),
                Err(refused.clone())
            );
        }
        let no_table = |_: &str| -> std::io::Result<String> { Err(std::io::Error::other("none")) };
        for command in config_commands(&link, &[true]) {
            assert_eq!(
                super::certificate_command(command, 0, &no_table),
                Err("cannot read /etc/passwd: none".to_owned())
            );
        }
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "nothing written beside the link"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Review r1 of item C, S2: where imedge is missing, `csr`, `certificate`, and `trust` with
    // `--hub-link`, `rpc`, and `enroll` run as root refuse before they read anything, and say why
    // they need that user: they trust it on the way to --config. Without `--hub-link`, the three
    // refuse to run as root at all (SEC-mesh-commands-refuse-root).
    // Verifies: SEC-root-walks-to-the-configuration
    #[test]
    fn the_commands_that_read_the_configuration_as_root_name_why_they_need_imedge() {
        let gid = nix::unistd::getegid().as_raw();
        let config = temp("config-no-imedge").join("node.toml");
        let missing = tables(
            "root:x:0:0::/root:/bin/sh\n".into(),
            format!("root:x:0:\nimedge:x:{gid}:\n"),
        );
        let no_user = "the user imedge does not exist; run as root, the command trusts the service \
                       user beside root on the way to --config or --output, and gives it the files \
                       it writes for the node: make it with packaging/install.sh";
        for command in config_commands(&config, &[true]) {
            assert_eq!(
                super::certificate_command(command, 0, &missing),
                Err(no_user.to_owned())
            );
        }
        assert_eq!(
            super::rpc_socket(None, &config, 0, &missing),
            Err(no_user.to_owned())
        );
        assert_eq!(
            super::enroll_with(&config, None, None, 0, &missing, "not read"),
            Err(no_user.to_owned())
        );
    }

    // SEC-root-walks-to-the-configuration §1, §2, and the maintainer's decision D51 of
    // 2026-12-14: `csr`, `certificate`, and `trust` with `--hub-link`, and `rpc` without
    // `--socket`, run as root, read `--config` through the walk and trust the service user
    // imedge, read from /etc/passwd, beside root. Here another uid is imedge, so the directory of
    // the test's user that holds `--config` is a third user's: each command refuses it, and so
    // does `enroll`, which takes the same reader. Without `--hub-link`, the three refuse to run as
    // root before that (SEC-mesh-commands-refuse-root, D58). Run as another user, a command, with
    // or without `--hub-link`, looks no user up, and still refuses a link; `rpc` with `--socket`
    // reads neither the configuration nor a table.
    // Verifies: SEC-root-walks-to-the-configuration, SEC-mesh-commands-refuse-root
    #[test]
    fn the_commands_that_read_the_configuration_as_root_trust_the_service_user_imedge() {
        let own = nix::unistd::geteuid().as_raw();
        let gid = nix::unistd::getegid().as_raw();
        let imedge = own + 2;
        let read = tables(
            format!("root:x:0:0::/root:/bin/sh\nimedge:x:{imedge}:{gid}::/:/sbin/nologin\n"),
            format!("root:x:0:\nimedge:x:{gid}:\n"),
        );
        let dir = temp("config-read");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let config = dir.join("node.toml");
        let socket = dir.join("node.sock");
        std::fs::write(
            &config,
            format!(
                "[node]\nuuid = \"4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40\"\nname = \"edge-01\"\n\
                 role = \"edge\"\nsocket = \"{}\"\n",
                socket.display()
            ),
        )
        .unwrap();
        let third = format!(
            "{path} is owned by the user {own}, neither by root, which runs the command, nor by \
             the service user ({imedge}), so that user could replace what a command run as root \
             reads or writes below it: name a path whose directories root or the service user \
             owns, or, where this directory serves the command alone, give it to the service \
             user, as `chown {imedge} {path}`",
            path = dir.display()
        );
        for command in config_commands(&config, &[true]) {
            assert_eq!(
                super::certificate_command(command, 0, &read),
                Err(third.clone())
            );
        }
        assert_eq!(
            super::rpc_socket(None, &config, 0, &read),
            Err(third.clone())
        );
        // `enroll` takes the same reader: it refuses the directory before the token is parsed or
        // a hub is asked.
        assert_eq!(
            super::enroll_with(&config, Some("192.0.2.1:5670"), None, 0, &read, "not read"),
            Err(third)
        );

        let unread = |_: &str| -> std::io::Result<String> { panic!("a table was read") };
        let link = dir.join("link.toml");
        std::os::unix::fs::symlink(&config, &link).unwrap();
        let refused = format!(
            "{} is a symbolic link; the command follows no link in place of the file it reads: \
             name the file it leads to",
            link.display()
        );
        for command in config_commands(&link, &[true, false]) {
            assert_eq!(
                super::certificate_command(command, own + 1, &unread),
                Err(refused.clone())
            );
        }
        assert_eq!(
            super::rpc_socket(None, &link, own + 1, &unread),
            Err(refused)
        );
        assert_eq!(
            super::rpc_socket(None, &config, own + 1, &unread),
            Ok(socket.clone())
        );
        assert_eq!(
            super::rpc_socket(Some(socket.clone()), &dir.join("missing.toml"), 0, &unread),
            Ok(socket)
        );
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            2,
            "nothing written beside the configuration"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // A build without the PHP hub's support offers none of the commands of the PHP mesh: no
    // `migrate-php`, and `csr`, `certificate`, and `trust` for the hub link alone (ticket 14 of
    // the hub), refusing the files of the mesh.
    // Verifies: ARC-roles-by-composition
    #[cfg(not(feature = "php-hub"))]
    #[test]
    fn a_build_without_the_php_hub_offers_no_command_of_the_php_mesh() {
        let Err(error) = Cli::try_parse_from(["imedge", "migrate-php"]) else {
            panic!("migrate-php is offered");
        };
        assert_eq!(
            error.kind(),
            clap::error::ErrorKind::InvalidSubcommand,
            "{error}"
        );
        for command in [
            &["csr"][..],
            &["certificate", "--cert", "-"],
            &["trust", "--ca-cert", "-"],
        ] {
            let mut args = vec!["imedge"];
            args.extend_from_slice(command);
            args.push("--hub-link");
            assert!(Cli::try_parse_from(&args).is_ok(), "{command:?} --hub-link");
        }
        let refused: Result<(), String> = mesh!(Ok(()));
        assert_eq!(
            refused,
            Err("this build has no peer links of the PHP mesh; name --hub-link".into())
        );
    }

    // The default build offers them.
    #[cfg(feature = "php-hub")]
    #[test]
    fn a_build_with_the_php_hub_offers_the_commands_of_the_php_mesh() {
        for command in ["migrate-php", "csr", "certificate", "trust"] {
            let Err(error) = Cli::try_parse_from(["imedge", command, "--help"]) else {
                panic!("{command} --help shows no help");
            };
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp,
                "{command}: {error}"
            );
        }
    }
}
