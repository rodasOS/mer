//! Git Changes inspector (`Staged` / `Worktree` / `Untracked`), lazy `Files` tree, commit box,
//! top-bar `±N` chip, and on-demand `.git/index` watcher.
//!
//! Nothing here polls: when the inspector is closed it holds no diff buffers and no filesystem
//! watches (`0.0 %` idle CPU). Status refreshes on shell prompts (`mer:ctx:`), focus changes,
//! explicit user actions, and (only while open) `notify` events on `.git/index` and `.git/HEAD`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use futures::StreamExt as _;
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, FocusHandle, FontWeight, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement,
    ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, Task,
    UniformListScrollHandle, div, prelude::FluentBuilder as _, px,
};
use mer_git::{
    DiffScope, FileDiff, FileKind, FilePreview, GitBadge, RepoStatus, StatusEntry, TextMatch,
    TreeEntry,
};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};

use super::context_menu::MenuTarget;
use super::{Focus, Prompt, PromptKind, WorkspaceView};
use crate::file_icons;
use crate::settings::AppSettings;
use crate::theme::with_alpha;
use crate::tooltip;

/// Which top tab is active in the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum SidebarTab {
    #[default]
    Spaces,
    Changes,
    Files,
}

/// Unified or Side-by-Side diff presentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum DiffMode {
    Unified,
    #[default]
    SideBySide,
}

/// Maximum on-disk image size rendered inline (10 MiB). Larger images offer `Open in app`.
const MAX_INLINE_IMAGE_BYTES: u64 = 10 * 1024 * 1024;
/// Maximum file matches shown in full-repo filename search.
const MAX_FILE_SEARCH_RESULTS: usize = 120;
/// Maximum content matches shown in full-repo text search.
const MAX_TEXT_SEARCH_RESULTS: usize = 200;

/// Search mode inside the `Files` panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum SearchMode {
    #[default]
    Files,
    Text,
}

#[derive(Clone, Copy)]
enum ChangesSection {
    Conflicts,
    Staged,
    Worktree,
}

/// Metadata for an inline native image preview.
pub(super) struct ImagePreviewState {
    pub(super) abs_path: PathBuf,
    pub(super) format_label: &'static str,
    pub(super) byte_len: u64,
    pub(super) too_large: bool,
    pub(super) zoom: f32,
}

/// Active diff or read-only file preview card. Only allocated while open.
pub(super) struct DiffViewState {
    pub(super) root: PathBuf,
    pub(super) path: String,
    /// `Some` for git diffs (`Staged`, `Worktree`, `Untracked`); `None` for read-only `Files` preview.
    pub(super) scope: Option<DiffScope>,
    pub(super) diff: Option<FileDiff>,
    pub(super) preview: Option<FilePreview>,
    pub(super) image: Option<ImagePreviewState>,
    /// 1-based line number to highlight when jumped to from full-repo text search.
    pub(super) highlight_line: Option<u32>,
    pub(super) mode: DiffMode,
    pub(super) expanded: bool,
    pub(super) full: bool,
    pub(super) scroll: UniformListScrollHandle,
    /// Horizontal pan offset (in pixels) for code lines while keeping line numbers fixed.
    pub(super) scroll_x: f32,
    pub(super) note: Option<String>,
}

/// Lightweight watcher on `.git/index` and `.git/HEAD` (2 watches, only while open).
struct IndexWatcher {
    git_dir: PathBuf,
    _watcher: RecommendedWatcher,
    _task: Task<()>,
}

/// State of the right/left inspector (`Changes`, `Files`, and the open `DiffViewState`).
#[allow(clippy::struct_excessive_bools)] // independent UI state flags
pub(super) struct InspectorState {
    pub(super) tab: SidebarTab,
    pub(super) cwd: Option<PathBuf>,
    pub(super) status: Option<RepoStatus>,
    pub(super) loading: bool,
    pub(super) commit_message: String,
    pub(super) commit_error: Option<String>,
    pub(super) committing: bool,
    pub(super) conflicts_collapsed: bool,
    pub(super) staged_collapsed: bool,
    pub(super) worktree_collapsed: bool,
    pub(super) show_hidden: bool,
    pub(super) files_filter_open: bool,
    pub(super) files_filter: String,
    pub(super) search_mode: SearchMode,
    pub(super) search_seq: u64,
    pub(super) search_loading: bool,
    pub(super) search_file_results: Vec<String>,
    pub(super) search_text_results: Vec<TextMatch>,
    pub(super) expanded_dirs: HashSet<String>,
    pub(super) dir_cache: HashMap<String, Vec<TreeEntry>>,
    pub(super) diff: Option<DiffViewState>,
    pub(super) commit_focus: FocusHandle,
    pub(super) diff_focus: FocusHandle,
    pub(super) files_filter_focus: FocusHandle,
    watcher: Option<IndexWatcher>,
}

impl InspectorState {
    pub(super) fn new(cx: &mut Context<WorkspaceView>) -> Self {
        Self {
            tab: SidebarTab::Spaces,
            cwd: None,
            status: None,
            loading: false,
            commit_message: String::new(),
            commit_error: None,
            committing: false,
            conflicts_collapsed: false,
            staged_collapsed: false,
            worktree_collapsed: false,
            show_hidden: false,
            files_filter_open: false,
            files_filter: String::new(),
            search_mode: SearchMode::Files,
            search_seq: 0,
            search_loading: false,
            search_file_results: Vec::new(),
            search_text_results: Vec::new(),
            expanded_dirs: HashSet::new(),
            dir_cache: HashMap::new(),
            diff: None,
            commit_focus: cx.focus_handle(),
            diff_focus: cx.focus_handle(),
            files_filter_focus: cx.focus_handle(),
            watcher: None,
        }
    }
}

fn image_format_label(path: &str) -> Option<&'static str> {
    let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("PNG"),
        "jpg" | "jpeg" => Some("JPG"),
        "webp" => Some("WEBP"),
        "gif" => Some("GIF"),
        "bmp" => Some("BMP"),
        "ico" => Some("ICO"),
        "svg" => Some("SVG"),
        _ => None,
    }
}

fn kind_color(palette: &crate::theme::Palette, kind: FileKind) -> Hsla {
    match kind {
        FileKind::Modified | FileKind::Renamed => palette.ansi[3], // yellow/amber
        FileKind::Added | FileKind::Copied => palette.ansi[2],     // green
        FileKind::Deleted | FileKind::Conflict => palette.ansi[1], // red
        FileKind::Untracked => palette.ansi[6],                    // cyan
    }
}

fn badge_color(palette: &crate::theme::Palette, badge: GitBadge) -> Hsla {
    match badge {
        GitBadge::Modified => palette.ansi[3],
        GitBadge::Added => palette.ansi[2],
        GitBadge::Deleted | GitBadge::Conflict => palette.ansi[1],
        GitBadge::Untracked => palette.ansi[6],
    }
}

fn split_filename(path: &str) -> (&str, Option<&str>) {
    match path.rsplit_once('/') {
        Some((dir, name)) => (name, Some(dir)),
        None => (path, None),
    }
}

impl WorkspaceView {
    pub(super) fn git_inspector_enabled(cx: &Context<Self>) -> bool {
        cx.global::<AppSettings>().config.terminal.git_inspector
    }

    pub(super) fn git_watch_enabled(cx: &Context<Self>) -> bool {
        cx.global::<AppSettings>().config.terminal.git_watch_index
    }

    /// Working directory of the currently focused pane, falling back to the workspace cwd.
    pub(super) fn active_pane_cwd(&self) -> Option<PathBuf> {
        let pane_id = self.model.focused_pane();
        self.model
            .pane(pane_id)
            .and_then(|pane| pane.context.cwd.clone().or_else(|| pane.cwd.clone()))
            .or_else(|| std::env::current_dir().ok())
    }

