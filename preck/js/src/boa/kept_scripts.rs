// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `js::kept_scripts`: what the engine keeps of the scripts that it has read, for when one of them is read again
//! (issues #2140 and #2381). SpiderMonkey has no counterpart here.
//!
//! A script can find out by time whether a text was read before. So the engine shares what it keeps only between
//! realms that the host gave the same number, and a realm without a number shares with none.

use std::num::NonZeroU64;

use super::context::JSContext;

/// Lets the current realm share with the realms of this thread that have the same number. Call it before the
/// realm runs its first script.
pub fn share_with(cx: &mut JSContext, number: NonZeroU64) {
    cx.state().ctx.realm().set_reader_group(number);
}

/// The number of the current realm, if it has one.
#[must_use]
pub fn number(cx: &mut JSContext) -> Option<NonZeroU64> {
    cx.state().ctx.realm().reader_group_number()
}

/// Keeps the scripts and functions that the current realm and those with its number compiled, while there is room,
/// for when they are read again. Call it before the page leaves for good: its code goes with it.
pub fn keep_code(cx: &mut JSContext) {
    let context = &mut cx.state().ctx;
    let realm = context.realm().clone();
    context.keep_code_of(&realm);
}

/// Lets this thread keep so many bytes more than what all threads of the process share. What is over goes at once.
pub fn set_more(cx: &mut JSContext, bytes: usize) {
    cx.state().ctx.set_more_for_read_scripts(bytes);
}

/// A number that stays the same while this thread uses nothing of what could be kept.
#[must_use]
pub fn uses(cx: &mut JSContext) -> u64 {
    cx.state().ctx.read_scripts_uses()
}

/// Drops all that is kept in this process. No context uses any of it from now on. This thread's lets go of it
/// here, the others when they next run something.
pub fn forget(cx: &mut JSContext) {
    forget_everywhere();
    cx.state().ctx.tidy_read_scripts();
}

/// The same for a thread that has no context.
pub fn forget_everywhere() {
    boa_engine::forget_read_scripts();
}

/// How many bytes are kept in this process.
#[must_use]
pub fn bytes() -> usize {
    boa_engine::kept_script_bytes()
}
