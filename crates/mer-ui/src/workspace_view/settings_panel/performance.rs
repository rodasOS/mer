//! The Performance panel: the optional features that cost something, each with what it costs.
//!
//! Nothing in `mer` polls, so none of these costs CPU while idle. They are grouped here so the
//! price of each one is in plain sight and a lighter setup is one click away.

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div};
use mer_config::Config;

use super::{Ui, WorkspaceView};

/// Turns every optional feature of this panel on or off together.
fn set_optional(config: &mut Config, on: bool) {
    config.terminal.scrollbar = on;
    config.terminal.context_chips = on;
    config.terminal.node_version_hint = on;
}

/// All of them are `on`.
fn all_optional_are(config: &Config, on: bool) -> bool {
    let terminal = &config.terminal;
    [terminal.scrollbar, terminal.context_chips, terminal.node_version_hint]
        .into_iter()
        .all(|value| value == on)
}

impl WorkspaceView {
    pub(super) fn render_performance(
        &self,
        ui: Ui,
        config: &Config,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // The note is the first child of the card, before the first row.
        self.claim_row();
        // "Everything on" and "Lightweight"; neither is selected when the features are mixed.
        let selected = if all_optional_are(config, true) {
            Some(0)
        } else if all_optional_are(config, false) {
            Some(1)
        } else {
            None
        };
        let presets = self
            .choice(
                ui,
                "performance-preset",
                vec!["Everything on".to_owned(), "Lightweight".to_owned()],
                selected,
                |this, position, cx| {
                    this.update_config(cx, move |config| set_optional(config, position == 0));
                },
                cx,
            )
            .into_any_element();
        vec![
            div()
                .py_3()
                .text_xs()
                .text_color(ui.dim)
                .child(
                    "Nothing in mer polls, so none of this costs CPU while idle. Each feature \
                     says what it costs and what it needs.",
                )
                .into_any_element(),
            self.row(
                ui,
                "Preset",
                "Switch the optional features below on or off at once. Scrollback and the \
                 other settings are left as they are",
                presets,
            ),
            self.row(
                ui,
                "Scrollback",
                "Lines kept per terminal, for new terminals. Memory: grows with the number of \
                 lines each terminal has filled",
                self.stepper(
                    ui,
                    "scrollback",
                    config.terminal.scrollback.to_string(),
                    (
                        |c| c.terminal.scrollback = c.terminal.scrollback.saturating_sub(1000),
                        |c| c.terminal.scrollback = c.terminal.scrollback.saturating_add(1000),
                    ),
                    cx,
                ),
            ),
            self.row(
                ui,
                "Scrollbar",
                "A scrollbar on each terminal and a button to jump back to the bottom. Cost: a \
                 few extra elements per frame while there is history; nothing otherwise",
                self.toggle(
                    ui,
                    "scrollbar",
                    config.terminal.scrollbar,
                    |c| c.terminal.scrollbar = !c.terminal.scrollbar,
                    cx,
                ),
            ),
            self.row(
                ui,
                "Git and node chips",
                "The branch and node version under each terminal, with a list to switch them. \
                 Cost: one tiny read when a prompt arrives, in the background. Needs the zsh \
                 integration (Agents)",
                self.toggle(
                    ui,
                    "context-chips",
                    config.terminal.context_chips,
                    |c| c.terminal.context_chips = !c.terminal.context_chips,
                    cx,
                ),
            ),
            self.row(
                ui,
                "Node version the project asks for",
                "Colors the node chip and marks the version in the list when .nvmrc or \
                 .node-version says otherwise. Cost: a few small file reads, once per folder or \
                 branch, in the background; it never runs nvm or fnm. Needs the chips",
                self.toggle(
                    ui,
                    "node-version-hint",
                    config.terminal.node_version_hint,
                    |c| c.terminal.node_version_hint = !c.terminal.node_version_hint,
                    cx,
                ),
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_presets_flip_every_optional_feature_together() {
        let mut config = Config::default();
        assert!(all_optional_are(&config, true), "everything is on by default");
        set_optional(&mut config, false);
        assert!(all_optional_are(&config, false));
        assert!(!config.terminal.scrollbar && !config.terminal.context_chips);
        assert!(!config.terminal.node_version_hint);
        config.terminal.scrollbar = true;
        assert!(!all_optional_are(&config, true) && !all_optional_are(&config, false));
        set_optional(&mut config, true);
        assert!(all_optional_are(&config, true));
    }

    #[test]
    fn the_presets_leave_other_settings_alone() {
        let mut config = Config::default();
        config.terminal.scrollback = 777;
        config.spaces.auto_sleep_minutes = 15;
        set_optional(&mut config, false);
        assert_eq!(config.terminal.scrollback, 777);
        assert_eq!(config.spaces.auto_sleep_minutes, 15);
    }
}
