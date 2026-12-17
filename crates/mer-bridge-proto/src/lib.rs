//! Versioned CBOR framing and DTOs for the `mer bridge` v2 streaming protocol.
//!
//! Shared by `mer` (desktop host) and `mer-mobile` (Android/iOS client) so both
//! sides stay strictly synchronized on wire types, limits, and pairing URIs.

#![deny(unsafe_code)]

use std::io::{Read, Write};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Wire protocol version negotiated by `mer bridge --stdio`.
pub const BRIDGE_PROTOCOL_VERSION: u16 = 2;

/// Hard upper bound for a single CBOR frame payload (256 KiB).
pub const MAX_FRAME_BYTES: usize = 256 * 1024;

/// JSON upgrade line sent over `mer.sock` to switch a connection from v1 to v2 CBOR streaming.
pub const UPGRADE_REQUEST_LINE: &str = "{\"v\":2,\"upgrade\":\"bridge\"}\n";

/// JSON acknowledgment line sent back by `mer` before switching to binary CBOR frames.
pub const UPGRADE_ACK_LINE: &str = "{\"v\":2,\"upgraded\":true}\n";

/// Exit code returned by `mer bridge --stdio` when no running `mer` instance owns `mer.sock`
/// (`EX_TEMPFAIL`), signaling `mer-mobile` to fall back to Plain SSH.
pub const EXIT_NO_INSTANCE: u8 = 75;

/// URI scheme used by desktop-to-mobile QR pairing payloads (contains zero secrets).
pub const PAIRING_URI_PREFIX: &str = "mer-pair://v1?";

/// Errors produced while encoding, decoding, or framing `mer-bridge` messages.
#[derive(Debug, thiserror::Error)]
pub enum ProtoError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("empty frame")]
    EmptyFrame,
    #[error("frame length {size} exceeds hard limit of {max} bytes")]
    FrameTooLarge { size: usize, max: usize },
    #[error("CBOR serialization failed: {0}")]
    Encode(String),
    #[error("CBOR deserialization failed: {0}")]
    Decode(String),
    #[error("invalid pairing URI: {0}")]
    InvalidPairingUri(String),
}

/// How the host PTY should respond when a mobile client attaches to a pane.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ResizeMode {
    /// Do not resize the desktop PTY (default when desktop window is open).
    Mirror,
    /// Resize the host PTY to match mobile viewport (default when headless or user toggles Fit).
    FitMobile { cols: u16, rows: u16 },
}

/// High-level semantic actions for an AI coding agent running in a pane.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum QuickAction {
    Approve,
    Deny,
    Interrupt,
    SubmitPrompt(String),
}

/// Messages sent from `mer-mobile` to `mer` desktop through `mer bridge --stdio`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum ClientMsg {
    Hello {
        protocol_version: u16,
        client_name: String,
        capabilities: Vec<String>,
    },
    GetSnapshot,
    AttachPane {
        pane_id: String,
        scrollback_lines: u16,
        resize_mode: ResizeMode,
    },
    DetachPane {
        pane_id: String,
    },
    PaneInput {
        pane_id: String,
        data: Vec<u8>,
    },
    /// Semantic action with idempotent `action_id` (UUID) to prevent double-send on Wi-Fi retry.
    AgentQuickAction {
        action_id: String,
        pane_id: String,
        action: QuickAction,
    },
    ResizePane {
        pane_id: String,
        cols: u16,
        rows: u16,
    },
    SpaceNew {
        cwd: Option<String>,
    },
    TerminalNew {
        cwd: Option<String>,
    },
    SpaceWake {
        space_id: String,
    },
    SpaceSleep {
        space_id: String,
    },
    TabFocus {
        space_id: String,
        tab_id: String,
    },
    Ping {
        nonce: u64,
    },
}

/// Agent lifecycle status mirrored to mobile clients.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum AgentStatusDto {
    Detected,
    Idle,
    Working,
    Waiting,
    Done,
}

/// Shell-reported context chips for a live pane.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PaneContextDto {
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
    pub node_version: Option<String>,
    pub at_prompt: bool,
}

