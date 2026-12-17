//! Mobile bridge session hub: serves connected `mer bridge --stdio` clients from `WorkspaceView`.
//!
//! Runs completely without Tokio and without requiring an open desktop window (ADR 0005 / ADR 0011).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::Context;
use mer_agents::{ActionDeduplicator, AgentKey, AgentStatus, quick_action_bytes};
use mer_bridge_proto::{
    AgentStatusDto, ClientMsg, HostMsg, PaneContextDto, PaneDto, QuickAction, ResizeMode, SpaceDto,
    TabDto, WorkspaceDto,
};
use mer_core::{PaneId, SpaceId, SpaceKind, SpaceState, TabId};
use mer_ipc::{BridgeEvent, BridgeId};

use super::WorkspaceView;

/// Active pane attachment for a single connected mobile bridge client.
struct AttachedPane {
    pane_id: PaneId,
    stop: Arc<AtomicBool>,
}

/// Per-client bridge state tracked inside `WorkspaceView`.
struct BridgeClient {
    tx: mpsc::Sender<HostMsg>,
    attached: Option<AttachedPane>,
    dedup: ActionDeduplicator,
}

/// All live `mer bridge --stdio` connections attached to this workspace.
#[derive(Default)]
pub(super) struct BridgeHub {
    clients: HashMap<BridgeId, BridgeClient>,
    revision: u64,
}

impl BridgeHub {
    pub(super) fn is_empty(&self) -> bool {
        self.clients.is_empty()
    }

    pub(super) fn next_revision(&mut self) -> u64 {
        self.revision = self.revision.saturating_add(1);
        self.revision
    }
}

fn to_agent_status_dto(status: AgentStatus, hooked: bool) -> AgentStatusDto {
    if !hooked && status == AgentStatus::Idle {
        return AgentStatusDto::Detected;
    }
    match status {
        AgentStatus::Idle => AgentStatusDto::Idle,
        AgentStatus::Working => AgentStatusDto::Working,
        AgentStatus::Waiting => AgentStatusDto::Waiting,
        AgentStatus::Done => AgentStatusDto::Done,
    }
}

fn now_unix_ms() -> u64 {
    let millis = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    u64::try_from(millis).unwrap_or(u64::MAX)
}

impl WorkspaceView {
    /// Handles a `v2` bridge lifecycle or client message event from `mer-ipc`.
    pub(super) fn handle_bridge_event(&mut self, event: BridgeEvent, cx: &mut Context<Self>) {
        match event {
            BridgeEvent::Connected { id, tx } => {
                self.bridge.clients.insert(
                    id,
                    BridgeClient { tx, attached: None, dedup: ActionDeduplicator::default() },
                );
            }
            BridgeEvent::Disconnected { id } => {
                self.detach_bridge_client(id, cx);
                self.bridge.clients.remove(&id);
            }
            BridgeEvent::Message { id, msg } => {
                self.handle_bridge_msg(id, msg, cx);
            }
        }
    }

    /// Broadcasts a fresh workspace snapshot to all connected mobile clients after a model change.
    pub(super) fn broadcast_bridge_snapshot(&mut self, cx: &Context<Self>) {
        if self.bridge.is_empty() {
            return;
        }
        let snapshot = self.build_workspace_dto(cx);
        let msg = HostMsg::WorkspaceSnapshot(snapshot);
        for client in self.bridge.clients.values() {
            let _ = client.tx.send(msg.clone());
        }
    }

    /// Pushes an agent transition event to all connected mobile clients.
    pub(super) fn broadcast_bridge_agent_state(
        &self,
        pane_id: PaneId,
        agent: &str,
        status: AgentStatus,
        hooked: bool,
        cx: &Context<Self>,
    ) {
        if self.bridge.is_empty() {
            return;
        }
        let (space_name, tab_title) = self.pane_location_labels(pane_id);
        let preview = self.live.get(&pane_id).and_then(|live| {
            let lines = live.view.read(cx).preview_lines(3);
            (!lines.is_empty()).then(|| lines.join("\n"))
        });
        let msg = HostMsg::AgentStateChanged {
            pane_id: pane_id.as_uuid().to_string(),
            space_name,
            tab_title,
            agent: agent.to_owned(),
            status: to_agent_status_dto(status, hooked),
            preview,
            timestamp_ms: now_unix_ms(),
        };
        for client in self.bridge.clients.values() {
            let _ = client.tx.send(msg.clone());
        }
    }

    fn pane_location_labels(&self, pane_id: PaneId) -> (String, String) {
        for space in self.model.spaces() {
            for tab in space.tabs() {
                if tab.contains(pane_id) {
                    return (space.display_name().to_owned(), tab.display_title().to_owned());
                }
            }
        }
        (String::new(), String::new())
    }

