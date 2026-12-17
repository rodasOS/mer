//! Unified diff parsing, word-level intra-line highlighting, side-by-side alignment, and
//! single-hunk patch generation.

use std::ops::Range;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::status::DiffScope;
use crate::tree::{FilePreview, read_file_preview};

/// Maximum raw diff size parsed by default before truncating (2 MiB).
pub const MAX_DIFF_BYTES: usize = 2 * 1024 * 1024;
/// Maximum diff lines parsed by default before truncating.
pub const MAX_DIFF_LINES: usize = 10_000;

/// Kind of a line inside a diff hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

/// One line inside a [`Hunk`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
    /// Byte ranges inside `text` that changed relative to the paired opposite line.
    pub emphasis: Vec<Range<usize>>,
}

/// A single `@@ ... @@` hunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub header: String,
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
    pub lines: Vec<DiffLine>,
    /// Raw lines (` `, `+`, `-`, `\ No newline...`) preserved verbatim for `git apply`.
    raw_lines: Vec<String>,
}

/// Parsed diff for a single file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    pub path: String,
    pub scope: DiffScope,
    pub binary: bool,
    pub truncated: bool,
    pub additions: usize,
    pub deletions: usize,
    pub hunks: Vec<Hunk>,
    /// File header lines (`diff --git ...`, `--- a/...`, `+++ b/...`) used for `hunk_patch`.
    pub raw_header: Vec<String>,
}

/// Flattened row for virtualized Unified rendering (`gpui::uniform_list`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnifiedRow {
    HunkHeader {
        hunk_index: usize,
        header: String,
    },
    Line {
        kind: LineKind,
        old_line: Option<u32>,
        new_line: Option<u32>,
        text: String,
        emphasis: Vec<Range<usize>>,
    },
}

/// One cell (left or right) in a Side-by-Side row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideBySideCell {
    pub line_no: Option<u32>,
    pub kind: LineKind,
    pub text: String,
    pub emphasis: Vec<Range<usize>>,
}

/// Flattened row for virtualized Side-by-Side rendering (`gpui::uniform_list`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SideBySideRow {
    HunkHeader { hunk_index: usize, header: String },
    Pair { old: Option<SideBySideCell>, new: Option<SideBySideCell> },
}

impl FileDiff {
    /// Flattens hunks into rows ready for a virtualized unified list.
    pub fn to_unified_rows(&self) -> Vec<UnifiedRow> {
        let mut rows = Vec::new();
        for (hunk_index, hunk) in self.hunks.iter().enumerate() {
            rows.push(UnifiedRow::HunkHeader { hunk_index, header: hunk.header.clone() });
            for line in &hunk.lines {
                rows.push(UnifiedRow::Line {
                    kind: line.kind,
                    old_line: line.old_line,
                    new_line: line.new_line,
                    text: line.text.clone(),
                    emphasis: line.emphasis.clone(),
                });
            }
        }
        rows
    }

    /// Flattens hunks into paired rows ready for a virtualized side-by-side list.
    pub fn to_side_by_side_rows(&self) -> Vec<SideBySideRow> {
        let mut rows = Vec::new();
        for (hunk_index, hunk) in self.hunks.iter().enumerate() {
            rows.push(SideBySideRow::HunkHeader { hunk_index, header: hunk.header.clone() });
            let lines = &hunk.lines;
            let mut i = 0;
            while i < lines.len() {
                if lines[i].kind == LineKind::Context {
                    let line = &lines[i];
                    rows.push(SideBySideRow::Pair {
                        old: Some(SideBySideCell {
                            line_no: line.old_line,
                            kind: LineKind::Context,
                            text: line.text.clone(),
                            emphasis: Vec::new(),
                        }),
                        new: Some(SideBySideCell {
                            line_no: line.new_line,
                            kind: LineKind::Context,
                            text: line.text.clone(),
                            emphasis: Vec::new(),
                        }),
                    });
                    i += 1;
                    continue;
                }
                let rem_start = i;
                while i < lines.len() && lines[i].kind == LineKind::Removed {
                    i += 1;
                }
                let add_start = i;
                while i < lines.len() && lines[i].kind == LineKind::Added {
                    i += 1;
                }
                let removed = &lines[rem_start..add_start];
                let added = &lines[add_start..i];
                let count = removed.len().max(added.len());
                for offset in 0..count {
                    let old = removed.get(offset).map(|line| SideBySideCell {
                        line_no: line.old_line,
                        kind: LineKind::Removed,
                        text: line.text.clone(),
                        emphasis: line.emphasis.clone(),
                    });
                    let new = added.get(offset).map(|line| SideBySideCell {
                        line_no: line.new_line,
                        kind: LineKind::Added,
                        text: line.text.clone(),
                        emphasis: line.emphasis.clone(),
                    });
                    rows.push(SideBySideRow::Pair { old, new });
                }
            }
        }
        rows
    }