/// Wire snapshot of a single terminal pane.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PaneDto {
    pub id: String,
    pub title: String,
    pub folder_name: Option<String>,
    pub program: Option<String>,
    pub agent: Option<String>,
    pub agent_status: Option<AgentStatusDto>,
    pub preview_lines: Vec<String>,
    pub context: PaneContextDto,
}

/// Wire snapshot of a tab inside a space.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TabDto {
    pub id: String,
    pub title: String,
    pub accent: Option<String>,
    pub sleeping: bool,
    pub active: bool,
    pub panes: Vec<PaneDto>,
    pub focused_pane_id: String,
}

/// Wire snapshot of a space or standalone terminal (ADR 0009).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpaceDto {
    pub id: String,
    pub name: String,
    /// `"space"` or `"terminal"`.
    pub kind: String,
    pub accent: Option<String>,
    pub sleeping: bool,
    pub active: bool,
    pub tabs: Vec<TabDto>,
}

/// Full workspace tree at a monotonic `revision`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceDto {
    pub revision: u64,
    pub active_space_id: String,
    pub spaces: Vec<SpaceDto>,
}

/// Incremental workspace updates pushed to connected mobile clients.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum WorkspaceDelta {
    /// Emitted when spaces/tabs structure changes (lightweight replace of affected space).
    SpaceUpdated {
        revision: u64,
        space: SpaceDto,
    },
    SpaceRemoved {
        revision: u64,
        space_id: String,
    },
    ActiveSpaceChanged {
        revision: u64,
        space_id: String,
        tab_id: String,
        pane_id: String,
    },
    PaneContextUpdated {
        revision: u64,
        pane_id: String,
        context: PaneContextDto,
    },
}

/// Messages pushed from `mer` desktop to `mer-mobile`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum HostMsg {
    Welcome {
        mer_version: String,
        hostname: String,
        window_open: bool,
    },
    WorkspaceSnapshot(WorkspaceDto),
    Delta(WorkspaceDelta),
    PaneSnapshot {
        pane_id: String,
        cols: u16,
        rows: u16,
        ansi_zstd: Vec<u8>,
    },
    PaneOutput {
        pane_id: String,
        seq: u64,
        bytes: Vec<u8>,
    },
    AgentStateChanged {
        pane_id: String,
        space_name: String,
        tab_title: String,
        agent: String,
        status: AgentStatusDto,
        preview: Option<String>,
        timestamp_ms: u64,
    },
    ActionAck {
        action_id: String,
        applied: bool,
        reason: Option<String>,
    },
    Pong {
        nonce: u64,
    },
    Error {
        code: String,
        message: String,
    },
}

/// Public, non-secret LAN pairing metadata encoded into the desktop QR code.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PairingPayload {
    pub v: u8,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub machine: String,
    pub host_fp: String,
    pub bridge_cmd: String,
    pub expires_at: u64,
}

impl PairingPayload {
    /// Encodes the payload into a compact `mer-pair://v1?...` URI with percent-encoded fields.
    #[must_use]
    pub fn to_uri(&self) -> String {
        format!(
            "{PAIRING_URI_PREFIX}host={}&port={}&user={}&machine={}&host_fp={}&bridge_cmd={}&expires_at={}",
            percent_encode(&self.host),
            self.port,
            percent_encode(&self.user),
            percent_encode(&self.machine),
            percent_encode(&self.host_fp),
            percent_encode(&self.bridge_cmd),
            self.expires_at,
        )
    }

