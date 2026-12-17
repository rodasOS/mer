use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::io::{ErrorKind, Read as _, Write as _};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;

use alacritty_terminal::event::{Event, EventListener, OnResize as _, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty::{self, EventedReadWrite as _};
#[cfg(windows)]
use alacritty_terminal::tty::{ChildEvent, EventedPty as _};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
#[cfg(windows)]
use polling::{Event as PollEvent, Events as PollEvents, PollMode, Poller};
#[cfg(unix)]
use rustix::event::{PollFd, PollFlags, poll};

use crate::scrollbar::ScrollState;

/// Bounded capacity (in read chunks) for the optional mobile bridge output tap.
const OUTPUT_TAP_CAPACITY: usize = 64;
/// Maximum bytes read from the PTY per iteration.
const PTY_READ_BUF_BYTES: usize = 64 * 1024;
/// Linux `EIO` raw errno returned when the PTY slave closes on child exit.
#[cfg(unix)]
const LINUX_EIO: i32 = 5;

#[derive(Debug, thiserror::Error)]
pub enum TermError {
    #[error("failed to open the pty: {0}")]
    Pty(#[from] std::io::Error),
}

/// Terminal size in cells plus the pixel size of one cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridSize {
    pub cols: u16,
    pub lines: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        usize::from(self.lines)
    }

    fn screen_lines(&self) -> usize {
        usize::from(self.lines)
    }

    fn columns(&self) -> usize {
        usize::from(self.cols)
    }
}

impl From<GridSize> for WindowSize {
    fn from(size: GridSize) -> Self {
        Self {
            num_lines: size.lines,
            num_cols: size.cols,
            cell_width: size.cell_width,
            cell_height: size.cell_height,
        }
    }
}

/// Forwards engine events to whoever owns the receiving end.
#[derive(Debug, Clone)]
pub struct EventProxy(UnboundedSender<Event>);

impl EventListener for EventProxy {
    fn send_event(&self, event: Event) {
        // The receiver only disappears when the view is gone; nothing to do then.
        let _ = self.0.unbounded_send(event);
    }
}

/// Program to run instead of the user's default shell.
#[derive(Debug, Clone)]
pub struct ShellCommand {
    pub program: String,
    pub args: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SpawnOptions {
    pub cwd: Option<PathBuf>,
    pub size: GridSize,
    pub scrollback: usize,
    /// `None` runs the user's login shell.
    pub shell: Option<ShellCommand>,
    /// Extra environment variables for the child.
    pub env: Vec<(String, String)>,
    /// ANSI text drawn into the grid before the shell starts (a restored session).
    pub restore: Option<String>,
}

impl SpawnOptions {
    pub fn new(cwd: Option<PathBuf>, size: GridSize, scrollback: usize) -> Self {
        Self { cwd, size, scrollback, shell: None, env: Vec::new(), restore: None }
    }
}

/// Commands sent from [`Session`] to the PTY I/O thread.
enum PtyMsg {
    Input(Cow<'static, [u8]>),
    Resize(WindowSize),
    Shutdown,
}

/// Active output tap sink attached by a mobile bridge subscriber.
struct TapSink {
    tx: SyncSender<Vec<u8>>,
    needs_resync: Arc<AtomicBool>,
}

#[derive(Default)]
struct TapSlot {
    active: AtomicBool,
    sink: Mutex<Option<TapSink>>,
}

impl TapSlot {
    /// Zero-overhead fast path when no mobile bridge is attached (single relaxed atomic load).
    #[inline]
    fn forward(&self, bytes: &[u8]) {
        if !self.active.load(Ordering::Relaxed) || bytes.is_empty() {
            return;
        }
        let Ok(mut guard) = self.sink.lock() else { return };
        let Some(sink) = guard.as_ref() else {
            self.active.store(false, Ordering::Relaxed);
            return;
        };
        match sink.tx.try_send(bytes.to_vec()) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                // Never stall the desktop PTY on slow Wi-Fi; mark for snapshot resync.
                sink.needs_resync.store(true, Ordering::Release);
            }
            Err(TrySendError::Disconnected(_)) => {
                *guard = None;
                self.active.store(false, Ordering::Release);
            }
        }
    }