    fn send_bridge(&self, id: BridgeId, msg: HostMsg) {
        if let Some(client) = self.bridge.clients.get(&id) {
            let _ = client.tx.send(msg);
        }
    }

    fn detach_bridge_client(&mut self, id: BridgeId, cx: &Context<Self>) {
        let Some(client) = self.bridge.clients.get_mut(&id) else { return };
        let Some(attached) = client.attached.take() else { return };
        attached.stop.store(true, Ordering::Release);
        let still_used =
            self.bridge.clients.values().any(|other| {
                other.attached.as_ref().is_some_and(|a| a.pane_id == attached.pane_id)
            });
        if !still_used && let Some(live) = self.live.get(&attached.pane_id) {
            live.view.read(cx).detach_output_tap();
        }
    }

    #[allow(clippy::too_many_lines)] // one dispatch arm per ClientMsg variant
    fn handle_bridge_msg(&mut self, id: BridgeId, msg: ClientMsg, cx: &mut Context<Self>) {
        match msg {
            ClientMsg::Hello { .. } => {
                self.send_bridge(
                    id,
                    HostMsg::Welcome {
                        mer_version: env!("CARGO_PKG_VERSION").to_owned(),
                        hostname: mer_agents::local_hostname(),
                        window_open: self.window.is_some(),
                    },
                );
                let snapshot = self.build_workspace_dto(cx);
                self.send_bridge(id, HostMsg::WorkspaceSnapshot(snapshot));
            }
            ClientMsg::GetSnapshot => {
                let snapshot = self.build_workspace_dto(cx);
                self.send_bridge(id, HostMsg::WorkspaceSnapshot(snapshot));
            }
            ClientMsg::AttachPane { pane_id, scrollback_lines, resize_mode } => {
                self.attach_bridge_pane(id, &pane_id, scrollback_lines, resize_mode, cx);
            }
            ClientMsg::DetachPane { .. } => {
                self.detach_bridge_client(id, cx);
            }
            ClientMsg::PaneInput { pane_id, data } => {
                let Some(pane_id) = PaneId::parse(&pane_id) else {
                    self.send_bridge(
                        id,
                        HostMsg::Error {
                            code: "invalid_pane_id".into(),
                            message: "pane_id is not a valid UUID".into(),
                        },
                    );
                    return;
                };
                if let Some(live) = self.live.get(&pane_id) {
                    live.view.read(cx).write_bytes(data);
                } else {
                    self.send_bridge(
                        id,
                        HostMsg::Error {
                            code: "pane_not_live".into(),
                            message: "pane is asleep or does not exist".into(),
                        },
                    );
                }
            }
            ClientMsg::AgentQuickAction { action_id, pane_id, action } => {
                self.handle_bridge_quick_action(id, action_id, &pane_id, &action, cx);
            }
            ClientMsg::ResizePane { pane_id, cols, rows } => {
                if let Some(pane_id) = PaneId::parse(&pane_id)
                    && let Some(live) = self.live.get(&pane_id)
                {
                    live.view.read(cx).resize_grid(cols, rows);
                }
            }
            ClientMsg::SpaceNew { cwd } => {
                let cwd = cwd.map(PathBuf::from).or_else(|| self.focused_cwd(cx));
                self.model.add_space(cwd);
                self.after_model_change(cx);
            }
            ClientMsg::TerminalNew { cwd } => {
                let cwd = cwd.map(PathBuf::from).or_else(|| self.focused_cwd(cx));
                self.model.add_terminal(cwd);
                self.after_model_change(cx);
            }
            ClientMsg::SpaceWake { space_id } => {
                if let Some(index) = self.space_index_by_id(&space_id) {
                    self.select_space(index, cx);
                } else {
                    self.send_bridge(
                        id,
                        HostMsg::Error {
                            code: "unknown_space".into(),
                            message: format!("unknown space `{space_id}`"),
                        },
                    );
                }
            }
            ClientMsg::SpaceSleep { space_id } => {
                if let Some(index) = self.space_index_by_id(&space_id) {
                    if let mer_ipc::Response::Error(message) = self.sleep_from_ctl(index, cx) {
                        self.send_bridge(
                            id,
                            HostMsg::Error { code: "cannot_sleep".into(), message },
                        );
                    }
                } else {
                    self.send_bridge(
                        id,
                        HostMsg::Error {
                            code: "unknown_space".into(),
                            message: format!("unknown space `{space_id}`"),
                        },
                    );
                }
            }
            ClientMsg::TabFocus { space_id, tab_id } => {
                if let Some(space_idx) = self.space_index_by_id(&space_id) {
                    self.select_space(space_idx, cx);
                    if let Some(tab_uuid) = TabId::parse(&tab_id)
                        && let Some(tab_idx) =
                            self.model.active_space().tabs().iter().position(|t| t.id == tab_uuid)
                    {
                        self.model.select_tab(tab_idx);
                        self.after_model_change(cx);
                    }
                }
            }
            ClientMsg::Ping { nonce } => {
                self.send_bridge(id, HostMsg::Pong { nonce });
            }
        }
    }