    /// Parses a `mer-pair://v1?...` URI into a validated [`PairingPayload`].
    pub fn from_uri(uri: &str) -> Result<Self, ProtoError> {
        let query = uri
            .trim()
            .strip_prefix(PAIRING_URI_PREFIX)
            .ok_or_else(|| ProtoError::InvalidPairingUri("missing mer-pair://v1? prefix".into()))?;
        let mut host = None;
        let mut port = 22u16;
        let mut user = None;
        let mut machine = None;
        let mut host_fp = None;
        let mut bridge_cmd = "mer bridge --stdio".to_owned();
        let mut expires_at = 0u64;

        for pair in query.split('&').filter(|s| !s.is_empty()) {
            let (key, value) = pair
                .split_once('=')
                .ok_or_else(|| ProtoError::InvalidPairingUri(format!("malformed pair `{pair}`")))?;
            let decoded = percent_decode(value)?;
            match key {
                "host" => host = Some(decoded),
                "port" => {
                    port = decoded.parse::<u16>().map_err(|_| {
                        ProtoError::InvalidPairingUri(format!("invalid port `{decoded}`"))
                    })?;
                }
                "user" => user = Some(decoded),
                "machine" => machine = Some(decoded),
                "host_fp" => host_fp = Some(decoded),
                "bridge_cmd" => bridge_cmd = decoded,
                "expires_at" => {
                    expires_at = decoded.parse::<u64>().map_err(|_| {
                        ProtoError::InvalidPairingUri(format!("invalid expires_at `{decoded}`"))
                    })?;
                }
                _ => {}
            }
        }

        let host = host
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ProtoError::InvalidPairingUri("missing host".into()))?;
        let user = user
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ProtoError::InvalidPairingUri("missing user".into()))?;
        let host_fp = host_fp
            .filter(|s| s.starts_with("SHA256:") && s.len() > "SHA256:".len())
            .ok_or_else(|| ProtoError::InvalidPairingUri("missing SHA256 host_fp".into()))?;
        let machine = machine.filter(|s| !s.is_empty()).unwrap_or_else(|| host.clone());
        if port == 0 {
            return Err(ProtoError::InvalidPairingUri("port must be non-zero".into()));
        }

        Ok(Self { v: 1, host, port, user, machine, host_fp, bridge_cmd, expires_at })
    }
}

/// Encodes a message into a single `[u32 big-endian length][CBOR payload]` frame.
pub fn encode_frame<T: Serialize>(msg: &T) -> Result<Vec<u8>, ProtoError> {
    let mut payload = Vec::new();
    ciborium::into_writer(msg, &mut payload).map_err(|e| ProtoError::Encode(e.to_string()))?;
    if payload.is_empty() {
        return Err(ProtoError::EmptyFrame);
    }
    if payload.len() > MAX_FRAME_BYTES {
        return Err(ProtoError::FrameTooLarge { size: payload.len(), max: MAX_FRAME_BYTES });
    }
    let len = u32::try_from(payload.len())
        .map_err(|_| ProtoError::FrameTooLarge { size: payload.len(), max: MAX_FRAME_BYTES })?;
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&len.to_be_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
}

/// Decodes a CBOR payload slice (without the 4-byte length prefix).
pub fn decode_payload<T: DeserializeOwned>(payload: &[u8]) -> Result<T, ProtoError> {
    if payload.is_empty() {
        return Err(ProtoError::EmptyFrame);
    }
    if payload.len() > MAX_FRAME_BYTES {
        return Err(ProtoError::FrameTooLarge { size: payload.len(), max: MAX_FRAME_BYTES });
    }
    ciborium::from_reader(payload).map_err(|e| ProtoError::Decode(e.to_string()))
}

/// Writes one length-prefixed CBOR frame to `writer` and flushes it.
pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, msg: &T) -> Result<(), ProtoError> {
    let frame = encode_frame(msg)?;
    writer.write_all(&frame)?;
    writer.flush()?;
    Ok(())
}

