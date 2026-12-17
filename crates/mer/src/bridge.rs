//! `mer bridge --stdio`: pure byte relay between SSH stdio and the upgraded `v2` `mer.sock`.

use std::io::{self, ErrorKind, Read as _, Write as _};
use std::net::Shutdown;
use std::path::Path;
use std::process::ExitCode;
use std::thread;

use mer_bridge_proto::EXIT_NO_INSTANCE;
use mer_ipc::Client;

const RELAY_BUF_BYTES: usize = 32 * 1024;

/// Runs `mer bridge --stdio`, exiting with code `75` (`EXIT_NO_INSTANCE`) if no instance runs.
pub fn run_stdio(socket_path: Option<&Path>) -> ExitCode {
    let Some(path) = socket_path else {
        return ExitCode::from(EXIT_NO_INSTANCE);
    };
    let Ok(stream) = Client::connect_bridge(path) else {
        return ExitCode::from(EXIT_NO_INSTANCE);
    };
    let Ok(mut sock_reader) = stream.try_clone() else {
        return ExitCode::FAILURE;
    };
    let mut sock_writer = stream;

    let to_stdout = thread::Builder::new().name("mer-bridge-out".to_owned()).spawn(move || {
        let mut stdout = io::stdout().lock();
        let mut buf = vec![0u8; RELAY_BUF_BYTES];
        loop {
            match sock_reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if stdout.write_all(&buf[..n]).is_err() || stdout.flush().is_err() {
                        break;
                    }
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        let _ = sock_reader.shutdown(Shutdown::Both);
    });

    let mut stdin = io::stdin().lock();
    let mut buf = vec![0u8; RELAY_BUF_BYTES];
    loop {
        match stdin.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if sock_writer.write_all(&buf[..n]).is_err() || sock_writer.flush().is_err() {
                    break;
                }
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let _ = sock_writer.shutdown(Shutdown::Both);
    if let Ok(handle) = to_stdout {
        let _ = handle.join();
    }
    ExitCode::SUCCESS
}
