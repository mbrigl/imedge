//! The switch of the PHP hub to the Rust hub (`imedge-hub switch`, the README's runbook *Switching
//! the hub*): the order of its steps, the undo of each, and its refusals
//! (ARC-protocol-crates-beside-the-core §8). The hub's composition crate reads the configuration
//! and
//! the PHP hub's files into a [`Plan`], refusing before anything changed where it cannot, and
//! wires the ports: [`ServiceControl`] for the services of the host, [`PhpHubWatch`] for the PHP
//! hub's table of instances and listeners, and [`SwitchFiles`] for the hub's files.
//!
//! The steps, in order, each with what its failure leaves (the convention "A command of several
//! steps says what each failure leaves"):
//!
//! 1. **Another hub instance writes the PHP hub's database** (a fresh record of a Rust hub, or
//!    more than one fresh record), or the table cannot be read: refused, nothing changed. The
//!    operator stops the other instance and switches again.
//! 2. **Stop the PHP hub**, then wait until its record is stopped or stale and no listener of it
//!    accepts a connection. Where the stop command fails, the table of instances cannot be read,
//!    or the PHP hub still runs once the wait ends, the stop command may have stopped or disabled
//!    it: the switch starts it again and refuses, nothing changed. Where that start fails too,
//!    the refusal names it, and the operator starts the PHP hub by hand.
//! 3. **Import the PHP hub's database** into a new database beside the shadow hub's (SQLite mode).
//!    A failure removes the new database and starts the PHP hub again; the shadow hub runs as
//!    before. Where the start fails, the message names it.
//! 4. **Copy the PHP hub's certificates** into the hub's state directory. A failure removes the
//!    imported database and starts the PHP hub again, as in step 3. Copied certificates stay in
//!    `php-ca` of the state directory, which the hub reads only for its overview of the
//!    certificates; the next switch copies them again.
//! 5. **Stop the shadow hub.** A failure removes the imported database and starts the PHP hub
//!    again, as in step 3.
//!
//! From here on each failure undoes what steps 6 to 11 did, in the reverse order, and starts the
//! PHP hub and the shadow hub again. The undo leaves the kept copy `<config>.shadow-<stamp>` of
//! step 8, and the directory `shadow-<stamp>` of step 7 empty beside `shadow-<stamp>-failed`.
//! Where a step of the undo fails, the undo stops there, and the message names the failure and
//! `imedge-hub-rollback`, which the operator runs.
//!
//! 6. **Check again that the PHP hub stopped**, since a worker of it may have escaped the stop. A
//!    PHP hub that runs again, or a table of instances that cannot be read, leaves nothing to undo
//!    but the start of both hubs.
//! 7. **Swap the databases** (SQLite mode): the shadow hub's files move aside and the imported
//!    ones into their place. The undo is recorded once the directory aside exists, before the
//!    first move, so that a swap that fails half way is undone: the files of the half swap move
//!    into `<aside>-failed`, and the shadow hub's back into place.
//! 8. **Keep the configuration of the shadow operation** beside it, then **write the switched
//!    one**. A failure of the copy leaves the configuration as it was; a failure of the write
//!    puts the kept copy back.
//! 9. **Give the PHP hub's metric store to the hub's user.** The undo is recorded before the
//!    command, so that a command that changed part of the store gives it back.
//! 10. **Serve the local socket** (MySQL mode): write and apply the tmpfiles override, write and
//!     enable the socket unit, and point the edge node beside the hub at its own socket. Each
//!     undo is recorded before its write: the undo disables and removes the socket unit, removes
//!     the override and applies the node's tmpfiles entry, and puts the edge node's
//!     configuration back.
//! 11. **Start the hub.** A failure undoes steps 7 to 10.
//!
//! Past step 11 the hub runs: a failure to list the certificates that hold the transition mode on
//! is a line of the output, not a failed switch.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::ports::{PhpHubWatch, ServiceAction, ServiceControl, SwitchFiles};

/// The socket of the edge node on a host that runs the hub (API-mysql-hub-serves-local-socket §6).
pub const EDGE_SOCKET: &str = "/run/imedge-edge/node.sock";

/// The store of the hub, which decides the steps of the switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The hub runs on the PHP hub's database (DAT-mysql-mode-ends-with-rest §5).
    Mysql,
    /// The hub runs on a database of its own, imported from the PHP hub's
    /// (DAT-central-store-own-schema §9, §12).
    Sqlite,
}

