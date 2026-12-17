//! Repository status read via `git --no-optional-locks status --porcelain=v2 -z -uall`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// Which side of git a diff or status entry belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiffScope {
    /// Changes staged in the index (`HEAD` vs index).
    Staged,
    /// Unstaged changes in the working tree (index vs worktree).
    Worktree,
    /// Untracked file not yet added to git.
    Untracked,
}

impl DiffScope {
    /// Short badge label shown in the diff header.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Staged => "Staged",
            Self::Worktree => "Worktree",
            Self::Untracked => "Untracked",
        }
    }
}

/// Change kind of a file in `git status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    Untracked,
    Conflict,
}

impl FileKind {
    /// Single-character badge shown next to each file row.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added => "A",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Copied => "C",
            Self::Untracked => "?",
            Self::Conflict => "U",
        }
    }
}

/// One changed file in a section of [`RepoStatus`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusEntry {
    pub path: String,
    pub orig_path: Option<String>,
    pub kind: FileKind,
}

/// Snapshot of a repository's working tree and index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoStatus {
    pub root: PathBuf,
    pub git_dir: PathBuf,
    pub staged: Vec<StatusEntry>,
    pub unstaged: Vec<StatusEntry>,
    pub untracked: Vec<StatusEntry>,
    pub conflicts: Vec<StatusEntry>,
}

impl RepoStatus {
    /// Number of unique changed paths across staged, unstaged, untracked, and conflicts.
    pub fn total_changes(&self) -> usize {
        let mut seen = HashSet::new();
        for entry in
            self.staged.iter().chain(&self.unstaged).chain(&self.untracked).chain(&self.conflicts)
        {
            seen.insert(entry.path.as_str());
        }
        seen.len()
    }

    /// Number of worktree items (unstaged + untracked + conflicts).
    pub fn worktree_count(&self) -> usize {
        self.unstaged.len() + self.untracked.len() + self.conflicts.len()
    }
}

fn kind_from_xy(byte: u8) -> Option<FileKind> {
    match byte {
        b'M' | b'T' => Some(FileKind::Modified),
        b'A' => Some(FileKind::Added),
        b'D' => Some(FileKind::Deleted),
        b'R' => Some(FileKind::Renamed),
        b'C' => Some(FileKind::Copied),
        _ => None,
    }
}

/// Parsed buckets of `git status --porcelain=v2 -z`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ParsedStatus {
    pub staged: Vec<StatusEntry>,
    pub unstaged: Vec<StatusEntry>,
    pub untracked: Vec<StatusEntry>,
    pub conflicts: Vec<StatusEntry>,
}

/// Parses the raw NUL-delimited stdout of `git status --porcelain=v2 -z`.
pub fn parse_porcelain_v2_z(bytes: &[u8]) -> ParsedStatus {
    let mut out = ParsedStatus::default();
    let mut iter = bytes.split(|&b| b == 0);
    while let Some(record) = iter.next() {
        if record.is_empty() {
            continue;
        }
        let line = String::from_utf8_lossy(record);
        if let Some(rest) = line.strip_prefix("1 ") {
            // 1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>
            let mut parts = rest.splitn(8, ' ');
            let Some(xy) = parts.next() else { continue };
            let Some(path) = parts.nth(6) else { continue };
            let xy = xy.as_bytes();
            if xy.len() < 2 {
                continue;
            }
            if let Some(kind) = kind_from_xy(xy[0]) {
                out.staged.push(StatusEntry { path: path.to_owned(), orig_path: None, kind });
            }
            if let Some(kind) = kind_from_xy(xy[1]) {
                out.unstaged.push(StatusEntry { path: path.to_owned(), orig_path: None, kind });
            }
        } else if let Some(rest) = line.strip_prefix("2 ") {
            // 2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path>\0<origPath>
            let mut parts = rest.splitn(9, ' ');
            let Some(xy) = parts.next() else { continue };
            let Some(path) = parts.nth(7) else { continue };
            let orig_path = iter.next().map(|raw| String::from_utf8_lossy(raw).into_owned());
            let xy = xy.as_bytes();
            if xy.len() < 2 {
                continue;
            }
            if let Some(kind) = kind_from_xy(xy[0]) {
                out.staged.push(StatusEntry {
                    path: path.to_owned(),
                    orig_path: orig_path.clone(),
                    kind,
                });
            }
            if let Some(kind) = kind_from_xy(xy[1]) {
                out.unstaged.push(StatusEntry { path: path.to_owned(), orig_path, kind });
            }
        } else if let Some(rest) = line.strip_prefix("u ") {
            // u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>
            let mut parts = rest.splitn(10, ' ');
            if let Some(path) = parts.nth(9) {
                out.conflicts.push(StatusEntry {
                    path: path.to_owned(),
                    orig_path: None,
                    kind: FileKind::Conflict,
                });
            }
        } else if let Some(path) = line.strip_prefix("? ") {
            if path.ends_with('/') {
                continue;
            }
            out.untracked.push(StatusEntry {
                path: path.to_owned(),
                orig_path: None,
                kind: FileKind::Untracked,
            });
        }
    }
    out
}

