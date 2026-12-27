// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which title-bar button of each window is under the pointer, and on which the left button
//! went down. Each window has its own: what happens in one says nothing about another.

use std::collections::BTreeMap;

/// The code that Windows has for each of the two buttons, or 0.
#[derive(Clone, Copy, Default)]
struct Mark {
    hover: u32,
    pressed: u32,
}

/// The marks of all windows, each under its key.
pub(super) struct Marks<K>(BTreeMap<K, Mark>);

impl<K: Ord> Marks<K> {
    pub(super) const fn new() -> Self {
        Marks(BTreeMap::new())
    }

    /// The pointer of `window` is on the button `code`, or on none (0). Answers whether that
    /// is new, so that the window must be told.
    pub(super) fn hover(&mut self, window: K, code: u32) -> bool {
        let mark = self.0.entry(window).or_default();
        std::mem::replace(&mut mark.hover, code) != code
    }

    /// The left button went down on the button `code` of `window`.
    pub(super) fn press(&mut self, window: K, code: u32) {
        self.0.entry(window).or_default().pressed = code;
    }

    /// Ends the press of `window`, and answers the button that it was begun on, or 0.
    pub(super) fn release(&mut self, window: K) -> u32 {
        self.0
            .get_mut(&window)
            .map_or(0, |mark| std::mem::take(&mut mark.pressed))
    }

    /// The window is gone.
    pub(super) fn forget(&mut self, window: K) {
        self.0.remove(&window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pointer goes from a button of one window to the same button of another: each window
    /// is told, so that no button stays lit in the window that was left.
    #[test]
    fn each_window_has_its_own_marks() {
        let mut marks = Marks::new();
        assert!(marks.hover(1, 20));
        assert!(marks.hover(2, 20));
        // The first window hears that the pointer has left, also after the second has it.
        assert!(marks.hover(1, 0));
        assert!(!marks.hover(2, 20));

        marks.press(1, 20);
        // Leaving another window does not end this press.
        assert_eq!(marks.release(2), 0);
        assert_eq!(marks.release(1), 20);
        assert_eq!(marks.release(1), 0);

        marks.forget(2);
        assert!(marks.hover(2, 20));
    }
}