/// What the switch knows before it stops anything, read by the hub's composition crate.
#[derive(Debug, Clone)]
pub struct Plan {
    pub mode: Mode,
    /// The hub's node UUID.
    pub hub: Uuid,
    /// The PHP hub's name and node UUID.
    pub php_name: String,
    pub php_uuid: Uuid,
    /// The PHP hub's CA directory.
    pub php_ca: PathBuf,
    /// The PHP hub's metric store of Icinga performance data, if it has one.
    pub store: Option<PathBuf>,
    /// The name of the PHP hub's database, for the messages.
    pub database: String,
    /// The hub's configuration, and the copy of the shadow operation's kept beside it.
    pub config: PathBuf,
    pub kept: PathBuf,
    /// The hub's state directory, and the directory the shadow hub's database moves into.
    pub state: PathBuf,
    pub aside: PathBuf,
    pub edge_config: PathBuf,
    pub tmpfiles: PathBuf,
    pub socket_unit: PathBuf,
    /// How long the PHP hub's record may take to show it stopped.
    pub stopped_within: Duration,
}

/// The ports the switch runs its steps through, and where it says each step it takes.
pub struct Ports<'a> {
    pub services: &'a dyn ServiceControl,
    pub php: &'a dyn PhpHubWatch,
    pub files: &'a dyn SwitchFiles,
    /// Told the step before each action on the services.
    pub progress: &'a dyn Fn(&str),
}

/// What the switch did, line by line, for the operator.
pub type Done = Vec<String>;

/// Why the switch stopped: before anything changed, or past the stop of the PHP hub, where it
/// started the PHP hub again where it could.
#[derive(Debug, thiserror::Error)]
pub enum SwitchError {
    #[error("{0}; nothing changed")]
    Refused(String),
    #[error("{0}")]
    Failed(String),
}

/// What the switch changed past the stop of the shadow hub, so that a failure undoes it.
#[derive(Default)]
struct Undo {
    /// The shadow hub's database files may have moved aside.
    swapped: bool,
    /// The shadow operation's configuration is kept beside the switched one.
    kept: bool,
    store_taken: Option<PathBuf>,
    override_written: bool,
    unit_written: bool,
    /// The edge node's configuration before the switch set its socket.
    edge: Option<String>,
}

impl Ports<'_> {
    /// Takes `action`, naming `step`.
    fn run(&self, step: &str, action: ServiceAction<'_>) -> Result<(), String> {
        (self.progress)(step);
        self.services
            .run(action)
            .map_err(|why| format!("{step}: {why}"))
    }

    /// What shows that the PHP hub runs: a fresh record in its table of instances, or a listener
    /// of it that accepts a connection; `None` where neither does.
    fn running(&self) -> Result<Option<String>, String> {
        let records = self.php.records()?;
        Ok(match records.iter().find(|r| r.fresh) {
            Some(record) => Some(format!(
                "the PHP hub's record of the process {} on {} is still fresh",
                record.pid, record.host
            )),
            None => self
                .php
                .accepting()
                .map(|listener| format!("the PHP node still accepts connections on {listener}")),
        })
    }
}

