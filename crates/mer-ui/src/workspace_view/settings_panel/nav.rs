//! Keyboard navigation of the settings panel, as plain state with no GPUI in it.
//!
//! The panel has two zones: the section bar and the controls of the active section. Focus walks
//! a ring: section bar, control 0, control 1, ..., last control, back to the section bar. The
//! view renders the controls, tells this struct how many there are (`set_controls`) and feeds it
//! keys; it answers with the `Command` to run. Nothing here knows what a control is.

/// Where the keyboard focus is inside the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Zone {
    #[default]
    Sections,
    Controls,
}

/// The keys the panel reacts to (`Esc` is handled by the caller).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Key {
    Left,
    Right,
    Up,
    Down,
    Tab,
    BackTab,
    Space,
    Enter,
}

impl Key {
    /// Maps a GPUI key name (`keystroke.key`) and the shift state.
    pub(super) fn from_name(name: &str, shift: bool) -> Option<Self> {
        Some(match name {
            "left" => Self::Left,
            "right" => Self::Right,
            "up" => Self::Up,
            "down" => Self::Down,
            "tab" if shift => Self::BackTab,
            "tab" => Self::Tab,
            "space" => Self::Space,
            "enter" => Self::Enter,
            _ => return None,
        })
    }
}

/// Which way an adjustable control is nudged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Adjust {
    Less,
    More,
}

/// What the view must do after a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Command {
    /// Only the focus moved (or nothing happened): redraw.
    Redraw,
    /// The section changed to this index.
    Section(usize),
    /// Space or Enter on control `n`.
    Activate(usize),
    /// Left or Right on control `n`.
    Adjust(usize, Adjust),
}

/// What a control receives from the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Input {
    Activate,
    Adjust(Adjust),
}

/// Whether a switch that is `on` must flip. Space and Enter flip it; Left turns it off and Right
/// turns it on, and neither does anything if it is already there.
pub(super) fn switch_flips(on: bool, input: Input) -> bool {
    match input {
        Input::Activate => true,
        Input::Adjust(Adjust::Less) => on,
        Input::Adjust(Adjust::More) => !on,
    }
}

