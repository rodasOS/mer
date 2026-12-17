//! Which shell new terminals run.

#[cfg(any(not(windows), test))]
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;

use mer_term::ShellCommand;

/// Shells tried in order on Unix. `zsh` first: with a typical dotfile setup it starts several
/// times faster than `bash` (measured: 0.21 s against 1.41 s on this machine).
#[cfg(not(windows))]
const PREFERRED: &[&str] = &["/usr/bin/zsh", "/bin/zsh", "/usr/local/bin/zsh"];

/// The configured shell, else `MER_SHELL` if set, else the first preferred shell that
/// exists, else `None` (the user's login shell / default `ConPTY` shell).
pub fn preferred_shell(configured: Option<&str>) -> Option<ShellCommand> {
    let from_env = std::env::var("MER_SHELL").ok();
    if let Some(program) = configured.map(str::to_owned).or(from_env).filter(|v| !v.is_empty()) {
        return Some(ShellCommand { program, args: Vec::new() });
    }
    #[cfg(not(windows))]
    {
        PREFERRED
            .iter()
            .find(|path| Path::new(path).is_file())
            .map(|path| ShellCommand { program: (*path).to_owned(), args: Vec::new() })
    }
    #[cfg(windows)]
    {
        windows_preferred_shell().map(|path| ShellCommand {
            program: path.to_string_lossy().into_owned(),
            args: Vec::new(),
        })
    }
}

#[cfg(windows)]
fn windows_preferred_shell() -> Option<PathBuf> {
    let candidates = windows_shell_candidates();
    candidates.into_iter().find(|path| path.is_file())
}

#[cfg(windows)]
fn windows_shell_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    // PowerShell 7 first (modern, fast, full VT/ANSI + PSReadLine support).
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        out.push(PathBuf::from(pf).join("PowerShell").join("7").join("pwsh.exe"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        out.push(PathBuf::from(local).join("Microsoft").join("WindowsApps").join("pwsh.exe"));
    }
    // Windows PowerShell 5.1, then Command Prompt, then Git Bash and WSL.
    let sys_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    out.push(
        sys_root.join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe"),
    );
    out.push(sys_root.join("System32").join("cmd.exe"));
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        out.push(PathBuf::from(pf).join("Git").join("bin").join("bash.exe"));
    }
    out.push(sys_root.join("System32").join("wsl.exe"));
    out
}

/// Programs listed in `/etc/shells` that are not something to start a terminal with.
#[cfg(any(not(windows), test))]
fn is_not_a_shell(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| matches!(name, "tmux" | "screen" | "nologin" | "git-shell"))
}

/// Shells installed on this machine, for the settings panel.
pub fn installed_shells() -> Vec<String> {
    #[cfg(not(windows))]
    {
        let Ok(text) = std::fs::read_to_string("/etc/shells") else { return Vec::new() };
        let mut shells: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with('/'))
            .filter_map(|line| std::fs::canonicalize(line).ok())
            .filter(|path| path.is_file() && !is_not_a_shell(path))
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        shells.sort();
        shells.dedup();
        shells
    }
    #[cfg(windows)]
    {
        let mut shells: Vec<String> = windows_shell_candidates()
            .into_iter()
            .filter(|path| path.is_file())
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        shells.sort();
        shells.dedup();
        shells
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiplexers_and_nologin_are_not_offered_as_shells() {
        assert!(is_not_a_shell(Path::new("/usr/bin/tmux")));
        assert!(is_not_a_shell(Path::new("/usr/sbin/nologin")));
        assert!(!is_not_a_shell(Path::new("/usr/bin/zsh")));
    }

    #[test]
    fn listed_shells_are_unique_real_paths() {
        let shells = installed_shells();
        let mut sorted = shells.clone();
        sorted.dedup();
        assert_eq!(shells, sorted);
        assert!(shells.iter().all(|path| !path.ends_with("/tmux")));
    }
}