    fn attach(&self) -> (Receiver<Vec<u8>>, Arc<AtomicBool>) {
        let (tx, rx) = mpsc::sync_channel(OUTPUT_TAP_CAPACITY);
        let needs_resync = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = self.sink.lock() {
            *guard = Some(TapSink { tx, needs_resync: Arc::clone(&needs_resync) });
            self.active.store(true, Ordering::Release);
        }
        (rx, needs_resync)
    }

    fn detach(&self) {
        self.active.store(false, Ordering::Release);
        if let Ok(mut guard) = self.sink.lock() {
            *guard = None;
        }
    }
}

/// Sender + wakeup mechanism so the PTY poll thread wakes immediately without polling.
#[cfg(unix)]
struct PtyChannel {
    tx: Sender<PtyMsg>,
    wake_tx: UnixStream,
}

#[cfg(unix)]
impl PtyChannel {
    fn send(&self, msg: PtyMsg) {
        if self.tx.send(msg).is_ok() {
            let mut wake = &self.wake_tx;
            let _ = wake.write(&[1u8]);
        }
    }
}

/// Sender + IOCP poller wakeup so the Windows `ConPTY` loop wakes immediately without polling.
#[cfg(windows)]
struct PtyChannel {
    tx: Sender<PtyMsg>,
    poller: Arc<Poller>,
}

#[cfg(windows)]
impl PtyChannel {
    fn send(&self, msg: PtyMsg) {
        if self.tx.send(msg).is_ok() {
            let _ = self.poller.notify();
        }
    }
}

/// A live shell attached to a PTY.
pub struct Session {
    term: Arc<FairMutex<Term<EventProxy>>>,
    channel: PtyChannel,
    tap: Arc<TapSlot>,
    size: GridSize,
    pid: u32,
    initial_cwd: Option<PathBuf>,
}

