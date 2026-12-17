//! Shell integration: lets the shell tell mer which command it is about to run.
//!
//! `/proc` only knows the name a process gave itself, and some programs rewrite it (`ionic
//! serve` shows up as `ionic`). The shell knows the exact line, so a small zsh or PowerShell
//! hook sends it to mer as a private title (see [`crate::COMMAND_MARKER`]). It only acts inside mer.

use crate::{COMMAND_MARKER, CONTEXT_MARKER};

/// The line added to `~/.zshrc`. Silent when `mer` is not installed.
pub const ZSHRC_LINE: &str = "command -v mer >/dev/null && eval \"$(mer shell-init zsh)\"";

const ZSHRC_COMMENT: &str = "# mer: name tabs after the command being run (only acts inside mer)";

/// The line added to a PowerShell `$PROFILE`. Silent when `mer` is not installed.
pub const PWSH_PROFILE_LINE: &str = "if (Get-Command mer -ErrorAction SilentlyContinue) { Invoke-Expression (& mer shell-init pwsh | Out-String) }";

/// Control sequence that clears the current half-typed command line at an idle prompt.
/// `Ctrl+U` on POSIX shells; `Escape` on Windows (`PSReadLine` Windows mode and `cmd.exe`).
#[cfg(windows)]
pub const CLEAR_LINE: &str = "\u{1b}";
/// Control sequence that clears the current half-typed command line at an idle prompt.
#[cfg(not(windows))]
pub const CLEAR_LINE: &str = "\u{15}";

/// The script `mer shell-init zsh` prints.
///
/// `preexec` reports the command about to run; `precmd` reports, at each prompt, the folder and
/// the node version of nvm (`$NVM_BIN`) and of fnm (`$FNM_MULTISHELL_PATH`, a symlink that the `:A`
/// modifier resolves inside zsh): plain parameters, no `node -v`, no process. Together
/// they also say whether the shell is idle at its prompt or busy with a command.
pub fn zsh_init_script() -> String {
    format!(
        "# mer shell integration: reports the command about to run and, at each prompt, the folder\n\
         # and node version, so tabs and chips can follow. It only acts inside a mer terminal and\n\
         # never launches a process.\n\
         if [[ -n $MER_PANE_ID ]]; then\n  \
           _mer_preexec() {{ print -rn -- $'\\e]2;{COMMAND_MARKER}'\"${{1//[[:cntrl:]]/ }}\"$'\\a' }}\n  \
           _mer_precmd() {{ print -rn -- $'\\e]2;{CONTEXT_MARKER}node='\"${{NVM_BIN:+${{NVM_BIN:h:t}}}}\"';nvm='\"${{NVM_DIR//[[:cntrl:]]/ }}\"';fnm='\"${{FNM_MULTISHELL_PATH:+${{FNM_MULTISHELL_PATH:A:h:t}}}}\"';fnmdir='\"${{FNM_DIR//[[:cntrl:]]/ }}\"';cwd='\"${{PWD//[[:cntrl:]]/ }}\"$'\\a' }}\n  \
           autoload -Uz add-zsh-hook\n  \
           add-zsh-hook preexec _mer_preexec\n  \
           add-zsh-hook precmd _mer_precmd\n\
         fi\n"
    )
}

/// The script `mer shell-init pwsh` prints for PowerShell 7 and Windows PowerShell 5.1.
///
/// Only acts inside a `mer` terminal (`$env:MER_PANE_ID`) and never launches child processes at
/// prompt time. Wraps `prompt` to emit `mer:ctx:` and hooks `PSReadLine` Enter for `mer:cmd:`.
pub fn pwsh_init_script() -> String {
    format!(
        "# mer shell integration for PowerShell: reports the command about to run and, at each\n\
         # prompt, the folder and node version. Only acts inside mer and spawns no processes.\n\
         if ($env:MER_PANE_ID -and -not $global:__mer_shell_init) {{\n\
           $global:__mer_shell_init = $true\n\
           $global:__mer_orig_prompt = if (Test-Path Function:\\prompt) {{ (Get-Item Function:\\prompt).ScriptBlock }} else {{ {{ \"PS $($executionContext.SessionState.Path.CurrentLocation)$('>' * ($nestedPromptLevel + 1)) \" }} }}\n\
           function global:prompt {{\n\
             $esc = [char]27; $bel = [char]7\n\
             $fnmVer = ''\n\
             if ($env:FNM_MULTISHELL_PATH) {{\n\
               $item = Get-Item -LiteralPath $env:FNM_MULTISHELL_PATH -ErrorAction SilentlyContinue\n\
               $target = if ($item -and $item.Target) {{ $item.Target | Select-Object -First 1 }} else {{ $env:FNM_MULTISHELL_PATH }}\n\
               if ($target -match 'node-versions[\\\\/](v[^\\\\/]+)') {{ $fnmVer = $Matches[1] }}\n\
             }}\n\
             $nvmVer = ''\n\
             if ($env:NVM_SYMLINK) {{\n\
               $item = Get-Item -LiteralPath $env:NVM_SYMLINK -ErrorAction SilentlyContinue\n\
               $target = if ($item -and $item.Target) {{ $item.Target | Select-Object -First 1 }} else {{ '' }}\n\
               if ($target) {{ $leaf = Split-Path -Leaf $target; if ($leaf -like 'v*') {{ $nvmVer = $leaf }} }}\n\
             }}\n\
             $nvmDir = if ($env:NVM_HOME) {{ $env:NVM_HOME -replace '[\\x00-\\x1f\\x7f]', ' ' }} else {{ '' }}\n\
             $fnmDir = if ($env:FNM_DIR) {{ $env:FNM_DIR -replace '[\\x00-\\x1f\\x7f]', ' ' }} else {{ '' }}\n\
             $cwd = ($PWD.ProviderPath) -replace '[\\x00-\\x1f\\x7f]', ' '\n\
             [Console]::Write(\"$esc]2;{CONTEXT_MARKER}node=$nvmVer;nvm=$nvmDir;fnm=$fnmVer;fnmdir=$fnmDir;cwd=$cwd$bel\")\n\
             & $global:__mer_orig_prompt\n\
           }}\n\
           if (Get-Module -Name PSReadLine) {{\n\
             Set-PSReadLineKeyHandler -Key Enter -ScriptBlock {{\n\
               $line = $null; $cursor = $null\n\
               [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$line, [ref]$cursor)\n\
               if ($line) {{\n\
                 $clean = $line -replace '[\\x00-\\x1f\\x7f]', ' '\n\
                 [Console]::Write(\"$([char]27)]2;{COMMAND_MARKER}$clean$([char]7)\")\n\
               }}\n\
               [Microsoft.PowerShell.PSConsoleReadLine]::AcceptLine()\n\
             }}\n\
           }}\n\
         }}\n"
    )
}