    fn space_index_by_id(&self, raw: &str) -> Option<usize> {
        let target = SpaceId::parse(raw)?;
        self.model.spaces().iter().position(|s| s.id == target)
    }

    fn attach_bridge_pane(
        &mut self,
        id: BridgeId,
        raw_pane_id: &str,
        scrollback_lines: u16,
        resize_mode: ResizeMode,
        cx: &mut Context<Self>,
    ) {
        self.detach_bridge_client(id, cx);
        let Some(pane_id) = PaneId::parse(raw_pane_id) else {
            self.send_bridge(
                id,
                HostMsg::Error {
                    code: "invalid_pane_id".into(),
                    message: "pane_id is not a valid UUID".into(),
                },
            );
            return;
        };
        let Some(live) = self.live.get(&pane_id) else {
            self.send_bridge(
                id,
                HostMsg::Error {
                    code: "pane_not_live".into(),
                    message: "pane is asleep or does not exist".into(),
                },
            );
            return;
        };

        let view = live.view.read(cx);
        if let ResizeMode::FitMobile { cols, rows } = resize_mode {
            view.resize_grid(cols, rows);
        }
        let size = view.grid_size();
        let ansi_zstd = view.snapshot_zstd(scrollback_lines.max(24)).unwrap_or_default();
        let (tap_rx, needs_resync) = view.attach_output_tap();

        self.send_bridge(
            id,
            HostMsg::PaneSnapshot {
                pane_id: raw_pane_id.to_owned(),
                cols: size.cols,
                rows: size.lines,
                ansi_zstd,
            },
        );

        let stop = Arc::new(AtomicBool::new(false));
        let Some(client) = self.bridge.clients.get_mut(&id) else { return };
        client.attached = Some(AttachedPane { pane_id, stop: Arc::clone(&stop) });
        let host_tx = client.tx.clone();
        let pane_str = raw_pane_id.to_owned();
        let stop_bg = Arc::clone(&stop);

        // Dedicated background relay thread draining the bounded PTY tap channel (no Tokio).
        let (resync_tx, mut resync_rx) = futures::channel::mpsc::unbounded::<()>();
        let _ = std::thread::Builder::new().name("mer-bridge-tap".to_owned()).spawn(move || {
            let mut seq = 1u64;
            while !stop_bg.load(Ordering::Acquire) {
                if needs_resync.swap(false, Ordering::AcqRel) {
                    let _ = resync_tx.unbounded_send(());
                }
                match tap_rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(bytes) => {
                        if host_tx
                            .send(HostMsg::PaneOutput { pane_id: pane_str.clone(), seq, bytes })
                            .is_err()
                        {
                            break;
                        }
                        seq = seq.saturating_add(1);
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });

        // If slow Wi-Fi ever trips `needs_resync`, send a fresh zstd snapshot from the UI thread.
        let pane_str_resync = raw_pane_id.to_owned();
        let stop_resync = stop;
        cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            while resync_rx.next().await.is_some() {
                if stop_resync.load(Ordering::Acquire) {
                    break;
                }
                let _ = this.update(cx, |this, cx| {
                    let Some(live) = this.live.get(&pane_id) else { return };
                    let view = live.view.read(cx);
                    let size = view.grid_size();
                    let ansi_zstd =
                        view.snapshot_zstd(scrollback_lines.max(24)).unwrap_or_default();
                    this.send_bridge(
                        id,
                        HostMsg::PaneSnapshot {
                            pane_id: pane_str_resync.clone(),
                            cols: size.cols,
                            rows: size.lines,
                            ansi_zstd,
                        },
                    );
                });
            }
        })
        .detach();
    }

