//! Pure keyboard-navigation rules shared by the dialogs and the context menus.
//!
//! They live here, without a window, so they are tested without a GPU: the UI only stores the
//! index they return and draws the focus ring around it.

/// Which way an arrow key (or Tab) moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Prev,
}

/// Moves the highlight of a list to the next or previous selectable row, wrapping around.
///
/// `selectable[i]` is false for separators and disabled rows, which are skipped. With no current
/// row, `Next` lands on the first selectable row and `Prev` on the last. Returns `None` when
/// nothing is selectable.
#[must_use]
pub fn step_selectable(selectable: &[bool], current: Option<usize>, step: Step) -> Option<usize> {
    let len = selectable.len();
    if len == 0 || !selectable.iter().any(|&ok| ok) {
        return None;
    }
    let start = match (current, step) {
        (Some(index), _) if index < len => index,
        (_, Step::Next) => len - 1,
        (_, Step::Prev) => 0,
    };
    (1..=len)
        .map(|offset| match step {
            Step::Next => (start + offset) % len,
            Step::Prev => (start + len - offset % len) % len,
        })
        .find(|&index| selectable[index])
}

/// The two buttons of a confirmation dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogButton {
    Cancel,
    Confirm,
}

/// The button Enter presses when the user has not moved the focus: the safe one (Cancel) for a
/// destructive dialog, the confirming one otherwise.
#[must_use]
pub const fn default_button(destructive: bool) -> DialogButton {
    if destructive { DialogButton::Cancel } else { DialogButton::Confirm }
}

/// The button that has focus, given the stored focus slot: `0` is the default button and any
/// other value the alternative one. Storing a slot (not a button) lets any caller that resets
/// it to `0` fall back to the safe default.
#[must_use]
pub const fn focused_button(destructive: bool, slot: usize) -> DialogButton {
    let default = default_button(destructive);
    if slot == 0 {
        default
    } else {
        match default {
            DialogButton::Cancel => DialogButton::Confirm,
            DialogButton::Confirm => DialogButton::Cancel,
        }
    }
}

/// The slot after Tab or an arrow key: with two buttons, the other one.
#[must_use]
pub const fn toggle_slot(slot: usize) -> usize {
    if slot == 0 { 1 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: [bool; 6] = [true, false, true, true, false, true];

    #[test]
    fn next_skips_unselectable_rows() {
        assert_eq!(step_selectable(&ROWS, Some(0), Step::Next), Some(2));
        assert_eq!(step_selectable(&ROWS, Some(3), Step::Next), Some(5));
    }

    #[test]
    fn prev_skips_unselectable_rows() {
        assert_eq!(step_selectable(&ROWS, Some(2), Step::Prev), Some(0));
        assert_eq!(step_selectable(&ROWS, Some(5), Step::Prev), Some(3));
    }

    #[test]
    fn wraps_in_both_directions() {
        assert_eq!(step_selectable(&ROWS, Some(5), Step::Next), Some(0));
        assert_eq!(step_selectable(&ROWS, Some(0), Step::Prev), Some(5));
    }

    #[test]
    fn no_current_row_starts_at_the_ends() {
        assert_eq!(step_selectable(&ROWS, None, Step::Next), Some(0));
        assert_eq!(step_selectable(&ROWS, None, Step::Prev), Some(5));
        let later = [false, true, true];
        assert_eq!(step_selectable(&later, None, Step::Next), Some(1));
    }

    #[test]
    fn single_selectable_row_stays_put() {
        let one = [false, true, false];
        assert_eq!(step_selectable(&one, Some(1), Step::Next), Some(1));
        assert_eq!(step_selectable(&one, Some(1), Step::Prev), Some(1));
    }

    #[test]
    fn nothing_selectable_gives_none() {
        assert_eq!(step_selectable(&[], None, Step::Next), None);
        assert_eq!(step_selectable(&[false, false], Some(0), Step::Prev), None);
    }

    #[test]
    fn stale_index_is_treated_as_none() {
        assert_eq!(step_selectable(&ROWS, Some(40), Step::Next), Some(0));
    }

    #[test]
    fn destructive_dialog_defaults_to_cancel() {
        assert_eq!(default_button(true), DialogButton::Cancel);
        assert_eq!(focused_button(true, 0), DialogButton::Cancel);
    }

    #[test]
    fn plain_dialog_defaults_to_confirm() {
        assert_eq!(default_button(false), DialogButton::Confirm);
        assert_eq!(focused_button(false, 0), DialogButton::Confirm);
    }

    #[test]
    fn tab_reaches_the_destructive_button_and_back() {
        let slot = toggle_slot(0);
        assert_eq!(focused_button(true, slot), DialogButton::Confirm);
        assert_eq!(focused_button(true, toggle_slot(slot)), DialogButton::Cancel);
        // Any non-zero slot counts as the alternative.
        assert_eq!(focused_button(true, 7), DialogButton::Confirm);
    }
}
