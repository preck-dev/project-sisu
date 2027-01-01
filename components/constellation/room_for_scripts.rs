// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which script thread may keep more of the scripts that it has read (issue #2478).
//!
//! What the script engine keeps for the next page of a site is bounded for each process. The thread of the page in
//! front gets room beside that bound (`js_kept_scripts_front_mib`), one thread in the whole browser. It is taken back
//! when another tab is in front and when memory is short. The thread itself gives it up after a time without use
//! (`components/script/boa/runtime/kept_scripts.rs`).

use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use log::warn;
use script_traits::ScriptThreadMessage;
use servo_base::id::WebViewId;
use servo_base::system_memory::{SystemMemory, system_memory};
use servo_config::pref;

use crate::event_loop::EventLoop;

/// The tabs in the order in which they were in front, the last one at the end. Several windows each have a tab that is
/// not hidden, so that alone does not say which one is in front.
#[derive(Default)]
pub(crate) struct FrontOrder(Vec<WebViewId>);

impl FrontOrder {
    /// A new tab, or one that is shown without the focus, as in a window behind another one. It takes nothing from
    /// the one in front, but it comes next.
    pub(crate) fn add(&mut self, webview_id: WebViewId) {
        self.0.insert(self.0.len().saturating_sub(1), webview_id);
    }

    /// The tab is shown again. If the last one is hidden, this one comes in its place, also without the focus: it is a
    /// new tab whose window still has the keyboard, and a tab of another window must not go before it later.
    pub(crate) fn show(
        &mut self,
        webview_id: WebViewId,
        has_focus: bool,
        is_shown: impl Fn(WebViewId) -> bool,
    ) {
        let last_is_shown = self.0.last().is_some_and(|last| is_shown(*last));
        if has_focus || !last_is_shown {
            self.bring_to_front(webview_id);
        } else if self.0.last() != Some(&webview_id) {
            self.remove(webview_id);
            self.add(webview_id);
        }
    }

    /// The tab got the focus. It stays in front when it loses it, until another one has it.
    pub(crate) fn bring_to_front(&mut self, webview_id: WebViewId) {
        self.remove(webview_id);
        self.0.push(webview_id);
    }

    pub(crate) fn remove(&mut self, webview_id: WebViewId) {
        self.0.retain(|other| *other != webview_id);
    }

    /// The last one of those that are shown.
    pub(crate) fn front(&self, is_shown: impl Fn(WebViewId) -> bool) -> Option<WebViewId> {
        self.0.iter().rev().copied().find(|id| is_shown(*id))
    }
}

/// No preference gives more, so that the engine can add the room to its bound.
const MOST_MIB: u64 = 1024;

/// A computer with less memory than this gives half the room. One that is sold with 8 GiB tells a little less than
/// that, since the system and the graphics card keep some, and it is to have all of the room.
const SMALL_COMPUTER: u64 = 7 << 30;

/// The thread that has the room.
struct Given {
    event_loop: Weak<EventLoop>,
    bytes: u64,
}

#[derive(Default)]
pub(crate) struct RoomForScripts {
    pub(crate) order: FrontOrder,
    given: Option<Given>,
    memory_is_short: bool,
    /// The memory of the computer in bytes, as of the last look.
    total_memory: u64,
    /// When to look at the memory again. `None` while no thread is to have the room.
    next_look: Option<Instant>,
}

impl RoomForScripts {
    pub(crate) fn next_look(&self) -> Option<Instant> {
        self.next_look
    }

    /// Gives the room to the thread of the page in front, and takes it from the one that had it. At each look the
    /// thread hears again that it has the room, so that it can see whether it used it in the meantime.
    pub(crate) fn settle(&mut self, front: Option<&Rc<EventLoop>>) {
        let most = pref!(js_kept_scripts_front_mib).min(MOST_MIB) << 20;
        let Some(front) = front.filter(|_| most > 0) else {
            self.take_back();
            self.next_look = None;
            return;
        };

        let now = Instant::now();
        let looks = self.next_look.is_none_or(|next_look| now >= next_look);
        if looks {
            let memory = system_memory();
            self.total_memory = memory.map_or(0, |memory| memory.total);
            self.memory_is_short = is_short(
                memory,
                self.memory_is_short,
                pref!(js_kept_scripts_short_memory_percent),
            );
            let wait = Duration::from_secs(pref!(js_kept_scripts_look_seconds).max(1));
            self.next_look = Some(now + wait);
        }

        let bytes = if self.memory_is_short {
            0
        } else {
            room_on(self.total_memory, most)
        };
        let has = self
            .given
            .as_ref()
            .filter(|given| std::ptr::eq(given.event_loop.as_ptr(), Rc::as_ptr(front)))
            .map(|given| given.bytes);
        if has.is_none() {
            self.take_back();
        }
        if has != Some(bytes) || (looks && bytes > 0) {
            send(front, bytes);
            self.given = Some(Given {
                event_loop: Rc::downgrade(front),
                bytes,
            });
        }
    }

    fn take_back(&mut self) {
        if let Some(given) = self.given.take() &&
            given.bytes > 0 &&
            let Some(event_loop) = given.event_loop.upgrade()
        {
            send(&event_loop, 0);
        }
    }
}

