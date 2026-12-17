//! Safe per-agent byte sequences for remote `QuickAction` commands and `action_id` deduplication.

use std::collections::VecDeque;

use mer_bridge_proto::QuickAction;

use crate::AgentStatus;

/// Maximum number of recent `action_id` values remembered per bridge session.
pub const ACTION_DEDUP_CAPACITY: usize = 64;

/// Why a [`QuickAction`] was refused without writing to the PTY.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickActionError {
    /// `Approve` or `Deny` arrived when the agent is no longer in [`AgentStatus::Waiting`].
    NotWaiting,
    /// This agent does not have a verified safe single-shot approve/deny sequence.
    UnsupportedQuickApprove,
}

impl QuickActionError {
    /// Wire reason string returned inside `HostMsg::ActionAck`.
    #[must_use]
    pub const fn wire_reason(self) -> &'static str {
        match self {
            Self::NotWaiting => "not_waiting",
            Self::UnsupportedQuickApprove => "unsupported_quick_approve",
        }
    }
}

/// Fixed-size ring buffer that suppresses duplicate `action_id` deliveries on Wi-Fi retries.
#[derive(Debug, Default)]
pub struct ActionDeduplicator {
    recent: VecDeque<String>,
}

impl ActionDeduplicator {
    /// Returns `true` if `action_id` is new and records it; returns `false` if already seen.
    pub fn record(&mut self, action_id: &str) -> bool {
        if action_id.is_empty() {
            return true;
        }
        if self.recent.iter().any(|seen| seen == action_id) {
            return false;
        }
        if self.recent.len() >= ACTION_DEDUP_CAPACITY {
            self.recent.pop_front();
        }
        self.recent.push_back(action_id.to_owned());
        true
    }
}

/// Translates a semantic [`QuickAction`] into safe PTY bytes for `agent` in `status`.
///
/// `Approve` and `Deny` are only allowed while `status == AgentStatus::Waiting`, so stale
/// notifications can never inject `y\r` into a shell or another prompt.
pub fn quick_action_bytes(
    agent: &str,
    status: AgentStatus,
    action: &QuickAction,
) -> Result<Vec<u8>, QuickActionError> {
    match action {
        QuickAction::Approve => {
            if status != AgentStatus::Waiting {
                return Err(QuickActionError::NotWaiting);
            }
            match agent {
                "claude" | "codex" => Ok(b"y\r".to_vec()),
                "antigravity" => Ok(b"\r".to_vec()),
                _ => Err(QuickActionError::UnsupportedQuickApprove),
            }
        }
        QuickAction::Deny => {
            if status != AgentStatus::Waiting {
                return Err(QuickActionError::NotWaiting);
            }
            match agent {
                "claude" | "codex" => Ok(b"n\r".to_vec()),
                "antigravity" => Ok(b"\x1b".to_vec()),
                _ => Err(QuickActionError::UnsupportedQuickApprove),
            }
        }
        QuickAction::Interrupt => match agent {
            "claude" => Ok(b"\x1b".to_vec()),
            _ => Ok(b"\x03".to_vec()),
        },
        QuickAction::SubmitPrompt(text) => {
            let mut bytes = text.as_bytes().to_vec();
            bytes.push(b'\r');
            Ok(bytes)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approve_and_deny_require_waiting_status() {
        for status in [AgentStatus::Idle, AgentStatus::Working, AgentStatus::Done] {
            assert_eq!(
                quick_action_bytes("claude", status, &QuickAction::Approve),
                Err(QuickActionError::NotWaiting)
            );
            assert_eq!(
                quick_action_bytes("codex", status, &QuickAction::Deny),
                Err(QuickActionError::NotWaiting)
            );
        }
    }

    #[test]
    fn known_agents_map_to_expected_sequences() {
        assert_eq!(
            quick_action_bytes("claude", AgentStatus::Waiting, &QuickAction::Approve),
            Ok(b"y\r".to_vec())
        );
        assert_eq!(
            quick_action_bytes("claude", AgentStatus::Waiting, &QuickAction::Deny),
            Ok(b"n\r".to_vec())
        );
        assert_eq!(
            quick_action_bytes("claude", AgentStatus::Working, &QuickAction::Interrupt),
            Ok(b"\x1b".to_vec())
        );
        assert_eq!(
            quick_action_bytes("antigravity", AgentStatus::Waiting, &QuickAction::Approve),
            Ok(b"\r".to_vec())
        );
        assert_eq!(
            quick_action_bytes("antigravity", AgentStatus::Waiting, &QuickAction::Deny),
            Ok(b"\x1b".to_vec())
        );
        assert_eq!(
            quick_action_bytes("codex", AgentStatus::Waiting, &QuickAction::Approve),
            Ok(b"y\r".to_vec())
        );
        assert_eq!(
            quick_action_bytes("codex", AgentStatus::Working, &QuickAction::Interrupt),
            Ok(b"\x03".to_vec())
        );
        assert_eq!(
            quick_action_bytes("gemini", AgentStatus::Waiting, &QuickAction::Approve),
            Err(QuickActionError::UnsupportedQuickApprove)
        );
        assert_eq!(
            quick_action_bytes(
                "gemini",
                AgentStatus::Idle,
                &QuickAction::SubmitPrompt("run tests".into())
            ),
            Ok(b"run tests\r".to_vec())
        );
    }

    #[test]
    fn deduplicator_keeps_a_ring_of_64_ids() {
        let mut dedup = ActionDeduplicator::default();
        assert!(dedup.record("id-0"));
        assert!(!dedup.record("id-0"));
        for idx in 1..ACTION_DEDUP_CAPACITY {
            assert!(dedup.record(&format!("id-{idx}")));
        }
        // Still within the 64-entry window.
        assert!(!dedup.record("id-0"));
        // One more evicts id-0.
        assert!(dedup.record("id-64"));
        assert!(dedup.record("id-0"));
    }
}