    /// Switches the sidebar tab and refreshes git/file data when entering `Changes` or `Files`.
    pub(super) fn set_sidebar_tab(&mut self, tab: SidebarTab, cx: &mut Context<Self>) {
        if !Self::git_inspector_enabled(cx) && tab != SidebarTab::Spaces {
            return;
        }
        self.inspector.tab = tab;
        if tab != SidebarTab::Spaces && self.sidebar_collapsed {
            self.sidebar_collapsed = false;
            self.persist_ui();
        }
        if tab == SidebarTab::Spaces {
            self.sync_git_watcher(cx);
        } else {
            self.refresh_inspector(true, cx);
        }
        cx.notify();
    }

    /// Toggles `tab`: if the sidebar is already showing it (and expanded), returns to `Spaces`;
    /// otherwise expands the sidebar and activates `tab`.
    pub(super) fn toggle_inspector_tab(&mut self, tab: SidebarTab, cx: &mut Context<Self>) {
        if !Self::git_inspector_enabled(cx) {
            return;
        }
        if !self.sidebar_collapsed && self.inspector.tab == tab {
            self.set_sidebar_tab(SidebarTab::Spaces, cx);
        } else {
            self.set_sidebar_tab(tab, cx);
        }
    }

    /// Refreshes repository status and active directory entries in the background.
    /// Does nothing when the feature is disabled, and skips heavy work when nothing needs it.
    pub(super) fn refresh_inspector(&mut self, force: bool, cx: &mut Context<Self>) {
        if !Self::git_inspector_enabled(cx) {
            self.inspector.status = None;
            self.inspector.watcher = None;
            return;
        }
        let Some(cwd) = self.active_pane_cwd() else {
            return;
        };
        let cwd_changed = self.inspector.cwd.as_ref() != Some(&cwd);
        if !force
            && !cwd_changed
            && self.inspector.tab == SidebarTab::Spaces
            && self.inspector.diff.is_none()
        {
            // Still update the top-bar `±N` chip when a prompt arrives (caller passes `force = true`).
            return;
        }
        self.inspector.cwd = Some(cwd.clone());
        if cwd_changed {
            self.inspector.dir_cache.clear();
            self.inspector.expanded_dirs.clear();
        }
        self.inspector.loading = true;

        let show_hidden = self.inspector.show_hidden;
        let expanded: Vec<String> = self.inspector.expanded_dirs.iter().cloned().collect();
        let need_files = self.inspector.tab == SidebarTab::Files;
        let open_diff = self
            .inspector
            .diff
            .as_ref()
            .and_then(|d| d.scope.map(|scope| (d.root.clone(), d.path.clone(), scope, d.full)));

        let task = cx.background_executor().spawn(async move {
            let status = mer_git::read_status(&cwd);
            let tree_root = status.as_ref().map_or(cwd.clone(), |s| s.root.clone());
            let mut dirs = HashMap::new();
            if need_files {
                dirs.insert(
                    String::new(),
                    mer_git::list_dir(&tree_root, "", show_hidden, status.as_ref()),
                );
                for rel in expanded {
                    dirs.insert(
                        rel.clone(),
                        mer_git::list_dir(&tree_root, &rel, show_hidden, status.as_ref()),
                    );
                }
            }
            let refreshed_diff = open_diff.and_then(|(diff_root, path, scope, full)| {
                let same_repo = status.as_ref().is_some_and(|s| s.root == diff_root);
                same_repo.then(|| mer_git::read_file_diff(&diff_root, &path, scope, full))
            });
            (cwd, status, dirs, refreshed_diff)
        });

        cx.spawn(async move |this, cx| {
            let (cwd, status, dirs, refreshed_diff) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.inspector.cwd.as_ref() != Some(&cwd) {
                    return;
                }
                this.inspector.loading = false;
                let new_root = status.as_ref().map(|s| s.root.clone());
                // Close an open git diff if the user moved into a different repository.
                if let Some(open) = this.inspector.diff.as_ref()
                    && open.scope.is_some()
                    && new_root.as_ref() != Some(&open.root)
                {
                    this.inspector.diff = None;
                }
                this.inspector.status = status;
                if !dirs.is_empty() {
                    this.inspector.dir_cache = dirs;
                }
                if let (Some(open), Some(new_diff)) = (this.inspector.diff.as_mut(), refreshed_diff)
                {
                    open.diff = Some(new_diff);
                }
                this.sync_git_watcher(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts or stops the `.git/index` + `.git/HEAD` watcher so it runs ONLY while the Changes
    /// panel or a git diff is open.
    pub(super) fn sync_git_watcher(&mut self, cx: &mut Context<Self>) {
        let should_watch = Self::git_inspector_enabled(cx)
            && Self::git_watch_enabled(cx)
            && (self.inspector.tab == SidebarTab::Changes
                || self.inspector.diff.as_ref().is_some_and(|d| d.scope.is_some()));
        let git_dir = if should_watch {
            self.inspector.status.as_ref().map(|s| s.git_dir.clone())
        } else {
            None
        };
        let Some(git_dir) = git_dir else {
            self.inspector.watcher = None;
            return;
        };
        if self.inspector.watcher.as_ref().is_some_and(|w| w.git_dir == git_dir) {
            return;
        }

        let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
        let Ok(mut watcher) = RecommendedWatcher::new(
            move |result: notify::Result<notify::Event>| {
                if let Ok(event) = result
                    && matches!(
                        event.kind,
                        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
                    )
                    && event.paths.iter().any(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| matches!(n, "index" | "HEAD"))
                    })
                {
                    let _ = tx.unbounded_send(());
                }
            },
            notify::Config::default(),
        ) else {
            self.inspector.watcher = None;
            return;
        };
        if watcher.watch(&git_dir, RecursiveMode::NonRecursive).is_err() {
            self.inspector.watcher = None;
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            while rx.next().await.is_some() {
                // Debounce bursts of index writes (e.g. rebase / checkout).
                cx.background_executor().timer(Duration::from_millis(300)).await;
                while rx.try_recv().is_ok() {}
                let Ok(()) = this.update(cx, |this, cx| {
                    this.refresh_inspector(true, cx);
                }) else {
                    break;
                };
            }
        });
        self.inspector.watcher = Some(IndexWatcher { git_dir, _watcher: watcher, _task: task });
    }

    /// Opens a git diff for `path` in `scope`.
    pub(super) fn open_file_diff(
        &mut self,
        path: String,
        scope: DiffScope,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.inspector.status.as_ref().map(|s| s.root.clone()) else {
            return;
        };
        let prev_mode = self.inspector.diff.as_ref().map_or(DiffMode::SideBySide, |d| d.mode);
        let prev_expanded = self.inspector.diff.as_ref().is_some_and(|d| d.expanded);
        self.inspector.diff = Some(DiffViewState {
            root: root.clone(),
            path: path.clone(),
            scope: Some(scope),
            diff: None,
            preview: None,
            image: None,
            highlight_line: None,
            mode: prev_mode,
            expanded: prev_expanded,
            full: false,
            scroll: UniformListScrollHandle::new(),
            scroll_x: 0.0,
            note: None,
        });
        self.want_focus = Some(Focus::Diff);
        self.sync_git_watcher(cx);
        cx.notify();

        let task = cx
            .background_executor()
            .spawn(async move { mer_git::read_file_diff(&root, &path, scope, false) });
        cx.spawn(async move |this, cx| {
            let diff = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(open) = this.inspector.diff.as_mut()
                    && open.path == diff.path
                    && open.scope == Some(diff.scope)
                {
                    open.diff = Some(diff);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Reloads the currently open diff without the default 2 MiB / 10k-line truncation cap.
    pub(super) fn load_full_diff(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.inspector.diff.as_mut() else {
            return;
        };
        let Some(scope) = open.scope else {
            return;
        };
        open.full = true;
        let root = open.root.clone();
        let path = open.path.clone();
        let task = cx
            .background_executor()
            .spawn(async move { mer_git::read_file_diff(&root, &path, scope, true) });
        cx.spawn(async move |this, cx| {
            let diff = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(open) = this.inspector.diff.as_mut()
                    && open.path == diff.path
                    && open.scope == Some(diff.scope)
                {
                    open.diff = Some(diff);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Opens a read-only preview of a file clicked in the `Files` explorer.
    pub(super) fn open_file_preview(&mut self, rel_path: String, cx: &mut Context<Self>) {
        self.open_file_preview_at(rel_path, None, cx);
    }

    /// Opens a read-only preview of a file (or native image preview), optionally jumping to a
    /// 1-based line number.
    pub(super) fn open_file_preview_at(
        &mut self,
        rel_path: String,
        target_line: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.inspector_root() else {
            return;
        };
        let prev_expanded = self.inspector.diff.as_ref().is_some_and(|d| d.expanded);
        self.inspector.diff = Some(DiffViewState {
            root: root.clone(),
            path: rel_path.clone(),
            scope: None,
            diff: None,
            preview: None,
            image: None,
            highlight_line: target_line,
            mode: DiffMode::Unified,
            expanded: prev_expanded,
            full: false,
            scroll: UniformListScrollHandle::new(),
            scroll_x: 0.0,
            note: None,
        });
        self.want_focus = Some(Focus::Diff);
        cx.notify();

        let path_for_check = rel_path.clone();
        if let Some(format_label) = image_format_label(&rel_path) {
            let abs_path = root.join(&rel_path);
            let task = cx.background_executor().spawn(async move {
                let byte_len = std::fs::metadata(&abs_path).map_or(0, |m| m.len());
                ImagePreviewState {
                    abs_path,
                    format_label,
                    byte_len,
                    too_large: byte_len > MAX_INLINE_IMAGE_BYTES,
                    zoom: 1.0,
                }
            });
            cx.spawn(async move |this, cx| {
                let image = task.await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(open) = this.inspector.diff.as_mut()
                        && open.scope.is_none()
                        && open.path == path_for_check
                    {
                        open.image = Some(image);
                        cx.notify();
                    }
                });
            })
            .detach();
            return;
        }

        let task = cx.background_executor().spawn(async move {
            mer_git::read_file_preview(&root, &rel_path, mer_git::tree::MAX_PREVIEW_BYTES)
        });
        cx.spawn(async move |this, cx| {
            let preview = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(open) = this.inspector.diff.as_mut()
                    && open.scope.is_none()
                    && open.path == path_for_check
                {
                    open.preview = Some(preview);
                    if let Some(line) = target_line {
                        open.scroll.scroll_to_item(
                            line.saturating_sub(1) as usize,
                            ScrollStrategy::Center,
                        );
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Closes the diff/preview card, releases its buffers, and restores focus to the terminal.
    pub(super) fn close_diff(&mut self, cx: &mut Context<Self>) {
        if self.inspector.diff.take().is_some() {
            self.want_focus = Some(Focus::Terminal);
            self.sync_git_watcher(cx);
            cx.notify();
        }
    }

    /// Toggles between split (Terminal + Diff) and expanded full-width Diff.
    pub(super) fn toggle_diff_expand(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = self.inspector.diff.as_mut() {
            open.expanded = !open.expanded;
            cx.notify();
        }
    }

    /// Toggles a directory node in the lazy `Files` tree, reading its children on demand.
    fn toggle_tree_dir(&mut self, rel_dir: String, cx: &mut Context<Self>) {
        if self.inspector.expanded_dirs.remove(&rel_dir) {
            cx.notify();
            return;
        }
        self.inspector.expanded_dirs.insert(rel_dir.clone());
        let Some(root) = self
            .inspector
            .status
            .as_ref()
            .map(|s| s.root.clone())
            .or_else(|| self.inspector.cwd.clone())
            .or_else(|| self.active_pane_cwd())
        else {
            cx.notify();
            return;
        };
        let show_hidden = self.inspector.show_hidden;
        let status = self.inspector.status.clone();
        let dir_key = rel_dir.clone();
        let task = cx
            .background_executor()
            .spawn(async move { mer_git::list_dir(&root, &rel_dir, show_hidden, status.as_ref()) });
        cx.spawn(async move |this, cx| {
            let entries = task.await;
            let _ = this.update(cx, |this, cx| {
                this.inspector.dir_cache.insert(dir_key, entries);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Runs a git mutation off the UI thread and refreshes status + open diff on completion.
    fn run_git_op(
        &mut self,
        op: impl FnOnce(&Path) -> Result<(), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.inspector.status.as_ref().map(|s| s.root.clone()) else {
            return;
        };
        let task = cx.background_executor().spawn(async move { op(&root) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.inspector.commit_error = None;
                    if let Some(open) = this.inspector.diff.as_mut() {
                        open.note = None;
                    }
                    this.refresh_inspector(true, cx);
                }
                Err(error) => {
                    if let Some(open) = this.inspector.diff.as_mut() {
                        open.note = Some(error.clone());
                    }
                    this.inspector.commit_error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn stage_file_action(&mut self, path: String, cx: &mut Context<Self>) {
        self.run_git_op(move |root| mer_git::stage_file(root, &path), cx);
    }

    pub(super) fn stage_all_action(&mut self, cx: &mut Context<Self>) {
        self.run_git_op(mer_git::stage_all, cx);
    }

    pub(super) fn unstage_file_action(&mut self, path: String, cx: &mut Context<Self>) {
        self.run_git_op(move |root| mer_git::unstage_file(root, &path), cx);
    }

    pub(super) fn unstage_all_action(&mut self, cx: &mut Context<Self>) {
        self.run_git_op(mer_git::unstage_all, cx);
    }

    pub(super) fn request_discard_all(&mut self, count: usize, cx: &mut Context<Self>) {
        if count == 0 {
            return;
        }
        self.prompt = Some(Prompt {
            kind: PromptKind::ConfirmDiscardAll { count },
            query: String::new(),
            selected: 0,
        });
        self.want_focus = Some(Focus::Prompt);
        cx.notify();
    }

    pub(super) fn discard_all_confirmed(&mut self, cx: &mut Context<Self>) {
        self.run_git_op(mer_git::discard_all, cx);
    }

    pub(super) fn request_discard_file(
        &mut self,
        path: String,
        untracked: bool,
        cx: &mut Context<Self>,
    ) {
        self.prompt = Some(Prompt {
            kind: PromptKind::ConfirmDiscardFile { path, untracked },
            query: String::new(),
            selected: 0,
        });
        self.want_focus = Some(Focus::Prompt);
        cx.notify();
    }

    pub(super) fn discard_file_confirmed(
        &mut self,
        path: String,
        untracked: bool,
        cx: &mut Context<Self>,
    ) {
        self.run_git_op(move |root| mer_git::discard_file(root, &path, untracked), cx);
    }

    pub(super) fn stage_hunk_action(&mut self, hunk_index: usize, cx: &mut Context<Self>) {
        let Some(open) = self.inspector.diff.as_ref() else { return };
        let Some(patch) = open.diff.as_ref().and_then(|d| d.hunk_patch(hunk_index)) else { return };
        let reverse = open.scope == Some(DiffScope::Staged);
        self.run_git_op(move |root| mer_git::apply_hunk(root, &patch, true, reverse), cx);
    }

    pub(super) fn request_discard_hunk(&mut self, hunk_index: usize, cx: &mut Context<Self>) {
        let Some(open) = self.inspector.diff.as_ref() else { return };
        let Some(patch) = open.diff.as_ref().and_then(|d| d.hunk_patch(hunk_index)) else {
            return;
        };
        let file_path = open.path.clone();
        self.prompt = Some(Prompt {
            kind: PromptKind::ConfirmDiscardHunk { path: file_path, patch },
            query: String::new(),
            selected: 0,
        });
        self.want_focus = Some(Focus::Prompt);
        cx.notify();
    }

    pub(super) fn discard_hunk_confirmed(&mut self, patch: String, cx: &mut Context<Self>) {
        self.run_git_op(move |root| mer_git::apply_hunk(root, &patch, false, true), cx);
    }

    fn inspector_root(&self) -> Option<PathBuf> {
        self.inspector
            .status
            .as_ref()
            .map(|s| s.root.clone())
            .or_else(|| self.inspector.cwd.clone())
            .or_else(|| self.active_pane_cwd())
    }

    fn resolve_inspector_path(&self, rel_path: &str) -> Option<PathBuf> {
        Some(self.inspector_root()?.join(rel_path))
    }

    pub(super) fn open_in_default_app(&self, rel_path: &str) {
        let Some(abs) = self.resolve_inspector_path(rel_path) else { return };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            let _ = Command::new("explorer.exe")
                .arg(&abs)
                .creation_flags(0x0800_0000)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        #[cfg(not(windows))]
        {
            let _ = Command::new("xdg-open")
                .arg(&abs)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    }

    pub(super) fn open_containing_folder(&self, rel_path: &str) {
        let Some(abs) = self.resolve_inspector_path(rel_path) else { return };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            let mut arg = std::ffi::OsString::from("/select,");
            arg.push(&abs);
            let _ = Command::new("explorer.exe")
                .arg(arg)
                .creation_flags(0x0800_0000)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        #[cfg(not(windows))]
        {
            // On KDE Plasma, `dolphin --select` opens the folder and highlights the file.
            if Command::new("dolphin")
                .arg("--select")
                .arg(&abs)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .is_ok()
            {
                return;
            }
            let folder = abs.parent().unwrap_or(&abs);
            let _ = Command::new("xdg-open")
                .arg(folder)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    }

    pub(super) fn open_dir_in_tab(&mut self, rel_path: &str, cx: &mut Context<Self>) {
        let Some(abs) = self.resolve_inspector_path(rel_path) else { return };
        self.model.add_tab(Some(abs));
        self.sync(cx);
        self.focus_active(cx);
        self.persist(cx);
        cx.notify();
    }

    pub(super) fn copy_inspector_path(
        &self,
        rel_path: &str,
        absolute: bool,
        cx: &mut Context<Self>,
    ) {
        let text = if absolute {
            let Some(abs) = self.resolve_inspector_path(rel_path) else { return };
            abs.to_string_lossy().into_owned()
        } else {
            rel_path.to_owned()
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    pub(super) fn request_delete_path(
        &mut self,
        rel_path: String,
        is_dir: bool,
        cx: &mut Context<Self>,
    ) {
        self.prompt = Some(Prompt {
            kind: PromptKind::ConfirmDeletePath { rel_path, is_dir },
            query: String::new(),
            selected: 0,
        });
        self.want_focus = Some(Focus::Prompt);
        cx.notify();
    }

    pub(super) fn delete_path_confirmed(
        &mut self,
        rel_path: String,
        is_dir: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(abs) = self.resolve_inspector_path(&rel_path) else { return };
        let deleted_rel = rel_path;
        let task = cx.background_executor().spawn(async move {
            if is_dir { std::fs::remove_dir_all(&abs) } else { std::fs::remove_file(&abs) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if result.is_ok() {
                    if this.inspector.diff.as_ref().is_some_and(|open| {
                        open.path == deleted_rel
                            || (is_dir && open.path.starts_with(&format!("{deleted_rel}/")))
                    }) {
                        this.inspector.diff = None;
                    }
                    if is_dir {
                        let prefix = format!("{deleted_rel}/");
                        this.inspector
                            .expanded_dirs
                            .retain(|d| d != &deleted_rel && !d.starts_with(&prefix));
                    }
                    this.inspector.dir_cache.clear();
                    this.refresh_inspector(true, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_inspector_search(&mut self) {
        self.inspector.search_seq = self.inspector.search_seq.wrapping_add(1);
        self.inspector.search_loading = false;
        self.inspector.search_file_results.clear();
        self.inspector.search_text_results.clear();
    }

    /// Runs a debounced full-repository file or text search off the UI thread.
    fn schedule_inspector_search(&mut self, cx: &mut Context<Self>) {
        let query = self.inspector.files_filter.trim().to_owned();
        if query.is_empty() {
            self.clear_inspector_search();
            cx.notify();
            return;
        }
        let Some(root) = self.inspector_root() else {
            return;
        };
        self.inspector.search_seq = self.inspector.search_seq.wrapping_add(1);
        let seq = self.inspector.search_seq;
        let mode = self.inspector.search_mode;
        let show_hidden = self.inspector.show_hidden;
        self.inspector.search_loading = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            // Brief debounce so fast typing only runs one ripgrep pass.
            cx.background_executor().timer(Duration::from_millis(90)).await;
            let still_current =
                this.read_with(cx, |this, _| this.inspector.search_seq == seq).unwrap_or(false);
            if !still_current {
                return;
            }
            match mode {
                SearchMode::Files => {
                    let task = cx.background_executor().spawn(async move {
                        mer_git::search_files(&root, &query, show_hidden, MAX_FILE_SEARCH_RESULTS)
                    });
                    let results = task.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.inspector.search_seq == seq {
                            this.inspector.search_loading = false;
                            this.inspector.search_file_results = results;
                            this.inspector.search_text_results.clear();
                            cx.notify();
                        }
                    });
                }
                SearchMode::Text => {
                    let task = cx.background_executor().spawn(async move {
                        mer_git::search_text(&root, &query, show_hidden, MAX_TEXT_SEARCH_RESULTS)
                    });
                    let results = task.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.inspector.search_seq == seq {
                            this.inspector.search_loading = false;
                            this.inspector.search_text_results = results;
                            this.inspector.search_file_results.clear();
                            cx.notify();
                        }
                    });
                }
            }
        })
        .detach();
    }

    fn on_files_filter_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        match key {
            "escape" => {
                self.inspector.files_filter.clear();
                self.inspector.files_filter_open = false;
                self.clear_inspector_search();
                self.want_focus = Some(Focus::Terminal);
                cx.notify();
            }
            "backspace" => {
                self.inspector.files_filter.pop();
                self.schedule_inspector_search(cx);
            }
            _ => {
                if !mods.control
                    && !mods.alt
                    && !mods.platform
                    && let Some(text) = &event.keystroke.key_char
                    && !text.chars().any(char::is_control)
                {
                    self.inspector.files_filter.push_str(text);
                    self.schedule_inspector_search(cx);
                }
            }
        }
        cx.stop_propagation();
    }

    pub(super) fn submit_commit(&mut self, cx: &mut Context<Self>) {
        if self.inspector.committing {
            return;
        }
        let message = self.inspector.commit_message.trim().to_owned();
        if message.is_empty() {
            return;
        }
        let Some(root) = self.inspector.status.as_ref().map(|s| s.root.clone()) else {
            return;
        };
        if self.inspector.status.as_ref().is_none_or(|s| s.staged.is_empty()) {
            self.inspector.commit_error =
                Some("Stage at least one file before committing".to_owned());
            cx.notify();
            return;
        }
        self.inspector.committing = true;
        self.inspector.commit_error = None;
        cx.notify();

        let task = cx.background_executor().spawn(async move { mer_git::commit(&root, &message) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.inspector.committing = false;
                match result {
                    Ok(_) => {
                        this.inspector.commit_message.clear();
                        this.inspector.commit_error = None;
                        this.refresh_inspector(true, cx);
                    }
                    Err(error) => {
                        this.inspector.commit_error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn on_commit_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        match key {
            "enter" => {
                self.submit_commit(cx);
            }
            "escape" => {
                self.want_focus = Some(Focus::Terminal);
                cx.notify();
            }
            "backspace" if mods.control => {
                let trimmed_len = self.inspector.commit_message.trim_end().len();
                self.inspector.commit_message.truncate(trimmed_len);
                if let Some(pos) = self.inspector.commit_message.rfind(char::is_whitespace) {
                    self.inspector.commit_message.truncate(pos + 1);
                } else {
                    self.inspector.commit_message.clear();
                }
                cx.notify();
            }
            "backspace" => {
                self.inspector.commit_message.pop();
                cx.notify();
            }
            "u" if mods.control => {
                self.inspector.commit_message.clear();
                cx.notify();
            }
            "v" if mods.control => {
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                {
                    let clean: String = text
                        .chars()
                        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
                        .filter(|c| !c.is_control())
                        .collect();
                    self.inspector.commit_message.push_str(&clean);
                    cx.notify();
                }
            }
            _ => {
                if !mods.control
                    && !mods.alt
                    && !mods.platform
                    && let Some(text) = &event.keystroke.key_char
                    && !text.chars().any(char::is_control)
                {
                    self.inspector.commit_message.push_str(text);
                    cx.notify();
                }
            }
        }
        cx.stop_propagation();
    }

    /// Top-bar `±N` badge next to the git branch chip.
    pub(super) fn render_top_changes_chip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !Self::git_inspector_enabled(cx) {
            return None;
        }
        let status = self.inspector.status.as_ref()?;
        let count = status.total_changes();
        let active = !self.sidebar_collapsed && self.inspector.tab == SidebarTab::Changes;
        let palette = &self.palette;
        let chrome = &palette.chrome;
        let (text, dim, hover, card_border) =
            (chrome.text, chrome.text_dim, palette.hover(), palette.card_border());
        let accent = palette.ansi[3];
        let bg = if active { with_alpha(accent, 0.16) } else { with_alpha(chrome.surface, 0.35) };
        let border = if active { with_alpha(accent, 0.55) } else { card_border };
        let fg = if count > 0 { accent } else { dim };

        Some(
            div()
                .id("top-changes-chip")
                .flex()
                .flex_row()
                .items_center()
                .gap(self.ui_px(4.0))
                .h(self.ui_px(24.0))
                .px(self.ui_px(8.0))
                .rounded_full()
                .border_1()
                .border_color(border)
                .bg(bg)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .cursor_pointer()
                .hover(move |pill| pill.bg(hover).text_color(text))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    this.toggle_inspector_tab(SidebarTab::Changes, cx);
                }))
                .child(SharedString::from(format!("±{count}")))
                .into_any_element(),
        )
    }

    /// Segmented tabs (`Spaces | Changes | Files`) rendered at the top of the sidebar.
    pub(super) fn render_sidebar_tabs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !Self::git_inspector_enabled(cx) {
            return None;
        }
        let palette = &self.palette;
        let chrome = &palette.chrome;
        let (text, dim, hover, card_border) =
            (chrome.text, chrome.text_dim, palette.hover(), palette.card_border());
        let active_bg = with_alpha(chrome.surface, 0.9);
        let active_tab = self.inspector.tab;
        let changes_count = self.inspector.status.as_ref().map_or(0, RepoStatus::total_changes);
        let changes_label = if changes_count > 0 {
            format!("Changes {changes_count}")
        } else {
            "Changes".to_owned()
        };

        let tab_btn = |id: &'static str, label: String, tab: SidebarTab, cx: &mut Context<Self>| {
            let is_active = active_tab == tab;
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .justify_center()
                .h(self.ui_px(26.0))
                .px_1()
                .rounded_lg()
                .text_xs()
                .font_weight(if is_active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                .text_color(if is_active { text } else { dim })
                .when(is_active, |el| el.bg(active_bg))
                .cursor_pointer()
                .hover(move |el| el.bg(hover).text_color(text))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.set_sidebar_tab(tab, cx);
                }))
                .child(div().overflow_hidden().whitespace_nowrap().child(label))
        };

        Some(
            div()
                .px(self.ui_px(10.0))
                .pt(self.ui_px(10.0))
                .pb(self.ui_px(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_1()
                        .p(px(2.0))
                        .rounded_lg()
                        .border_1()
                        .border_color(card_border)
                        .bg(palette.frame())
                        .child(tab_btn(
                            "sidebar-tab-spaces",
                            "Spaces".to_owned(),
                            SidebarTab::Spaces,
                            cx,
                        ))
                        .child(tab_btn(
                            "sidebar-tab-changes",
                            changes_label,
                            SidebarTab::Changes,
                            cx,
                        ))
                        .child(tab_btn(
                            "sidebar-tab-files",
                            "Files".to_owned(),
                            SidebarTab::Files,
                            cx,
                        )),
                )
                .into_any_element(),
        )
    }

    /// Renders the `Changes` tab inside the sidebar (`Commit`, `STAGED`, `WORKTREE`).
    #[allow(clippy::too_many_lines)] // GPUI builder chain
    pub(super) fn render_changes_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let chrome = &palette.chrome;
        let (text, dim, hover, card_border) =
            (chrome.text, chrome.text_dim, palette.hover(), palette.card_border());

        let Some(status) = self.inspector.status.as_ref() else {
            return div()
                .flex_1()
                .min_h_0()
                .px(self.ui_px(12.0))
                .py(self.ui_px(16.0))
                .text_xs()
                .text_color(dim)
                .child(if self.inspector.loading {
                    "Reading git status…"
                } else {
                    "Not inside a git repository."
                })
                .into_any_element();
        };

        let conflicts_count = status.conflicts.len();
        let staged_count = status.staged.len();
        let worktree_count = status.unstaged.len() + status.untracked.len();
        let can_commit = staged_count > 0
            && !self.inspector.commit_message.trim().is_empty()
            && !self.inspector.committing;
        let commit_text = if self.inspector.commit_message.is_empty() {
            "Commit message…".to_owned()
        } else {
            self.inspector.commit_message.clone()
        };
        let commit_is_placeholder = self.inspector.commit_message.is_empty();

        let commit_box = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px(self.ui_px(10.0))
            .py(self.ui_px(6.0))
            .child(
                div()
                    .id("commit-input")
                    .track_focus(&self.inspector.commit_focus)
                    .flex_1()
                    .min_w_0()
                    .h(self.ui_px(28.0))
                    .px_2()
                    .flex()
                    .items_center()
                    .rounded_lg()
                    .border_1()
                    .border_color(card_border)
                    .bg(palette.frame())
                    .text_xs()
                    .text_color(if commit_is_placeholder { dim } else { text })
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                        this.on_commit_key(event, cx);
                    }))
                    .child(commit_text),
            )
            .child(
                div()
                    .id("commit-submit")
                    .h(self.ui_px(28.0))
                    .px_2()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .border_1()
                    .border_color(if can_commit {
                        with_alpha(chrome.accent, 0.6)
                    } else {
                        card_border
                    })
                    .bg(if can_commit { with_alpha(chrome.accent, 0.2) } else { palette.frame() })
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if can_commit { text } else { dim })
                    .when(can_commit, |btn| btn.cursor_pointer().hover(move |b| b.bg(hover)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.submit_commit(cx);
                    }))
                    .child(if self.inspector.committing { "…" } else { "Commit" }),
            )
            .child(
                div()
                    .id("changes-refresh")
                    .size(self.ui_px(28.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .border_1()
                    .border_color(card_border)
                    .bg(palette.frame())
                    .text_xs()
                    .text_color(dim)
                    .cursor_pointer()
                    .hover(move |b| b.bg(hover).text_color(text))
                    .tooltip(tooltip::tip(palette, "Refresh git status", []))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.refresh_inspector(true, cx);
                    }))
                    .child("↻"),
            );

        let error_banner = self.inspector.commit_error.as_ref().map(|err| {
            div()
                .mx(self.ui_px(10.0))
                .mb_1()
                .px_2()
                .py_1()
                .rounded_lg()
                .bg(with_alpha(palette.ansi[1], 0.14))
                .text_xs()
                .text_color(palette.ansi[1])
                .child(err.clone())
        });

        let header_action_btn = |id: &'static str, glyph: &'static str, label: &'static str| {
            div()
                .id(id)
                .size(self.ui_px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .text_xs()
                .text_color(dim)
                .cursor_pointer()
                .hover(move |b| b.bg(hover).text_color(text))
                .tooltip(tooltip::tip(palette, label, []))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(glyph)
        };

        let section_header = |id: &'static str,
                              title: &'static str,
                              title_color: Hsla,
                              count: usize,
                              collapsed: bool,
                              actions: Vec<AnyElement>,
                              section: ChangesSection,
                              cx: &mut Context<Self>| {
            div()
                .id(id)
                .mx(self.ui_px(6.0))
                .mt(self.ui_px(4.0))
                .px(self.ui_px(6.0))
                .py(self.ui_px(4.0))
                .rounded_lg()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_1()
                .cursor_pointer()
                .hover(move |row| row.bg(hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    match section {
                        ChangesSection::Conflicts => {
                            this.inspector.conflicts_collapsed =
                                !this.inspector.conflicts_collapsed;
                        }
                        ChangesSection::Staged => {
                            this.inspector.staged_collapsed = !this.inspector.staged_collapsed;
                        }
                        ChangesSection::Worktree => {
                            this.inspector.worktree_collapsed = !this.inspector.worktree_collapsed;
                        }
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(self.ui_px(4.0))
                        .child(file_icons::render_chevron(!collapsed, self.ui_px(11.0), dim))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(title_color)
                                .child(title),
                        ),
                )
                .child(
                    div().flex().flex_row().items_center().gap(px(2.0)).children(actions).child(
                        div()
                            .ml(self.ui_px(2.0))
                            .px(self.ui_px(6.0))
                            .rounded_full()
                            .bg(with_alpha(chrome.surface, 0.7))
                            .text_xs()
                            .text_color(dim)
                            .child(count.to_string()),
                    ),
                )
        };

        let conflicts_collapsed = self.inspector.conflicts_collapsed;
        let staged_collapsed = self.inspector.staged_collapsed;
        let worktree_collapsed = self.inspector.worktree_collapsed;

        let conflict_rows: Vec<AnyElement> = if conflicts_collapsed {
            Vec::new()
        } else {
            status
                .conflicts
                .iter()
                .enumerate()
                .map(|(idx, entry)| {
                    self.render_change_row(idx + 20_000, entry, DiffScope::Worktree, cx)
                })
                .collect()
        };

        let staged_rows: Vec<AnyElement> = if staged_collapsed {
            Vec::new()
        } else {
            status
                .staged
                .iter()
                .enumerate()
                .map(|(idx, entry)| self.render_change_row(idx, entry, DiffScope::Staged, cx))
                .collect()
        };

        let worktree_rows: Vec<AnyElement> = if worktree_collapsed {
            Vec::new()
        } else {
            status
                .unstaged
                .iter()
                .map(|e| (e, DiffScope::Worktree))
                .chain(status.untracked.iter().map(|e| (e, DiffScope::Untracked)))
                .enumerate()
                .map(|(idx, (entry, scope))| self.render_change_row(idx + 10_000, entry, scope, cx))
                .collect()
        };

        let staged_actions = vec![
            header_action_btn("changes-unstage-all", "−", "Unstage all changes")
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    this.unstage_all_action(cx);
                }))
                .into_any_element(),
        ];

        let worktree_actions = vec![
            header_action_btn("changes-stage-all", "+", "Stage all changes")
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    this.stage_all_action(cx);
                }))
                .into_any_element(),
            header_action_btn("changes-discard-all", "↺", "Discard all changes")
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.request_discard_all(worktree_count, cx);
                }))
                .into_any_element(),
        ];

        let empty_note =
            (conflicts_count == 0 && staged_count == 0 && worktree_count == 0).then(|| {
                div()
                    .px(self.ui_px(12.0))
                    .py(self.ui_px(12.0))
                    .text_xs()
                    .text_color(dim)
                    .child("Working tree clean.")
            });

        let conflicts_hdr = (conflicts_count > 0).then(|| {
            section_header(
                "changes-section-conflicts",
                "CONFLICTS",
                palette.ansi[1],
                conflicts_count,
                conflicts_collapsed,
                Vec::new(),
                ChangesSection::Conflicts,
                cx,
            )
        });
        let staged_hdr = (staged_count > 0).then(|| {
            section_header(
                "changes-section-staged",
                "STAGED",
                dim,
                staged_count,
                staged_collapsed,
                staged_actions,
                ChangesSection::Staged,
                cx,
            )
        });
        let worktree_hdr = (worktree_count > 0).then(|| {
            section_header(
                "changes-section-worktree",
                "CHANGES",
                dim,
                worktree_count,
                worktree_collapsed,
                worktree_actions,
                ChangesSection::Worktree,
                cx,
            )
        });

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(commit_box)
            .children(error_banner)
            .child(
                div()
                    .id("changes-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_2()
                    .when_some(conflicts_hdr, |col, hdr| col.child(hdr).children(conflict_rows))
                    .when_some(staged_hdr, |col, hdr| col.child(hdr).children(staged_rows))
                    .when_some(worktree_hdr, |col, hdr| col.child(hdr).children(worktree_rows))
                    .children(empty_note),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_lines)] // row with click + inline stage/unstage/discard buttons
    fn render_change_row(
        &self,
        id_index: usize,
        entry: &StatusEntry,
        scope: DiffScope,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
        let chrome = &palette.chrome;
        let (text, dim, hover) = (chrome.text, chrome.text_dim, palette.hover());
        let selected = self
            .inspector
            .diff
            .as_ref()
            .is_some_and(|open| open.scope == Some(scope) && open.path == entry.path);
        let (name, dir) = split_filename(&entry.path);
        let badge_fg = kind_color(palette, entry.kind);
        let path_open = entry.path.clone();
        let path_menu = entry.path.clone();
        let path_act = entry.path.clone();
        let path_discard = entry.path.clone();
        let untracked = scope == DiffScope::Untracked;

        let action_btn = |id: (&'static str, usize), glyph: &'static str, tip: &'static str| {
            div()
                .id(id)
                .size(self.ui_px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .text_xs()
                .text_color(dim)
                .cursor_pointer()
                .hover(move |b| b.bg(hover).text_color(text))
                .tooltip(tooltip::tip(palette, tip, []))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(glyph)
        };

        let mut actions = div().flex().flex_row().items_center().gap(px(2.0)).flex_none();
        if scope == DiffScope::Staged {
            actions =
                actions.child(action_btn(("unstage", id_index), "−", "Unstage file").on_click(
                    cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.unstage_file_action(path_act.clone(), cx);
                    }),
                ));
        } else {
            let discard_tip = if untracked { "Delete untracked file" } else { "Discard changes" };
            actions = actions
                .child(action_btn(("stage", id_index), "+", "Stage file").on_click(cx.listener(
                    move |this, _: &ClickEvent, _window, cx| {
                        this.stage_file_action(path_act.clone(), cx);
                    },
                )))
                .child(action_btn(("discard", id_index), "↺", discard_tip).on_click(cx.listener(
                    move |this, _: &ClickEvent, _window, cx| {
                        this.request_discard_file(path_discard.clone(), untracked, cx);
                    },
                )));
        }

        div()
            .id(("change-row", id_index))
            .mx(self.ui_px(8.0))
            .px(self.ui_px(8.0))
            .py(self.ui_px(5.0))
            .rounded_lg()
            .border_1()
            .border_color(if selected {
                with_alpha(chrome.accent, 0.55)
            } else {
                gpui::hsla(0.0, 0.0, 0.0, 0.0)
            })
            .when(selected, |r| r.bg(with_alpha(chrome.accent, 0.12)))
            .flex()
            .flex_row()
            .items_center()
            .gap(self.ui_px(6.0))
            .cursor_pointer()
            .hover(move |r| r.bg(hover))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    this.open_menu(
                        MenuTarget::File { rel_path: path_menu.clone(), is_dir: false },
                        event.position,
                        cx,
                    );
                }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                this.open_file_diff(path_open.clone(), scope, cx);
            }))
            .child(file_icons::render_file(&entry.path, self.ui_px(13.0), palette))
            .child(
                div()
                    .w(self.ui_px(12.0))
                    .flex_none()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(badge_fg)
                    .child(entry.kind.code()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_xs()
                            .text_color(text)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(name.to_owned()),
                    )
                    .children(dir.map(|d| {
                        div()
                            .text_size(self.ui_px(11.0))
                            .text_color(dim)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(d.to_owned())
                    })),
            )
            .child(actions)
            .into_any_element()
    }

    /// Renders the lazy `Files` explorer tab inside the sidebar (Zed Minimal layout).
    #[allow(clippy::too_many_lines)] // GPUI builder chain for header, filter bar, and tree
    pub(super) fn render_files_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let chrome = &palette.chrome;
        let (text, dim, hover, card_border) =
            (chrome.text, chrome.text_dim, palette.hover(), palette.card_border());
        let root_name = self
            .inspector
            .status
            .as_ref()
            .map(|s| s.root.as_path())
            .or(self.inspector.cwd.as_deref())
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("files")
            .to_owned();

        let has_query = !self.inspector.files_filter.trim().is_empty();
        let has_expanded = !self.inspector.expanded_dirs.is_empty();
        let tool_sz = self.ui_px(13.0);

        let tool_btn = |id: &'static str, active: bool, enabled: bool, icon: AnyElement| {
            div()
                .id(id)
                .size(self.ui_px(22.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .when(active, |b| b.bg(with_alpha(chrome.accent, 0.16)))
                .when(enabled, |b| b.cursor_pointer().hover(move |b| b.bg(hover)))
                .when(!enabled, |b| b.opacity(0.4))
                .child(icon)
        };

        let search_btn = tool_btn(
            "files-toggle-search",
            self.inspector.files_filter_open,
            true,
            file_icons::render_search(
                tool_sz,
                if self.inspector.files_filter_open { text } else { dim },
            ),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
            this.inspector.files_filter_open = !this.inspector.files_filter_open;
            if this.inspector.files_filter_open {
                this.want_focus = Some(Focus::FilesFilter);
            } else {
                this.inspector.files_filter.clear();
                this.clear_inspector_search();
                this.want_focus = Some(Focus::Terminal);
            }
            cx.notify();
        }));

