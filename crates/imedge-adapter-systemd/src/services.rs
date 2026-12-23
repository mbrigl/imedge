//! The control of the services of the hub's host (`ServiceControl`), and the run of the edge's
//! program (`EdgeProgram`): the processes the switch of the hub and the migration of a PHP node
//! start, which no composition crate starts itself (ARC-protocol-crates-beside-the-core §9).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

use imedge_app::ports::{EdgeProgram, ServiceAction, ServiceControl};

/// The commands of systemd and its tools for each action, on a host where the PHP hub's unit is
/// `imedge.service`, the hub's `imedge-hub.service`, and the PHP hub's user `imedge`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemdServices;

impl SystemdServices {
    /// The commands of `action`, each a program and its arguments, run in order.
    fn commands<'a>(action: ServiceAction<'a>) -> Vec<Vec<&'a OsStr>> {
        let words = |line: &'static str| line.split(' ').map(OsStr::new).collect::<Vec<_>>();
        let chown = |owner: &'static str, store: &'a Path| {
            let mut command = words(owner);
            command.push(store.as_os_str());
            command
        };
        match action {
            ServiceAction::StopPhpHub => vec![words("systemctl disable --now imedge")],
            ServiceAction::StartPhpHub => vec![words("systemctl enable --now imedge")],
            ServiceAction::StopHub => vec![words("systemctl stop imedge-hub")],
            ServiceAction::StartHub => vec![words("systemctl enable --now imedge-hub")],
            ServiceAction::ApplyTmpfiles => {
                vec![words(
                    "systemd-tmpfiles --create /etc/tmpfiles.d/imedge.conf",
                )]
            }
            ServiceAction::RestoreTmpfiles => vec![
                words("systemctl daemon-reload"),
                words("systemd-tmpfiles --create /usr/lib/tmpfiles.d/imedge.conf"),
            ],
            ServiceAction::EnableSocket => vec![
                words("systemctl daemon-reload"),
                words("systemctl enable --now imedge-hub.socket"),
            ],
            ServiceAction::DisableSocket => {
                vec![words("systemctl disable --now imedge-hub.socket")]
            }
            ServiceAction::TakeStore(store) => {
                vec![chown("chown -R imedge-hub:imedge-hub --", store)]
            }
            ServiceAction::GiveStore(store) => vec![chown("chown -R imedge:imedge --", store)],
        }
    }
}