fn send(event_loop: &EventLoop, bytes: u64) {
    if let Err(error) = event_loop.send(ScriptThreadMessage::SetRoomForReadScripts(bytes)) {
        warn!("Could not tell an event loop how much it may keep of its scripts: {error}");
    }
}

/// The room on a computer with `total` bytes of memory.
fn room_on(total: u64, most: u64) -> u64 {
    if total < SMALL_COMPUTER {
        most / 2
    } else {
        most
    }
}

/// Whether less than `percent` of the system's memory is available. Once it was short, there must be twice as much
/// before it is not, so that the room does not come and go. A system that cannot be asked counts as short.
fn is_short(memory: Option<SystemMemory>, was_short: bool, percent: u64) -> bool {
    let Some(memory) = memory else {
        return true;
    };
    let percent = if was_short {
        percent.saturating_mul(2)
    } else {
        percent
    };
    u128::from(memory.available) * 100 < u128::from(memory.total) * u128::from(percent)
}

#[cfg(test)]
mod tests {
    use servo_base::id::{BrowsingContextId, PipelineNamespace, TEST_NAMESPACE};

    use super::*;

    #[test]
    fn memory_that_was_short_must_grow_to_twice_the_limit() {
        let memory = |available| {
            Some(SystemMemory {
                total: 1000,
                available,
            })
        };
        assert!(is_short(memory(99), false, 10));
        assert!(!is_short(memory(100), false, 10));
        assert!(is_short(memory(199), true, 10));
        assert!(!is_short(memory(200), true, 10));
        assert!(!is_short(memory(0), true, 0));
        assert!(is_short(memory(1000), true, 100));
        assert!(is_short(None, false, 10));
    }

    #[test]
    fn a_small_computer_gives_half_the_room() {
        let mib = |mib: u64| mib << 20;
        assert_eq!(room_on(mib(4096), mib(96)), mib(48));
        assert_eq!(room_on(mib(7167), mib(96)), mib(48));
        // Sold with 8 GiB.
        assert_eq!(room_on(mib(7600), mib(96)), mib(96));
        assert_eq!(room_on(mib(65536), mib(96)), mib(96));
    }

    #[test]
    fn the_front_is_the_last_one_shown() {
        PipelineNamespace::install(TEST_NAMESPACE);
        let new = || WebViewId::mock_for_testing(BrowsingContextId::new());
        let (one, two, three) = (new(), new(), new());
        let mut order = FrontOrder::default();
        assert_eq!(order.front(|_| true), None);
        order.add(one);
        assert_eq!(order.front(|_| true), Some(one));
        // A tab that opens in the back takes nothing.
        order.add(two);
        assert_eq!(order.front(|_| true), Some(one));
        // One that opens in front hides the other one.
        assert_eq!(order.front(|id| id != one), Some(two));
        order.bring_to_front(two);
        order.add(three);
        assert_eq!(order.front(|_| true), Some(two));
        assert_eq!(order.front(|id| id != two), Some(three));
        order.remove(two);
        order.bring_to_front(one);
        assert_eq!(order.front(|_| true), Some(one));
        assert_eq!(order.front(|_| false), None);
    }

    #[test]
    fn a_tab_shown_without_the_focus_takes_nothing() {
        PipelineNamespace::install(TEST_NAMESPACE);
        let new = || WebViewId::mock_for_testing(BrowsingContextId::new());
        let (one, two, three) = (new(), new(), new());
        let mut order = FrontOrder::default();
        for id in [one, two, three] {
            order.add(id);
        }
        order.bring_to_front(two);
        order.bring_to_front(three);
        order.show(one, false, |_| true);
        assert_eq!(order.front(|_| true), Some(three));
        // It comes next, before a tab that had the focus earlier: its window may be the one in use.
        assert_eq!(order.front(|id| id != three), Some(one));
        // The one in front stays there when it is hidden and shown, as in a window that was minimised.
        order.show(three, false, |_| true);
        assert_eq!(order.front(|_| true), Some(three));
        order.show(two, true, |_| true);
        assert_eq!(order.front(|_| true), Some(two));
    }

    #[test]
    fn a_new_tab_without_the_focus_keeps_its_place_before_other_windows() {
        PipelineNamespace::install(TEST_NAMESPACE);
        let new = || WebViewId::mock_for_testing(BrowsingContextId::new());
        // The first window shows `old`, the second one `over`, with `under` behind it.
        let (old, under, over, opened) = (new(), new(), new(), new());
        let mut order = FrontOrder::default();
        for id in [old, under, over] {
            order.add(id);
        }
        order.bring_to_front(old);
        // A new tab in the first window. The address line has the keyboard, so the page has no focus.
        order.add(opened);
        let shown = |id| id == opened || id == over;
        order.show(opened, false, shown);
        assert_eq!(order.front(shown), Some(opened));
        // The tab of the second window closes itself, and the one behind it is shown.
        order.remove(over);
        let shown = |id| id == opened || id == under;
        order.show(under, false, shown);
        assert_eq!(order.front(shown), Some(opened));
    }
}
