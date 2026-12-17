# ADR 0012: Lightweight Git Inspector, Lazy Files Explorer, and Virtualized Diff Viewer

- Status: Accepted
- Date: 2026-12-15

## Context

Users working with coding agents and terminals inside `mer` frequently need to inspect staged vs
worktree changes, browse project folders, review diffs (unified or side-by-side), and stage,
unstage, discard, or commit changes without leaving the terminal or opening a full IDE.

`mer`'s non-negotiable constraints are `0.0 %` idle CPU (no polling), low RSS (~145–155 MiB
baseline), small release binary, `unsafe_code = "deny"`, no `-dev` system packages, and pure
headless-testable logic outside `mer-ui`.

## Decision

1. **New pure crate `mer-git` with zero external dependencies:**
   - Reads repository state off the UI thread via `git --no-optional-locks status --porcelain=v2 -z -unormal`
     and single-file `git --no-optional-locks diff --no-ext-diff -U3` (respecting user config,
     worktrees, and `core.fsmonitor` with 0 B dependency bloat).
   - Implements word-level intra-line emphasis, side-by-side alignment, and single-hunk patch
     generation (`git apply --cached --unidiff-zero`) in pure Rust.
   - Implements a stateless per-line lexical syntax highlighter (~12 languages) mapped directly to
     `Palette::ansi` in `mer-ui`, automatically adapting to every dark and light `mer` theme without
     `tree-sitter` or `.tmTheme` packs.
   - Implements a lazy directory lister (`std::fs::read_dir` on expand) with O(N changes) git badge
     rollup and bounded read-only file previews (512 KiB limit, binary detection).
2. **Ephemeral UI integration (`mer-ui`):**
   - Segmented sidebar tabs (`Spaces | Changes | Files`) and a top-bar `±N` chip next to the branch
     chip.
   - The Diff card renders as a sibling of `WorkspaceView::render_layout` using `gpui::uniform_list`
     virtualization, never mutating `mer_core::Layout` or SQLite persistence.
   - Responsive rules: auto-Unified below 680 px diff width, auto-Expanded below 860 px main width,
     plus manual expand (`⤢`) and clean close (`×` / `Esc`) that frees diff buffers and restores
     terminal focus.
   - Optional `notify` watcher on `.git/index` and `.git/HEAD` (2 watches, 300 ms debounce) active
     only while `Changes` or a git diff is open; controlled alongside the inspector in
     **Settings → Performance** (`terminal.git_inspector`, `terminal.git_watch_index`).

## Consequences

- Zero idle CPU and zero memory overhead while closed.
- Zero new third-party crates added to the dependency graph (`notify` was already in the workspace).
- Lexical highlighting is approximate compared to full AST parsers (`tree-sitter`), trading deep
  semantic coloring for ~30 KB code size, < 0.2 ms per 500 lines, and automatic theme harmony.