impl ServiceControl for SystemdServices {
    fn run(&self, action: ServiceAction<'_>) -> Result<(), String> {
        for words in Self::commands(action) {
            let (program, arguments) = words.split_first().ok_or("no command")?;
            let line = words
                .iter()
                .map(|w| w.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ");
            let status = Command::new(program)
                .args(arguments)
                .status()
                .map_err(|e| format!("cannot run {}: {e}", program.to_string_lossy()))?;
            if !status.success() {
                return Err(format!("`{line}` failed with {status}"));
            }
        }
        Ok(())
    }
}

/// The commands the operator names for some actions, each run by `bash -c`, the metric store in
/// `$STORE`; any action without one goes to `otherwise`, such as [`SystemdServices`].
#[derive(Debug, Clone)]
pub struct OperatorCommands<S> {
    pub stop_php: Option<String>,
    pub start_php: Option<String>,
    pub stop_hub: Option<String>,
    pub start_hub: Option<String>,
    pub apply_tmpfiles: Option<String>,
    pub restore_tmpfiles: Option<String>,
    pub enable_socket: Option<String>,
    pub disable_socket: Option<String>,
    pub take_store: Option<String>,
    pub give_store: Option<String>,
    pub otherwise: S,
}

impl<S> OperatorCommands<S> {
    /// The operator's command of `action`, if any.
    fn command(&self, action: ServiceAction<'_>) -> Option<&str> {
        match action {
            ServiceAction::StopPhpHub => &self.stop_php,
            ServiceAction::StartPhpHub => &self.start_php,
            ServiceAction::StopHub => &self.stop_hub,
            ServiceAction::StartHub => &self.start_hub,
            ServiceAction::ApplyTmpfiles => &self.apply_tmpfiles,
            ServiceAction::RestoreTmpfiles => &self.restore_tmpfiles,
            ServiceAction::EnableSocket => &self.enable_socket,
            ServiceAction::DisableSocket => &self.disable_socket,
            ServiceAction::TakeStore(_) => &self.take_store,
            ServiceAction::GiveStore(_) => &self.give_store,
        }
        .as_deref()
    }
}

impl<S: ServiceControl> ServiceControl for OperatorCommands<S> {
    fn run(&self, action: ServiceAction<'_>) -> Result<(), String> {
        let Some(command) = self.command(action) else {
            return self.otherwise.run(action);
        };
        let mut bash = Command::new("bash");
        bash.arg("-c").arg(command);
        if let ServiceAction::TakeStore(store) | ServiceAction::GiveStore(store) = action {
            bash.env("STORE", store);
        }
        let status = bash.status().map_err(|e| format!("cannot run bash: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("`{command}` failed with {status}"))
        }
    }
}

/// The edge's program `imedge`, at `program`, which writes the edge's configuration of a PHP node
/// by `imedge import-php --beside-hub`.
#[derive(Debug, Clone)]
pub struct EdgeCommand {
    pub program: PathBuf,
}

impl EdgeProgram for EdgeCommand {
    fn import_beside_hub(&self, home: &Path, env_files: &[PathBuf]) -> Result<Vec<u8>, String> {
        let output = Command::new(&self.program)
            .arg("import-php")
            .arg("--beside-hub")
            .arg("--home")
            .arg(home)
            .args(
                env_files
                    .iter()
                    .flat_map(|f| [OsStr::new("--env-file"), f.as_os_str()]),
            )
            .output()
            .map_err(|e| format!("cannot run {}: {e}", self.program.display()))?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(format!(
                "{} import-php --beside-hub failed: {}",
                self.program.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of its own below the system's temporary directory.
    fn directory(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("imedge-services-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The service control that every action reaches only where the operator names none.
    struct Unnamed;

    impl ServiceControl for Unnamed {
        fn run(&self, action: ServiceAction<'_>) -> Result<(), String> {
            Err(format!("unnamed {action:?}"))
        }
    }

    #[test]
    fn the_operators_command_runs_by_bash_with_the_store_and_the_rest_goes_to_systemd() {
        let dir = directory("operator");
        let log = dir.join("log");
        let commands = OperatorCommands {
            take_store: Some(format!("echo \"take $STORE\" >> '{}'", log.display())),
            stop_hub: Some("exit 3".into()),
            stop_php: None,
            start_php: None,
            start_hub: None,
            apply_tmpfiles: None,
            restore_tmpfiles: None,
            enable_socket: None,
            disable_socket: None,
            give_store: None,
            otherwise: Unnamed,
        };
        commands
            .run(ServiceAction::TakeStore(Path::new("/the store")))
            .unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "take /the store\n");
        assert_eq!(
            commands.run(ServiceAction::StopHub).unwrap_err(),
            "`exit 3` failed with exit status: 3"
        );
        assert_eq!(
            commands.run(ServiceAction::StartHub).unwrap_err(),
            "unnamed StartHub"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn systemd_takes_the_commands_the_runbook_names() {
        let line = |action| {
            SystemdServices::commands(action)
                .iter()
                .map(|words| {
                    words
                        .iter()
                        .map(|w| w.to_string_lossy())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect::<Vec<_>>()
                .join(" && ")
        };
        let store = Path::new("/var/lib/imedge/metrics");
        for (action, expected) in [
            (ServiceAction::StopPhpHub, "systemctl disable --now imedge"),
            (ServiceAction::StartPhpHub, "systemctl enable --now imedge"),
            (ServiceAction::StopHub, "systemctl stop imedge-hub"),
            (ServiceAction::StartHub, "systemctl enable --now imedge-hub"),
            (
                ServiceAction::ApplyTmpfiles,
                "systemd-tmpfiles --create /etc/tmpfiles.d/imedge.conf",
            ),
            (
                ServiceAction::RestoreTmpfiles,
                "systemctl daemon-reload && systemd-tmpfiles --create \
                 /usr/lib/tmpfiles.d/imedge.conf",
            ),
            (
                ServiceAction::EnableSocket,
                "systemctl daemon-reload && systemctl enable --now imedge-hub.socket",
            ),
            (
                ServiceAction::DisableSocket,
                "systemctl disable --now imedge-hub.socket",
            ),
            (
                ServiceAction::TakeStore(store),
                "chown -R imedge-hub:imedge-hub -- /var/lib/imedge/metrics",
            ),
            (
                ServiceAction::GiveStore(store),
                "chown -R imedge:imedge -- /var/lib/imedge/metrics",
            ),
        ] {
            assert_eq!(line(action), expected);
        }
    }

    #[test]
    fn the_edge_program_writes_the_configuration_or_says_why_it_failed() {
        let dir = directory("edge");
        let program = dir.join("imedge");
        // A child of its own writes the program: a file this process held open for writing
        // could pass to a child another test forks meanwhile, and running it would then fail
        // with ETXTBSY (Text file busy).
        let wrote = std::process::Command::new("sh")
            .args([
                "-c",
                "printf '%s' \"$1\" > \"$2\" && chmod 0755 \"$2\"",
                "sh",
            ])
            .arg(
                "#!/bin/sh\nif [ \"$5\" = --env-file ]; then echo \"$@\"; else echo no >&2; \
                 exit 1; fi\n",
            )
            .arg(&program)
            .status()
            .unwrap();
        assert!(wrote.success());
        let edge = EdgeCommand {
            program: program.clone(),
        };
        let written = edge
            .import_beside_hub(Path::new("/home"), &[PathBuf::from("/env")])
            .unwrap();
        assert_eq!(
            written,
            b"import-php --beside-hub --home /home --env-file /env\n"
        );
        assert_eq!(
            edge.import_beside_hub(Path::new("/home"), &[]).unwrap_err(),
            format!("{} import-php --beside-hub failed: no", program.display())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
