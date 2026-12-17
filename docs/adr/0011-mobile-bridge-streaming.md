# ADR 0011: Mobile Bridge Streaming (`v2`) Without Tokio

- **Status:** Accepted
- **Date:** 2026-12-12

## Context

`mer-mobile` (Android companion client) connects over standard SSH on the local network (LAN) to control live spaces, sleeping tabs, standalone terminals, and AI coding agents running inside `mer` on Linux desktop.

`mer` already exposes a versioned Unix socket (`$XDG_RUNTIME_DIR/mer/mer.sock`) using single-line JSON (`{"v":1,...}`) for `mer ctl` and `mer hook`. That protocol closes after a single request/response with a 2-second timeout and does not stream terminal bytes or live workspace deltas.

At the same time, `mer` desktop intentionally avoids a heavy async runtime like Tokio (ADR 0003, ADR 0005): `mer-ipc` uses `std::os::unix::net::UnixStream` + `std::thread` + `futures::channel::mpsc`, and `mer-term` runs one OS thread per PTY.

## Decision

1. **Shared protocol crate (`crates/mer-bridge-proto`):**
   - Pure `#![deny(unsafe_code)]` crate depending only on `serde`, `ciborium`, and `thiserror`.
   - Defines all `ClientMsg`, `HostMsg`, workspace/pane/agent DTOs, `PairingPayload` (`mer-pair://v1?...`), and length-prefixed CBOR framing (`[u32 big-endian length][CBOR]`, hard cap `MAX_FRAME_BYTES = 256 KiB`).
   - Consumed by `mer-mobile` pinned to a specific git `rev` of `mer` so desktop and mobile cannot drift.

2. **Backwards-compatible `v2` upgrade in `mer-ipc` (no Tokio):**
   - Every connection still starts with the existing 2-second read/write timeout and reads one line.
   - `{"v":1,...}` requests take the exact existing path (`mer ctl`, `mer hook`, `Ping`).
   - `{"v":2,"upgrade":"bridge"}\n` disables the read timeout (`None`), sets a 10-second write timeout, responds `{"v":2,"upgraded":true}\n`, and hands the duplex `UnixStream` to a blocking reader loop + writer `std::thread` forwarding `ClientMsg` / `HostMsg` frames to and from `WorkspaceView`.

3. **Zero-overhead optional PTY output tap in `mer-term`:**
   - `Session` runs a 100% safe `rustix::event::poll` I/O thread per PTY.
   - An `AtomicBool` fast path checks whether a mobile bridge tap is attached; when detached (normal desktop use), overhead is a single relaxed atomic load with zero locking and zero allocations.
   - When attached, raw PTY chunks are sent with non-blocking `SyncSender::try_send` (bounded capacity 64). If a slow Wi-Fi client fills the queue, a `needs_resync` flag is raised instead of blocking the desktop PTY, and a fresh `zstd`-compressed ANSI `PaneSnapshot` is sent once drained.

4. **CLI bridge command (`mer bridge --stdio`):**
   - Connects to `mer.sock`, performs the `v2` upgrade, and relays raw bytes bidirectionally between `stdin`/`stdout` (SSH exec channel) and the Unix socket.
   - Exits with code `75` (`EX_TEMPFAIL`) when no `mer` instance is running so `mer-mobile` can fall back cleanly to Plain SSH.

5. **Safe `AgentQuickAction` execution:**
   - Server-side 64-entry `action_id` ring buffer prevents duplicate execution on Wi-Fi retries.
   - `Approve` and `Deny` are only injected when the pane has a known agent currently in `AgentStatus::Waiting`, using the per-agent sequence table in `mer-agents`.

## Consequences

- **Positive:** Zero extra TCP ports, zero extra daemons (ADR 0003 preserved), zero Tokio in `mer` desktop, headless compatibility (ADR 0005 preserved), and zero performance impact on desktop when no mobile client is connected.
- **Trade-offs:** Closing `mer` completely (`mer quit`) ends bridge sessions until `mer` starts again (mobile falls back to Plain SSH in that case).
