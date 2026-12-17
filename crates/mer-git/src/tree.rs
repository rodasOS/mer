//! Lazy directory listing and safe file preview for the `Files` explorer.

use std::collections::HashMap;
use std::fs;
use std::io::Read as _;
use std::path::Path;

use crate::status::{FileKind, RepoStatus};

/// Default preview size limit (512 KiB).
pub const MAX_PREVIEW_BYTES: usize = 512 * 1024;

/// Git status badge shown on a file or rolled up onto its parent directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GitBadge {
    Untracked,
    Added,
    Deleted,
    Modified,
    Conflict,
}

impl GitBadge {
    /// Single-character label shown on the row.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Untracked => "?",
            Self::Added => "A",
            Self::Deleted => "D",
            Self::Modified => "M",
            Self::Conflict => "U",
        }
    }

    const fn from_kind(kind: FileKind) -> Self {
        match kind {
            FileKind::Untracked => Self::Untracked,
            FileKind::Added | FileKind::Copied => Self::Added,
            FileKind::Deleted => Self::Deleted,
            FileKind::Modified | FileKind::Renamed => Self::Modified,
            FileKind::Conflict => Self::Conflict,
        }
    }
}

/// One row of a lazily expanded folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    pub name: String,
    /// Relative path using `/` separators from the tree root.
    pub rel_path: String,
    pub is_dir: bool,
    pub badge: Option<GitBadge>,
}

/// Read-only preview of a file clicked in the `Files` tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilePreview {
    Text { lines: Vec<String>, truncated: bool },
    Binary { size: u64 },
    Error(String),
}

fn build_badge_map(status: &RepoStatus) -> HashMap<String, GitBadge> {
    let mut map: HashMap<String, GitBadge> = HashMap::new();
    let entries = status
        .staged
        .iter()
        .chain(&status.unstaged)
        .chain(&status.untracked)
        .chain(&status.conflicts);
    for entry in entries {
        let badge = GitBadge::from_kind(entry.kind);
        let clean = entry.path.trim_end_matches('/');
        map.entry(clean.to_owned()).and_modify(|cur| *cur = (*cur).max(badge)).or_insert(badge);
        // Roll up badge onto every ancestor folder in O(depth).
        let mut cursor = clean;
        while let Some((parent, _)) = cursor.rsplit_once('/') {
            map.entry(parent.to_owned())
                .and_modify(|cur| *cur = (*cur).max(badge))
                .or_insert(badge);
            cursor = parent;
        }
    }
    map
}

/// Lists one directory level lazily (`std::fs::read_dir`), sorted folders-first, decorated with
/// git badges from `status` when available.
pub fn list_dir(
    root: &Path,
    rel_dir: &str,
    show_hidden: bool,
    status: Option<&RepoStatus>,
) -> Vec<TreeEntry> {
    let dir = if rel_dir.is_empty() { root.to_path_buf() } else { root.join(rel_dir) };
    let Ok(read_dir) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let badges = status.map(build_badge_map);
    let mut entries = Vec::new();
    for item in read_dir.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        if name == ".git" {
            continue;
        }
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let is_dir = item.file_type().is_ok_and(|ft| ft.is_dir());
        let rel_path = if rel_dir.is_empty() { name.clone() } else { format!("{rel_dir}/{name}") };
        let badge = badges.as_ref().and_then(|map| map.get(&rel_path).copied());
        entries.push(TreeEntry { name, rel_path, is_dir, badge });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    entries
}

/// Reads a bounded preview of `rel_path` under `root`.
pub fn read_file_preview(root: &Path, rel_path: &str, max_bytes: usize) -> FilePreview {
    let path = root.join(rel_path);
    let meta = match fs::metadata(&path) {
        Ok(meta) => meta,
        Err(error) => return FilePreview::Error(error.to_string()),
    };
    let size = meta.len();
    let mut file = match fs::File::open(&path) {
        Ok(file) => file,
        Err(error) => return FilePreview::Error(error.to_string()),
    };
    let limit = max_bytes.saturating_add(1);
    let mut buf = Vec::with_capacity(limit.min(64 * 1024));
    if let Err(error) = file.by_ref().take(limit as u64).read_to_end(&mut buf) {
        return FilePreview::Error(error.to_string());
    }
    let truncated = buf.len() > max_bytes;
    if truncated {
        buf.truncate(max_bytes);
    }
    // Check first 8 KiB for NUL bytes to detect binary files quickly.
    if buf.iter().take(8192).any(|&b| b == 0) {
        return FilePreview::Binary { size };
    }
    let text = String::from_utf8_lossy(&buf);
    let lines = text.lines().map(str::to_owned).collect();
    FilePreview::Text { lines, truncated }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::status::StatusEntry;

    #[test]
    fn lists_folders_first_hides_dotfiles_and_rolls_up_git_badges() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("src/ui")).unwrap();
        fs::write(dir.path().join("src/ui/view.rs"), "fn main() {}\n").unwrap();
        fs::write(dir.path().join("Cargo.toml"), "[package]\n").unwrap();
        fs::write(dir.path().join(".env"), "SECRET=1\n").unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();

        let status = RepoStatus {
            root: PathBuf::from(dir.path()),
            git_dir: dir.path().join(".git"),
            staged: Vec::new(),
            unstaged: vec![StatusEntry {
                path: "src/ui/view.rs".to_owned(),
                orig_path: None,
                kind: FileKind::Modified,
            }],
            untracked: Vec::new(),
            conflicts: Vec::new(),
        };

        let entries = list_dir(dir.path(), "", false, Some(&status));
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "src");
        assert!(entries[0].is_dir);
        assert_eq!(entries[0].badge, Some(GitBadge::Modified));
        assert_eq!(entries[1].name, "Cargo.toml");
        assert_eq!(entries[1].badge, None);

        let with_hidden = list_dir(dir.path(), "", true, Some(&status));
        assert!(with_hidden.iter().any(|e| e.name == ".env"));
        assert!(!with_hidden.iter().any(|e| e.name == ".git"));
    }

    #[test]
    fn preview_detects_binary_and_truncates_large_text() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("bin.dat"), b"\x89PNG\r\n\x1a\n\x00\x00\x00").unwrap();
        fs::write(dir.path().join("big.txt"), "hello world\n".repeat(100)).unwrap();

        assert!(matches!(
            read_file_preview(dir.path(), "bin.dat", 1024),
            FilePreview::Binary { size: 11 }
        ));
        match read_file_preview(dir.path(), "big.txt", 32) {
            FilePreview::Text { truncated, lines } => {
                assert!(truncated);
                assert!(!lines.is_empty());
            }
            other => panic!("unexpected preview: {other:?}"),
        }
    }
}
