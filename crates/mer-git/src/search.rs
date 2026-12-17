//! Fast full-repository file name search and full-text content search.
//!
//! Uses `rg` (ripgrep, SIMD-accelerated and `.gitignore`-aware) when available on `$PATH`, with a
//! pure-Rust / `git grep` fallback so search still works in minimal environments. Always runs off
//! the UI thread and caps results so rendering stays instant.

use std::ops::Range;
use std::path::Path;
use std::process::Stdio;

/// Maximum characters kept per matching line preview (prevents minified lines from bloating UI).
const MAX_LINE_CHARS: usize = 180;
/// Maximum file size scanned during text search (1 MiB).
const MAX_TEXT_FILE_BYTES: u64 = 1024 * 1024;
/// Directories skipped by the fallback recursive walker.
const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules", "vendor", "dist", "build", ".next"];

/// One content match returned by [`search_text`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMatch {
    /// Repository-relative path using `/` separators.
    pub rel_path: String,
    /// 1-based line number.
    pub line_number: u32,
    /// 1-based byte/column offset reported by the matcher.
    pub column: u32,
    /// Trimmed single-line excerpt for display.
    pub line_text: String,
    /// Highlight range (UTF-8 byte offsets) inside `line_text`, if located.
    pub match_range: Option<Range<usize>>,
}

/// Searches all files under `root` whose relative path matches `query` (case-insensitive),
/// ranked so filename matches appear before deep path matches.
#[must_use]
pub fn search_files(root: &Path, query: &str, show_hidden: bool, limit: usize) -> Vec<String> {
    let query = query.trim();
    if query.is_empty() || limit == 0 {
        return Vec::new();
    }
    let query_lower = query.to_ascii_lowercase();
    let files = list_all_files_rg(root, show_hidden)
        .unwrap_or_else(|| list_all_files_walk(root, show_hidden, 15_000));

    let mut ranked: Vec<(u8, usize, String)> = files
        .into_iter()
        .filter_map(|rel| {
            let lower = rel.to_ascii_lowercase();
            let name = lower.rsplit('/').next().unwrap_or(&lower);
            let score = if name == query_lower {
                0
            } else if name.starts_with(&query_lower) {
                1
            } else if name.contains(&query_lower) {
                2
            } else if lower.contains(&query_lower) {
                3
            } else {
                return None;
            };
            let len = rel.len();
            Some((score, len, rel))
        })
        .collect();

    ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
    ranked.truncate(limit);
    ranked.into_iter().map(|(_, _, rel)| rel).collect()
}

/// Searches file contents under `root` for literal `query` (smart-case), returning up to `limit`
/// structured matches.
#[must_use]
pub fn search_text(root: &Path, query: &str, show_hidden: bool, limit: usize) -> Vec<TextMatch> {
    let query = query.trim();
    if query.is_empty() || limit == 0 {
        return Vec::new();
    }
    if let Some(matches) = search_text_rg(root, query, show_hidden, limit) {
        return matches;
    }
    search_text_fallback(root, query, show_hidden, limit)
}

