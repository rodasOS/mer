//! Non-secret LAN pairing metadata for `mer-mobile` QR pairing.

use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use mer_bridge_proto::PairingPayload;
use sha2::{Digest as _, Sha256};

/// Default location of the OpenSSH Ed25519 host public key.
#[cfg(windows)]
pub const DEFAULT_SSH_HOST_PUBKEY: &str = r"C:\ProgramData\ssh\ssh_host_ed25519_key.pub";
/// Default location of the OpenSSH Ed25519 host public key on Fedora / Linux.
#[cfg(not(windows))]
pub const DEFAULT_SSH_HOST_PUBKEY: &str = "/etc/ssh/ssh_host_ed25519_key.pub";

/// Why local LAN pairing metadata could not be assembled.
#[derive(Debug, thiserror::Error)]
pub enum PairingError {
    #[error("could not detect a private RFC1918 LAN IPv4 address")]
    NoLanAddress,
    #[error("could not read SSH host key `{path}`: {source}")]
    HostKeyIo {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("malformed OpenSSH public key line")]
    MalformedHostKey,
}

/// Computes the OpenSSH `SHA256:<base64>` fingerprint of an OpenSSH public key line.
pub fn openssh_sha256_fingerprint(public_key_line: &str) -> Result<String, PairingError> {
    let mut parts = public_key_line.split_whitespace();
    let _algo = parts.next().ok_or(PairingError::MalformedHostKey)?;
    let key_b64 = parts.next().ok_or(PairingError::MalformedHostKey)?;
    let raw = STANDARD.decode(key_b64).map_err(|_| PairingError::MalformedHostKey)?;
    if raw.is_empty() {
        return Err(PairingError::MalformedHostKey);
    }
    let digest = Sha256::digest(&raw);
    Ok(format!("SHA256:{}", STANDARD_NO_PAD.encode(digest)))
}

/// Reads an OpenSSH public key file and computes its `SHA256:...` fingerprint.
pub fn ssh_host_fingerprint(path: &Path) -> Result<String, PairingError> {
    let text = std::fs::read_to_string(path)
        .map_err(|source| PairingError::HostKeyIo { path: path.display().to_string(), source })?;
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .ok_or(PairingError::MalformedHostKey)?;
    openssh_sha256_fingerprint(line)
}

/// Best-effort detection of the local RFC1918 LAN IPv4 address without sending any packets.
#[must_use]
pub fn detect_lan_ipv4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    // TEST-NET-1 (RFC 5737): `connect` on UDP only performs a kernel route lookup.
    socket.connect("192.0.2.1:80").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if v4.is_private() => Some(v4),
        _ => None,
    }
}

/// Reads the local machine hostname cleanly from `/etc/hostname` or environment.
#[must_use]
pub fn local_hostname() -> String {
    #[cfg(windows)]
    {
        std::env::var("COMPUTERNAME")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "windows-host".to_owned())
    }
    #[cfg(not(windows))]
    {
        std::fs::read_to_string("/etc/hostname")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("HOSTNAME").ok().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "linux-host".to_owned())
    }
}

/// Assembles a public, secret-free [`PairingPayload`] for this host.
pub fn build_local_pairing(port: u16, ttl_secs: u64) -> Result<PairingPayload, PairingError> {
    let host = detect_lan_ipv4().ok_or(PairingError::NoLanAddress)?.to_string();
    let host_fp = ssh_host_fingerprint(Path::new(DEFAULT_SSH_HOST_PUBKEY))?;
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "user".to_owned());
    let machine = local_hostname();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    Ok(PairingPayload {
        v: 1,
        host,
        port,
        user,
        machine,
        host_fp,
        bridge_cmd: "mer bridge --stdio".to_owned(),
        expires_at: now.saturating_add(ttl_secs),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openssh_fingerprint_matches_sha256_of_key_blob() {
        // Synthetic 16-byte key blob base64-encoded.
        let blob = b"0123456789abcdef";
        let line = format!("ssh-ed25519 {} host@lan", STANDARD.encode(blob));
        let fp = openssh_sha256_fingerprint(&line).expect("valid key");
        let expected = format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(blob)));
        assert_eq!(fp, expected);
    }

    #[test]
    fn rejects_malformed_key_lines() {
        assert!(openssh_sha256_fingerprint("").is_err());
        assert!(openssh_sha256_fingerprint("ssh-ed25519").is_err());
        assert!(openssh_sha256_fingerprint("ssh-ed25519 !!!not-base64!!!").is_err());
    }
}
