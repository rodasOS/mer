//! Pure git inspection, diff parsing, lightweight lexical highlighting, lazy file tree, and
//! staging/hunk operations for `mer`.
//!
//! No window or GPU dependencies: every piece runs off the UI thread and is unit-tested headless.

pub mod diff;
pub mod highlight;
pub mod ops;
pub mod search;
pub mod status;
pub mod tree;

pub use diff::{
    DiffLine, FileDiff, Hunk, LineKind, MAX_DIFF_BYTES, MAX_DIFF_LINES, SideBySideCell,
    SideBySideRow, UnifiedRow, parse_unified_diff, read_file_diff,
};
pub use highlight::{Language, TokenKind, TokenSpan, highlight_line};
pub use ops::{
    apply_hunk, commit, discard_all, discard_file, stage_all, stage_file, unstage_all, unstage_file,
};
pub use search::{TextMatch, search_files, search_text};
pub use status::{DiffScope, FileKind, RepoStatus, StatusEntry, parse_porcelain_v2_z, read_status};
pub use tree::{FilePreview, GitBadge, TreeEntry, list_dir, read_file_preview};

/// Builds a background [`std::process::Command`] that never flashes a console window on Windows.
pub(crate) fn bg_command(program: &str) -> std::process::Command {
    #[allow(unused_mut)]
    let mut cmd = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}
