/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A picture that cannot be decoded is a broken picture, however its decoder says so.
//!
//! The decoders are written by others. They return an error for most files that they cannot read,
//! and may panic for the rest. Whoever asked for the picture should see no difference.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};

use log::warn;

thread_local! {
    static IS_CATCHING: Cell<bool> = const { Cell::new(false) };
}

/// Whether this thread is in [`catch_decoder_panic`]. A panic hook that ends the process must not
/// do so then.
pub fn is_catching_decoder_panic() -> bool {
    IS_CATCHING.get()
}

/// What `decode` returns, or `None` if it panics.
///
/// `decode` must not leave anything half changed that is used after a panic.
pub fn catch_decoder_panic<T>(decode: impl FnOnce() -> T) -> Option<T> {
    // One call may be inside of another.
    let was_catching = IS_CATCHING.replace(true);
    let result = catch_unwind(AssertUnwindSafe(decode));
    IS_CATCHING.set(was_catching);
    if result.is_err() {
        warn!("A decoder panicked");
    }
    result.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_is_passed_on_and_a_panic_is_none() {
        assert_eq!(catch_decoder_panic(|| 1), Some(1));
        assert_eq!(catch_decoder_panic(|| -> u8 { panic!("wanted") }), None);
    }

    #[test]
    fn the_hook_is_told_only_during_the_call() {
        assert!(!is_catching_decoder_panic());
        catch_decoder_panic(|| {
            assert!(is_catching_decoder_panic());
            catch_decoder_panic(|| panic!("wanted"));
            // Still in the outer call.
            assert!(is_catching_decoder_panic());
        })
        .expect("the outer call does not panic");
        assert!(!is_catching_decoder_panic());
        catch_decoder_panic(|| panic!("wanted"));
        assert!(!is_catching_decoder_panic());
    }
}