    /// Builds a valid single-hunk unified patch suitable for `git apply --cached --unidiff-zero`.
    pub fn hunk_patch(&self, hunk_index: usize) -> Option<String> {
        let hunk = self.hunks.get(hunk_index)?;
        if self.raw_header.is_empty() {
            return None;
        }
        let mut patch = String::new();
        for line in &self.raw_header {
            patch.push_str(line);
            patch.push('\n');
        }
        patch.push_str(&hunk.header);
        patch.push('\n');
        for line in &hunk.raw_lines {
            patch.push_str(line);
            patch.push('\n');
        }
        Some(patch)
    }
}

fn parse_range_spec(spec: &str) -> Option<(u32, u32)> {
    let body = spec.strip_prefix('-').or_else(|| spec.strip_prefix('+'))?;
    if let Some((start, count)) = body.split_once(',') {
        Some((start.parse().ok()?, count.parse().ok()?))
    } else {
        Some((body.parse().ok()?, 1))
    }
}

fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    let rest = line.strip_prefix("@@ ")?;
    let (ranges, _) = rest.split_once(" @@")?;
    let mut parts = ranges.split_whitespace();
    let (old_start, old_count) = parse_range_spec(parts.next()?)?;
    let (new_start, new_count) = parse_range_spec(parts.next()?)?;
    Some((old_start, old_count, new_start, new_count))
}

/// Splits a line into alternating word / whitespace / punctuation byte slices for intra-line diff.
fn tokenize_intraline(text: &str) -> Vec<Range<usize>> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let b = bytes[i];
        if b.is_ascii_alphanumeric() || b == b'_' {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
        } else if b.is_ascii_whitespace() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
        } else {
            let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
            i += ch_len;
        }
        tokens.push(start..i);
    }
    tokens
}

fn merge_ranges(ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        if range.is_empty() {
            continue;
        }
        if let Some(last) = out.last_mut()
            && last.end == range.start
        {
            last.end = range.end;
            continue;
        }
        out.push(range);
    }
    out
}