/// Resolves the repository root and git directory for `cwd`, returning `None` outside a repo.
pub fn repo_paths(cwd: &Path) -> Option<(PathBuf, PathBuf)> {
    let output = crate::bg_command("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(cwd)
        .args(["rev-parse", "--show-toplevel", "--absolute-git-dir"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.lines();
    let root = PathBuf::from(lines.next()?.trim());
    let git_dir = PathBuf::from(lines.next()?.trim());
    Some((root, git_dir))
}

/// Reads the repository status for `cwd`. Starts `git`: call off the UI thread.
pub fn read_status(cwd: &Path) -> Option<RepoStatus> {
    let (root, git_dir) = repo_paths(cwd)?;
    let output = crate::bg_command("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(&root)
        .args(["status", "--porcelain=v2", "-z", "-uall"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let parsed = parse_porcelain_v2_z(&output.stdout);
    Some(RepoStatus {
        root,
        git_dir,
        staged: parsed.staged,
        unstaged: parsed.unstaged,
        untracked: parsed.untracked,
        conflicts: parsed.conflicts,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command;

    use super::*;

    #[test]
    fn parses_staged_unstaged_both_rename_conflict_and_untracked() {
        let mut raw = Vec::new();
        raw.extend_from_slice(
            b"1 M. N... 100644 100644 100644 aaaaaaa bbbbbbb crates/mer-git/src/lib.rs\0",
        );
        raw.extend_from_slice(
            b"1 .M N... 100644 100644 100644 aaaaaaa bbbbbbb crates/mer-ui/src/theme.rs\0",
        );
        raw.extend_from_slice(b"1 MM N... 100644 100644 100644 aaaaaaa bbbbbbb Cargo.toml\0");
        raw.extend_from_slice(
            b"2 R. N... 100644 100644 100644 aaaaaaa bbbbbbb R100 new.rs\0old.rs\0",
        );
        raw.extend_from_slice(b"u UU N... 100644 100644 100644 100644 aaa bbb ccc conflict.rs\0");
        raw.extend_from_slice(b"? docs/new.md\0");
        raw.extend_from_slice(b"? empty-dir/\0");

        let parsed = parse_porcelain_v2_z(&raw);
        assert_eq!(parsed.staged.len(), 3);
        assert_eq!(parsed.staged[0].path, "crates/mer-git/src/lib.rs");
        assert_eq!(parsed.staged[0].kind, FileKind::Modified);
        assert_eq!(parsed.staged[1].path, "Cargo.toml");
        assert_eq!(parsed.staged[2].path, "new.rs");
        assert_eq!(parsed.staged[2].orig_path.as_deref(), Some("old.rs"));
        assert_eq!(parsed.staged[2].kind, FileKind::Renamed);

        assert_eq!(parsed.unstaged.len(), 2);
        assert_eq!(parsed.unstaged[0].path, "crates/mer-ui/src/theme.rs");
        assert_eq!(parsed.unstaged[1].path, "Cargo.toml");

        assert_eq!(parsed.conflicts.len(), 1);
        assert_eq!(parsed.conflicts[0].path, "conflict.rs");

        assert_eq!(parsed.untracked.len(), 1);
        assert_eq!(parsed.untracked[0].path, "docs/new.md");
    }

    #[test]
    fn reads_status_of_real_temporary_repo() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        if !git(&["init", "-q", "-b", "main"]) {
            return;
        }
        fs::write(dir.path().join("a.txt"), "one\n").unwrap();
        assert!(git(&["add", "a.txt"]));
        assert!(git(&["commit", "-q", "-m", "init"]));

        fs::write(dir.path().join("a.txt"), "two\n").unwrap();
        fs::write(dir.path().join("b.txt"), "staged\n").unwrap();
        assert!(git(&["add", "b.txt"]));
        fs::write(dir.path().join("c.txt"), "untracked\n").unwrap();
        fs::create_dir_all(dir.path().join("nested/sub")).unwrap();
        fs::write(dir.path().join("nested/sub/d.txt"), "nested untracked\n").unwrap();

        let status = read_status(dir.path()).unwrap();
        assert_eq!(status.staged.len(), 1);
        assert_eq!(status.staged[0].path, "b.txt");
        assert_eq!(status.unstaged.len(), 1);
        assert_eq!(status.unstaged[0].path, "a.txt");
        assert_eq!(status.untracked.len(), 2);
        assert_eq!(status.untracked[0].path, "c.txt");
        assert_eq!(status.untracked[1].path, "nested/sub/d.txt");
        assert!(status.untracked.iter().all(|e| !e.path.ends_with('/')));
        assert_eq!(status.total_changes(), 4);
    }
}
