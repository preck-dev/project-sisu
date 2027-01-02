/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The messages that one turn of the event loop gathers, and the order in which they are handled:
//! what the first process has sent, input with it, goes before what else waits (issues #2246 and
//! #2259).

use std::collections::VecDeque;

/// Gathers `first` and all that `next` has ready. `keep` sees each message as it is taken, and
/// returns none for one that is not to be handled later. Those of the first process are returned
/// in front of the others, also the ones that arrived while the others were being gathered. Both
/// groups keep their order.
pub fn gather<T>(
    first: T,
    mut next: impl FnMut() -> Option<T>,
    mut keep: impl FnMut(T) -> Option<T>,
    from_first_process: impl Fn(&T) -> bool,
) -> VecDeque<T> {
    let mut message = Some(first);
    let (mut front, others): (VecDeque<T>, VecDeque<T>) =
        std::iter::from_fn(|| message.take().or_else(&mut next))
            .filter_map(&mut keep)
            .partition(from_first_process);
    front.extend(others);
    front
}

/// Notes that `page` was asked for something whose one answer serves all who asked since the last
/// one.
///
/// The cursor under the pointer is asked for after every new picture, and each answer is a hit test
/// of the page. A long page that was busy has dozens of requests waiting, and answering each as it
/// came held back the next display list (issue #2831). They are pulled from the channel one at a
/// time, so they are collected here and not looked for among the waiting messages.
pub fn ask_once<T: PartialEq>(asked: &mut Vec<T>, page: T) {
    if !asked.contains(&page) {
        asked.push(page);
    }
}

/// Puts a message of the first process that came after the gathering behind the older ones from
/// there, ahead of everything else.
pub fn put_behind_older<T>(
    waiting: &mut VecDeque<T>,
    newer: T,
    from_first_process: impl Fn(&T) -> bool,
) {
    let place = waiting
        .iter()
        .rposition(from_first_process)
        .map_or(0, |last| last + 1);
    waiting.insert(place, newer);
}
