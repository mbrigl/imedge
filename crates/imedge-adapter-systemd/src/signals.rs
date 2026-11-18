use std::io;

use imedge_app::ports::StopRequest;
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::iterator::Signals;

/// The stop request by SIGTERM, which systemd sends on `systemctl stop`, or by SIGINT.
pub struct SignalStop {
    signals: Signals,
}

impl SignalStop {
    /// Registers the handlers. A signal that arrives from here on is kept until `wait` reads it.
    pub fn register() -> io::Result<Self> {
        Ok(Self {
            signals: Signals::new([SIGTERM, SIGINT])?,
        })
    }
}

impl StopRequest for SignalStop {
    fn wait(&mut self) -> io::Result<()> {
        match self.signals.forever().next() {
            Some(_) => Ok(()),
            None => Err(io::Error::other("the signal handlers were closed")),
        }
    }
}
