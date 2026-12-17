#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod bridge;
mod cli;

use std::process::ExitCode;

use mimalloc::MiMalloc;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

fn main() -> ExitCode {
    #[cfg(windows)]
    attach_parent_console_if_cli();
    disable_transparent_huge_pages();
    cli::run()
}

/// When `mer.exe` is built with `windows_subsystem = "windows"`, launching it from Explorer or
/// the Start menu opens no console window. If invoked from a terminal with CLI arguments
/// (`mer ctl`, `mer --help`, ...) and none of the standard handles are already redirected pipes,
/// attach to the parent console so interactive output reaches the caller's shell.
#[cfg(windows)]
#[allow(unsafe_code)] // Win32 GetStdHandle / AttachConsole FFI
fn attach_parent_console_if_cli() {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
        STD_OUTPUT_HANDLE,
    };

    if std::env::args_os().nth(1).is_none() {
        return;
    }

    // SAFETY: `GetStdHandle` and `AttachConsole` take plain integer constants and have no memory
    // safety preconditions.
    unsafe {
        let has_handle = |kind| {
            let h = GetStdHandle(kind);
            !h.is_null() && h != INVALID_HANDLE_VALUE
        };
        if !has_handle(STD_INPUT_HANDLE)
            && !has_handle(STD_OUTPUT_HANDLE)
            && !has_handle(STD_ERROR_HANDLE)
        {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

/// Keeps the heap in 4 KiB pages.
///
/// mimalloc reserves one big arena and, with transparent huge pages, every 2 MiB chunk it touches
/// becomes resident in full: about 60 MB more RSS in an idle terminal. This is best effort, so a
/// kernel without the prctl is simply ignored. The flag is inherited by child processes.
fn disable_transparent_huge_pages() {
    #[cfg(unix)]
    let _ = rustix::thread::disable_transparent_huge_pages(true);
}