/// Computes word-level changed byte ranges between a removed line and an added line.
/// Capped at 160 tokens per side so pathological minified lines never stall the background thread.
pub fn compute_intraline(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let old_toks = tokenize_intraline(old);
    let new_toks = tokenize_intraline(new);
    if old_toks.is_empty() || new_toks.is_empty() || old_toks.len() > 160 || new_toks.len() > 160 {
        return (Vec::new(), Vec::new());
    }

    // Trim common prefix and suffix first to shrink the DP table.
    let mut prefix = 0;
    while prefix < old_toks.len()
        && prefix < new_toks.len()
        && old[old_toks[prefix].clone()] == new[new_toks[prefix].clone()]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_toks.len() - prefix
        && suffix < new_toks.len() - prefix
        && old[old_toks[old_toks.len() - 1 - suffix].clone()]
            == new[new_toks[new_toks.len() - 1 - suffix].clone()]
    {
        suffix += 1;
    }

    let old_mid = &old_toks[prefix..old_toks.len() - suffix];
    let new_mid = &new_toks[prefix..new_toks.len() - suffix];
    if old_mid.is_empty() && new_mid.is_empty() {
        return (Vec::new(), Vec::new());
    }
    if old_mid.is_empty() {
        return (Vec::new(), merge_ranges(new_mid.to_vec()));
    }
    if new_mid.is_empty() {
        return (merge_ranges(old_mid.to_vec()), Vec::new());
    }

    let rows = old_mid.len();
    let cols_mid = new_mid.len();
    let stride = cols_mid + 1;
    let mut dp = vec![0u16; (rows + 1) * stride];
    for row in (0..rows).rev() {
        for col in (0..cols_mid).rev() {
            dp[row * stride + col] = if old[old_mid[row].clone()] == new[new_mid[col].clone()] {
                dp[(row + 1) * stride + (col + 1)] + 1
            } else {
                dp[(row + 1) * stride + col].max(dp[row * stride + (col + 1)])
            };
        }
    }

    let mut old_changed = Vec::new();
    let mut new_changed = Vec::new();
    let (mut row, mut col) = (0, 0);
    while row < rows && col < cols_mid {
        if old[old_mid[row].clone()] == new[new_mid[col].clone()] {
            row += 1;
            col += 1;
        } else if dp[(row + 1) * stride + col] >= dp[row * stride + (col + 1)] {
            old_changed.push(old_mid[row].clone());
            row += 1;
        } else {
            new_changed.push(new_mid[col].clone());
            col += 1;
        }
    }
    while row < rows {
        old_changed.push(old_mid[row].clone());
        row += 1;
    }
    while col < cols_mid {
        new_changed.push(new_mid[col].clone());
        col += 1;
    }

    (merge_ranges(old_changed), merge_ranges(new_changed))
}

fn annotate_intraline(hunk: &mut Hunk) {
    let mut i = 0;
    while i < hunk.lines.len() {
        if hunk.lines[i].kind == LineKind::Context {
            i += 1;
            continue;
        }
        let rem_start = i;
        while i < hunk.lines.len() && hunk.lines[i].kind == LineKind::Removed {
            i += 1;
        }
        let add_start = i;
        while i < hunk.lines.len() && hunk.lines[i].kind == LineKind::Added {
            i += 1;
        }
        let pair_count = (add_start - rem_start).min(i - add_start);
        for offset in 0..pair_count {
            let (old_em, new_em) = compute_intraline(
                &hunk.lines[rem_start + offset].text,
                &hunk.lines[add_start + offset].text,
            );
            hunk.lines[rem_start + offset].emphasis = old_em;
            hunk.lines[add_start + offset].emphasis = new_em;
        }
    }
}