    fn handle_bridge_quick_action(
        &mut self,
        id: BridgeId,
        action_id: String,
        raw_pane_id: &str,
        action: &QuickAction,
        cx: &mut Context<Self>,
    ) {
        let is_new =
            self.bridge.clients.get_mut(&id).is_some_and(|client| client.dedup.record(&action_id));
        if !is_new {
            self.send_bridge(
                id,
                HostMsg::ActionAck { action_id, applied: false, reason: Some("duplicate".into()) },
            );
            return;
        }
        let Some(pane_id) = PaneId::parse(raw_pane_id) else {
            self.send_bridge(
                id,
                HostMsg::ActionAck {
                    action_id,
                    applied: false,
                    reason: Some("invalid_pane_id".into()),
                },
            );
            return;
        };
        let Some(live) = self.live.get(&pane_id) else {
            self.send_bridge(
                id,
                HostMsg::ActionAck {
                    action_id,
                    applied: false,
                    reason: Some("pane_not_live".into()),
                },
            );
            return;
        };

        let (agent_name, status) = match self.agents.get(&pane_id) {
            Some(info) => (info.name.as_str(), info.status),
            None => {
                // Allow SubmitPrompt / Interrupt on a plain shell pane; guard Approve/Deny.
                match action {
                    QuickAction::Approve | QuickAction::Deny => {
                        self.send_bridge(
                            id,
                            HostMsg::ActionAck {
                                action_id,
                                applied: false,
                                reason: Some("not_waiting".into()),
                            },
                        );
                        return;
                    }
                    QuickAction::Interrupt | QuickAction::SubmitPrompt(_) => {
                        ("shell", AgentStatus::Idle)
                    }
                }
            }
        };

        match quick_action_bytes(agent_name, status, action) {
            Ok(bytes) => {
                live.view.read(cx).write_bytes(bytes);
                match action {
                    QuickAction::Interrupt => self.agent_key(pane_id, AgentKey::Interrupt, cx),
                    QuickAction::SubmitPrompt(_) | QuickAction::Approve | QuickAction::Deny => {
                        self.agent_key(pane_id, AgentKey::Submit, cx);
                    }
                }
                self.send_bridge(id, HostMsg::ActionAck { action_id, applied: true, reason: None });
            }
            Err(err) => {
                self.send_bridge(
                    id,
                    HostMsg::ActionAck {
                        action_id,
                        applied: false,
                        reason: Some(err.wire_reason().to_owned()),
                    },
                );
            }
        }
    }

    fn build_workspace_dto(&mut self, cx: &Context<Self>) -> WorkspaceDto {
        let revision = self.bridge.next_revision();
        let active_space_idx = self.model.active_index();
        let active_space_id = self.model.active_space().id.as_uuid().to_string();
        let spaces = self
            .model
            .spaces()
            .iter()
            .enumerate()
            .map(|(space_idx, space)| {
                let active_tab_idx = space.active_tab_index();
                let tabs = space
                    .tabs()
                    .iter()
                    .enumerate()
                    .map(|(tab_idx, tab)| {
                        let panes = tab
                            .pane_ids()
                            .into_iter()
                            .filter_map(|pane_id| {
                                let pane = tab.pane(pane_id)?;
                                let agent_info = self.agents.get(&pane_id);
                                let preview_lines = if agent_info.is_some() {
                                    self.live
                                        .get(&pane_id)
                                        .map(|live| live.view.read(cx).preview_lines(3))
                                        .unwrap_or_default()
                                } else {
                                    Vec::new()
                                };
                                Some(PaneDto {
                                    id: pane_id.as_uuid().to_string(),
                                    title: pane.title.clone(),
                                    folder_name: pane.folder_name().map(str::to_owned),
                                    program: pane
                                        .program
                                        .as_ref()
                                        .and_then(|p| p.name())
                                        .map(str::to_owned),
                                    agent: agent_info.map(|a| a.name.clone()),
                                    agent_status: agent_info
                                        .map(|a| to_agent_status_dto(a.status, a.hooked)),
                                    preview_lines,
                                    context: PaneContextDto {
                                        cwd: pane
                                            .folder_path()
                                            .map(|p| p.to_string_lossy().into_owned()),
                                        git_branch: pane.context.branch.clone(),
                                        node_version: pane.context.node.clone(),
                                        at_prompt: pane.context.at_prompt,
                                    },
                                })
                            })
                            .collect();
                        TabDto {
                            id: tab.id.as_uuid().to_string(),
                            title: tab.display_title().to_owned(),
                            accent: tab.color.map(|c| c.name().to_owned()),
                            sleeping: tab.sleeping,
                            active: tab_idx == active_tab_idx,
                            panes,
                            focused_pane_id: tab.focused().as_uuid().to_string(),
                        }
                    })
                    .collect();
                SpaceDto {
                    id: space.id.as_uuid().to_string(),
                    name: space.display_name().to_owned(),
                    kind: match space.kind() {
                        SpaceKind::Space => "space",
                        SpaceKind::Terminal => "terminal",
                    }
                    .to_owned(),
                    accent: space.color.map(|c| c.name().to_owned()),
                    sleeping: space.state == SpaceState::Sleeping,
                    active: space_idx == active_space_idx,
                    tabs,
                }
            })
            .collect();

        WorkspaceDto { revision, active_space_id, spaces }
    }
}