/// Reads one length-prefixed CBOR frame from `reader`, enforcing [`MAX_FRAME_BYTES`].
pub fn read_frame<R: Read, T: DeserializeOwned>(reader: &mut R) -> Result<T, ProtoError> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf)?;
    let size = u32::from_be_bytes(len_buf) as usize;
    if size == 0 {
        return Err(ProtoError::EmptyFrame);
    }
    if size > MAX_FRAME_BYTES {
        return Err(ProtoError::FrameTooLarge { size, max: MAX_FRAME_BYTES });
    }
    let mut payload = vec![0u8; size];
    reader.read_exact(&mut payload)?;
    decode_payload(&payload)
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b':') {
            out.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn percent_decode(input: &str) -> Result<String, ProtoError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            if idx + 2 >= bytes.len() {
                return Err(ProtoError::InvalidPairingUri("truncated percent-encoding".into()));
            }
            let hex = std::str::from_utf8(&bytes[idx + 1..idx + 3])
                .map_err(|_| ProtoError::InvalidPairingUri("non-utf8 escape".into()))?;
            let value = u8::from_str_radix(hex, 16)
                .map_err(|_| ProtoError::InvalidPairingUri(format!("bad escape `%{hex}`")))?;
            out.push(value);
            idx += 3;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ProtoError::InvalidPairingUri("non-utf8 field".into()))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn sample_workspace() -> WorkspaceDto {
        WorkspaceDto {
            revision: 7,
            active_space_id: "sp-1".into(),
            spaces: vec![SpaceDto {
                id: "sp-1".into(),
                name: "mer".into(),
                kind: "space".into(),
                accent: Some("blue".into()),
                sleeping: false,
                active: true,
                tabs: vec![TabDto {
                    id: "tab-1".into(),
                    title: "claude".into(),
                    accent: None,
                    sleeping: false,
                    active: true,
                    focused_pane_id: "pane-1".into(),
                    panes: vec![PaneDto {
                        id: "pane-1".into(),
                        title: "claude".into(),
                        folder_name: Some("mer".into()),
                        program: Some("claude".into()),
                        agent: Some("claude".into()),
                        agent_status: Some(AgentStatusDto::Waiting),
                        preview_lines: vec!["Run cargo test?".into(), "[y/N]".into()],
                        context: PaneContextDto {
                            cwd: Some("/home/user/projects/mer".into()),
                            git_branch: Some("main".into()),
                            node_version: Some("v22.14.0".into()),
                            at_prompt: false,
                        },
                    }],
                }],
            }],
        }
    }

    #[test]
    fn every_client_msg_round_trips_through_framed_cbor() {
        let messages = vec![
            ClientMsg::Hello {
                protocol_version: BRIDGE_PROTOCOL_VERSION,
                client_name: "mer-mobile-android".into(),
                capabilities: vec!["cbor".into(), "zstd".into(), "agent_events".into()],
            },
            ClientMsg::GetSnapshot,
            ClientMsg::AttachPane {
                pane_id: "pane-1".into(),
                scrollback_lines: 400,
                resize_mode: ResizeMode::Mirror,
            },
            ClientMsg::AttachPane {
                pane_id: "pane-2".into(),
                scrollback_lines: 200,
                resize_mode: ResizeMode::FitMobile { cols: 80, rows: 24 },
            },
            ClientMsg::DetachPane { pane_id: "pane-1".into() },
            ClientMsg::PaneInput { pane_id: "pane-1".into(), data: b"ls -la\r".to_vec() },
            ClientMsg::AgentQuickAction {
                action_id: "act-1".into(),
                pane_id: "pane-1".into(),
                action: QuickAction::Approve,
            },
            ClientMsg::AgentQuickAction {
                action_id: "act-2".into(),
                pane_id: "pane-1".into(),
                action: QuickAction::Deny,
            },
            ClientMsg::AgentQuickAction {
                action_id: "act-3".into(),
                pane_id: "pane-1".into(),
                action: QuickAction::Interrupt,
            },
            ClientMsg::AgentQuickAction {
                action_id: "act-4".into(),
                pane_id: "pane-1".into(),
                action: QuickAction::SubmitPrompt("fix clippy".into()),
            },
            ClientMsg::ResizePane { pane_id: "pane-1".into(), cols: 100, rows: 32 },
            ClientMsg::SpaceNew { cwd: Some("/tmp".into()) },
            ClientMsg::TerminalNew { cwd: None },
            ClientMsg::SpaceWake { space_id: "sp-2".into() },
            ClientMsg::SpaceSleep { space_id: "sp-2".into() },
            ClientMsg::TabFocus { space_id: "sp-1".into(), tab_id: "tab-1".into() },
            ClientMsg::Ping { nonce: 42 },
        ];

        let mut wire = Vec::new();
        for msg in &messages {
            write_frame(&mut wire, msg).expect("write frame");
        }
        let mut cursor = Cursor::new(wire);
        for expected in &messages {
            let actual: ClientMsg = read_frame(&mut cursor).expect("read frame");
            assert_eq!(&actual, expected);
        }
    }

    #[test]
    fn every_host_msg_round_trips_through_framed_cbor() {
        let ws = sample_workspace();
        let messages = vec![
            HostMsg::Welcome {
                mer_version: "0.1.1".into(),
                hostname: "fedora-workstation".into(),
                window_open: true,
            },
            HostMsg::WorkspaceSnapshot(ws.clone()),
            HostMsg::Delta(WorkspaceDelta::SpaceUpdated {
                revision: 8,
                space: ws.spaces[0].clone(),
            }),
            HostMsg::Delta(WorkspaceDelta::SpaceRemoved { revision: 9, space_id: "sp-2".into() }),
            HostMsg::Delta(WorkspaceDelta::ActiveSpaceChanged {
                revision: 10,
                space_id: "sp-1".into(),
                tab_id: "tab-1".into(),
                pane_id: "pane-1".into(),
            }),
            HostMsg::Delta(WorkspaceDelta::PaneContextUpdated {
                revision: 11,
                pane_id: "pane-1".into(),
                context: PaneContextDto {
                    cwd: Some("/tmp".into()),
                    git_branch: Some("feat".into()),
                    node_version: None,
                    at_prompt: true,
                },
            }),
            HostMsg::PaneSnapshot {
                pane_id: "pane-1".into(),
                cols: 100,
                rows: 30,
                ansi_zstd: vec![1, 2, 3, 4],
            },
            HostMsg::PaneOutput { pane_id: "pane-1".into(), seq: 1, bytes: b"hello\r\n".to_vec() },
            HostMsg::AgentStateChanged {
                pane_id: "pane-1".into(),
                space_name: "mer".into(),
                tab_title: "claude".into(),
                agent: "claude".into(),
                status: AgentStatusDto::Waiting,
                preview: Some("Allow bash command?".into()),
                timestamp_ms: 1_797_050_000_000,
            },
            HostMsg::ActionAck {
                action_id: "act-1".into(),
                applied: false,
                reason: Some("duplicate".into()),
            },
            HostMsg::Pong { nonce: 99 },
            HostMsg::Error { code: "unknown_pane".into(), message: "pane not found".into() },
        ];

        let mut wire = Vec::new();
        for msg in &messages {
            write_frame(&mut wire, msg).expect("write frame");
        }
        let mut cursor = Cursor::new(wire);
        for expected in &messages {
            let actual: HostMsg = read_frame(&mut cursor).expect("read frame");
            assert_eq!(&actual, expected);
        }
    }

    #[test]
    fn oversize_and_zero_frames_are_rejected() {
        let zero = 0u32.to_be_bytes();
        let err = read_frame::<_, ClientMsg>(&mut Cursor::new(zero)).unwrap_err();
        assert!(matches!(err, ProtoError::EmptyFrame));

        let too_big = u32::try_from(MAX_FRAME_BYTES + 1).unwrap().to_be_bytes();
        let err = read_frame::<_, ClientMsg>(&mut Cursor::new(too_big)).unwrap_err();
        assert!(matches!(err, ProtoError::FrameTooLarge { .. }));

        let big_msg =
            ClientMsg::PaneInput { pane_id: "p".into(), data: vec![b'a'; MAX_FRAME_BYTES] };
        let err = encode_frame(&big_msg).unwrap_err();
        assert!(matches!(err, ProtoError::FrameTooLarge { .. }));
    }

    #[test]
    fn pairing_uri_round_trips_and_validates() {
        let payload = PairingPayload {
            v: 1,
            host: "192.168.1.42".into(),
            port: 22,
            user: "developer".into(),
            machine: "fedora-workstation".into(),
            host_fp: "SHA256:9f2a8c1eAbCdEf0123456789+/=".into(),
            bridge_cmd: "mer bridge --stdio".into(),
            expires_at: 1_797_050_000,
        };
        let uri = payload.to_uri();
        assert!(uri.starts_with(PAIRING_URI_PREFIX));
        let parsed = PairingPayload::from_uri(&uri).expect("parses");
        assert_eq!(parsed, payload);

        assert!(PairingPayload::from_uri("https://example.com").is_err());
        assert!(PairingPayload::from_uri("mer-pair://v1?host=192.168.1.42&user=a").is_err());
    }
}