/// The keystrokes that run `command` at an idle shell prompt: clears whatever was half typed,
/// then writes the command and Enter. `None` if the command has control characters.
///
/// Callers must first make sure nothing but the shell owns the terminal (see
/// `PaneContext::accepts_commands`): these keys would reach a running program otherwise.
pub fn command_input(command: &str) -> Option<String> {
    (!command.chars().any(char::is_control)).then(|| format!("{CLEAR_LINE}{command}\r"))
}

/// Adds the integration to the text of a `.zshrc`. Returns the new text and whether it changed;
/// an already integrated file is returned as it was.
pub fn patch_zshrc(current: &str) -> (String, bool) {
    patch_profile(current, ZSHRC_LINE)
}

/// Adds the integration to a PowerShell `$PROFILE`. Returns the new text and whether it changed;
/// an already integrated file is returned as it was.
pub fn patch_pwsh_profile(current: &str) -> (String, bool) {
    patch_profile(current, PWSH_PROFILE_LINE)
}

fn patch_profile(current: &str, line: &str) -> (String, bool) {
    if current.contains("mer shell-init") {
        return (current.to_owned(), false);
    }
    let mut text = current.to_owned();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    if !text.is_empty() {
        text.push('\n');
    }
    text.push_str(ZSHRC_COMMENT);
    text.push('\n');
    text.push_str(line);
    text.push('\n');
    (text, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_only_acts_inside_mer_and_uses_the_marker() {
        let script = zsh_init_script();
        assert!(script.contains("[[ -n $MER_PANE_ID ]]"));
        assert!(script.contains("mer:cmd:"));
        assert!(script.contains("add-zsh-hook preexec"));
    }

    #[test]
    fn the_pwsh_script_only_acts_inside_mer_and_uses_both_markers() {
        let script = pwsh_init_script();
        assert!(script.contains("$env:MER_PANE_ID"));
        assert!(script.contains("mer:cmd:"));
        assert!(script.contains("mer:ctx:node="));
        assert!(script.contains("function global:prompt"));
        assert!(script.contains("PSReadLine"));
    }

    #[test]
    fn the_script_reports_the_prompt_without_starting_a_process() {
        let script = zsh_init_script();
        assert!(script.contains("add-zsh-hook precmd"));
        assert!(script.contains("mer:ctx:node="));
        assert!(script.contains("${NVM_BIN:+${NVM_BIN:h:t}}"));
        assert!(script.contains("${FNM_MULTISHELL_PATH:+${FNM_MULTISHELL_PATH:A:h:t}}"));
        assert!(script.contains(";fnmdir="));
        assert!(!script.contains("$(") && !script.contains('`'), "no command substitution");
    }

    #[test]
    fn the_hooks_print_raw_so_a_folder_name_cannot_inject_escapes() {
        // A folder literally named `x\e[2J` must stay text: without `-r`, `print` would turn the
        // two characters `\e` into a real ESC.
        let script = zsh_init_script();
        assert!(script.contains("print -rn -- "));
        assert!(!script.contains("print -n -- "));
    }

    #[test]
    fn commands_are_typed_after_clearing_the_line() {
        assert_eq!(command_input("ls").as_deref(), Some(format!("{CLEAR_LINE}ls\r").as_str()));
        assert_eq!(command_input("a\nb"), None);
    }

    #[test]
    fn patching_appends_once_and_keeps_the_rest() {
        let (patched, changed) = patch_zshrc("export A=1");
        assert!(changed);
        assert!(patched.starts_with("export A=1\n\n"));
        assert!(patched.contains(ZSHRC_LINE));
        let (again, changed_again) = patch_zshrc(&patched);
        assert!(!changed_again);
        assert_eq!(again, patched);

        let (pwsh, pwsh_changed) = patch_pwsh_profile("$env:A = 1");
        assert!(pwsh_changed);
        assert!(pwsh.contains(PWSH_PROFILE_LINE));
        let (pwsh_again, pwsh_changed_again) = patch_pwsh_profile(&pwsh);
        assert!(!pwsh_changed_again);
        assert_eq!(pwsh_again, pwsh);
    }

    #[test]
    fn an_empty_file_gets_just_the_block() {
        let (patched, changed) = patch_zshrc("");
        assert!(changed);
        assert!(patched.starts_with("# mer:"));
    }
}
