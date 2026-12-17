use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use mer_bridge_proto::UPGRADE_REQUEST_LINE;

use crate::bridge::is_bridge_ack;
use crate::protocol::{IpcError, Request, Response, decode_response, encode_request};

const IO_TIMEOUT: Duration = Duration::from_secs(2);
/// Longer than the server's 2 s wait for a `Ctl` reply, so its "timed out" answer can arrive.
const READ_TIMEOUT: Duration = Duration::from_millis(3500);
const MAX_LINE: u64 = 1 << 20;

/// Blocking client for the running instance.
#[derive(Debug)]
pub struct Client;

impl Client {
    /// Sends one request and waits for its response using the default control timeouts.
    ///
    /// # Errors
    /// Fails when the socket cannot be reached or the exchange times out or is malformed.
    pub fn send(path: &Path, request: &Request) -> Result<Response, IpcError> {
        Self::send_with_timeouts(path, request, IO_TIMEOUT, READ_TIMEOUT)
    }

    /// Sends one request with a single tight timeout for both write and read (used by `mer hook`).
    ///
    /// # Errors
    /// Fails when the socket cannot be reached or the exchange times out or is malformed.
    pub fn send_with_timeout(
        path: &Path,
        request: &Request,
        timeout: Duration,
    ) -> Result<Response, IpcError> {
        Self::send_with_timeouts(path, request, timeout, timeout)
    }

    fn send_with_timeouts(
        path: &Path,
        request: &Request,
        write_timeout: Duration,
        read_timeout: Duration,
    ) -> Result<Response, IpcError> {
        let mut stream = UnixStream::connect(path)?;
        stream.set_write_timeout(Some(write_timeout))?;
        stream.set_read_timeout(Some(read_timeout))?;
        stream.write_all(&encode_request(request)?)?;
        stream.flush()?;
        let mut line = String::new();
        BufReader::new(stream.take(MAX_LINE)).read_line(&mut line)?;
        if line.is_empty() {
            return Err(IpcError::Protocol("connection closed without a response".to_owned()));
        }
        decode_response(&line)
    }

    /// True only when a `Ping` gets `Pong`.
    #[must_use]
    pub fn is_running(path: &Path) -> bool {
        matches!(Self::send(path, &Request::Ping), Ok(Response::Pong))
    }

    /// Connects to the running instance and upgrades the socket to the `v2` CBOR bridge stream.
    ///
    /// # Errors
    /// Fails when no instance is listening, the upgrade handshake fails, or i/o times out.
    pub fn connect_bridge(path: &Path) -> Result<UnixStream, IpcError> {
        let mut stream = UnixStream::connect(path)?;
        stream.set_write_timeout(Some(IO_TIMEOUT))?;
        stream.set_read_timeout(Some(READ_TIMEOUT))?;
        stream.write_all(UPGRADE_REQUEST_LINE.as_bytes())?;
        stream.flush()?;

        // Read the single JSON ack line one byte at a time so no following CBOR bytes are buffered.
        let mut line = Vec::with_capacity(64);
        let mut byte = [0u8; 1];
        loop {
            let n = stream.read(&mut byte)?;
            if n == 0 {
                return Err(IpcError::Protocol("connection closed during bridge upgrade".into()));
            }
            line.push(byte[0]);
            if byte[0] == b'\n' {
                break;
            }
            if line.len() > 4096 {
                return Err(IpcError::Protocol("bridge upgrade reply too long".into()));
            }
        }
        let ack = std::str::from_utf8(&line)
            .map_err(|_| IpcError::Protocol("non-utf8 bridge upgrade reply".into()))?;
        if !is_bridge_ack(ack) {
            return Err(IpcError::Protocol(format!("bridge upgrade rejected: {}", ack.trim())));
        }
        stream.set_read_timeout(None)?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        Ok(stream)
    }
}
