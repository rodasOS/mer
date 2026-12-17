//! Agent detection (process inspection), activity states and hook installation.
//!
//! Two layers: the process layer always works and says *which* agent is in the foreground
//! of a terminal; the hook layer (the agent calls `mer hook`) says what it is *doing*.

mod git;
mod hooks;
mod install;
mod long_command;
mod node;
mod pairing;
mod process;
mod quick_action;
mod registry;
mod shell;
mod state;

pub use git::{
    Head, current_head, current_head_with_dir, find_git_dir, list_branches, switch_input,
};
pub use hooks::{
    HookError, antigravity_hook_response, parse_antigravity_payload, parse_claude_payload,
    parse_codex_payload, patch_antigravity_hooks, patch_claude_settings, patch_codex_config,
};
pub use install::{backup_once, replace_file, shell_quote};
pub use long_command::{format_duration, is_interactive, should_notify};
pub use node::{NodeManager, NodeNeed, is_alias, parse_version_file, required_version, resolve};
pub use pairing::{
    DEFAULT_SSH_HOST_PUBKEY, PairingError, build_local_pairing, detect_lan_ipv4, local_hostname,
    openssh_sha256_fingerprint, ssh_host_fingerprint,
};
pub use process::{
    COMMAND_MARKER, CONTEXT_MARKER, ForegroundProcess, NodeReport, ShellReport, StatInfo,
    command_from_title, context_from_title, foreground, parse_stat, program_label,
};
pub use quick_action::{
    ACTION_DEDUP_CAPACITY, ActionDeduplicator, QuickActionError, quick_action_bytes,
};
pub use registry::{AgentRegistry, AgentRule, display_name};
pub use shell::{
    CLEAR_LINE, PWSH_PROFILE_LINE, ZSHRC_LINE, command_input, patch_pwsh_profile, patch_zshrc,
    pwsh_init_script, zsh_init_script,
};
pub use state::{AgentKey, AgentStatus, HookKind, reports_turn_start};