impl Session {
    pub fn spawn(options: SpawnOptions) -> Result<(Self, UnboundedReceiver<Event>), TermError> {
        let (tx, rx) = unbounded();
        let proxy = EventProxy(tx);

        let config = Config { scrolling_history: options.scrollback, ..Config::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &options.size, proxy.clone())));

        if let Some(ansi) = &options.restore {
            // Drawn before the IO thread exists, so it cannot interleave with shell output.
            Processor::<StdSyncHandler>::new().advance(&mut *term.lock(), ansi.as_bytes());
        }

        let initial_cwd = options.cwd.clone();
        let mut env = HashMap::from([
            ("TERM".to_owned(), "xterm-256color".to_owned()),
            ("COLORTERM".to_owned(), "truecolor".to_owned()),
        ]);
        env.extend(options.env);
        let escape_shell = options.shell.is_some();
        let shell = options.shell.map(|command| tty::Shell::new(command.program, command.args));
        #[cfg(windows)]
        let pty_options = tty::Options {
            shell,
            working_directory: options.cwd,
            env,
            escape_args: escape_shell,
            ..tty::Options::default()
        };
        #[cfg(not(windows))]
        let pty_options = {
            let _ = escape_shell;
            tty::Options { shell, working_directory: options.cwd, env, ..tty::Options::default() }
        };
        let pty = tty::new(&pty_options, options.size.into(), 0)?;
        #[cfg(unix)]
        let pid = pty.child().id();
        #[cfg(windows)]
        let pid = pty.child_watcher().pid().map_or(0, std::num::NonZeroU32::get);

        let (msg_tx, msg_rx) = mpsc::channel();
        let tap = Arc::new(TapSlot::default());

        let io_term = Arc::clone(&term);
        let io_tap = Arc::clone(&tap);
        #[cfg(unix)]
        let channel = {
            let (wake_rx, wake_tx) = UnixStream::pair()?;
            wake_rx.set_nonblocking(true)?;
            wake_tx.set_nonblocking(true)?;
            thread::Builder::new().name("mer-pty".to_owned()).spawn(move || {
                run_pty_loop(pty, &io_term, &proxy, &msg_rx, wake_rx, &io_tap);
            })?;
            PtyChannel { tx: msg_tx, wake_tx }
        };
        #[cfg(windows)]
        let channel = {
            let poller = Arc::new(Poller::new()?);
            let io_poller = Arc::clone(&poller);
            thread::Builder::new().name("mer-pty".to_owned()).spawn(move || {
                run_pty_loop(pty, &io_term, &proxy, &msg_rx, &io_poller, &io_tap);
            })?;
            PtyChannel { tx: msg_tx, poller }
        };

        Ok((Self { term, channel, tap, size: options.size, pid, initial_cwd }, rx))
    }

    pub fn term(&self) -> &Arc<FairMutex<Term<EventProxy>>> {
        &self.term
    }

    /// Process id of the shell.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Current working directory of the shell (`/proc` on Unix, starting directory fallback on Windows).
    pub fn cwd(&self) -> Option<PathBuf> {
        #[cfg(unix)]
        {
            std::fs::read_link(format!("/proc/{}/cwd", self.pid))
                .ok()
                .or_else(|| self.initial_cwd.clone())
        }
        #[cfg(windows)]
        {
            self.initial_cwd.clone()
        }
    }

    pub fn size(&self) -> GridSize {
        self.size
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            self.channel.send(PtyMsg::Input(bytes));
        }
    }

    pub fn resize(&mut self, size: GridSize) {
        if size == self.size {
            return;
        }
        self.size = size;
        self.term.lock().resize(size);
        self.channel.send(PtyMsg::Resize(size.into()));
    }

    pub fn scroll(&self, delta: i32) {
        self.term.lock().scroll_display(Scroll::Delta(delta));
    }

    pub fn scroll_to_bottom(&self) {
        self.term.lock().scroll_display(Scroll::Bottom);
    }

    /// How far the view is scrolled, read under a single lock.
    pub fn scroll_state(&self) -> ScrollState {
        let term = self.term.lock();
        let grid = term.grid();
        ScrollState {
            offset: grid.display_offset(),
            history: grid.history_size(),
            screen: grid.screen_lines(),
        }
    }

    /// Scrolls so that the view sits `offset` lines above the bottom.
    pub fn scroll_to_offset(&self, offset: usize) {
        let mut term = self.term.lock();
        let current = term.grid().display_offset();
        let delta =
            i32::try_from(offset).unwrap_or(i32::MAX) - i32::try_from(current).unwrap_or(i32::MAX);
        if delta != 0 {
            term.scroll_display(Scroll::Delta(delta));
        }
    }

    /// The visible screen and scrollback as ANSI text, ready for [`SpawnOptions::restore`].
    pub fn snapshot_ansi(&self) -> String {
        crate::snapshot::snapshot_ansi(&self.term.lock())
    }

    /// Last `max_lines` of scrollback and screen compressed with zstd for `mer bridge`.
    pub fn snapshot_zstd(&self, max_lines: u16) -> std::io::Result<Vec<u8>> {
        let ansi = crate::snapshot::snapshot_ansi_tail(&self.term.lock(), max_lines);
        crate::snapshot::compress_zstd(&ansi)
    }

    /// Last `count` non-empty plain-text lines (without ANSI) for mobile agent previews.
    pub fn preview_lines(&self, count: usize) -> Vec<String> {
        crate::snapshot::preview_lines(&self.term.lock(), count)
    }

    /// Like [`Self::snapshot_ansi`], but detached from the session so several panes can be
    /// captured at the same time on different threads.
    pub fn snapshotter(&self) -> impl FnOnce() -> String + Send + 'static + use<> {
        let term = Arc::clone(&self.term);
        move || crate::snapshot::snapshot_ansi(&term.lock())
    }

    /// Attaches a bounded non-blocking output tap for `mer bridge` streaming.
    pub fn attach_output_tap(&self) -> (Receiver<Vec<u8>>, Arc<AtomicBool>) {
        self.tap.attach()
    }

    /// Detaches any active mobile bridge output tap.
    pub fn detach_output_tap(&self) {
        self.tap.detach();
    }

    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session").field("size", &self.size).finish_non_exhaustive()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.tap.detach();
        self.channel.send(PtyMsg::Shutdown);
    }
}

struct PendingWrite {
    bytes: Cow<'static, [u8]>,
    offset: usize,
}

#[cfg(unix)]
fn drain_wakeup(wake_rx: &mut UnixStream) {
    let mut drain = [0u8; 64];
    while wake_rx.read(&mut drain).is_ok_and(|n| n > 0) {}
}