fn list_all_files_rg(root: &Path, show_hidden: bool) -> Option<Vec<String>> {
    let mut cmd = crate::bg_command("rg");
    cmd.current_dir(root)
        .args(["--files", "--color=never", "--no-messages"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if show_hidden {
        cmd.args(["--hidden", "--glob", "!.git"]);
    }
    let output = cmd.output().ok()?;
    // Exit codes: 0 = found files, 1 = no files found, 2+ = fatal error.
    if !output.status.success() && output.status.code() != Some(1) {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Some(
        stdout
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| l.strip_prefix("./").or_else(|| l.strip_prefix(".\\")).unwrap_or(l))
            .map(|l| l.replace('\\', "/"))
            .collect(),
    )
}

fn list_all_files_walk(root: &Path, show_hidden: bool, cap: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![String::new()];
    while let Some(rel_dir) = stack.pop() {
        if out.len() >= cap {
            break;
        }
        let abs = if rel_dir.is_empty() { root.to_path_buf() } else { root.join(&rel_dir) };
        let Ok(read_dir) = std::fs::read_dir(&abs) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ".git" || (!show_hidden && name.starts_with('.')) {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let rel = if rel_dir.is_empty() { name.clone() } else { format!("{rel_dir}/{name}") };
            if ft.is_dir() {
                if !SKIP_DIRS.contains(&name.as_str()) {
                    stack.push(rel);
                }
            } else if ft.is_file() {
                out.push(rel);
                if out.len() >= cap {
                    break;
                }
            }
        }
    }
    out
}

fn search_text_rg(
    root: &Path,
    query: &str,
    show_hidden: bool,
    limit: usize,
) -> Option<Vec<TextMatch>> {
    let mut cmd = crate::bg_command("rg");
    cmd.current_dir(root)
        .args([
            "--fixed-strings",
            "--smart-case",
            "--line-number",
            "--column",
            "--no-heading",
            "--color=never",
            "--no-messages",
            "--max-filesize",
            "1M",
            "--max-count",
            "20",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if show_hidden {
        cmd.args(["--hidden", "--glob", "!.git"]);
    }
    cmd.arg("--").arg(query);

    let output = cmd.output().ok()?;
    if !output.status.success() && output.status.code() != Some(1) {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut matches = Vec::new();
    for line in stdout.lines() {
        if matches.len() >= limit {
            break;
        }
        if let Some(parsed) = parse_rg_line(line, query) {
            matches.push(parsed);
        }
    }
    Some(matches)
}

fn parse_rg_line(raw: &str, query: &str) -> Option<TextMatch> {
    // Format: `path:line:col:text`
    let (path, rest) = raw.split_once(':')?;
    let (line_s, rest) = rest.split_once(':')?;
    let (col_s, text) = rest.split_once(':')?;
    let line_number: u32 = line_s.parse().ok()?;
    let column: u32 = col_s.parse().ok()?;
    let rel_path = path.strip_prefix("./").unwrap_or(path).to_owned();
    let (line_text, match_range) = build_excerpt(text, query);
    Some(TextMatch { rel_path, line_number, column, line_text, match_range })
}

fn build_excerpt(raw: &str, query: &str) -> (String, Option<Range<usize>>) {
    let trimmed = raw.trim();
    let line_text = if trimmed.chars().count() > MAX_LINE_CHARS {
        let mut s: String = trimmed.chars().take(MAX_LINE_CHARS).collect();
        s.push('…');
        s
    } else {
        trimmed.to_owned()
    };
    let match_range = find_match_range(&line_text, query);
    (line_text, match_range)
}

fn find_match_range(haystack: &str, query: &str) -> Option<Range<usize>> {
    if query.is_empty() {
        return None;
    }
    // Smart-case: if query has any uppercase letter, match case-sensitively first.
    if query.chars().any(char::is_uppercase)
        && let Some(pos) = haystack.find(query)
    {
        return Some(pos..pos + query.len());
    }
    if haystack.is_ascii() && query.is_ascii() {
        let h_lower = haystack.to_ascii_lowercase();
        let q_lower = query.to_ascii_lowercase();
        let pos = h_lower.find(&q_lower)?;
        return Some(pos..pos + q_lower.len());
    }
    haystack.find(query).map(|pos| pos..pos + query.len())
}

fn search_text_fallback(
    root: &Path,
    query: &str,
    show_hidden: bool,
    limit: usize,
) -> Vec<TextMatch> {
    let files = list_all_files_walk(root, show_hidden, 5_000);
    let case_sensitive = query.chars().any(char::is_uppercase);
    let query_lower = query.to_ascii_lowercase();
    let mut out = Vec::new();

    for rel_path in files {
        if out.len() >= limit {
            break;
        }
        let abs = root.join(&rel_path);
        let Ok(meta) = std::fs::metadata(&abs) else {
            continue;
        };
        if meta.len() > MAX_TEXT_FILE_BYTES {
            continue;
        }
        let Ok(bytes) = std::fs::read(&abs) else {
            continue;
        };
        if bytes.iter().take(4096).any(|&b| b == 0) {
            continue;
        }
        let Ok(content) = std::str::from_utf8(&bytes) else {
            continue;
        };
        let mut per_file = 0usize;
        for (idx, line) in content.lines().enumerate() {
            let found = if case_sensitive {
                line.find(query)
            } else {
                line.to_ascii_lowercase().find(&query_lower)
            };
            if let Some(col) = found {
                let (line_text, match_range) = build_excerpt(line, query);
                #[allow(clippy::cast_possible_truncation)]
                out.push(TextMatch {
                    rel_path: rel_path.clone(),
                    line_number: (idx + 1) as u32,
                    column: (col + 1) as u32,
                    line_text,
                    match_range,
                });
                per_file += 1;
                if per_file >= 20 || out.len() >= limit {
                    break;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rg_line_and_computes_match_range() {
        let m = parse_rg_line("crates/mer-ui/src/lib.rs:42:5:    const FOO: usize = 1;", "const")
            .expect("valid rg line");
        assert_eq!(m.rel_path, "crates/mer-ui/src/lib.rs");
        assert_eq!(m.line_number, 42);
        assert_eq!(m.column, 5);
        assert_eq!(m.line_text, "const FOO: usize = 1;");
        assert_eq!(m.match_range, Some(0..5));
    }

    #[test]
    fn searches_files_and_text_in_temp_dir() {
        let dir = std::env::temp_dir().join(format!("mer-search-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/nested")).unwrap();
        std::fs::write(dir.join("src/nested/helper.rs"), "pub const ANSWER: u32 = 42;\n").unwrap();
        std::fs::write(dir.join("README.md"), "# Hello\nconst in docs\n").unwrap();

        let files = search_files(&dir, "helper", false, 50);
        assert_eq!(files, vec!["src/nested/helper.rs".to_owned()]);

        let hits = search_text(&dir, "const", false, 50);
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().any(|h| h.rel_path == "src/nested/helper.rs" && h.line_number == 1));
        assert!(hits.iter().any(|h| h.rel_path == "README.md" && h.line_number == 2));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