/// Refuses where another hub instance than the PHP hub writes the PHP hub's database.
fn alone(plan: &Plan, ports: &Ports<'_>) -> Result<(), String> {
    let writers = ports.php.records()?;
    let fresh: Vec<_> = writers.iter().filter(|r| r.fresh).collect();
    if let Some(rust) = fresh.iter().find(|r| r.rust) {
        return Err(format!(
            "another hub instance writes the PHP hub's database {}: the Rust hub of the process \
             {} ({}) on {}",
            plan.database, rust.pid, rust.path, rust.host
        ));
    }
    if fresh.len() > 1 {
        return Err(format!(
            "{} hub instances write the PHP hub's database {}: the processes {}; stop all but the \
             PHP hub",
            fresh.len(),
            plan.database,
            fresh
                .iter()
                .map(|r| format!("{} on {}", r.pid, r.host))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(())
}

/// Stops the PHP hub, and waits until its record in the table of instances is stopped or stale
/// and none of its listeners accepts a connection.
fn stop_the_php_hub(plan: &Plan, ports: &Ports<'_>) -> Result<(), String> {
    ports
        .run("stop the PHP hub", ServiceAction::StopPhpHub)
        .map_err(|e| format!("cannot stop the PHP hub: {e}"))?;
    let deadline = Instant::now() + plan.stopped_within;
    loop {
        match ports.running()? {
            None => return Ok(()),
            Some(still) if Instant::now() >= deadline => {
                return Err(format!(
                    "{still} {} seconds after the stop: the PHP hub still runs",
                    plan.stopped_within.as_secs()
                ));
            }
            Some(_) => ports.php.pause(),
        }
    }
}

/// Refuses where the PHP hub runs again since its stop, as a worker of it that escaped the stop
/// does (decision 51 of the hub's pull request): checked just before the hub takes over the PHP
/// hub's database, which no two hubs may write at once.
fn still_stopped(ports: &Ports<'_>) -> Result<(), String> {
    match ports.running()? {
        None => Ok(()),
        Some(why) => Err(format!(
            "the PHP hub runs again since its stop: {why}; stop each of its processes, then \
             switch again"
        )),
    }
}

/// Switches the PHP hub of `plan` to the hub, through `ports`.
///
/// # Errors
/// [`SwitchError::Refused`] where it changed nothing, such as when the PHP hub cannot be stopped
/// or another hub instance writes its database; [`SwitchError::Failed`] past that point.
pub fn switch(plan: &Plan, ports: &Ports<'_>) -> Result<Done, SwitchError> {
    alone(plan, ports).map_err(SwitchError::Refused)?;
    let mut done = Done::new();
    if let Err(e) = stop_the_php_hub(plan, ports) {
        // The stop command may have stopped or disabled the PHP hub: start it again, so that
        // nothing changed.
        return Err(SwitchError::Refused(
            match ports.run("start the PHP hub again", ServiceAction::StartPhpHub) {
                Ok(()) => format!("{e}; started the PHP hub again"),
                Err(again) => format!("{e}; and {again}: start the PHP hub by hand"),
            },
        ));
    }
    done.push(
        "the PHP hub is stopped: its record in the table of instances is stopped or stale, and \
         no listener of it accepts a connection"
            .into(),
    );
    // From here on a failure before the shadow hub stops starts the PHP hub again.
    let again = |why: String| {
        let started = ports.run("start the PHP hub again", ServiceAction::StartPhpHub);
        SwitchError::Failed(match started {
            Ok(()) => format!("{why}; the PHP hub runs again, and the shadow hub as before"),
            Err(e) => format!("{why}; and {e}"),
        })
    };
    if plan.mode == Mode::Sqlite {
        match ports.files.import() {
            Ok(lines) => done.extend(lines),
            Err(e) => {
                ports.files.discard_import();
                return Err(again(format!("the import refused: {e}")));
            }
        }
    }
    let copied = ports.files.import_certificates().map_err(|e| {
        ports.files.discard_import();
        again(e)
    })?;
    done.push(format!(
        "took over the PHP hub's CA certificate and {copied} certificates of {} into {}",
        plan.php_ca.join("signed").display(),
        plan.state.join("php-ca").display()
    ));
    if let Err(e) = ports.run("stop the shadow hub", ServiceAction::StopHub) {
        ports.files.discard_import();
        return Err(again(e));
    }
    let mut undo = Undo::default();
    if let Err(why) = take_over(plan, ports, &mut undo, &mut done) {
        // The imported database, where a failure came before the swap moved it.
        ports.files.discard_import();
        let store = plan
            .store
            .as_ref()
            .map(|s| format!(" --store {}", s.display()))
            .unwrap_or_default();
        return Err(SwitchError::Failed(
            match undo_the_switch(plan, ports, &undo) {
                Ok(steps) => format!("{why}; undone: {}", steps.join("; ")),
                Err(e) => format!(
                    "{why}; undoing it failed: {e}; run imedge-hub-rollback{store} to start the \
                     PHP hub again"
                ),
            },
        ));
    }
    done.push(format!(
        "the hub {} runs in place of the PHP hub {} ({}); run `imedge hub follow {}` on every \
         edge host",
        plan.hub, plan.php_name, plan.php_uuid, plan.hub
    ));
    // The hub runs: a failure to list the certificates is a line of the output, not a failed
    // switch.
    match ports.files.holding_the_transition_mode() {
        Ok(holding) if holding.is_empty() => {
            done.push("no certificate without UUID and roles holds the transition mode on".into());
        }
        Ok(holding) => {
            done.push(format!(
                "the transition mode stays on: {} certificates without UUID and roles hold it \
                 on, the PHP hub's own among them until the acceptance:",
                holding.len()
            ));
            done.extend(holding.into_iter().map(|line| format!("  {line}")));
        }
        Err(e) => done.push(format!(
            "the hub runs, but cannot list the certificates that hold the transition mode on: \
             {e}; run `imedge-hub certificates`"
        )),
    }
    Ok(done)
}

/// The switch's changes past the stop of the shadow hub, steps 6 to 11, each recorded in `undo`:
/// the databases, the configuration, the metric store, the socket, and the start of the hub.
fn take_over(
    plan: &Plan,
    ports: &Ports<'_>,
    undo: &mut Undo,
    done: &mut Done,
) -> Result<(), String> {
    still_stopped(ports)?;
    if plan.mode == Mode::Sqlite {
        ports.files.set_aside()?;
        // Before the first move: a swap that fails half way is undone as well.
        undo.swapped = true;
        ports.files.swap()?;
        done.push(format!(
            "moved the shadow hub's database to {} and put the imported one in its place",
            plan.aside.display()
        ));
    }
    ports.files.keep_config()?;
    undo.kept = true;
    ports.files.write_config()?;
    done.push(format!(
        "{} names the PHP hub's {}; the shadow operation's file is {}",
        plan.config.display(),
        match plan.mode {
            Mode::Mysql => "database and metric store",
            Mode::Sqlite => "metric store",
        },
        plan.kept.display()
    ));
    if let Some(store) = &plan.store {
        undo.store_taken = Some(store.clone());
        ports.run(
            "give the PHP hub's metric store to the hub",
            ServiceAction::TakeStore(store),
        )?;
    }
    if plan.mode == Mode::Mysql {
        serve_the_socket(plan, ports, undo, done)?;
    }
    ports.run("start the hub", ServiceAction::StartHub)
}

/// Serves the PHP hub's local socket from the hub in MySQL mode
/// (API-mysql-hub-serves-local-socket §5–§7): the tmpfiles override of /run/imedge, the socket
/// unit, and the edge node's socket beside it.
fn serve_the_socket(
    plan: &Plan,
    ports: &Ports<'_>,
    undo: &mut Undo,
    done: &mut Done,
) -> Result<(), String> {
    undo.override_written = true;
    ports.files.write_override()?;
    ports.run(
        "apply the tmpfiles override of /run/imedge",
        ServiceAction::ApplyTmpfiles,
    )?;
    undo.unit_written = true;
    ports.files.write_socket_unit()?;
    ports.run("enable imedge-hub.socket", ServiceAction::EnableSocket)?;
    if let Some(before) = ports.files.edge_config()? {
        undo.edge = Some(before.clone());
        ports.files.point_edge_at_its_socket(&before)?;
        done.push(format!(
            "{} names the socket {EDGE_SOCKET}; restart the edge node to take it",
            plan.edge_config.display()
        ));
    }
    Ok(())
}

/// Undoes `undo` in the reverse order and starts the PHP hub and the shadow hub again; the
/// steps it took, or the first that failed.
fn undo_the_switch(plan: &Plan, ports: &Ports<'_>, undo: &Undo) -> Result<Vec<String>, String> {
    let mut steps = Vec::new();
    if let Some(edge) = &undo.edge {
        ports.files.put_edge_back(edge)?;
        steps.push(format!("put {} back", plan.edge_config.display()));
    }
    if undo.unit_written {
        ports.run("disable imedge-hub.socket", ServiceAction::DisableSocket)?;
        ports.files.remove_socket_unit()?;
        steps.push(format!("removed {}", plan.socket_unit.display()));
    }
    if undo.override_written {
        ports.files.remove_override()?;
        ports.run(
            "apply the node's tmpfiles entry",
            ServiceAction::RestoreTmpfiles,
        )?;
        steps.push(format!("removed {}", plan.tmpfiles.display()));
    }
    if let Some(store) = &undo.store_taken {
        ports.run(
            "give the PHP hub's metric store back",
            ServiceAction::GiveStore(store),
        )?;
        steps.push(format!("gave {} back", store.display()));
    }
    if undo.kept {
        ports.files.restore_config()?;
        steps.push(format!(
            "put the shadow operation's {} back",
            plan.config.display()
        ));
    }
    if undo.swapped {
        let failed = ports.files.swap_back()?;
        steps.push(format!(
            "put the shadow hub's database back, the imported one into {}",
            failed.display()
        ));
    }
    ports.run("start the PHP hub again", ServiceAction::StartPhpHub)?;
    ports.run("start the shadow hub again", ServiceAction::StartHub)?;
    steps.push("the PHP hub and the shadow hub run again".into());
    Ok(steps)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::*;
    use crate::ports::InstanceRecord;

    /// Where the database files of the hub's state directory stand.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Database {
        Shadow,
        Imported,
        /// A swap that failed half way: the shadow hub's files aside, the imported ones not in
        /// their place.
        Half,
    }

    /// The host the fake ports act on: what runs, and what the hub's files hold.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct World {
        php_runs: bool,
        /// A worker of the PHP hub escaped its stop, and runs again once the shadow hub stopped.
        php_escapes: bool,
        hub_runs: bool,
        store_with_hub: bool,
        override_written: bool,
        override_applied: bool,
        unit_written: bool,
        socket_enabled: bool,
        edge: &'static str,
        config_switched: bool,
        database: Database,
        staging: bool,
        // What a failure may leave, as the module's list says.
        kept: bool,
        certificates: bool,
        aside: bool,
    }

    impl World {
        fn before() -> World {
            World {
                php_runs: true,
                php_escapes: false,
                hub_runs: true,
                store_with_hub: false,
                override_written: false,
                override_applied: false,
                unit_written: false,
                socket_enabled: false,
                edge: "before",
                config_switched: false,
                database: Database::Shadow,
                staging: false,
                kept: false,
                certificates: false,
                aside: false,
            }
        }

        /// The world before, with what the module's list lets a failure leave: the kept copy of
        /// the configuration, the copied certificates, and the directory of the swap.
        fn as_before(&self) -> World {
            World {
                kept: self.kept,
                certificates: self.certificates,
                aside: self.aside,
                php_escapes: self.php_escapes,
                ..World::before()
            }
        }
    }

    /// The fake ports of one host: each fails at the steps or file operations of `failing`,
    /// with "fake failure of <name>".
    struct Host {
        world: RefCell<World>,
        failing: BTreeSet<&'static str>,
        /// The step last announced, which names the action on the services.
        step: RefCell<String>,
        /// Every step and file operation, in order.
        calls: RefCell<Vec<String>>,
        /// Records of other hub instances in the table of instances.
        others: Vec<InstanceRecord>,
        /// The PHP hub keeps running when it is stopped.
        stays: bool,
        /// The PHP node's listener still accepts connections once the PHP hub stopped.
        listening: bool,
        /// The read of the table of instances of this number, from 1, fails.
        records_fail: Option<usize>,
    }

    impl Host {
        fn new(failing: &[&'static str]) -> Host {
            Host {
                world: RefCell::new(World::before()),
                failing: failing.iter().copied().collect(),
                step: RefCell::new(String::new()),
                calls: RefCell::new(Vec::new()),
                others: Vec::new(),
                stays: false,
                listening: false,
                records_fail: None,
            }
        }

        /// Logs `name`, and fails where `failing` names it.
        fn call(&self, name: &str) -> Result<(), String> {
            self.calls.borrow_mut().push(name.to_owned());
            if self.failing.contains(name) {
                Err(format!("fake failure of {name}"))
            } else {
                Ok(())
            }
        }

        fn change(&self, name: &str, f: impl FnOnce(&mut World)) -> Result<(), String> {
            self.call(name)?;
            f(&mut self.world.borrow_mut());
            Ok(())
        }

        fn world(&self) -> World {
            self.world.borrow().clone()
        }
    }

    impl ServiceControl for Host {
        fn run(&self, action: ServiceAction<'_>) -> Result<(), String> {
            let step = self.step.borrow().clone();
            let mut world = self.world.borrow_mut();
            if self.failing.contains(step.as_str()) {
                self.calls.borrow_mut().push(step.clone());
                match action {
                    // A stop command may have stopped and disabled the PHP hub before it failed.
                    ServiceAction::StopPhpHub => world.php_runs = false,
                    // A chown may have changed part of the store before it failed.
                    ServiceAction::TakeStore(_) => world.store_with_hub = true,
                    // systemd-tmpfiles may have applied part of the override.
                    ServiceAction::ApplyTmpfiles => world.override_applied = world.override_written,
                    // The socket unit may have been enabled before its start failed.
                    ServiceAction::EnableSocket => world.socket_enabled = world.unit_written,
                    // The hub may have started before it failed.
                    ServiceAction::StartHub => world.hub_runs = true,
                    _ => {}
                }
                return Err(format!("fake failure of {step}"));
            }
            self.calls.borrow_mut().push(step);
            match action {
                ServiceAction::StopPhpHub => world.php_runs = self.stays,
                ServiceAction::StartPhpHub => world.php_runs = true,
                ServiceAction::StopHub => {
                    world.hub_runs = false;
                    if world.php_escapes {
                        world.php_runs = true;
                    }
                }
                ServiceAction::StartHub => world.hub_runs = true,
                ServiceAction::ApplyTmpfiles => world.override_applied = world.override_written,
                ServiceAction::RestoreTmpfiles => world.override_applied = false,
                ServiceAction::EnableSocket => world.socket_enabled = world.unit_written,
                ServiceAction::DisableSocket => world.socket_enabled = false,
                ServiceAction::TakeStore(store) => {
                    assert_eq!(store, Path::new("/store"));
                    world.store_with_hub = true;
                }
                ServiceAction::GiveStore(store) => {
                    assert_eq!(store, Path::new("/store"));
                    world.store_with_hub = false;
                }
            }
            Ok(())
        }
    }

    impl PhpHubWatch for Host {
        fn records(&self) -> Result<Vec<InstanceRecord>, String> {
            self.call("records")?;
            let read = self
                .calls
                .borrow()
                .iter()
                .filter(|c| *c == "records")
                .count();
            if self.records_fail == Some(read) {
                return Err(format!("fake failure of records {read}"));
            }
            let mut records = self.others.clone();
            records.push(InstanceRecord {
                host: "hub-host".into(),
                pid: 4242,
                path: "/usr/bin/imedge-daemon".into(),
                fresh: self.world.borrow().php_runs,
                rust: false,
            });
            Ok(records)
        }

        fn accepting(&self) -> Option<String> {
            self.listening.then(|| "0.0.0.0:5661".to_owned())
        }

        fn pause(&self) {}
    }

    impl SwitchFiles for Host {
        fn import(&self) -> Result<Vec<String>, String> {
            self.change("import", |w| w.staging = true)?;
            Ok(vec!["imported".into()])
        }

        fn discard_import(&self) {
            self.calls.borrow_mut().push("discard_import".into());
            self.world.borrow_mut().staging = false;
        }

        fn import_certificates(&self) -> Result<usize, String> {
            self.change("import_certificates", |w| w.certificates = true)?;
            Ok(2)
        }

        fn set_aside(&self) -> Result<(), String> {
            self.change("set_aside", |w| w.aside = true)
        }

        fn swap(&self) -> Result<(), String> {
            if let Err(e) = self.call("swap") {
                self.world.borrow_mut().database = Database::Half;
                return Err(e);
            }
            let mut world = self.world.borrow_mut();
            world.database = Database::Imported;
            world.staging = false;
            Ok(())
        }

        fn swap_back(&self) -> Result<PathBuf, String> {
            assert!(
                self.world.borrow().aside,
                "a swap back without its directory aside"
            );
            self.change("swap_back", |w| w.database = Database::Shadow)?;
            Ok("/state/shadow-stamp-failed".into())
        }

        fn keep_config(&self) -> Result<(), String> {
            self.change("keep_config", |w| w.kept = true)
        }

        fn write_config(&self) -> Result<(), String> {
            self.change("write_config", |w| w.config_switched = true)
        }

        fn restore_config(&self) -> Result<(), String> {
            assert!(
                self.world.borrow().kept,
                "a configuration put back that was not kept"
            );
            self.change("restore_config", |w| w.config_switched = false)
        }

        fn write_override(&self) -> Result<(), String> {
            self.change("write_override", |w| w.override_written = true)
        }

        fn remove_override(&self) -> Result<(), String> {
            self.change("remove_override", |w| w.override_written = false)
        }

        fn write_socket_unit(&self) -> Result<(), String> {
            self.change("write_socket_unit", |w| w.unit_written = true)
        }

        fn remove_socket_unit(&self) -> Result<(), String> {
            self.change("remove_socket_unit", |w| w.unit_written = false)
        }

        fn edge_config(&self) -> Result<Option<String>, String> {
            self.call("edge_config")?;
            Ok(Some(self.world.borrow().edge.to_owned()))
        }

        fn point_edge_at_its_socket(&self, before: &str) -> Result<(), String> {
            assert_eq!(before, "before");
            self.change("point_edge_at_its_socket", |w| w.edge = "pointed")
        }

        fn put_edge_back(&self, before: &str) -> Result<(), String> {
            assert_eq!(before, "before");
            self.change("put_edge_back", |w| w.edge = "before")
        }

        fn holding_the_transition_mode(&self) -> Result<Vec<String>, String> {
            self.call("holding_the_transition_mode")?;
            Ok(vec!["legacy.pem".into()])
        }
    }

    fn plan(mode: Mode) -> Plan {
        Plan {
            mode,
            hub: Uuid::from_u128(1),
            php_name: "php-hub".into(),
            php_uuid: Uuid::from_u128(2),
            php_ca: "/php/.imedge/CA".into(),
            store: Some("/store".into()),
            database: "imedge".into(),
            config: "/etc/imedge-hub/hub.toml".into(),
            kept: "/etc/imedge-hub/hub.toml.shadow-stamp".into(),
            state: "/state".into(),
            aside: "/state/shadow-stamp".into(),
            edge_config: "/etc/imedge/node.toml".into(),
            tmpfiles: "/etc/tmpfiles.d/imedge.conf".into(),
            socket_unit: "/etc/systemd/system/imedge-hub.socket".into(),
            stopped_within: Duration::ZERO,
        }
    }

    fn run(host: &Host, mode: Mode) -> Result<Done, SwitchError> {
        let progress = |step: &str| *host.step.borrow_mut() = step.to_owned();
        switch(
            &plan(mode),
            &Ports {
                services: host,
                php: host,
                files: host,
                progress: &progress,
            },
        )
    }

    /// The steps and file operations a switch in `mode` takes that has none fail, in order.
    fn forward(mode: Mode) -> Vec<String> {
        let host = Host::new(&[]);
        run(&host, mode).unwrap();
        host.calls.take()
    }

    // Verifies: ARC-protocol-crates-beside-the-core
    #[test]
    fn a_switch_without_a_failure_leaves_the_hub_running_in_place_of_the_php_hub() {
        for mode in [Mode::Mysql, Mode::Sqlite] {
            let host = Host::new(&[]);
            let done = run(&host, mode).unwrap();
            let world = host.world();
            assert!(!world.php_runs && world.hub_runs, "{mode:?}: {world:?}");
            assert!(world.store_with_hub && world.config_switched && world.kept);
            assert_eq!(world.override_applied, mode == Mode::Mysql);
            assert_eq!(world.socket_enabled, mode == Mode::Mysql);
            assert_eq!(world.edge == "pointed", mode == Mode::Mysql);
            let database = match mode {
                Mode::Mysql => Database::Shadow,
                Mode::Sqlite => Database::Imported,
            };
            assert_eq!(world.database, database);
            assert!(!world.staging);
            assert!(
                done.iter().any(|l| l.starts_with(
                    "the hub 00000000-0000-0000-0000-000000000001 \
                                                   runs in place of the PHP hub php-hub"
                )),
                "{done:?}"
            );
            assert_eq!(done.last().map(String::as_str), Some("  legacy.pem"));
        }
    }

    // Criterion 3 of ticket 02 of the revision of 2026-12-07: each step fails in turn; each
    // failure leaves what the module's list says, the PHP hub and the shadow hub running as
    // before, a refusal before the stop of the PHP hub's effect saying nothing changed.
    // Verifies: ARC-protocol-crates-beside-the-core
    #[test]
    fn each_failing_step_leaves_both_hubs_as_before_and_what_the_list_says() {
        for mode in [Mode::Mysql, Mode::Sqlite] {
            let steps = forward(mode);
            let last = steps.len() - 1;
            assert_eq!(steps[last], "holding_the_transition_mode");
            // Each step up to the start of the hub; past it the hub runs.
            for failing in &steps[..last] {
                if failing == "records" {
                    continue;
                }
                let name: &'static str = failing.clone().leak();
                let host = Host::new(&[name]);
                let failed = run(&host, mode).expect_err(name);
                let said = failed.to_string();
                assert!(said.contains(&format!("fake failure of {name}")), "{said}");
                let world = host.world();
                assert_eq!(world, world.as_before(), "{mode:?}, {name}: {said}");
                let refused = matches!(failed, SwitchError::Refused(_));
                assert_eq!(
                    refused,
                    name == "stop the PHP hub",
                    "{mode:?}, {name}: {said}"
                );
                if refused {
                    assert!(said.ends_with("started the PHP hub again; nothing changed"));
                } else {
                    assert!(!said.contains("imedge-hub-rollback"), "{said}");
                }
                if world.kept {
                    assert!(said.contains("put the shadow operation's"), "{said}");
                }
                if world.aside {
                    assert!(said.contains("into /state/shadow-stamp-failed"), "{said}");
                }
            }
        }
    }

    // A refusal after a side effect names what it could not undo: each step of the undo fails in
    // turn after the start of the hub failed.
    // Verifies: ARC-protocol-crates-beside-the-core
    #[test]
    fn a_failing_undo_names_its_step_and_the_rollback() {
        for mode in [Mode::Mysql, Mode::Sqlite] {
            let host = Host::new(&["start the hub"]);
            let said = run(&host, mode).unwrap_err().to_string();
            let undo: Vec<String> = host
                .calls
                .take()
                .into_iter()
                .skip_while(|c| c != "start the hub")
                .skip(1)
                .filter(|c| c != "discard_import")
                .collect();
            assert!(said.contains("; undone: "), "{said}");
            assert_eq!(undo.last().unwrap(), "start the shadow hub again");
            for failing in undo {
                let name: &'static str = failing.leak();
                let host = Host::new(&["start the hub", name]);
                let said = run(&host, mode).unwrap_err().to_string();
                assert!(
                    said.contains("undoing it failed: ")
                        && said
                            .contains(&format!("fake failure of {name}; run imedge-hub-rollback"))
                        && said.contains("run imedge-hub-rollback --store /store to start the PHP"),
                    "{mode:?}, {name}: {said}"
                );
            }
        }
    }

    // Before the shadow hub stops, a failure starts the PHP hub again; where that fails too, the
    // message names it.
    // Verifies: ARC-protocol-crates-beside-the-core
    #[test]
    fn a_php_hub_that_does_not_start_again_is_named() {
        let host = Host::new(&["stop the PHP hub", "start the PHP hub again"]);
        let said = run(&host, Mode::Mysql).unwrap_err().to_string();
        assert!(
            said.ends_with(
                "and start the PHP hub again: fake failure of start the PHP hub again: start the \
                 PHP hub by hand; nothing changed"
            ),
            "{said}"
        );
        assert!(!host.world().php_runs);
        for failing in ["import", "import_certificates", "stop the shadow hub"] {
            let host = Host::new(&[failing, "start the PHP hub again"]);
            let said = run(&host, Mode::Sqlite).unwrap_err().to_string();
            assert!(
                said.ends_with(
                    "and start the PHP hub again: fake failure of start the PHP hub again"
                ),
                "{failing}: {said}"
            );
            assert!(!host.world().staging, "{failing}");
        }
    }

    // Verifies: ARC-protocol-crates-beside-the-core
    #[test]
    fn a_php_hub_that_keeps_running_or_runs_again_stops_the_switch() {
        // Its record stays fresh after the stop: it is started again, nothing changed.
        let host = Host {
            stays: true,
            ..Host::new(&[])
        };
        let failed = run(&host, Mode::Mysql).unwrap_err();
        assert!(matches!(failed, SwitchError::Refused(_)));
        assert_eq!(
            failed.to_string(),
            "the PHP hub's record of the process 4242 on hub-host is still fresh 0 seconds after \
             the stop: the PHP hub still runs; started the PHP hub again; nothing changed"
        );
        assert_eq!(
            *host.calls.borrow(),
            [
                "records",
                "stop the PHP hub",
                "records",
                "start the PHP hub again"
            ]
        );
        // A worker of it escaped the stop and runs once the shadow hub stopped.
        for mode in [Mode::Mysql, Mode::Sqlite] {
            let host = Host::new(&[]);
            host.world.borrow_mut().php_escapes = true;
            let said = run(&host, mode).unwrap_err().to_string();
            assert!(
                said.starts_with(
                    "the PHP hub runs again since its stop: the PHP hub's record of the process \
                     4242 on hub-host is still fresh"
                ),
                "{said}"
            );
            let world = host.world();
            assert_eq!(world, world.as_before(), "{mode:?}");
            assert!(!host.calls.borrow().iter().any(|c| c == "set_aside"));
        }
        // A listener of the PHP node still accepts connections after the stop.
        let host = Host {
            listening: true,
            ..Host::new(&[])
        };
        assert_eq!(
            run(&host, Mode::Mysql).unwrap_err().to_string(),
            "the PHP node still accepts connections on 0.0.0.0:5661 0 seconds after the stop: \
             the PHP hub still runs; started the PHP hub again; nothing changed"
        );
        assert!(host.world().php_runs);
    }

    // The table of instances cannot be read: before the stop nothing changed; during the wait the
    // PHP hub is started again; at the check before the take-over the switch is undone.
    // Verifies: ARC-protocol-crates-beside-the-core
    #[test]
    fn a_table_of_instances_that_cannot_be_read_leaves_what_the_list_says() {
        for (read, refused, said) in [
            (1, true, "fake failure of records 1; nothing changed"),
            (
                2,
                true,
                "fake failure of records 2; started the PHP hub again; nothing changed",
            ),
            (
                3,
                false,
                "fake failure of records 3; undone: the PHP hub and the shadow hub run again",
            ),
        ] {
            for mode in [Mode::Mysql, Mode::Sqlite] {
                let host = Host {
                    records_fail: Some(read),
                    ..Host::new(&[])
                };
                let failed = run(&host, mode).unwrap_err();
                assert_eq!(matches!(failed, SwitchError::Refused(_)), refused);
                assert_eq!(failed.to_string(), said, "{mode:?}");
                let world = host.world();
                assert_eq!(world, world.as_before(), "{mode:?}, read {read}");
            }
        }
    }

    // Verifies: ARC-protocol-crates-beside-the-core
    #[test]
    fn another_hub_instance_on_the_php_hubs_database_is_refused_before_any_step() {
        let record = |pid, rust| InstanceRecord {
            host: "other".into(),
            pid,
            path: "/usr/bin/imedge-hub".into(),
            fresh: true,
            rust,
        };
        for (others, said) in [
            (
                vec![record(7, true)],
                "another hub instance writes the PHP hub's database imedge: the Rust hub of the \
                 process 7 (/usr/bin/imedge-hub) on other; nothing changed",
            ),
            (
                vec![record(8, false)],
                "2 hub instances write the PHP hub's database imedge: the processes 8 on other, \
                 4242 on hub-host; stop all but the PHP hub; nothing changed",
            ),
        ] {
            let host = Host {
                others,
                ..Host::new(&[])
            };
            let failed = run(&host, Mode::Mysql).unwrap_err();
            assert!(matches!(failed, SwitchError::Refused(_)));
            assert_eq!(failed.to_string(), said);
            assert_eq!(*host.calls.borrow(), ["records"]);
        }
    }
}
