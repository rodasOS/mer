//! Git write operations executed off the UI thread (never touching the terminal PTY).

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;

fn run_git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = crate::bg_command("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if stderr.is_empty() {
            Err(format!("git exited with {}", output.status))
        } else {
            Err(stderr)
        }
    }
}

/// Stages a single file (modified, deleted, or untracked).
pub fn stage_file(root: &Path, path: &str) -> Result<(), String> {
    run_git(root, &["add", "--", path]).map(|_| ())
}

/// Stages all unstaged modifications, deletions, and untracked files in the repository.
pub fn stage_all(root: &Path) -> Result<(), String> {
    run_git(root, &["add", "-A"]).map(|_| ())
}

/// Unstages a single file (works both with and without an initial commit).
pub fn unstage_file(root: &Path, path: &str) -> Result<(), String> {
    if run_git(root, &["restore", "--staged", "--", path]).is_ok() {
        return Ok(());
    }
    // Repositories without HEAD yet cannot use `git restore --staged`.
    run_git(root, &["rm", "--cached", "-q", "--", path]).map(|_| ())
}

/// Unstages all staged files (works both with and without an initial commit).
pub fn unstage_all(root: &Path) -> Result<(), String> {
    if run_git(root, &["restore", "--staged", "--", "."]).is_ok() {
        return Ok(());
    }
    // Repositories without HEAD yet cannot use `git restore --staged`.
    run_git(root, &["rm", "--cached", "-r", "-q", "--", "."]).map(|_| ())
}

/// Discards unstaged changes for a tracked file, or deletes an untracked file/folder.
pub fn discard_file(root: &Path, path: &str, untracked: bool) -> Result<(), String> {
    if untracked {
        let target = root.join(path);
        if target.is_dir() {
            fs::remove_dir_all(&target).map_err(|error| error.to_string())
        } else if target.exists() {
            fs::remove_file(&target).map_err(|error| error.to_string())
        } else {
            Ok(())
        }
    } else {
        run_git(root, &["restore", "--worktree", "--", path]).map(|_| ())
    }
}

/// Discards all unstaged worktree modifications and removes all untracked files.
pub fn discard_all(root: &Path) -> Result<(), String> {
    // Ignore restore failure when there are no tracked files yet (only untracked).
    let _ = run_git(root, &["restore", "--worktree", "--", "."]);
    run_git(root, &["clean", "-fd"]).map(|_| ())
}

/// Applies a single-hunk patch to the index (`cached = true`) or worktree (`cached = false`),
/// optionally in reverse (`reverse = true`).
pub fn apply_hunk(root: &Path, patch: &str, cached: bool, reverse: bool) -> Result<(), String> {
    let mut cmd = crate::bg_command("git");
    cmd.arg("-C").arg(root).arg("apply").arg("--unidiff-zero");
    if cached {
        cmd.arg("--cached");
    }
    if reverse {
        cmd.arg("-R");
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|error| error.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(patch.as_bytes()).map_err(|error| error.to_string())?;
    }
    let output = child.wait_with_output().map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if stderr.is_empty() {
            format!("git apply failed ({})", output.status)
        } else {
            stderr
        })
    }
}

/// Commits currently staged changes with `message`.
pub fn commit(root: &Path, message: &str) -> Result<String, String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return Err("Commit message cannot be empty".to_owned());
    }
    run_git(root, &["commit", "-m", trimmed])
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;
    use crate::diff::read_file_diff;
    use crate::status::{DiffScope, read_status};

    fn init_repo(dir: &Path) -> bool {
        let run = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        if !run(&["init", "-q", "-b", "main"]) {
            return false;
        }
        assert!(run(&["config", "user.name", "t"]));
        assert!(run(&["config", "user.email", "t@t"]));
        assert!(run(&["config", "commit.gpgsign", "false"]));
        true
    }

    #[test]
    fn stage_unstage_discard_and_hunk_apply_work_on_real_repo() {
        let dir = tempfile::tempdir().unwrap();
        if !init_repo(dir.path()) {
            return;
        }
        let mut original = String::new();
        for idx in 1..=20 {
            use std::fmt::Write as _;
            let _ = writeln!(original, "line {idx}");
        }
        fs::write(dir.path().join("demo.txt"), &original).unwrap();
        stage_file(dir.path(), "demo.txt").unwrap();
        commit(dir.path(), "initial").unwrap();

        // Modify two separate hunks.
        let modified = original
            .replace("line 2\n", "line 2 edited\n")
            .replace("line 18\n", "line 18 edited\n");
        fs::write(dir.path().join("demo.txt"), &modified).unwrap();

        let diff = read_file_diff(dir.path(), "demo.txt", DiffScope::Worktree, false);
        assert_eq!(diff.hunks.len(), 2);

        // Stage only the first hunk.
        let patch = diff.hunk_patch(0).unwrap();
        apply_hunk(dir.path(), &patch, true, false).unwrap();

        let status = read_status(dir.path()).unwrap();
        assert_eq!(status.staged.len(), 1);
        assert_eq!(status.unstaged.len(), 1);

        // Unstage the whole file, then discard worktree changes.
        unstage_file(dir.path(), "demo.txt").unwrap();
        discard_file(dir.path(), "demo.txt", false).unwrap();
        let status = read_status(dir.path()).unwrap();
        assert_eq!(status.total_changes(), 0);
    }

    #[test]
    fn stage_all_unstage_all_and_discard_all_work_on_real_repo() {
        let dir = tempfile::tempdir().unwrap();
        if !init_repo(dir.path()) {
            return;
        }
        fs::write(dir.path().join("tracked.txt"), "v1\n").unwrap();
        stage_all(dir.path()).unwrap();
        commit(dir.path(), "init").unwrap();

        fs::write(dir.path().join("tracked.txt"), "v2\n").unwrap();
        fs::create_dir_all(dir.path().join("newdir")).unwrap();
        fs::write(dir.path().join("newdir/extra.txt"), "hi\n").unwrap();

        stage_all(dir.path()).unwrap();
        let status = read_status(dir.path()).unwrap();
        assert_eq!(status.staged.len(), 2);
        assert_eq!(status.worktree_count(), 0);

        unstage_all(dir.path()).unwrap();
        let status = read_status(dir.path()).unwrap();
        assert!(status.staged.is_empty());
        assert_eq!(status.unstaged.len(), 1);
        assert_eq!(status.untracked.len(), 1);

        discard_all(dir.path()).unwrap();
        let status = read_status(dir.path()).unwrap();
        assert_eq!(status.total_changes(), 0);
    }
}
