//! Full-duplex `v2` CBOR streaming upgrade over `mer.sock` (no Tokio, std threads only).

use std::io::{BufReader, Write as _};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use futures::channel::mpsc::UnboundedSender;
use mer_bridge_proto::{ClientMsg, HostMsg, UPGRADE_ACK_LINE, read_frame, write_frame};
use serde::Deserialize;

const BRIDGE_WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// Identifier for a single connected `mer bridge --stdio` session.
pub type BridgeId = u64;

/// Events emitted by an upgraded `v2` bridge connection to [`WorkspaceView`].
#[derive(Debug)]
pub enum BridgeEvent {
    Connected { id: BridgeId, tx: mpsc::Sender<HostMsg> },
    Message { id: BridgeId, msg: ClientMsg },
    Disconnected { id: BridgeId },
}

#[derive(Deserialize)]
struct UpgradeLine {
    v: u32,
    upgrade: String,
}

#[derive(Deserialize)]
struct UpgradeAck {
    v: u32,
    upgraded: bool,
}

/// True when the first JSON line requests a `v2` mobile bridge upgrade.
pub(crate) fn is_bridge_upgrade(line: &str) -> bool {
    serde_json::from_str::<UpgradeLine>(line).is_ok_and(|req| req.v == 2 && req.upgrade == "bridge")
}

/// True when the server replied with a valid `v2` bridge upgrade acknowledgment.
pub(crate) fn is_bridge_ack(line: &str) -> bool {
    serde_json::from_str::<UpgradeAck>(line).is_ok_and(|ack| ack.v == 2 && ack.upgraded)
}

/// Upgrades a live connection from `v1` JSON to full-duplex `v2` length-prefixed CBOR streaming.
pub(crate) fn serve_bridge(
    mut reader: BufReader<UnixStream>,
    mut writer: UnixStream,
    id: BridgeId,
    bridge_tx: &UnboundedSender<BridgeEvent>,
) {
    if reader.get_ref().set_read_timeout(None).is_err()
        || writer.set_write_timeout(Some(BRIDGE_WRITE_TIMEOUT)).is_err()
    {
        return;
    }
    if writer.write_all(UPGRADE_ACK_LINE.as_bytes()).is_err() || writer.flush().is_err() {
        return;
    }

    let (host_tx, host_rx) = mpsc::channel::<HostMsg>();
    if bridge_tx.unbounded_send(BridgeEvent::Connected { id, tx: host_tx }).is_err() {
        return;
    }

    let writer_handle = thread::Builder::new().name("mer-bridge-tx".to_owned()).spawn(move || {
        while let Ok(msg) = host_rx.recv() {
            if write_frame(&mut writer, &msg).is_err() {
                let _ = writer.shutdown(Shutdown::Both);
                break;
            }
        }
    });

    while let Ok(msg) = read_frame::<_, ClientMsg>(&mut reader) {
        if bridge_tx.unbounded_send(BridgeEvent::Message { id, msg }).is_err() {
            break;
        }
    }

    let _ = bridge_tx.unbounded_send(BridgeEvent::Disconnected { id });
    let _ = reader.get_ref().shutdown(Shutdown::Both);
    if let Ok(handle) = writer_handle {
        let _ = handle.join();
    }
}
