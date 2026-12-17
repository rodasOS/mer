# ADR 0013: Native Windows port (`x86_64-pc-windows-msvc`)

- **Date:** 2026-12-16
- **Status:** Accepted

## Context

`mer` was originally built solely for the maintainer's Linux desktop (Fedora, KDE Plasma on
Wayland), with public `.deb`/`.rpm` Linux releases added in ADR 0006. Expanding `mer` to Windows
10/11 while keeping the same single-process, fast, low-memory philosophy requires bridging the
Unix-specific subsystems without adding overhead or third-party bloat on Linux.

## Decision

Support `x86_64-pc-windows-msvc` from the same workspace using `#[cfg(unix)]` / `#[cfg(windows)]`
boundaries and zero new external crates beyond those already pinned in `Cargo.lock`:

1. **UI & GPU (`mer-ui`):** Gate Linux-only GPUI features (`wayland`, `font-kit`) under
   `target.'cfg(any(target_os = "linux", target_os = "freebsd"))'` so Windows builds GPUI's native
   DirectX 11 + DirectWrite backend (`gpui_windows`). Keep custom frameless window controls visible
   with `WindowControlArea` (`Min`, `Max`, `Close`, `Drag`) so Windows 11 Snap Layouts, Aero Snap,
   and window dragging work natively. Default terminal font on Windows is `Cascadia Mono` (with
   DirectWrite fallback to `Consolas`) and UI font is `Segoe UI`.
2. **Terminal engine (`mer-term`):** Keep Linux's `rustix::event::poll` + `UnixStream::pair` loop
   untouched. On Windows, drive `alacritty_terminal::tty::windows::Pty` (ConPTY) with an
   event-driven IOCP `polling::Poller` loop (`poller.notify()` wakeups, `PTY_CHILD_EVENT_TOKEN`
   for exit detection, `TapSlot` forwarding for the mobile bridge). Sleeping spaces still own zero
   ConPTY/`conhost.exe` processes.
3. **IPC & Mobile Bridge (`mer-ipc`):** Use native Windows `AF_UNIX` stream sockets via
   `uds_windows` (already in `Cargo.lock`), storing the socket at `%LOCALAPPDATA%\mer\run\mer.sock`
   (or `$XDG_RUNTIME_DIR/mer/mer.sock` when set). Both `v1` JSON (`mer ctl`, `mer hook`) and `v2`
   full-duplex CBOR (`mer bridge --stdio`) work unchanged.
4. **Process inspection & PowerShell integration (`mer-agents`):** Replace `/proc` foreground
   inspection on Windows with a lightweight Win32 `CreateToolhelp32Snapshot` descendant walk
   (skipping `conhost.exe`/`OpenConsole.exe`, no `sysinfo`). Add `mer shell-init pwsh` for
   PowerShell 7 / 5.1 (`prompt` + `PSReadLine` Enter hook, zero child processes at prompt) and use
   `Escape` instead of `Ctrl+U` to clear lines on Windows. Support both `fnm` and `nvm-windows`.
5. **Dual GUI/CLI executable & no-window helpers (`mer`, `mer-git`, `mer-ui`):** Build release
   `mer.exe` with `windows_subsystem = "windows"` so launching from Explorer opens no console
   window, while `attach_parent_console_if_cli()` calls `AttachConsole(ATTACH_PARENT_PROCESS)`
   when invoked with CLI arguments and unredirected handles (preserving redirected pipes for
   `mer hook`, `mer shell-init`, and `mer bridge --stdio`). Pass `CREATE_NO_WINDOW` to background
   `git`, `rg`, and `explorer.exe` invocations, and play notification sounds asynchronously via
   Win32 `PlaySoundW`.
6. **CI & Releases:** Add a `windows-latest` job to `.github/workflows/ci.yml` and build
   `mer-windows-x86_64.exe` (`target-cpu=x86-64-v2`) in `.github/workflows/release-windows.yml`.

## Consequences

- Linux binaries and runtime behavior are completely unchanged (zero extra dependencies, zero extra
  allocations or threads).
- A handful of tightly scoped `#[allow(unsafe_code)]` blocks exist exclusively under
  `#[cfg(windows)]` for Win32 FFI (`CreateToolhelp32Snapshot`, `PlaySoundW`, `AttachConsole`, and
  `alacritty_terminal::tty::EventedReadWrite::register`), each with a `// SAFETY:` justification.
- Windows ConPTY adds inherent OS overhead compared to a Linux PTY, making `mer`'s sleeping spaces
  even more impactful on Windows.
