//! Versioned `AF_UNIX` socket protocol between the window, `mer hook`, `mer ctl`, and `mer bridge`.
//!
//! Wire format: one line of JSON per message, `{"v":1,"request":...}` from the client and
//! `{"v":1,"response":...}` back. A different `v` is answered with an error.

mod bridge;
mod client;
mod protocol;
mod server;

pub(crate) mod sys {
    #[cfg(unix)]
    pub use std::os::unix::net::{UnixListener, UnixStream};
    #[cfg(windows)]
    pub use uds_windows::{UnixListener, UnixStream};
}

pub use bridge::{BridgeEvent, BridgeId};
pub use client::Client;
pub use protocol::{CtlCommand, IpcError, PROTOCOL_VERSION, Request, Response, SpaceInfo};
pub use server::{Incoming, Server};
pub use sys::UnixStream as IpcStream;

use std::path::PathBuf;

/// Environment variable holding the pane id (a UUID) for processes started inside a pane.
pub const ENV_PANE_ID: &str = "MER_PANE_ID";
/// Environment variable holding the socket path of the running instance.
pub const ENV_SOCKET: &str = "MER_SOCKET";

/// Default IPC socket path: `$XDG_RUNTIME_DIR/mer/mer.sock` when set and absolute; on Windows
/// falls back to `%LOCALAPPDATA%\mer\run\mer.sock`.
#[must_use]
pub fn socket_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
        && dir.is_absolute()
    {
        return Some(dir.join("mer").join("mer.sock"));
    }
    #[cfg(windows)]
    {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .or_else(|| std::env::var_os("HOME"))
                    .map(|home| PathBuf::from(home).join("AppData").join("Local"))
            })?;
        return Some(base.join("mer").join("run").join("mer.sock"));
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(test)]
mod tests;
