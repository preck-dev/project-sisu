// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A value that one thread uses and another ends without waiting for it.

use std::sync::atomic::{AtomicBool, Ordering, fence};

use parking_lot::Mutex;

/// Holds a value until [`Endable::end`] is called. The value is dropped by `end`, or, if it is in
/// use then, by [`Endable::with`] once it is done.
pub struct Endable<T> {
    value: Mutex<Option<T>>,
    ended: AtomicBool,
}

impl<T> Endable<T> {
    pub fn new(value: T) -> Self {
        Endable {
            value: Mutex::new(Some(value)),
            ended: AtomicBool::new(false),
        }
    }

    /// Runs `use_value` on the value, if it is still there. May wait for another user of it.
    pub fn with(&self, use_value: impl FnOnce(&T)) {
        if let Some(value) = self.value.lock().as_ref() {
            use_value(value);
        }
        // `end` came while the lock was held here, and left the value to this. The fence pairs
        // with the one in `end`: without both, a processor with weak ordering (ARM) may let
        // `end` still see the lock held and this still see no end.
        fence(Ordering::SeqCst);
        if self.ended.load(Ordering::SeqCst) {
            self.value.lock().take();
        }
    }

    /// Never waits.
    pub fn end(&self) {
        self.ended.store(true, Ordering::SeqCst);
        // Pairs with the fence in `with`.
        fence(Ordering::SeqCst);
        if let Some(mut value) = self.value.try_lock() {
            value.take();
        }
    }

    /// Whether the value has been dropped. May wait for a user of it.
    pub fn is_gone(&self) -> bool {
        self.value.lock().is_none()
    }
}

#[cfg(test)]
mod tests {
    use std::hint::{black_box, spin_loop};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    use super::Endable;

    #[test]
    fn test_an_end_during_a_use_drops_the_value() {
        let endable = Endable::new(());
        endable.with(|_| endable.end());
        assert!(endable.is_gone());
    }

    /// Waits until `counter` has reached `value`, spinning so that both threads go on together.
    fn wait_for(counter: &AtomicUsize, value: usize) {
        let mut turns = 0_u32;
        while counter.load(Ordering::Acquire) < value {
            turns = turns.wrapping_add(1);
            if turns % 1024 == 0 {
                thread::yield_now();
            } else {
                spin_loop();
            }
        }
    }

    /// An end at a varying point beside a use. On x86-64 this cannot tell whether the fences are
    /// there; it is meant for ARM too.
    #[test]
    fn test_an_end_beside_a_use_drops_the_value() {
        const ROUNDS: usize = 100_000;
        let endables: Vec<_> = (0..ROUNDS).map(|_| Endable::new(0)).collect();
        let (started, used) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let mut kept = 0;
        thread::scope(|scope| {
            scope.spawn(|| {
                for (round, endable) in endables.iter().enumerate() {
                    wait_for(&started, round + 1);
                    for _ in 0..round % 61 {
                        spin_loop();
                    }
                    endable.with(|value| {
                        black_box(*value);
                    });
                    used.store(round + 1, Ordering::Release);
                }
            });
            for (round, endable) in endables.iter().enumerate() {
                started.store(round + 1, Ordering::Release);
                for _ in 0..round % 67 {
                    spin_loop();
                }
                endable.end();
                wait_for(&used, round + 1);
                // Counted and not asserted here, so that the other thread is not left waiting.
                kept += usize::from(!endable.is_gone());
            }
        });
        assert_eq!(kept, 0, "values kept after their end");
    }
}
