// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which of the shared pictures the engine may write and the window may read (issue #1225).
//!
//! There are [`SLOTS`] textures. The window reads one, the newest one waits for the window, and
//! the engine writes one that is neither. Two counters that only go up are the values of two
//! fences on the card: the engine's says that a picture has been written, the window's that it
//! has stopped reading one. Nothing here touches the card, so it is tested on every system.

pub const SLOTS: usize = 3;

#[derive(Debug, Default)]
pub struct Slots {
    /// The texture that the window draws.
    shown: Option<usize>,
    /// The newest written texture that the window has not taken yet, with the engine's value.
    pending: Option<(usize, u64)>,
    /// For each texture, the window's value after which it is no longer read. 0: never read.
    free_after: [u64; SLOTS],
    written: u64,
    released: u64,
}

/// What the window does on the card before it draws the texture it has just taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Taken {
    /// Wait until the engine's fence has this value: the texture is written then.
    pub wait_for: u64,
    /// Set the window's fence to this value: what was drawn before reads the old texture, and
    /// has ended when the value is reached.
    pub release: Option<u64>,
}

impl Slots {
    /// The texture to write next, and the value of the window's fence to wait for first.
    pub fn to_write(&self) -> (usize, u64) {
        let pending = self.pending.map(|(slot, _)| slot);
        let slot = (0..SLOTS)
            .find(|&slot| Some(slot) != self.shown && Some(slot) != pending)
            .expect("three textures, of which at most two are in use");
        (slot, self.free_after[slot])
    }

    /// `slot` is being written. Returns the value the engine's fence gets when it is done.
    pub fn written(&mut self, slot: usize) -> u64 {
        self.written += 1;
        self.pending = Some((slot, self.written));
        self.written
    }

    /// The window goes over to the newest picture, if there is one that it does not show.
    pub fn take(&mut self) -> Option<Taken> {
        let (slot, wait_for) = self.pending.take()?;
        let release = self.shown.replace(slot).map(|old| {
            self.released += 1;
            self.free_after[old] = self.released;
            self.released
        });
        Some(Taken { wait_for, release })
    }

    pub fn shown(&self) -> Option<usize> {
        self.shown
    }

    /// The largest value that the window's fence has been asked to reach.
    pub fn released(&self) -> u64 {
        self.released
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_window_reads_or_has_coming_is_not_written() {
        let mut slots = Slots::default();
        // Every mix of writing and taking, eight steps long.
        for steps in 0..256_u32 {
            for step in 0..8 {
                if steps & (1 << step) == 0 {
                    let (slot, _) = slots.to_write();
                    assert_ne!(Some(slot), slots.shown());
                    assert_ne!(Some(slot), slots.pending.map(|(slot, _)| slot));
                    slots.written(slot);
                } else {
                    slots.take();
                }
            }
        }
    }

    #[test]
    fn a_texture_that_was_read_is_written_only_after_the_window_let_it_go() {
        let mut slots = Slots::default();
        assert_eq!(slots.to_write(), (0, 0));
        assert_eq!(slots.written(0), 1);
        assert_eq!(
            slots.take(),
            Some(Taken {
                wait_for: 1,
                release: None
            })
        );
        assert_eq!(slots.written(1), 2);
        assert_eq!(
            slots.take(),
            Some(Taken {
                wait_for: 2,
                release: Some(1)
            })
        );
        // Texture 0 was on the window: it waits for the value that says it no longer is.
        assert_eq!(slots.to_write(), (0, 1));
        assert_eq!(slots.released(), 1);
    }

    #[test]
    fn only_the_newest_picture_is_taken_and_only_once() {
        let mut slots = Slots::default();
        slots.written(0);
        let (second, _) = slots.to_write();
        slots.written(second);
        assert_eq!(slots.take().map(|taken| taken.wait_for), Some(2));
        assert_eq!(slots.shown(), Some(second));
        assert_eq!(slots.take(), None);
    }
}