/// The option a group of `len` choices moves to, or `None` to leave it as it is. Left and Right
/// stop at the ends (from no selection they go to the last or the first); Space and Enter pick
/// the next one and wrap, so a two-option group toggles.
pub(super) fn choice_after(selected: Option<usize>, len: usize, input: Input) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    match (input, selected) {
        (Input::Activate, Some(i)) => Some((i + 1) % len),
        (Input::Activate | Input::Adjust(Adjust::More), None) => Some(0),
        (Input::Adjust(Adjust::Less), None) => Some(last),
        (Input::Adjust(Adjust::More), Some(i)) => (i < last).then_some(i + 1),
        (Input::Adjust(Adjust::Less), Some(i)) => i.checked_sub(1),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PanelNav {
    zone: Zone,
    section: usize,
    sections: usize,
    control: usize,
    controls: usize,
    /// The ring is drawn only after a key was used, never after a click.
    visible: bool,
}

impl Default for PanelNav {
    fn default() -> Self {
        Self::new(1)
    }
}

impl PanelNav {
    pub(super) fn new(sections: usize) -> Self {
        Self {
            zone: Zone::Sections,
            section: 0,
            sections: sections.max(1),
            control: 0,
            controls: 0,
            visible: false,
        }
    }

    pub(super) fn section(&self) -> usize {
        self.section
    }

    /// How many controls the active section has, known after it is drawn. Keeps `control` valid.
    pub(super) fn set_controls(&mut self, count: usize) {
        self.controls = count;
        if count == 0 {
            self.control = 0;
            self.zone = Zone::Sections;
        } else {
            self.control = self.control.min(count - 1);
        }
    }

    /// Goes to a section (a click on the bar, or `mer ctl show settings:<name>`).
    pub(super) fn select_section(&mut self, index: usize) {
        self.section = index.min(self.sections - 1);
        self.control = 0;
        self.controls = 0;
        self.zone = Zone::Sections;
    }

    /// Next (`forward`) or previous section, wrapping. Does not move the focus zone.
    pub(super) fn cycle_section(&mut self, forward: bool) -> usize {
        let next = if forward {
            (self.section + 1) % self.sections
        } else {
            (self.section + self.sections - 1) % self.sections
        };
        self.section = next;
        self.control = 0;
        self.controls = 0;
        next
    }

    /// A key outside this struct (Ctrl+Tab) moved the focus: show the ring.
    pub(super) fn show_ring(&mut self) {
        self.visible = true;
    }

    /// A pointer click: the ring disappears until a key is used again.
    pub(super) fn hide_ring(&mut self) {
        self.visible = false;
    }

    /// Forgets keyboard state when the panel is closed.
    pub(super) fn reset(&mut self) {
        *self = Self::new(self.sections);
    }

    /// The section bar shows the ring.
    pub(super) fn ring_on_sections(&self) -> bool {
        self.visible && self.zone == Zone::Sections
    }

    /// The control that shows the ring, if any.
    pub(super) fn ring_on_control(&self) -> Option<usize> {
        (self.visible && self.zone == Zone::Controls).then_some(self.control)
    }

    /// The control the keyboard sits on, whether or not the ring is shown.
    pub(super) fn current_control(&self) -> Option<usize> {
        (self.zone == Zone::Controls).then_some(self.control)
    }

    pub(super) fn press(&mut self, key: Key) -> Command {
        self.visible = true;
        match self.zone {
            Zone::Sections => self.press_in_sections(key),
            Zone::Controls => self.press_in_controls(key),
        }
    }

    fn press_in_sections(&mut self, key: Key) -> Command {
        match key {
            Key::Left => Command::Section(self.cycle_section(false)),
            Key::Right => Command::Section(self.cycle_section(true)),
            Key::Down | Key::Tab | Key::Enter | Key::Space => {
                self.enter_controls(0);
                Command::Redraw
            }
            Key::Up | Key::BackTab => {
                self.enter_controls(self.controls.saturating_sub(1));
                Command::Redraw
            }
        }
    }

    fn press_in_controls(&mut self, key: Key) -> Command {
        match key {
            Key::Down | Key::Tab => {
                if self.control + 1 >= self.controls {
                    self.zone = Zone::Sections;
                } else {
                    self.control += 1;
                }
                Command::Redraw
            }
            Key::Up | Key::BackTab => {
                if self.control == 0 {
                    self.zone = Zone::Sections;
                } else {
                    self.control -= 1;
                }
                Command::Redraw
            }
            Key::Left => Command::Adjust(self.control, Adjust::Less),
            Key::Right => Command::Adjust(self.control, Adjust::More),
            Key::Space | Key::Enter => Command::Activate(self.control),
        }
    }

    /// Moves into the controls zone, or stays on the bar if the section has none.
    fn enter_controls(&mut self, index: usize) {
        if self.controls > 0 {
            self.zone = Zone::Controls;
            self.control = index.min(self.controls - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nav(sections: usize, controls: usize) -> PanelNav {
        let mut nav = PanelNav::new(sections);
        nav.set_controls(controls);
        nav
    }

    #[test]
    fn switches_flip_on_activate_and_follow_left_right() {
        assert!(switch_flips(true, Input::Activate) && switch_flips(false, Input::Activate));
        assert!(switch_flips(true, Input::Adjust(Adjust::Less)));
        assert!(!switch_flips(false, Input::Adjust(Adjust::Less)));
        assert!(switch_flips(false, Input::Adjust(Adjust::More)));
        assert!(!switch_flips(true, Input::Adjust(Adjust::More)));
    }

    #[test]
    fn choices_stop_at_the_ends_with_arrows_and_wrap_with_space() {
        let more = Input::Adjust(Adjust::More);
        let less = Input::Adjust(Adjust::Less);
        assert_eq!(choice_after(Some(0), 3, more), Some(1));
        assert_eq!(choice_after(Some(2), 3, more), None);
        assert_eq!(choice_after(Some(0), 3, less), None);
        assert_eq!(choice_after(Some(2), 3, less), Some(1));
        assert_eq!(choice_after(Some(2), 3, Input::Activate), Some(0));
        assert_eq!(choice_after(Some(0), 2, Input::Activate), Some(1));
        // A mixed state (no option selected) lands on the first or the last.
        assert_eq!(choice_after(None, 2, more), Some(0));
        assert_eq!(choice_after(None, 2, less), Some(1));
        assert_eq!(choice_after(None, 2, Input::Activate), Some(0));
        assert_eq!(choice_after(None, 0, Input::Activate), None);
    }

    #[test]
    fn keys_are_mapped_by_name_and_shift() {
        assert_eq!(Key::from_name("left", false), Some(Key::Left));
        assert_eq!(Key::from_name("tab", false), Some(Key::Tab));
        assert_eq!(Key::from_name("tab", true), Some(Key::BackTab));
        assert_eq!(Key::from_name("space", false), Some(Key::Space));
        assert_eq!(Key::from_name("a", false), None);
    }

    #[test]
    fn left_and_right_on_the_bar_change_section_and_wrap() {
        let mut nav = nav(6, 3);
        assert_eq!(nav.press(Key::Right), Command::Section(1));
        assert_eq!(nav.press(Key::Left), Command::Section(0));
        assert_eq!(nav.press(Key::Left), Command::Section(5));
        assert_eq!(nav.press(Key::Right), Command::Section(0));
        assert_eq!(nav.section(), 0);
    }

    #[test]
    fn down_walks_the_ring_through_every_control_and_back_to_the_bar() {
        let mut nav = nav(6, 3);
        assert_eq!(nav.current_control(), None);
        for expected in [0, 1, 2] {
            assert_eq!(nav.press(Key::Down), Command::Redraw);
            assert_eq!(nav.current_control(), Some(expected));
        }
        nav.press(Key::Down);
        assert_eq!(nav.current_control(), None, "after the last control comes the bar");
        assert!(nav.ring_on_sections());
        nav.press(Key::Down);
        assert_eq!(nav.current_control(), Some(0), "and the ring starts again");
    }

    #[test]
    fn up_walks_backwards_and_wraps_from_the_bar_to_the_last_control() {
        let mut nav = nav(6, 3);
        nav.press(Key::Up);
        assert_eq!(nav.current_control(), Some(2));
        nav.press(Key::Up);
        nav.press(Key::Up);
        assert_eq!(nav.current_control(), Some(0));
        nav.press(Key::Up);
        assert_eq!(nav.current_control(), None);
        // Tab and Shift+Tab are the same as Down and Up.
        nav.press(Key::Tab);
        assert_eq!(nav.current_control(), Some(0));
        nav.press(Key::BackTab);
        assert_eq!(nav.current_control(), None);
    }

    #[test]
    fn left_right_space_and_enter_on_a_control_become_commands() {
        let mut nav = nav(6, 3);
        nav.press(Key::Down);
        nav.press(Key::Down);
        assert_eq!(nav.press(Key::Left), Command::Adjust(1, Adjust::Less));
        assert_eq!(nav.press(Key::Right), Command::Adjust(1, Adjust::More));
        assert_eq!(nav.press(Key::Space), Command::Activate(1));
        assert_eq!(nav.press(Key::Enter), Command::Activate(1));
    }

    #[test]
    fn a_section_without_controls_keeps_focus_on_the_bar() {
        let mut nav = nav(6, 0);
        assert_eq!(nav.press(Key::Down), Command::Redraw);
        assert_eq!(nav.press(Key::Up), Command::Redraw);
        assert_eq!(nav.current_control(), None);
        assert!(nav.ring_on_sections());
    }

    #[test]
    fn changing_section_resets_the_control_and_survives_a_shrinking_list() {
        let mut nav = nav(6, 5);
        for _ in 0..5 {
            nav.press(Key::Down);
        }
        assert_eq!(nav.current_control(), Some(4));
        nav.set_controls(2);
        assert_eq!(nav.current_control(), Some(1), "clamped, never out of range");
        nav.set_controls(0);
        assert_eq!(nav.current_control(), None);
        assert_eq!(nav.cycle_section(true), 1);
        nav.set_controls(4);
        nav.press(Key::Down);
        assert_eq!(nav.current_control(), Some(0));
    }

    #[test]
    fn the_ring_only_shows_after_a_key_and_hides_on_click() {
        let mut nav = nav(6, 3);
        assert!(!nav.ring_on_sections() && nav.ring_on_control().is_none());
        nav.press(Key::Right);
        assert!(nav.ring_on_sections());
        nav.set_controls(3); // the view reports the new section's controls once drawn
        nav.press(Key::Down);
        assert_eq!(nav.ring_on_control(), Some(0));
        nav.hide_ring();
        assert!(nav.ring_on_control().is_none() && !nav.ring_on_sections());
        nav.press(Key::Down);
        assert_eq!(nav.ring_on_control(), Some(1));
    }

    #[test]
    fn selecting_a_section_by_click_returns_to_the_bar_and_reset_clears_all() {
        let mut nav = nav(6, 3);
        nav.press(Key::Down);
        nav.select_section(4);
        assert_eq!(nav.section(), 4);
        assert_eq!(nav.current_control(), None);
        nav.select_section(99);
        assert_eq!(nav.section(), 5, "out of range clamps to the last section");
        nav.reset();
        assert_eq!(nav.section(), 0);
        assert!(!nav.ring_on_sections());
    }
}
