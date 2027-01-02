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
//!
//! A tab of a private window takes no part in it (issue #2641): a page can find out by time whether it has the room,
//! and that must say nothing about a private window.

use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use log::warn;
use script_traits::ScriptThreadMessage;
use servo_base::id::WebViewId;
use servo_base::system_memory::{SystemMemory, system_memory};
use servo_config::pref;

use crate::event_loop::EventLoop;

/// The tab in front. Several windows each have a tab that is shown, so that alone does not say which one it is.
/// Private tabs are passed over: whatever happens to one, the tab in front stays the same, as if another program had
/// the focus.
#[derive(Default)]
pub(crate) struct FrontTab(Option<WebViewId>);

impl FrontTab {
    /// The tab that had the focus last, or took the place of that one. It can be hidden.
    pub(crate) fn get(&self) -> Option<WebViewId> {
        self.0
    }

    /// The tab is new, or shown again. Without the focus, as in a window behind another one, it takes nothing from a
    /// tab in front that is shown. If that one is hidden or gone, this one comes in its place: it can be a new tab
    /// whose window still has the keyboard.
    #[expect(clippy::fn_params_excessive_bools)]
    pub(crate) fn show(
        &mut self,
        webview_id: WebViewId,
        is_private: bool,
        has_focus: bool,
        front_is_shown: bool,
    ) {
        if !is_private && (has_focus || !front_is_shown) {
            self.0 = Some(webview_id);
        }
    }

    /// The tab got the focus. It stays in front when it loses it, until another one has it.
    pub(crate) fn focus(&mut self, webview_id: WebViewId, is_private: bool) {
        if !is_private {
            self.0 = Some(webview_id);
        }
    }

    /// The tab is closed. No other one that is shown already takes its place by that: its page could tell by time
    /// that a tab of another window was closed.
    pub(crate) fn remove(&mut self, webview_id: WebViewId) {
        if self.0 == Some(webview_id) {
            self.0 = None;
        }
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
    pub(crate) front: FrontTab,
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

    fn tabs<const N: usize>() -> [WebViewId; N] {
        PipelineNamespace::install(TEST_NAMESPACE);
        std::array::from_fn(|_| WebViewId::mock_for_testing(BrowsingContextId::new()))
    }

    #[test]
    fn a_tab_shown_without_the_focus_takes_nothing() {
        let [one, two] = tabs();
        let mut front = FrontTab::default();
        assert_eq!(front.get(), None);
        front.show(one, false, false, false);
        assert_eq!(front.get(), Some(one));
        front.show(two, false, false, true);
        assert_eq!(front.get(), Some(one));
        front.show(two, false, true, true);
        assert_eq!(front.get(), Some(two));
        front.focus(one, false);
        assert_eq!(front.get(), Some(one));
    }

    #[test]
    fn a_tab_shown_after_the_one_in_front_was_hidden_takes_its_place() {
        // The first window shows `old`, the second one `over`, with `under` behind it.
        let [old, opened, over, under] = tabs();
        let mut front = FrontTab::default();
        front.focus(over, false);
        front.focus(old, false);
        // A new tab in the first window. The address line has the keyboard, so the page has no focus.
        front.show(opened, false, false, false);
        assert_eq!(front.get(), Some(opened));
        // The tab of the second window closes itself, and the one behind it is shown.
        front.remove(over);
        front.show(under, false, false, true);
        assert_eq!(front.get(), Some(opened));
    }

    #[test]
    fn no_tab_takes_the_place_of_one_that_is_closed_until_it_is_shown() {
        let [one, two, three] = tabs();
        let mut front = FrontTab::default();
        front.focus(two, false);
        front.focus(one, false);
        front.remove(three);
        assert_eq!(front.get(), Some(one));
        front.remove(one);
        assert_eq!(front.get(), None);
        front.show(three, false, false, false);
        assert_eq!(front.get(), Some(three));
    }

    #[test]
    fn a_private_tab_is_never_in_front_and_changes_nothing() {
        let [private, one] = tabs();
        let mut front = FrontTab::default();
        front.show(private, true, false, false);
        front.show(private, true, true, false);
        front.focus(private, true);
        assert_eq!(front.get(), None);
        front.focus(one, false);
        front.focus(private, true);
        front.show(private, true, true, true);
        // The tab in front is hidden.
        front.show(private, true, false, false);
        front.remove(private);
        assert_eq!(front.get(), Some(one));
    }
}