/// Parses raw unified diff bytes produced by `git diff`.
#[allow(clippy::too_many_lines)] // unified diff state machine
pub fn parse_unified_diff(path: &str, scope: DiffScope, raw: &[u8], full: bool) -> FileDiff {
    let mut truncated = false;
    let slice = if !full && raw.len() > MAX_DIFF_BYTES {
        truncated = true;
        &raw[..MAX_DIFF_BYTES]
    } else {
        raw
    };
    let text = String::from_utf8_lossy(slice);
    let mut diff = FileDiff {
        path: path.to_owned(),
        scope,
        binary: false,
        truncated,
        additions: 0,
        deletions: 0,
        hunks: Vec::new(),
        raw_header: Vec::new(),
    };

    let mut current: Option<Hunk> = None;
    let mut old_ln = 0u32;
    let mut new_ln = 0u32;
    let mut total_lines = 0usize;

    for raw_line in text.lines() {
        if current.is_none() {
            if raw_line.starts_with("Binary files ") || raw_line == "GIT binary patch" {
                diff.binary = true;
                return diff;
            }
            if let Some((old_start, old_count, new_start, new_count)) = parse_hunk_header(raw_line)
            {
                old_ln = old_start;
                new_ln = new_start;
                current = Some(Hunk {
                    header: raw_line.to_owned(),
                    old_start,
                    old_count,
                    new_start,
                    new_count,
                    lines: Vec::new(),
                    raw_lines: Vec::new(),
                });
            } else {
                diff.raw_header.push(raw_line.to_owned());
            }
            continue;
        }

        if let Some((old_start, old_count, new_start, new_count)) = parse_hunk_header(raw_line) {
            if let Some(mut finished) = current.take() {
                annotate_intraline(&mut finished);
                diff.hunks.push(finished);
            }
            old_ln = old_start;
            new_ln = new_start;
            current = Some(Hunk {
                header: raw_line.to_owned(),
                old_start,
                old_count,
                new_start,
                new_count,
                lines: Vec::new(),
                raw_lines: Vec::new(),
            });
            continue;
        }

        if !full && total_lines >= MAX_DIFF_LINES {
            diff.truncated = true;
            break;
        }

        let Some(hunk) = current.as_mut() else { continue };
        if let Some(body) = raw_line.strip_prefix('+') {
            hunk.raw_lines.push(raw_line.to_owned());
            hunk.lines.push(DiffLine {
                kind: LineKind::Added,
                old_line: None,
                new_line: Some(new_ln),
                text: body.to_owned(),
                emphasis: Vec::new(),
            });
            new_ln += 1;
            diff.additions += 1;
            total_lines += 1;
        } else if let Some(body) = raw_line.strip_prefix('-') {
            hunk.raw_lines.push(raw_line.to_owned());
            hunk.lines.push(DiffLine {
                kind: LineKind::Removed,
                old_line: Some(old_ln),
                new_line: None,
                text: body.to_owned(),
                emphasis: Vec::new(),
            });
            old_ln += 1;
            diff.deletions += 1;
            total_lines += 1;
        } else if let Some(body) = raw_line.strip_prefix(' ') {
            hunk.raw_lines.push(raw_line.to_owned());
            hunk.lines.push(DiffLine {
                kind: LineKind::Context,
                old_line: Some(old_ln),
                new_line: Some(new_ln),
                text: body.to_owned(),
                emphasis: Vec::new(),
            });
            old_ln += 1;
            new_ln += 1;
            total_lines += 1;
        } else if raw_line.starts_with('\\') {
            hunk.raw_lines.push(raw_line.to_owned());
        }
    }

    if let Some(mut finished) = current {
        annotate_intraline(&mut finished);
        diff.hunks.push(finished);
    }

    diff
}

/// Builds a synthetic all-added [`FileDiff`] for an untracked file.
fn build_untracked_diff(root: &Path, path: &str, full: bool) -> FileDiff {
    let limit = if full { usize::MAX / 2 } else { MAX_DIFF_BYTES };
    match read_file_preview(root, path, limit) {
        FilePreview::Binary { .. } => FileDiff {
            path: path.to_owned(),
            scope: DiffScope::Untracked,
            binary: true,
            truncated: false,
            additions: 0,
            deletions: 0,
            hunks: Vec::new(),
            raw_header: Vec::new(),
        },
        FilePreview::Text { lines, mut truncated } => {
            let take = if full { lines.len() } else { lines.len().min(MAX_DIFF_LINES) };
            if take < lines.len() {
                truncated = true;
            }
            let diff_lines = lines
                .into_iter()
                .take(take)
                .enumerate()
                .map(|(idx, text)| {
                    #[allow(clippy::cast_possible_truncation)]
                    let line_no = (idx + 1) as u32;
                    DiffLine {
                        kind: LineKind::Added,
                        old_line: None,
                        new_line: Some(line_no),
                        text,
                        emphasis: Vec::new(),
                    }
                })
                .collect::<Vec<_>>();
            #[allow(clippy::cast_possible_truncation)]
            let count = diff_lines.len() as u32;
            let hunk = Hunk {
                header: format!("@@ -0,0 +1,{count} @@"),
                old_start: 0,
                old_count: 0,
                new_start: 1,
                new_count: count,
                raw_lines: Vec::new(),
                lines: diff_lines,
            };
            FileDiff {
                path: path.to_owned(),
                scope: DiffScope::Untracked,
                binary: false,
                truncated,
                additions: take,
                deletions: 0,
                hunks: if take == 0 { Vec::new() } else { vec![hunk] },
                raw_header: Vec::new(),
            }
        }
        FilePreview::Error(_) => FileDiff {
            path: path.to_owned(),
            scope: DiffScope::Untracked,
            binary: false,
            truncated: false,
            additions: 0,
            deletions: 0,
            hunks: Vec::new(),
            raw_header: Vec::new(),
        },
    }
}

