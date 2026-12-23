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
    /// Manage the one-time tokens with which a new node enrolls at the hub's CA over the port of
    /// the hub link (`imedge enroll`): issue one, bound to one tenant and its roles and perhaps
    /// to one node, list them, or revoke an unused one at once. The command reaches the running
    /// hub over its admin socket; the hub keeps the digest of a token's secret alone and shows
    /// the token once, when it issues it.
    Enrollment {
        #[command(subcommand)]
        action: EnrollmentAction,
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
    /// The hub's CA (SEC-hub-ca-one-online-key): print the SHA-256 fingerprint of its
    /// certificate, or issue a node certificate from a node's request, such as `imedge csr
    /// --hub-link` prints it.
    Ca {
        #[command(subcommand)]
        action: CaAction,
        /// The configuration file of the hub, which names its state directory and admin socket.
        #[arg(long, default_value = config::DEFAULT_PATH, global = true)]
        config: PathBuf,
    },
    /// Show the overview of the certificates: each registered node, and whether the hub's CA
    /// issued it a certificate, and each certificate of the PHP mesh still without the node UUID
    /// or the roles, with its node. The transition mode stays on while it lists one. The command
    /// reaches the running hub over its admin socket.
    Certificates {
        /// The configuration file of the hub, which names its admin socket.
        #[arg(long, default_value = config::DEFAULT_PATH)]
        config: PathBuf,
    },
    /// Import the database of a PHP hub into the hub's own store, which holds no inventory yet:
    /// read on one consistent snapshot of the database that [store.mysql] of the file SOURCE
    /// names, as the configuration of a hub in MySQL mode names it, and written whole or not at
    /// all, each secret of a credential sealed. The command never writes to that database, and it
    /// refuses while a hub runs on its store; it needs imedge-hub built with the Cargo feature
    /// mysql. The import names its use by one of three options, and refuses, writing nothing,
    /// without one or with two of them. In shadow operation, --php-store names the PHP hub's own
    /// metric store, whose files it leaves out and reports, or --no-php-store says that the PHP
    /// hub has none. At the end of the MySQL mode, --ends-mysql-mode has it write the mark of the
    /// switch into the configuration of the hub in SQLite mode.
    Import {
        /// The file whose section [store.mysql] names the PHP hub's database.
        source: PathBuf,
        /// The UUID of the PHP hub's own metric store of Icinga performance data, the `uuid` of
        /// its `.icinga-metrics/metric-store.json`: the import leaves its files out and reports
        /// them, since the Rust hub writes its own. The database does not tell that store from a
        /// node's, so without it the import would place its files under an edge node. The
        /// import refuses a store of which the database holds no file.
        #[arg(long)]
        php_store: Option<uuid::Uuid>,
        /// The PHP hub of SOURCE has no metric store of its own, so the import keeps every file
        /// of the database, under the node that wrote it or as the hub's own.
        #[arg(long)]
        no_php_store: bool,
        /// The import ends the MySQL mode (DAT-mysql-mode-ends-with-rest §10): SOURCE is the
        /// configuration of the hub in MySQL mode, which the import leaves unchanged, and the
        /// import writes the mark of the switch, [hub] switched = true, into the configuration of
        /// the hub (SEC-tokens-name-node-until-switch §10). It refuses a SOURCE without that mark,
        /// which the switch in MySQL mode writes: a shadow operation's PHP hub may still hold
        /// nodes the hub does not know.
        #[arg(long)]
        ends_mysql_mode: bool,
        /// The configuration file of the hub, which names its state directory.
        #[arg(long, default_value = config::DEFAULT_PATH)]
        config: PathBuf,
    },
    /// Switch the PHP hub to this hub in one maintenance window (the README's runbook *Switching
    /// the hub*): stop the PHP hub and check its stop in its table of instances, take over its
    /// certificates and its metric store of Icinga performance data, in SQLite mode import its
    /// database into a new database that replaces the shadow hub's, in MySQL mode point the hub at
    /// its database and give the hub /run/imedge/node.sock, then stop the shadow hub and start the
    /// hub. It refuses, changing nothing, where it cannot stop the PHP hub or another hub instance
    /// writes its database. It reaches no edge host; the runbook runs `imedge hub follow` there. It
    /// needs imedge-hub built with the Cargo feature mysql. Each COMMAND runs through bash -c.
    Switch(Box<SwitchArgs>),
    /// Import a PHP node of the role all-in-one, the PHP hub where it polls as well, into two
    /// configurations (ARC-roles-by-composition §3): the hub's, in MySQL mode on a copy of the
    /// database of its inventory feature for the shadow operation, with a new UUID, beside the
    /// file that names that database for `imedge-hub switch`; and the edge's, which keeps the PHP
    /// node's UUID, written by `imedge import-php --beside-hub`, to start after the switch. It
    /// needs imedge-hub built with the Cargo feature mysql.
    MigratePhp(Box<MigratePhpArgs>),
    /// Compare the PHP hub with this Rust hub in shadow operation: the nodes, the rows the change
    /// streams wrote, and the configuration each hands the edge nodes, read from the PHP hub's
    /// database that [store.mysql] of the file PHP names and from this hub's store, both beside
    /// the running hubs and without a write, each side on one snapshot; and, with --rrd, the RRD
    /// files of Icinga performance data of both over the period, within the tolerance. The rows
    /// are compared exactly and leave out the files of the hubs' own metric stores, the PHP hub's
    /// named by --php-store. It writes the report as Markdown and JSON into the directory of the
    /// reports, one pair per run, and fails where it finds a difference of G-4; a configuration
    /// written after the copy or the import is drift, and a row the import leaves out a known
    /// difference, each reported apart. It needs imedge-hub built with the Cargo feature mysql.
    Compare(Box<CompareArgs>),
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
enum CaAction {
    /// Print the SHA-256 fingerprint of the CA certificate keys/ca.pem of the state directory,
    /// which an operator compares with the one `imedge trust --hub-link` prints on an edge host.
    Fingerprint,
    /// Issue the certificate of the node that a certificate signing request names, with the
    /// given roles, and print it. The running hub signs, over its admin socket.
    Sign {
        /// The roles, such as peer or peer,control,admin.
        #[arg(long)]
        roles: String,
        /// The file of the request, a PEM document; standard input by default.
        request: Option<PathBuf>,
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

#[derive(Subcommand)]
enum EnrollmentAction {
    /// Issue a one-time token for a new node of a tenant, its UUID or `default`, and print it
    /// once. The token holds the fingerprint of the hub's CA, by which the node checks the hub.
    Issue {
        /// The tenant of the node, its UUID or `default`.
        #[arg(long)]
        tenant: String,
        /// The roles of the node's certificate, such as peer or peer,control.
        #[arg(long)]
        roles: String,
        /// The node UUID the token alone enrolls. A node the hub knows already, such as an edge
        /// node of the PHP hub, enrolls only with a token that names it.
        #[arg(long)]
        node: Option<uuid::Uuid>,
        /// The token's lifetime, such as 3600s, 90m, or 12h; 24 hours by default, 7 days at
        /// most.
        #[arg(long, value_parser = imedge_adapter_admin::tokens::parse_lifetime)]
        expires: Option<std::time::Duration>,
    },
    /// List the one-time tokens: id, tenant, roles, node, when a token expires or that it
    /// expired, and whether a node used it.
    List,
    /// Revoke an unused one-time token by its id, at once.
    Revoke { id: uuid::Uuid },
}

/// A period such as `3600`, `3600s`, `90m`, `12h`, or `1d`, in seconds, above 0.
fn parse_period(text: &str) -> Result<u64, String> {
    Some(parse_seconds(text)?)
        .filter(|n| *n > 0)
        .ok_or_else(|| format!("{text}: a period is a number of s, m, h, or d above 0"))
}

/// A time such as `0`, `3600s`, `90m`, `12h`, or `1d`, in seconds.
fn parse_seconds(text: &str) -> Result<u64, String> {
    let (number, unit) = match text.find(|c: char| !c.is_ascii_digit()) {
        Some(at) => text.split_at(at),
        None => (text, "s"),
    };
    let factor = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3_600,
        "d" => 86_400,
        _ => return Err(format!("{text}: a period is a number of s, m, h, or d")),
    };
    number
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(factor))
        .ok_or_else(|| format!("{text}: a time is a number of s, m, h, or d"))
}

/// What `imedge-hub compare` is asked for; a build without the MySQL mode reads none of it.
#[derive(clap::Args)]
#[cfg_attr(not(feature = "mysql"), allow(dead_code))]
struct CompareArgs {
    /// The file whose section [store.mysql] names the PHP hub's database.
    php: PathBuf,
    /// The UUID of the PHP hub's own metric store of Icinga performance data, the `uuid` of its
    /// `.icinga-metrics/metric-store.json`: the rows leave its files out, which no change stream
    /// writes. Required, since the database does not tell that store from a node's.
    #[arg(long)]
    php_store: uuid::Uuid,
    /// The directory of that metric store, which holds `rrdcached/data`, to compare its RRD files
    /// with the Rust hub's own. They are read on disk; the comparison never speaks to the PHP
    /// hub's rrdcached. The run fails where the `uuid` of its
    /// `.icinga-metrics/metric-store.json` is not --php-store.
    #[arg(long)]
    rrd: Option<PathBuf>,
    /// The time before the end of the period that the series leave out, within which the PHP
    /// hub's rrdcached may still hold values it has not written; a pair of RRD files of which one
    /// was last updated before it and the other within it is a difference. It must exceed that
    /// rrdcached's -w plus -z plus the longest check interval of a host.
    #[arg(long, default_value = "2h", value_parser = parse_seconds)]
    settle_window: u64,
    /// How long both hubs are read again while the two stand at different positions of a node's
    /// stream; a node still so then is a difference.
    #[arg(long, default_value = "5m", value_parser = parse_seconds)]
    catch_up: u64,
    /// The period of the series up to now, such as 3600s, 90m, 12h, or 1d.
    #[arg(long, default_value = "1d", value_parser = parse_period)]
    period: u64,
    /// The end of the period, in seconds since the epoch; now by default.
    #[arg(long)]
    end: Option<u64>,
    /// How far two numbers may lie apart, relative to the larger.
    #[arg(long, default_value_t = 0.01)]
    relative: f64,
    /// How far two numbers may lie apart, absolutely.
    #[arg(long, default_value_t = 0.0)]
    absolute: f64,
    /// The directory of the reports; reports/ in the state directory by default.
    #[arg(long)]
    reports: Option<PathBuf>,
    /// An edge node to compare, with the targets either hub assigns it; repeated for more. Every
    /// node by default; name the nodes linked to both hubs while the rest are not yet.
    #[arg(long = "node")]
    nodes: Vec<uuid::Uuid>,
    /// The configuration file of the hub, which names its store and its metric store.
    #[arg(long, default_value = config::DEFAULT_PATH)]
    config: PathBuf,
}

/// Refuses `imedge-hub compare` run as root, its effective uid `euid` being 0: its rrdtool asks
/// the hub's rrdcached to flush the files it reads, on a socket that the hub's service user
/// controls (SEC-rrdtool-reaches-rrdcached-without-root §4).
#[cfg_attr(not(feature = "mysql"), allow(dead_code))]
fn refuse_root(euid: u32) -> Result<(), String> {
    if euid == 0 {
        return Err(
            "imedge-hub compare runs as the hub's service user, not as root: its rrdtool asks \
             the hub's rrdcached to flush the files it reads, on a socket that imedge-hub \
             controls; run it as `runuser -u imedge-hub -- imedge-hub compare ...`, or by \
             `systemctl start imedge-hub-compare.service`"
                .to_owned(),
        );
    }
    Ok(())
}

#[cfg(not(feature = "mysql"))]
fn compare(_: &CompareArgs, _: u32) -> Result<(), String> {
    Err(
        "the comparison of the shadow operation reads the PHP hub's database, so it needs \
         imedge-hub built with the Cargo feature mysql (DAT-mysql-mode-ends-with-rest §1)"
            .to_owned(),
    )
}

/// Runs the comparison, prints where its report went, and fails where it found a difference of
/// G-4. Run as root, its effective uid `euid` being 0, it is refused before it reads anything
/// ([`refuse_root`]).
#[cfg(feature = "mysql")]
fn compare(args: &CompareArgs, euid: u32) -> Result<(), String> {
    use imedge_domain::series::Tolerance;
    use imedge_hub::compare;

    refuse_root(euid)?;
    let config = HubConfig::load(&args.config).map_err(|e| e.to_string())?;
    let reports = args
        .reports
        .clone()
        .unwrap_or_else(|| config.hub.state_directory.join("reports"));
    let written = compare::run(
        &config,
        &compare::Options {
            php: args.php.clone(),
            php_store: args.php_store,
            php_rrd: args.rrd.clone(),
            settle_window: args.settle_window,
            catch_up: std::time::Duration::from_secs(args.catch_up),
            period: args.period,
            end: args.end,
            tolerance: Tolerance {
                relative: args.relative,
                absolute: args.absolute,
            },
            reports,
            nodes: args.nodes.clone(),
        },
    )?;
    let report = &written.report;
    println!(
        "imedge-hub: compared {}: {} differences of G-4, {} of configuration drift; the report \
         is {} and {}",
        report
            .compared
            .iter()
            .map(|(t, n)| format!("{t} {n}"))
            .collect::<Vec<_>>()
            .join(", "),
        report.differences.len(),
        report.drift.len(),
        written.markdown.display(),
        written.json.display()
    );
    if report.differs() {
        return Err(format!(
            "the comparison found {} differences of G-4 between the PHP hub and the Rust hub; \
             see {}",
            report.differences.len(),
            written.markdown.display()
        ));
    }
    Ok(())
}

/// Refuses an import that names no use, or `--no-php-store` beside another use, before the
/// import reads or writes anything. The switch's own import calls the import itself and passes
/// none of the three. The pair of `--php-store` and `--ends-mysql-mode` the import refuses.
fn import_use(php_store: bool, no_php_store: bool, ends_mysql_mode: bool) -> Result<(), String> {
    if no_php_store && php_store {
        return Err(
            "--no-php-store and --php-store exclude each other: --no-php-store says the \
             PHP hub has no metric store of its own, and --php-store names it"
                .to_owned(),
        );
    }
    if no_php_store && ends_mysql_mode {
        return Err(
            "--no-php-store and --ends-mysql-mode exclude each other: --no-php-store \
             names an import of shadow operation from a PHP hub's database, which the end of the \
             MySQL mode is not"
                .to_owned(),
        );
    }
    if !(php_store || no_php_store || ends_mysql_mode) {
        return Err(
            "the import names neither --php-store <uuid> nor --no-php-store nor \
             --ends-mysql-mode, and writes nothing: in shadow operation, name the PHP hub's own \
             metric store with --php-store <uuid>, the uuid of its \
             .icinga-metrics/metric-store.json, or say with --no-php-store that it has none; at \
             the end of the MySQL mode, name --ends-mysql-mode"
                .to_owned(),
        );
    }
    Ok(())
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
        Command::Import {
            source,
            php_store,
            no_php_store,
            ends_mysql_mode,
            config: path,
        } => {
            import_use(php_store.is_some(), no_php_store, ends_mysql_mode)?;
            let config = HubConfig::load(&path).map_err(|e| e.to_string())?;
            let asked = imedge_hub::import::Asked {
                source: &source,
                php_store,
                ends_mysql_mode,
            };
            for line in imedge_hub::import::import(&config, &path, asked)? {
                println!("{}", printable(&line));
            }
            Ok(())
        }
        // The one read of the effective uid of the comparison, which refuses root
        // (SEC-rrdtool-reaches-rrdcached-without-root §4).
        Command::Compare(args) => compare(&args, nix::unistd::geteuid().as_raw()),
        Command::Switch(args) => switch(&args),
        Command::MigratePhp(args) => migrate_php(&args),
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
        Command::Ca { action, config } => ca(&config, action),
        Command::Certificates { config } => certificates(&config),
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
        Command::Enrollment { action, config } => enrollment(&config, action),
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

/// The command `enrollment`: issues, lists, or revokes the one-time tokens of the enrollment.
fn enrollment(config: &Path, action: EnrollmentAction) -> Result<(), String> {
    match action {
        EnrollmentAction::Issue {
            tenant,
            roles,
            node,
            expires,
        } => {
            imedge_adapter_admin::parse_roles(&roles)?;
            let node = node.map_or_else(|| "-".to_owned(), |n| n.to_string());
            let lifetime = expires.map_or_else(|| "-".to_owned(), |l| l.as_secs().to_string());
            let answer = ask(
                config,
                &format!("enrollment-issue {tenant} {roles} {node} {lifetime}"),
            )?;
            let mut parts = answer.first().map(|a| a.split(' ')).into_iter().flatten();
            let (Some(id), Some(token), Some(Ok(at))) = (
                parts.next(),
                parts.next(),
                parts.next().map(str::parse::<u64>),
            ) else {
                return Err("the hub answered no token".into());
            };
            let expiry = imedge_adapter_admin::tokens::utc(at);
            println!(
                "enrollment token {id} of the tenant {tenant}, roles {roles}, node {node}, \
                 expires {expiry}; shown this once:"
            );
            println!("{token}");
            Ok(())
        }
        EnrollmentAction::List => administer(config, "enrollments"),
        EnrollmentAction::Revoke { id } => administer(config, &format!("enrollment-revoke {id}")),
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

fn ca(path: &Path, action: CaAction) -> Result<(), String> {
    match action {
        CaAction::Fingerprint => {
            let config = HubConfig::load(path).map_err(|e| e.to_string())?;
            let fingerprint =
                imedge_adapter_pki::custody::ca_fingerprint(&config.hub.state_directory)
                    .map_err(|e| e.to_string())?;
            println!("SHA-256 fingerprint of the hub's CA: {fingerprint}");
            Ok(())
        }
        CaAction::Sign { roles, request } => {
            imedge_adapter_admin::parse_roles(&roles)?;
            let pem = match &request {
                Some(file) => std::fs::read_to_string(file)
                    .map_err(|e| format!("cannot read {}: {e}", file.display()))?,
                None => {
                    use std::io::Read as _;
                    let mut text = String::new();
                    // A request is a few hundred bytes; 64 KiB bounds what standard input gives.
                    #[allow(clippy::disallowed_methods, reason = "bounded to 64 KiB by take")]
                    std::io::stdin()
                        .take(64 * 1024)
                        .read_to_string(&mut text)
                        .map_err(|e| format!("cannot read the request: {e}"))?;
                    text
                }
            };
            let body: String = pem
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with("-----"))
                .collect();
            administer(path, &format!("ca-sign {roles} {body}"))
        }
    }
}

fn certificates(path: &Path) -> Result<(), String> {
    let lines = ask(path, "certificates")?;
    let mut names = std::collections::HashMap::new();
    let mut unreissued = Vec::new();
    println!("Registered nodes:");
    for line in &lines {
        match line.split(' ').collect::<Vec<_>>().as_slice() {
            ["node", node, "issued", serial, expiry, name @ ..] => {
                let name = name.join(" ");
                let expiry = expiry
                    .parse()
                    .map_or_else(|_| (*expiry).to_owned(), imedge_adapter_admin::tokens::utc);
                println!(
                    "  {node} {}: a certificate of the hub's CA, serial {serial}, valid until \
                     {expiry}",
                    printable(&name)
                );
                names.insert(*node, name);
            }
            ["node", node, "none", name @ ..] => {
                let name = name.join(" ");
                println!(
                    "  {node} {}: no certificate of the hub's CA",
                    printable(&name)
                );
                names.insert(*node, name);
            }
            ["unreissued", node, file @ ..] => unreissued.push((*node, file.join(" "))),
            _ => return Err(format!("the hub answered {line:?}")),
        }
    }
    if unreissued.is_empty() {
        println!("No certificate without UUID and roles.");
        return Ok(());
    }
    println!(
        "Certificates without UUID and roles ({}), which keep the transition mode on:",
        unreissued.len()
    );
    for (node, file) in unreissued {
        let name = names
            .get(node)
            .map_or("a node the hub does not know", String::as_str);
        println!("  {}: node {node}, {}", printable(&file), printable(name));
    }
    Ok(())
}

/// The arguments of `imedge-hub migrate-php`.
#[derive(clap::Args)]
struct MigratePhpArgs {
    /// The home directory of the PHP node's user.
    #[arg(long, default_value = "/var/lib/imedge")]
    home: PathBuf,
    /// An environment file of the PHP node's unit, passed to the edge's program; repeatable.
    #[arg(long = "env-file")]
    env_files: Vec<PathBuf>,
    /// The hub's configuration file to write.
    #[arg(long, default_value = config::DEFAULT_PATH)]
    output: PathBuf,
    /// The file to write whose [store.mysql] names the PHP node's database, for the switch.
    #[arg(long = "php-output", default_value = "/etc/imedge-hub/php.toml")]
    php_output: PathBuf,
    /// The copy of the PHP node's database on the same server that the hub's configuration
    /// names for the shadow operation, until the switch.
    #[arg(long = "shadow-database", default_value = "imedge_shadow")]
    shadow_database: String,
    /// The edge's configuration file to write.
    #[arg(long = "edge-output", default_value = "/etc/imedge/node.toml")]
    edge_output: PathBuf,
    /// The file of the database password to write, of the hub's user with mode 0600.
    #[arg(
        long = "password-file",
        default_value = "/etc/imedge-hub/mysql.password"
    )]
    password_file: PathBuf,
    /// The edge's program.
    #[arg(long = "edge-program", default_value = "/usr/bin/imedge")]
    edge_program: PathBuf,
    /// The hub's state directory, written into its configuration.
    #[arg(long = "state-directory", default_value = config::DEFAULT_STATE_DIRECTORY)]
    state_directory: PathBuf,
    /// The hub's admin socket, written into its configuration.
    #[arg(long = "admin-socket", default_value = config::DEFAULT_ADMIN_SOCKET)]
    admin_socket: PathBuf,
}

#[cfg(feature = "mysql")]
fn migrate_php(args: &MigratePhpArgs) -> Result<(), String> {
    let edge = imedge_adapter_systemd::EdgeCommand {
        program: args.edge_program.clone(),
    };
    let options = imedge_hub::migrate_php::Options {
        home: args.home.clone(),
        env_files: args.env_files.clone(),
        output: args.output.clone(),
        php_output: args.php_output.clone(),
        shadow_database: args.shadow_database.clone(),
        edge_output: args.edge_output.clone(),
        password_file: args.password_file.clone(),
        state_directory: args.state_directory.clone(),
        admin_socket: args.admin_socket.clone(),
    };
    let done = imedge_hub::migrate_php::migrate(&options, &edge)?;
    for line in done {
        println!("imedge-hub migrate-php: {}", printable(&line));
    }
    Ok(())
}

#[cfg(not(feature = "mysql"))]
fn migrate_php(_args: &MigratePhpArgs) -> Result<(), String> {
    Err(
        "the import of a PHP node of the role all-in-one needs imedge-hub built with the Cargo \
         feature mysql (DAT-mysql-mode-ends-with-rest §1), since the hub runs on its database"
            .to_owned(),
    )
}

/// The arguments of `imedge-hub switch`.
#[derive(clap::Args)]
struct SwitchArgs {
    /// The file whose section [store.mysql] names the PHP hub's database, such as the comparison's
    /// /etc/imedge-hub/php.toml.
    php: PathBuf,
    /// The configuration file of the hub, of the shadow operation; the switch rewrites it and
    /// keeps the old one beside it.
    #[arg(long, default_value = config::DEFAULT_PATH)]
    config: PathBuf,
    /// The home directory of the PHP hub's user, which holds .imedge.
    #[arg(long, default_value = "/var/lib/imedge")]
    php_home: PathBuf,
    /// The configuration of the edge node beside the hub, whose socket the switch sets in MySQL
    /// mode; skipped where it does not exist.
    #[arg(long, default_value = "/etc/imedge/node.toml")]
    edge_config: PathBuf,
    /// The tmpfiles override that gives /run/imedge to root, in MySQL mode.
    #[arg(long, default_value = "/etc/tmpfiles.d/imedge.conf")]
    tmpfiles: PathBuf,
    /// The socket unit of the hub's local socket, in MySQL mode.
    #[arg(long, default_value = "/etc/systemd/system/imedge-hub.socket")]
    socket_unit: PathBuf,
    /// COMMAND that stops the PHP hub and keeps it from starting at a boot; by default
    /// `systemctl disable --now imedge`. Each COMMAND runs by `bash -c`, in place of systemd's.
    #[arg(long)]
    stop_php: Option<String>,
    /// COMMAND that starts the PHP hub again where the switch fails after its stop; by default
    /// `systemctl enable --now imedge`.
    #[arg(long)]
    start_php: Option<String>,
    /// COMMAND that stops the hub of the shadow operation; by default `systemctl stop imedge-hub`.
    #[arg(long)]
    stop_hub: Option<String>,
    /// COMMAND that starts the hub; by default `systemctl enable --now imedge-hub`.
    #[arg(long)]
    start_hub: Option<String>,
    /// COMMAND that applies the tmpfiles override, in MySQL mode; by default `systemd-tmpfiles
    /// --create /etc/tmpfiles.d/imedge.conf`.
    #[arg(long)]
    apply_tmpfiles: Option<String>,
    /// COMMAND that enables the socket unit, in MySQL mode; by default `systemctl daemon-reload
    /// && systemctl enable --now imedge-hub.socket`.
    #[arg(long)]
    enable_socket: Option<String>,
    /// COMMAND that gives the PHP hub's metric store, in $STORE, to the hub's user; by default
    /// `chown -R imedge-hub:imedge-hub -- "$STORE"`.
    #[arg(long)]
    take_store: Option<String>,
    /// COMMAND that gives the store back to the PHP hub's user, where a failure undoes the switch;
    /// by default `chown -R imedge:imedge -- "$STORE"`.
    #[arg(long)]
    give_store: Option<String>,
    /// COMMAND that disables the socket unit, where a failure undoes the switch; by default
    /// `systemctl disable --now imedge-hub.socket`.
    #[arg(long)]
    disable_socket: Option<String>,
    /// COMMAND that applies the node's tmpfiles entry once the override is gone, where a failure
    /// undoes the switch; by default `systemctl daemon-reload && systemd-tmpfiles --create
    /// /usr/lib/tmpfiles.d/imedge.conf`.
    #[arg(long)]
    restore_tmpfiles: Option<String>,
    /// A listener of the PHP node, besides those of its node.json, that must refuse connections
    /// once the PHP hub stopped; repeatable.
    #[arg(long = "php-listener")]
    php_listeners: Vec<String>,
    /// Seconds the PHP hub's record may take to show it stopped; a record not refreshed for 60
    /// seconds counts as stopped.
    #[arg(long, default_value_t = 75)]
    stopped_within: u64,
}

#[cfg(feature = "mysql")]
fn switch(args: &SwitchArgs) -> Result<(), String> {
    let options = imedge_hub::switch::Options {
        config: args.config.clone(),
        php: args.php.clone(),
        php_home: args.php_home.clone(),
        edge_config: args.edge_config.clone(),
        tmpfiles: args.tmpfiles.clone(),
        socket_unit: args.socket_unit.clone(),
        php_listeners: args.php_listeners.clone(),
        stopped_within: std::time::Duration::from_secs(args.stopped_within),
    };
    // systemd's commands, or those the operator names (ARC-protocol-crates-beside-the-core §9).
    let services = imedge_adapter_systemd::OperatorCommands {
        stop_php: args.stop_php.clone(),
        start_php: args.start_php.clone(),
        stop_hub: args.stop_hub.clone(),
        start_hub: args.start_hub.clone(),
        apply_tmpfiles: args.apply_tmpfiles.clone(),
        restore_tmpfiles: args.restore_tmpfiles.clone(),
        enable_socket: args.enable_socket.clone(),
        disable_socket: args.disable_socket.clone(),
        take_store: args.take_store.clone(),
        give_store: args.give_store.clone(),
        otherwise: imedge_adapter_systemd::SystemdServices,
    };
    let progress = |step: &str| println!("imedge-hub switch: {step}");
    let done =
        imedge_hub::switch::switch(&options, &services, &progress).map_err(|e| e.to_string())?;
    for line in done {
        println!("imedge-hub switch: {}", printable(&line));
    }
    Ok(())
}

#[cfg(not(feature = "mysql"))]
fn switch(_args: &SwitchArgs) -> Result<(), String> {
    Err(
        "the switch of the PHP hub needs imedge-hub built with the Cargo feature mysql \
         (DAT-mysql-mode-ends-with-rest §1); this build holds the hub's own store alone"
            .to_owned(),
    )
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

#[cfg(test)]
mod tests {
    use super::refuse_root;

    // SEC-rrdtool-reaches-rrdcached-without-root §4, the maintainer's decision D54 of 2026-12-14:
    // `imedge-hub compare` run as root, its effective uid being 0, is refused with a message that
    // names how to run it as the hub's service user; any other user passes.
    // Verifies: SEC-rrdtool-reaches-rrdcached-without-root
    #[test]
    fn compare_refuses_to_run_as_root() {
        let refused = refuse_root(0).unwrap_err();
        assert!(refused.contains("not as root"), "{refused}");
        assert!(refused.contains("runuser -u imedge-hub --"), "{refused}");
        assert_eq!(refuse_root(992), Ok(()));
        assert_eq!(refuse_root(1000), Ok(()));
    }

    // SEC-rrdtool-reaches-rrdcached-without-root §4: `compare` refuses root before it reads its
    // configuration, here one that does not exist, whose error would come first otherwise. The
    // read of the effective uid in `run` passes it in; no test runs as root.
    // Verifies: SEC-rrdtool-reaches-rrdcached-without-root
    #[cfg(feature = "mysql")]
    #[test]
    fn compare_as_root_is_refused_before_it_reads_the_configuration() {
        use clap::Parser;

        let cli = super::Cli::try_parse_from([
            "imedge-hub",
            "compare",
            "--config",
            "/nonexistent/hub.toml",
            "--php-store",
            "00000000-0000-0000-0000-000000000001",
            "/nonexistent/php.toml",
        ])
        .unwrap();
        let super::Command::Compare(args) = cli.command else {
            panic!("no comparison");
        };
        let refused = super::compare(&args, 0).unwrap_err();
        assert!(refused.contains("runuser -u imedge-hub --"), "{refused}");
        let other = super::compare(&args, 1000).unwrap_err();
        assert!(!other.contains("not as root"), "{other}");
    }
}
