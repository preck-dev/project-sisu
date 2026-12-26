// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! When a press on the row is a drag, which tab has its close button and where the thin lines
//! are (rules TB3 and TB7 of `docs/design/ux/tabs.md`). Where the tabs are is `group_row.rs`'s
//! to say, and where a dragged one goes `tab_drag.rs`'s. It has no window in it, so its tests
//! need neither Iced nor the engine.

/// How far the pointer has to move, in pixels, before a press on a tab is a drag and not a click.
pub const DRAG_AFTER: f32 = 4.0;

/// Which tab has its button that closes it: the one that is shown, the one that the pointer is
/// on, and the one that has the keyboard.
pub fn has_close(
    index: usize,
    shown: usize,
    pointed: Option<usize>,
    keyboard: Option<usize>,
) -> bool {
    index == shown || pointed == Some(index) || keyboard == Some(index)
}

/// Whether the thin line stands before the tab in the place `index`: only between two tabs that
/// are flat on the band, so none beside the tab that is shown or the one the pointer is on.
/// `before` is the tab that stands right before it in the row, if one does and neither of the two
/// is in a group (rule GR12 of `tab-groups.md`).
pub fn line_before(
    before: Option<usize>,
    index: usize,
    shown: usize,
    pointed: Option<usize>,
) -> bool {
    let flat = |at: usize| at != shown && pointed != Some(at);
    before.is_some_and(|before| flat(before) && flat(index))
}

/// The left button, from a press on a tab or a label to the release. It is what the window keeps
/// between the messages of the pointer, so that the rule is in one place: a drag begins with a
/// press on the row, goes on only while the button is held, and ends with the release, wherever
/// it comes from. While nothing is held, the pointer moving along the row reorders nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hand {
    /// Where the button was pressed, and whether the pointer has moved far enough since.
    held: Option<(f32, bool)>,
}

impl Hand {
    /// The left button was pressed on the row, with the pointer at `x`.
    pub fn press(&mut self, x: f32) {
        self.held = Some((x, false));
    }

    /// The left button was let go, over the row or anywhere else.
    pub fn release(&mut self) {
        self.held = None;
    }

    /// Whether the button is held now.
    pub fn is_down(&self) -> bool {
        self.held.is_some()
    }

    /// Whether it is held and is a drag, not a click so far.
    pub fn is_moving(&self) -> bool {
        self.held.is_some_and(|(_, moved)| moved)
    }

    /// The pointer is at `x`. Says whether something is dragged.
    pub fn dragging(&mut self, x: f32) -> bool {
        if let Some((start, moved)) = &mut self.held {
            *moved |= (x - *start).abs() >= DRAG_AFTER;
        }
        self.is_moving()
    }

    /// The pointer has left the row while the button is held: a drag, wherever it went.
    pub fn pulled_out(&mut self) {
        if let Some((_, moved)) = &mut self.held {
            *moved = true;
        }
    }

    /// Escape: the drag ends. Says whether there was one; a press that did not become a drag has
    /// nothing to put back.
    pub fn cancel(&mut self) -> bool {
        let moving = self.is_moving();
        self.release();
        moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_close_button_is_on_the_shown_the_pointed_and_the_keyboard_tab() {
        let has: Vec<bool> = (0..4)
            .map(|at| has_close(at, 0, Some(2), Some(3)))
            .collect();
        assert_eq!(has, [true, false, true, true]);
        assert!(!has_close(1, 0, None, None));
    }

    #[test]
    fn the_line_stands_only_between_two_flat_tabs() {
        let lines = |shown, pointed| -> Vec<bool> {
            (0..5)
                .map(|at: usize| line_before(at.checked_sub(1), at, shown, pointed))
                .collect()
        };
        assert_eq!(lines(0, None), [false, false, true, true, true]);
        assert_eq!(lines(2, None), [false, true, false, false, true]);
        assert_eq!(lines(0, Some(3)), [false, false, true, false, false]);
        // None where no tab stands right before: a group or a label does.
        assert!(!line_before(None, 2, 0, None));
    }

    #[test]
    fn a_press_is_a_click_until_the_pointer_has_moved_far_enough() {
        let mut hand = Hand::default();
        hand.press(100.0);
        assert!(!hand.dragging(100.0 + DRAG_AFTER - 1.0));
        assert!(!hand.dragging(100.0 - DRAG_AFTER + 1.0));
        assert!(!hand.cancel(), "a click has nothing to put back");
        assert!(!hand.is_down());
        hand.press(100.0);
        assert!(hand.dragging(100.0 - DRAG_AFTER));
        // Back where it was pressed, it is a drag still.
        assert!(hand.dragging(100.0));
        assert!(hand.cancel());
        assert!(!hand.is_down());
    }

    #[test]
    fn nothing_is_dragged_while_the_button_is_up() {
        let mut hand = Hand::default();
        hand.press(100.0);
        hand.release();
        // The pointer then goes to another tab, as the pointer of the pilot walk does.
        assert!(!hand.dragging(340.0));
        assert!(!hand.is_moving());
        assert!(!hand.cancel());
    }
}
