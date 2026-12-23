use std::io;

use imedge_domain::{NodeIdentity, NodeRole};

use crate::ports::{ServiceManager, StopRequest};

/// Why the node failed to run.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("telling the service manager failed: {0}")]
    ServiceManager(#[source] io::Error),
    #[error("waiting for the stop request failed: {0}")]
    StopRequest(#[source] io::Error),
}

/// Runs the node: reports it ready, waits until it is asked to stop, and reports it stopping.
pub fn run_node(
    identity: &NodeIdentity,
    role: NodeRole,
    manager: &impl ServiceManager,
    stop: &mut impl StopRequest,
) -> Result<(), RunError> {
    let status = format!(
        "node {} ({}) is ready as {role}",
        identity.name, identity.uuid
    );
    manager.ready(&status).map_err(RunError::ServiceManager)?;
    stop.wait().map_err(RunError::StopRequest)?;
    manager.stopping().map_err(RunError::ServiceManager)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use uuid::Uuid;

    use super::*;

    #[derive(Default)]
    struct Recorder(RefCell<Vec<String>>);

    impl ServiceManager for Recorder {
        fn ready(&self, status: &str) -> io::Result<()> {
            self.0.borrow_mut().push(format!("ready: {status}"));
            Ok(())
        }
        fn stopping(&self) -> io::Result<()> {
            self.0.borrow_mut().push("stopping".into());
            Ok(())
        }
    }

    struct Stop<'a>(&'a Recorder);

    impl StopRequest for Stop<'_> {
        fn wait(&mut self) -> io::Result<()> {
            self.0.0.borrow_mut().push("stop requested".into());
            Ok(())
        }
    }

    fn identity() -> NodeIdentity {
        NodeIdentity {
            uuid: Uuid::parse_str("4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40").unwrap(),
            name: "edge-01".into(),
        }
    }

    // Verifies: ARC-protocol-crates-beside-the-core
    #[test]
    fn the_node_reports_ready_then_waits_then_reports_stopping() {
        let recorder = Recorder::default();
        let mut stop = Stop(&recorder);
        run_node(&identity(), NodeRole::Edge, &recorder, &mut stop).unwrap();
        assert_eq!(
            *recorder.0.borrow(),
            [
                "ready: node edge-01 (4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f40) is ready as edge",
                "stop requested",
                "stopping",
            ]
        );
    }

    #[test]
    fn a_failed_stop_request_leaves_out_the_stopping_report() {
        struct Broken;
        impl StopRequest for Broken {
            fn wait(&mut self) -> io::Result<()> {
                Err(io::Error::other("no signal"))
            }
        }
        let recorder = Recorder::default();
        let err = run_node(&identity(), NodeRole::Hub, &recorder, &mut Broken).unwrap_err();
        assert!(matches!(err, RunError::StopRequest(_)));
        assert_eq!(recorder.0.borrow().len(), 1);
    }
}