fn drain_messages(
    msg_rx: &Receiver<PtyMsg>,
    pty: &mut tty::Pty,
    write_queue: &mut VecDeque<PendingWrite>,
) -> bool {
    while let Ok(msg) = msg_rx.try_recv() {
        match msg {
            PtyMsg::Input(bytes) => {
                if !bytes.is_empty() {
                    write_queue.push_back(PendingWrite { bytes, offset: 0 });
                }
            }
            PtyMsg::Resize(size) => pty.on_resize(size),
            PtyMsg::Shutdown => return false,
        }
    }
    true
}

fn flush_writes(pty: &mut tty::Pty, write_queue: &mut VecDeque<PendingWrite>) -> bool {
    while let Some(front) = write_queue.front_mut() {
        match pty.writer().write(&front.bytes[front.offset..]) {
            Ok(0) => break,
            Ok(n) => {
                front.offset += n;
                if front.offset >= front.bytes.len() {
                    write_queue.pop_front();
                }
            }
            Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                break;
            }
            Err(_) => return false,
        }
    }
    true
}

#[cfg(unix)]
fn run_pty_loop(
    mut pty: tty::Pty,
    term: &Arc<FairMutex<Term<EventProxy>>>,
    proxy: &EventProxy,
    msg_rx: &Receiver<PtyMsg>,
    mut wake_rx: UnixStream,
    tap: &TapSlot,
) {
    let mut parser = Processor::<StdSyncHandler>::new();
    let mut buf = vec![0u8; PTY_READ_BUF_BYTES];
    let mut write_queue: VecDeque<PendingWrite> = VecDeque::new();

    'io: loop {
        let pty_flags =
            if write_queue.is_empty() { PollFlags::IN } else { PollFlags::IN | PollFlags::OUT };
        let (pty_revents, wake_revents) = {
            let mut fds =
                [PollFd::new(pty.file(), pty_flags), PollFd::new(&wake_rx, PollFlags::IN)];
            if let Err(err) = poll(&mut fds, None) {
                if err == rustix::io::Errno::INTR {
                    continue;
                }
                break 'io;
            }
            (fds[0].revents(), fds[1].revents())
        };

        if wake_revents.contains(PollFlags::IN) {
            drain_wakeup(&mut wake_rx);
            if !drain_messages(msg_rx, &mut pty, &mut write_queue) {
                break 'io;
            }
        }

        if !write_queue.is_empty() && !flush_writes(&mut pty, &mut write_queue) {
            break 'io;
        }

        if pty_revents.intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR) {
            let mut processed = 0usize;
            loop {
                match pty.reader().read(&mut buf) {
                    Ok(0) => {
                        term.lock().exit();
                        proxy.send_event(Event::Wakeup);
                        break 'io;
                    }
                    Ok(got) => {
                        let chunk = &buf[..got];
                        tap.forward(chunk);
                        {
                            let mut locked = term.lock();
                            parser.advance(&mut *locked, chunk);
                        }
                        processed += got;
                        if processed >= PTY_READ_BUF_BYTES {
                            break;
                        }
                    }
                    Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                    Err(err) if err.kind() == ErrorKind::Interrupted => {}
                    Err(err) if err.raw_os_error() == Some(LINUX_EIO) => {
                        term.lock().exit();
                        proxy.send_event(Event::Wakeup);
                        break 'io;
                    }
                    Err(_) => {
                        term.lock().exit();
                        proxy.send_event(Event::Wakeup);
                        break 'io;
                    }
                }
            }
            if processed > 0 {
                proxy.send_event(Event::Wakeup);
            }
        }
    }
}

