use std::ffi::OsString;
use std::io;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};

use imedge_app::ports::ServiceManager;

/// The notification socket of systemd, read from `NOTIFY_SOCKET`. Without the variable, as when
/// the node runs outside a unit of `Type=notify`, every notification is a no-op.
#[derive(Debug, Clone)]
pub struct SdNotify {
    socket: Option<OsString>,
}

impl SdNotify {
    /// The socket that `NOTIFY_SOCKET` names, if any.
    pub fn from_env() -> Self {
        Self::new(std::env::var_os("NOTIFY_SOCKET"))
    }

    /// The given socket: a path, or an abstract name after `@`.
    pub fn new(socket: Option<OsString>) -> Self {
        Self {
            socket: socket.filter(|s| !s.is_empty()),
        }
    }

    fn send(&self, state: &str) -> io::Result<()> {
        let Some(socket) = &self.socket else {
            return Ok(());
        };
        let bytes = socket.as_bytes();
        let addr = match bytes.strip_prefix(b"@") {
            Some(name) => SocketAddr::from_abstract_name(name)?,
            None => SocketAddr::from_pathname(socket)?,
        };
        let sent = UnixDatagram::unbound()?.send_to_addr(state.as_bytes(), &addr)?;
        if sent == state.len() {
            Ok(())
        } else {
            Err(io::Error::other("the notification was truncated"))
        }
    }
}

impl ServiceManager for SdNotify {
    fn ready(&self, status: &str) -> io::Result<()> {
        let status = status.replace('\n', " ");
        self.send(&format!("READY=1\nSTATUS={status}\n"))
    }

    fn stopping(&self) -> io::Result<()> {
        self.send("STOPPING=1\n")
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn receive(socket: &UnixDatagram) -> String {
        let mut buf = [0u8; 512];
        let n = socket.recv(&mut buf).unwrap();
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }

    #[test]
    fn ready_and_stopping_reach_a_socket_by_path() {
        let dir = std::env::temp_dir().join(format!("imedge-notify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("notify.sock");
        let _ = std::fs::remove_file(&path);
        let socket = UnixDatagram::bind(&path).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();

        let notify = SdNotify::new(Some(path.clone().into_os_string()));
        notify.ready("up\nand running").unwrap();
        assert_eq!(receive(&socket), "READY=1\nSTATUS=up and running\n");
        notify.stopping().unwrap();
        assert_eq!(receive(&socket), "STOPPING=1\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_abstract_socket_is_named_after_an_at_sign() {
        let name = format!("imedge-notify-test-{}", std::process::id());
        let addr = SocketAddr::from_abstract_name(name.as_bytes()).unwrap();
        let socket = UnixDatagram::bind_addr(&addr).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();

        SdNotify::new(Some(format!("@{name}").into()))
            .stopping()
            .unwrap();
        assert_eq!(receive(&socket), "STOPPING=1\n");
    }

    #[test]
    fn without_a_socket_notifications_are_no_ops() {
        let notify = SdNotify::new(None);
        notify.ready("ready").unwrap();
        notify.stopping().unwrap();
        SdNotify::new(Some(OsString::new())).ready("ready").unwrap();
    }
}