        let collapse_btn = tool_btn(
            "files-collapse-all",
            false,
            has_expanded && !has_query,
            file_icons::render_collapse_all(tool_sz, dim),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
            if !this.inspector.expanded_dirs.is_empty() {
                this.inspector.expanded_dirs.clear();
                cx.notify();
            }
        }));

        let hidden_btn = tool_btn(
            "files-toggle-hidden",
            self.inspector.show_hidden,
            true,
            file_icons::render_eye(
                self.inspector.show_hidden,
                tool_sz,
                if self.inspector.show_hidden { text } else { dim },
            ),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
            this.inspector.show_hidden = !this.inspector.show_hidden;
            this.inspector.dir_cache.clear();
            this.refresh_inspector(true, cx);
            if !this.inspector.files_filter.trim().is_empty() {
                this.schedule_inspector_search(cx);
            }
        }));

        let search_mode = self.inspector.search_mode;
        let filter_bar = self.inspector.files_filter_open.then(|| {
            let empty = self.inspector.files_filter.is_empty();
            let placeholder = match search_mode {
                SearchMode::Files => "Search all files…",
                SearchMode::Text => "Search text in repo…",
            };
            let shown = if empty {
                placeholder.to_owned()
            } else {
                format!("{}▏", self.inspector.files_filter)
            };
            let active_bg = with_alpha(chrome.surface, 0.9);
            let mode_pill = |id: &'static str, label: &'static str, target: SearchMode| {
                let is_on = search_mode == target;
                div()
                    .id(id)
                    .flex_1()
                    .h(self.ui_px(20.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .text_size(self.ui_px(11.0))
                    .font_weight(if is_on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                    .text_color(if is_on { text } else { dim })
                    .when(is_on, |el| el.bg(active_bg))
                    .cursor_pointer()
                    .hover(move |el| el.bg(hover).text_color(text))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        if this.inspector.search_mode != target {
                            this.inspector.search_mode = target;
                            this.want_focus = Some(Focus::FilesFilter);
                            this.schedule_inspector_search(cx);
                        }
                    }))
                    .child(label)
            };
            div()
                .px(self.ui_px(10.0))
                .pt(self.ui_px(6.0))
                .pb(self.ui_px(6.0))
                .flex()
                .flex_col()
                .gap(self.ui_px(5.0))
                .border_b_1()
                .border_color(with_alpha(card_border, 0.6))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(2.0))
                        .p(px(2.0))
                        .rounded_lg()
                        .border_1()
                        .border_color(card_border)
                        .bg(palette.frame())
                        .child(mode_pill("search-mode-files", "Files", SearchMode::Files))
                        .child(mode_pill("search-mode-text", "Text", SearchMode::Text)),
                )
                .child(
                    div()
                        .id("files-filter-input")
                        .track_focus(&self.inspector.files_filter_focus)
                        .h(self.ui_px(26.0))
                        .px_2()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(self.ui_px(6.0))
                        .rounded_lg()
                        .border_1()
                        .border_color(with_alpha(chrome.accent, 0.55))
                        .bg(palette.frame())
                        .text_xs()
                        .text_color(if empty { dim } else { text })
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                            this.on_files_filter_key(event, cx);
                        }))
                        .child(file_icons::render_search(self.ui_px(12.0), dim))
                        .child(div().flex_1().min_w_0().overflow_hidden().child(shown)),
                )
        });

        let mut rows = Vec::new();
        let status_note = if has_query {
            if self.inspector.search_loading {
                Some("Searching…")
            } else {
                match search_mode {
                    SearchMode::Files => {
                        self.collect_file_search_rows(&mut rows, cx);
                        rows.is_empty().then_some("No matching files.")
                    }
                    SearchMode::Text => {
                        self.collect_text_search_rows(&mut rows, cx);
                        rows.is_empty().then_some("No matching lines.")
                    }
                }
            }
        } else {
            self.collect_tree_rows("", 0, &mut rows, cx);
            None
        };

        let empty_note = status_note.map(|msg| {
            div().px(self.ui_px(12.0)).py(self.ui_px(12.0)).text_xs().text_color(dim).child(msg)
        });

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(self.ui_px(12.0))
                    .py(self.ui_px(5.0))
                    .border_b_1()
                    .border_color(with_alpha(card_border, 0.6))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(dim)
                            .child(root_name),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(2.0))
                            .flex_none()
                            .child(search_btn)
                            .child(collapse_btn)
                            .child(hidden_btn),
                    ),
            )
            .children(filter_bar)
            .child(
                div()
                    .id("files-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pt(self.ui_px(4.0))
                    .pb_2()
                    .children(rows)
                    .children(empty_note),
            )
            .into_any_element()
    }

    fn collect_file_search_rows(&self, out: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let palette = &self.palette;
        let chrome = &palette.chrome;
        let (text, dim, hover) = (chrome.text, chrome.text_dim, palette.hover());
        let icon_sz = self.ui_px(14.0);

        for (idx, rel_path) in self.inspector.search_file_results.iter().enumerate() {
            let (name, dir) = split_filename(rel_path);
            let selected = self
                .inspector
                .diff
                .as_ref()
                .is_some_and(|open| open.scope.is_none() && open.path == *rel_path);
            let path_open = rel_path.clone();
            let path_menu = rel_path.clone();

            out.push(
                div()
                    .id(("search-file-row", idx))
                    .mx(self.ui_px(6.0))
                    .px(self.ui_px(8.0))
                    .py(self.ui_px(4.0))
                    .rounded_lg()
                    .when(selected, |r| r.bg(with_alpha(chrome.accent, 0.14)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(self.ui_px(6.0))
                    .cursor_pointer()
                    .hover(move |r| r.bg(hover))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            this.open_menu(
                                MenuTarget::File { rel_path: path_menu.clone(), is_dir: false },
                                event.position,
                                cx,
                            );
                        }),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.open_file_preview(path_open.clone(), cx);
                    }))
                    .child(file_icons::render_file(rel_path, icon_sz, palette))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(text)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(name.to_owned()),
                            )
                            .children(dir.map(|d| {
                                div()
                                    .text_size(self.ui_px(10.5))
                                    .text_color(dim)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(d.to_owned())
                            })),
                    )
                    .into_any_element(),
            );
        }
    }

    #[allow(clippy::too_many_lines)] // grouped file headers + highlighted line excerpts
    fn collect_text_search_rows(&self, out: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let palette = &self.palette;
        let chrome = &palette.chrome;
        let (text, dim, hover) = (chrome.text, chrome.text_dim, palette.hover());
        let icon_sz = self.ui_px(13.0);
        let hit_fill = with_alpha(palette.ansi[3], 0.24);
        let hit_text = palette.ansi[3];

        // Group contiguous matches by file path (ripgrep emits matches grouped per file).
        let matches = &self.inspector.search_text_results;
        let mut cursor = 0;
        let mut group_idx = 0usize;
        while cursor < matches.len() {
            let file_path = &matches[cursor].rel_path;
            let start = cursor;
            while cursor < matches.len() && matches[cursor].rel_path == *file_path {
                cursor += 1;
            }
            let group = &matches[start..cursor];
            let (name, dir) = split_filename(file_path);
            let path_menu = file_path.clone();

            out.push(
                div()
                    .id(("search-text-file", group_idx))
                    .mx(self.ui_px(6.0))
                    .mt(if group_idx == 0 { px(0.0) } else { self.ui_px(6.0) })
                    .px(self.ui_px(6.0))
                    .py(self.ui_px(3.0))
                    .rounded_md()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(self.ui_px(5.0))
                    .cursor_pointer()
                    .hover(move |r| r.bg(hover))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            this.open_menu(
                                MenuTarget::File { rel_path: path_menu.clone(), is_dir: false },
                                event.position,
                                cx,
                            );
                        }),
                    )
                    .child(file_icons::render_file(file_path, icon_sz, palette))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(self.ui_px(4.0))
                            .overflow_hidden()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(text)
                                    .whitespace_nowrap()
                                    .child(name.to_owned()),
                            )
                            .children(dir.map(|d| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(self.ui_px(10.5))
                                    .text_color(dim)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(d.to_owned())
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(self.ui_px(5.0))
                            .rounded_full()
                            .bg(with_alpha(chrome.surface, 0.7))
                            .text_size(self.ui_px(10.0))
                            .text_color(dim)
                            .child(group.len().to_string()),
                    )
                    .into_any_element(),
            );
            group_idx += 1;

            for (offset, hit) in group.iter().enumerate() {
                let row_id = start + offset;
                let path_open = hit.rel_path.clone();
                let line_no = hit.line_number;
                let excerpt = render_highlighted_excerpt(
                    &hit.line_text,
                    hit.match_range.as_ref(),
                    with_alpha(text, 0.82),
                    hit_text,
                    hit_fill,
                );
                out.push(
                    div()
                        .id(("search-text-hit", row_id))
                        .mx(self.ui_px(6.0))
                        .pl(self.ui_px(18.0))
                        .pr(self.ui_px(6.0))
                        .h(self.ui_px(22.0))
                        .rounded_md()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(self.ui_px(6.0))
                        .cursor_pointer()
                        .hover(move |r| r.bg(hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.open_file_preview_at(path_open.clone(), Some(line_no), cx);
                        }))
                        .child(
                            div()
                                .w(self.ui_px(28.0))
                                .flex_none()
                                .text_right()
                                .text_size(self.ui_px(10.5))
                                .text_color(dim)
                                .child(line_no.to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(self.ui_px(11.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(excerpt),
                        )
                        .into_any_element(),
                );
            }
        }
    }

    #[allow(clippy::too_many_lines)] // tree row with indent guides, icons, pills, and context menu
    fn collect_tree_rows(
        &self,
        rel_dir: &str,
        depth: usize,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let Some(entries) = self.inspector.dir_cache.get(rel_dir) else {
            return;
        };
        let palette = &self.palette;
        let chrome = &palette.chrome;
        let (text, dim, hover) = (chrome.text, chrome.text_dim, palette.hover());
        let guide_color = with_alpha(dim, 0.22);

        for entry in entries {
            let idx = out.len();
            let expanded = entry.is_dir && self.inspector.expanded_dirs.contains(&entry.rel_path);
            let selected = !entry.is_dir
                && self
                    .inspector
                    .diff
                    .as_ref()
                    .is_some_and(|open| open.scope.is_none() && open.path == entry.rel_path);
            let rel_path = entry.rel_path.clone();
            let rel_path_menu = entry.rel_path.clone();
            let is_dir = entry.is_dir;
            let muted = if is_dir {
                file_icons::is_muted_folder(&entry.name)
            } else {
                file_icons::is_muted_file(&entry.name)
            };
            let icon_sz = self.ui_px(14.0);
            let chev_sz = self.ui_px(11.0);
            let leading_chevron = if is_dir {
                file_icons::render_chevron(expanded, chev_sz, with_alpha(text, 0.5))
            } else {
                div().w(chev_sz).flex_none().into_any_element()
            };
            let leading_icon = if is_dir {
                file_icons::render_folder(&entry.name, expanded, icon_sz, palette)
            } else {
                file_icons::render_file(&entry.rel_path, icon_sz, palette)
            };

            let guides = (0..depth).map(|_| {
                div()
                    .w(self.ui_px(14.0))
                    .h_full()
                    .flex_none()
                    .flex()
                    .justify_center()
                    .child(div().w(px(1.0)).h_full().bg(guide_color))
            });

            let badge = entry.badge.map(|b| {
                let fg = badge_color(palette, b);
                div()
                    .flex_none()
                    .px(self.ui_px(5.0))
                    .py(px(1.0))
                    .rounded_md()
                    .bg(with_alpha(fg, 0.14))
                    .text_size(self.ui_px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(b.code())
            });

            out.push(
                div()
                    .id(("tree-row", idx))
                    .mx(self.ui_px(6.0))
                    .pl(self.ui_px(6.0))
                    .pr(self.ui_px(8.0))
                    .h(self.ui_px(24.0))
                    .rounded_lg()
                    .when(selected, |r| r.bg(with_alpha(chrome.accent, 0.14)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .cursor_pointer()
                    .hover(move |r| r.bg(hover))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            this.open_menu(
                                MenuTarget::File { rel_path: rel_path_menu.clone(), is_dir },
                                event.position,
                                cx,
                            );
                        }),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        if is_dir {
                            this.toggle_tree_dir(rel_path.clone(), cx);
                        } else {
                            this.open_file_preview(rel_path.clone(), cx);
                        }
                    }))
                    .children(guides)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(self.ui_px(5.0))
                            .child(leading_chevron)
                            .child(leading_icon)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .font_weight(if is_dir && !muted {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if muted {
                                        dim
                                    } else if is_dir {
                                        text
                                    } else {
                                        with_alpha(text, 0.88)
                                    })
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(entry.name.clone()),
                            ),
                    )
                    .children(badge)
                    .into_any_element(),
            );

            if expanded {
                self.collect_tree_rows(&entry.rel_path, depth + 1, out, cx);
            }
        }
    }
}

fn render_highlighted_excerpt(
    text: &str,
    range: Option<&std::ops::Range<usize>>,
    normal_fg: Hsla,
    hit_text: Hsla,
    hit_fill: Hsla,
) -> AnyElement {
    let Some(range) = range.filter(|r| {
        r.start < r.end
            && r.end <= text.len()
            && text.is_char_boundary(r.start)
            && text.is_char_boundary(r.end)
    }) else {
        return div().text_color(normal_fg).child(text.to_owned()).into_any_element();
    };
    let before = &text[..range.start];
    let matched = &text[range.start..range.end];
    let after = &text[range.end..];
    div()
        .flex()
        .flex_row()
        .whitespace_nowrap()
        .when(!before.is_empty(), |row| {
            row.child(div().text_color(normal_fg).child(before.to_owned()))
        })
        .child(
            div()
                .rounded_sm()
                .bg(hit_fill)
                .text_color(hit_text)
                .font_weight(FontWeight::SEMIBOLD)
                .child(matched.to_owned()),
        )
        .when(!after.is_empty(), |row| {
            row.child(div().text_color(normal_fg).child(after.to_owned()))
        })
        .into_any_element()
}