/// Reads the diff for a single file in `root`. Starts `git`: call off the UI thread.
pub fn read_file_diff(root: &Path, path: &str, scope: DiffScope, full: bool) -> FileDiff {
    if scope == DiffScope::Untracked {
        return build_untracked_diff(root, path, full);
    }
    let mut cmd = Command::new("git");
    cmd.arg("--no-optional-locks").arg("-C").arg(root).args([
        "diff",
        "--no-ext-diff",
        "--no-color",
        "-U3",
    ]);
    if scope == DiffScope::Staged {
        cmd.arg("--cached");
    }
    cmd.arg("--")
        .arg(path)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null());

    match cmd.output() {
        Ok(out) if out.status.success() => parse_unified_diff(path, scope, &out.stdout, full),
        _ => FileDiff {
            path: path.to_owned(),
            scope,
            binary: false,
            truncated: false,
            additions: 0,
            deletions: 0,
            hunks: Vec::new(),
            raw_header: Vec::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_DIFF: &str = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,4 +10,5 @@ fn demo() {
 let active = true;
-let width = 220;
+let width = 260;
+let extra = 1;
 return width;
";

    #[test]
    fn parses_hunks_line_numbers_intraline_and_side_by_side() {
        let diff =
            parse_unified_diff("src/lib.rs", DiffScope::Worktree, SAMPLE_DIFF.as_bytes(), false);
        assert!(!diff.binary);
        assert!(!diff.truncated);
        assert_eq!(diff.additions, 2);
        assert_eq!(diff.deletions, 1);
        assert_eq!(diff.hunks.len(), 1);

        let hunk = &diff.hunks[0];
        assert_eq!(hunk.old_start, 10);
        assert_eq!(hunk.new_start, 10);
        assert_eq!(hunk.lines[1].text, "let width = 220;");
        assert_eq!(hunk.lines[2].text, "let width = 260;");
        // Only "220" vs "260" should be emphasized.
        assert_eq!(hunk.lines[1].emphasis, vec![12..15]);
        assert_eq!(hunk.lines[2].emphasis, vec![12..15]);

        let sbs = diff.to_side_by_side_rows();
        assert_eq!(sbs.len(), 5); // 1 hunk header + 4 paired rows
        assert!(matches!(sbs[0], SideBySideRow::HunkHeader { hunk_index: 0, .. }));
        // The extra added line has no left partner.
        assert!(matches!(sbs[3], SideBySideRow::Pair { old: None, new: Some(_) }));

        let patch = diff.hunk_patch(0).unwrap();
        assert!(patch.contains("--- a/src/lib.rs"));
        assert!(patch.contains("@@ -10,4 +10,5 @@"));
        assert!(patch.contains("+let width = 260;"));
    }

    #[test]
    fn detects_binary_diff() {
        let raw = b"diff --git a/a.png b/a.png\nBinary files a/a.png and b/a.png differ\n";
        let diff = parse_unified_diff("a.png", DiffScope::Worktree, raw, false);
        assert!(diff.binary);
        assert!(diff.hunks.is_empty());
    }
}