#[cfg(windows)]
fn drain_pty_reads(
    pty: &mut tty::Pty,
    buf: &mut [u8],
    term: &Arc<FairMutex<Term<EventProxy>>>,
    parser: &mut Processor<StdSyncHandler>,
    tap: &TapSlot,
) -> Result<usize, std::io::Error> {
    let mut processed = 0usize;
    loop {
        match pty.reader().read(buf) {
            // `alacritty_terminal`'s Windows `UnblockedReader::read` returns `Ok(0)` on
            // `Poll::Pending` (no bytes ready yet), not EOF; child exit arrives via
            // `PTY_CHILD_EVENT_TOKEN`.
            Ok(0) => break,
            Ok(got) => {
                let chunk = &buf[..got];
                tap.forward(chunk);
                {
                    let mut locked = term.lock();
                    parser.advance(&mut *locked, chunk);
                }
                processed += got;
                if processed >= PTY_READ_BUF_BYTES {
                    break;
                }
            }
            Err(err) if err.kind() == ErrorKind::WouldBlock => break,
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(processed)
}

#[cfg(windows)]
#[allow(unsafe_code)] // `alacritty_terminal::tty::EventedReadWrite::register` is an unsafe trait method
fn register_pty(
    pty: &mut tty::Pty,
    poller: &Arc<Poller>,
    interest: PollEvent,
    mode: PollMode,
) -> std::io::Result<()> {
    // SAFETY: `pty` lives for the entire duration of `run_pty_loop` and `pty.deregister(poller)`
    // runs before `pty` or `poller` is dropped, matching `alacritty_terminal::event_loop`.
    unsafe { pty.register(poller, interest, mode) }
}

#[cfg(windows)]
fn run_pty_loop(
    mut pty: tty::Pty,
    term: &Arc<FairMutex<Term<EventProxy>>>,
    proxy: &EventProxy,
    msg_rx: &Receiver<PtyMsg>,
    poller: &Arc<Poller>,
    tap: &TapSlot,
) {
    let mut parser = Processor::<StdSyncHandler>::new();
    let mut buf = vec![0u8; PTY_READ_BUF_BYTES];
    let mut write_queue: VecDeque<PendingWrite> = VecDeque::new();
    let mut interest = PollEvent::readable(0);
    let poll_mode = PollMode::Level;

    if register_pty(&mut pty, poller, interest, poll_mode).is_err() {
        term.lock().exit();
        proxy.send_event(Event::Wakeup);
        return;
    }

    let mut events = PollEvents::new();

    'io: loop {
        events.clear();
        if let Err(err) = poller.wait(&mut events, None) {
            if err.kind() == ErrorKind::Interrupted {
                continue;
            }
            break 'io;
        }

        if !drain_messages(msg_rx, &mut pty, &mut write_queue) {
            break 'io;
        }

        if !write_queue.is_empty() && !flush_writes(&mut pty, &mut write_queue) {
            break 'io;
        }

        let mut exited = false;
        let mut saw_readable = false;
        for event in events.iter() {
            match event.key {
                tty::PTY_CHILD_EVENT_TOKEN => {
                    if matches!(pty.next_child_event(), Some(ChildEvent::Exited(_))) {
                        exited = true;
                    }
                }
                tty::PTY_READ_WRITE_TOKEN => {
                    if event.readable {
                        saw_readable = true;
                    }
                    if event.writable
                        && !write_queue.is_empty()
                        && !flush_writes(&mut pty, &mut write_queue)
                    {
                        break 'io;
                    }
                }
                _ => {}
            }
        }

        if saw_readable || exited {
            match drain_pty_reads(&mut pty, &mut buf, term, &mut parser, tap) {
                Ok(processed) if processed > 0 => proxy.send_event(Event::Wakeup),
                Ok(_) => {}
                Err(_) => {
                    term.lock().exit();
                    proxy.send_event(Event::Wakeup);
                    break 'io;
                }
            }
        }

        if exited {
            term.lock().exit();
            proxy.send_event(Event::Wakeup);
            break 'io;
        }

        let needs_write = !write_queue.is_empty();
        if needs_write != interest.writable {
            interest.writable = needs_write;
            if pty.reregister(poller, interest, poll_mode).is_err() {
                break 'io;
            }
        }
    }

    let _ = pty.deregister(poller);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cwd_follows_the_shell_directory() {
        let dir = std::env::temp_dir().canonicalize().expect("temp dir exists");
        let size = GridSize { cols: 80, lines: 24, cell_width: 8, cell_height: 16 };
        let (session, _events) =
            Session::spawn(SpawnOptions::new(Some(dir.clone()), size, 100)).expect("shell starts");
        assert_eq!(session.cwd(), Some(dir));
    }

    #[test]
    fn scroll_state_follows_the_view_and_clamps_to_the_history() {
        let size = GridSize { cols: 80, lines: 24, cell_width: 8, cell_height: 16 };
        // Drawn before the shell starts, so the history is there without waiting for output.
        let text = (1..=300).fold(String::new(), |mut text, n| {
            text.push_str(&n.to_string());
            text.push_str("\r\n");
            text
        });
        let options = SpawnOptions { restore: Some(text), ..SpawnOptions::new(None, size, 1000) };
        let (session, _events) = Session::spawn(options).expect("shell starts");

        let bottom = session.scroll_state();
        assert_eq!((bottom.offset, bottom.screen), (0, 24));
        assert!(bottom.history >= 270, "history is {}", bottom.history);
        assert!(bottom.has_history() && !bottom.is_scrolled());

        session.scroll_to_offset(50);
        assert_eq!(session.scroll_state().offset, 50);
        session.scroll_to_offset(10);
        assert_eq!(session.scroll_state().offset, 10);
        session.scroll_to_offset(1_000_000);
        assert_eq!(session.scroll_state().offset, session.scroll_state().history);
        session.scroll_to_bottom();
        assert!(!session.scroll_state().is_scrolled());
    }

    #[test]
    fn output_tap_receives_live_pty_bytes_and_snapshots_compress() {
        let size = GridSize { cols: 80, lines: 24, cell_width: 8, cell_height: 16 };
        #[cfg(unix)]
        let shell = ShellCommand {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "echo mer-bridge-ok; sleep 0.2".into()],
        };
        #[cfg(windows)]
        let shell = ShellCommand {
            program: "powershell.exe".into(),
            args: vec![
                "-NoProfile".into(),
                "-Command".into(),
                "Start-Sleep -Milliseconds 150; Write-Output mer-bridge-ok; Start-Sleep -Milliseconds 250".into(),
            ],
        };
        let options = SpawnOptions { shell: Some(shell), ..SpawnOptions::new(None, size, 200) };
        let (session, _events) = Session::spawn(options).expect("shell starts");
        let (rx, needs_resync) = session.attach_output_tap();
        let mut seen = Vec::new();
        let timeout = if cfg!(windows) { 5 } else { 2 };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout);
        while std::time::Instant::now() < deadline {
            if let Ok(chunk) = rx.recv_timeout(std::time::Duration::from_millis(50)) {
                seen.extend_from_slice(&chunk);
                if String::from_utf8_lossy(&seen).contains("mer-bridge-ok") {
                    break;
                }
            }
        }
        assert!(
            String::from_utf8_lossy(&seen).contains("mer-bridge-ok"),
            "captured: {:?}",
            String::from_utf8_lossy(&seen)
        );
        assert!(!needs_resync.load(Ordering::Acquire));

        let compressed = session.snapshot_zstd(50).expect("compress");
        let restored = String::from_utf8(zstd::decode_all(compressed.as_slice()).unwrap()).unwrap();
        assert!(restored.contains("mer-bridge-ok"), "restored: {restored:?}");
        assert!(session.preview_lines(3).iter().any(|l| l.contains("mer-bridge-ok")));
        session.detach_output_tap();
    }

    #[test]
    fn full_tap_sets_resync_flag_without_blocking() {
        let slot = TapSlot::default();
        let (_rx, needs_resync) = slot.attach();
        for _ in 0..(OUTPUT_TAP_CAPACITY + 5) {
            slot.forward(b"burst");
        }
        assert!(needs_resync.load(Ordering::Acquire));
    }

    #[test]
    fn spawning_a_session_is_fast() {
        let size = GridSize { cols: 80, lines: 24, cell_width: 8, cell_height: 16 };
        let mut worst = std::time::Duration::ZERO;
        let runs = if cfg!(windows) { 5 } else { 20 };
        for _ in 0..runs {
            let started = std::time::Instant::now();
            #[cfg(windows)]
            let options = SpawnOptions {
                shell: Some(ShellCommand { program: "cmd.exe".into(), args: Vec::new() }),
                ..SpawnOptions::new(None, size, 100)
            };
            #[cfg(not(windows))]
            let options = SpawnOptions::new(None, size, 100);
            let (session, _events) = Session::spawn(options).expect("shell starts");
            worst = worst.max(started.elapsed());
            drop(session);
        }
        eprintln!("worst Session::spawn of {runs}: {worst:?}");
        // Opening a terminal must never freeze the UI thread noticeably.
        let limit = if cfg!(windows) {
            std::time::Duration::from_millis(2500)
        } else {
            std::time::Duration::from_millis(100)
        };
        assert!(worst < limit, "spawn took {worst:?}");
    }
}
