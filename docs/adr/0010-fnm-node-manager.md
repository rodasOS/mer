# 0010. fnm as a node version manager, chosen in Settings

Status: accepted. Extends [0008](0008-shell-context-chips.md).

## Context
The node chip, its picker and the `.nvmrc` hint only understood nvm. The maintainer moves to fnm,
and wants to pick either one in Settings, with fnm by default and no cost in performance.

## Decision
- A `NodeManager { Fnm (default), Nvm }` in `mer-agents` owns what differs between them: where the
  installed versions live (`$FNM_DIR/node-versions`, `$NVM_DIR/versions/node`), which part of the
  prompt report to use, the command typed on choosing (`fnm use`, `nvm use`) and the install hint.
- The prompt title carries both managers, so the shell script does not depend on the setting and
  switching takes effect at the next prompt: `mer:ctx:node=<v>;nvm=<dir>;fnm=<v>;fnmdir=<dir>;cwd=<folder>`.
  The `fnm` fields are optional when parsing, so shells opened with the older script still report.
- fnm's active version is `${FNM_MULTISHELL_PATH:A:h:t}`: `fnm env` makes that path a symlink to
  `<dir>/node-versions/<version>/installation`, and zsh's `:A` resolves it without a process. No
  `fnm current`, no `node -v`.
- `terminal.node_manager` (`"fnm" | "nvm"`) lives in `[terminal]`; the Settings row is in the Terminal
  panel, not in Performance, because it costs nothing and is not optional. `mer-config` now depends on
  `mer-agents` for the type (no cycle: `mer-agents` has no `mer-*` dependency).
- `PaneContext::set_node` forgets the cached `.nvmrc` lookup when the manager folder changes, since it
  was matched against another list of versions.
- `.nvmrc` and `.node-version` are read the same way for both.

## Consequences
- Per prompt: two more parameter expansions in zsh (one symlink resolution, no fork) and two more
  fields to parse. Disk reads are unchanged: once per `(folder, branch)` and when a picker opens, in
  the background.
- Default is fnm, so an nvm user sees no node chip until they choose nvm in Settings.
- volta and asdf are still not understood.
