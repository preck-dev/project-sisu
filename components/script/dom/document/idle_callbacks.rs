/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The idle callbacks of one document. <https://w3c.github.io/requestidlecallback/>

use std::cell::Cell;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use js::context::JSContext;
use script_bindings::callback::TracedCallback;
use script_bindings::cell::DomRefCell;

use crate::dom::bindings::callback::{ExceptionHandling, RootedCallback};
use crate::dom::bindings::codegen::Bindings::WindowBinding::IdleRequestCallback;
use crate::dom::globalscope::GlobalScope;
use crate::dom::window::idledeadline::IdleDeadline;
use crate::event_loop::idle_period::next_period_allowed;
use crate::event_loop::timers::{OneshotTimerCallback, OneshotTimerHandle};

#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct IdleCallback {
    handle: u32,
    callback: TracedCallback<IdleRequestCallback>,
    timeout: Option<OneshotTimerHandle>,
}

impl js::gc::Rootable for IdleCallback {}

#[derive(Default, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct IdleCallbacks {
    last_handle: Cell<u32>,
    /// <https://w3c.github.io/requestidlecallback/#dfn-list-of-idle-request-callbacks>
    requested: DomRefCell<VecDeque<IdleCallback>>,
    /// <https://w3c.github.io/requestidlecallback/#dfn-list-of-runnable-idle-callbacks>
    runnable: DomRefCell<VecDeque<IdleCallback>>,
    last_period: Cell<Option<Instant>>,
    /// Whether the idle period that began last is one of this page's. A hidden page has few.
    has_period: Cell<bool>,
}

impl IdleCallbacks {
    /// <https://w3c.github.io/requestidlecallback/#dom-window-requestidlecallback>
    pub(crate) fn request(
        &self,
        global: &GlobalScope,
        callback: RootedCallback<IdleRequestCallback>,
        timeout: u32,
    ) -> u32 {
        let handle = self.last_handle.get() + 1;
        self.last_handle.set(handle);
        // The timer is one of the window's, so it stands still while the page is left.
        let timeout = (timeout > 0).then(|| {
            global.schedule_callback(
                OneshotTimerCallback::IdleCallbackTimeout(handle),
                Duration::from_millis(timeout.into()),
            )
        });
        self.requested.borrow_mut().push_back(IdleCallback {
            handle,
            callback: callback.to_traced(),
            timeout,
        });
        handle
    }

    /// <https://w3c.github.io/requestidlecallback/#dom-window-cancelidlecallback>
    pub(crate) fn cancel(&self, global: &GlobalScope, handle: u32) {
        for list in [&self.requested, &self.runnable] {
            let mut list = list.borrow_mut();
            if let Some(index) = list.iter().position(|entry| entry.handle == handle) {
                if let Some(timer) = list.remove(index).and_then(|entry| entry.timeout) {
                    global.unschedule_callback(timer);
                }
                return;
            }
        }
    }

    pub(crate) fn any_waiting(&self) -> bool {
        !self.requested.borrow().is_empty() || !self.runnable.borrow().is_empty()
    }

    pub(crate) fn any_runnable(&self) -> bool {
        self.has_period.get() && !self.runnable.borrow().is_empty()
    }

    /// Begins an idle period: what has been requested until now may run in it. Returns when to
    /// look again, if the page is hidden and has had a period too recently.
    pub(crate) fn start_period(&self, now: Instant, hidden: bool) -> Option<Instant> {
        self.has_period.set(false);
        // Also for what an earlier period left over.
        if !self.any_waiting() {
            return None;
        }
        if let Some(allowed) = next_period_allowed(hidden, self.last_period.get()) &&
            allowed > now
        {
            return Some(allowed);
        }
        self.last_period.set(Some(now));
        self.has_period.set(true);
        self.runnable
            .borrow_mut()
            .append(&mut self.requested.borrow_mut());
        None
    }

    /// <https://w3c.github.io/requestidlecallback/#invoke-idle-callbacks-algorithm>
    pub(crate) fn run_next(&self, cx: &mut JSContext, global: &GlobalScope, deadline: Instant) {
        rooted!(&in(cx) let entry = self.runnable.borrow_mut().pop_front());
        let Some(ref entry) = *entry else {
            return;
        };
        if let Some(timer) = entry.timeout {
            global.unschedule_callback(timer);
        }
        let deadline = IdleDeadline::new(cx, global, deadline, false);
        let _ = entry
            .callback
            .Call__(cx, &deadline, ExceptionHandling::Report);
    }

    /// <https://w3c.github.io/requestidlecallback/#invoke-idle-callback-timeout-algorithm>
    pub(crate) fn run_timed_out(&self, cx: &mut JSContext, global: &GlobalScope, handle: u32) {
        rooted!(&in(cx) let mut entry = None::<IdleCallback>);
        for list in [&self.requested, &self.runnable] {
            let mut list = list.borrow_mut();
            if let Some(index) = list.iter().position(|entry| entry.handle == handle) {
                entry.set(list.remove(index));
                break;
            }
        }
        let Some(ref entry) = *entry else {
            return;
        };
        let deadline = IdleDeadline::new(cx, global, Instant::now(), true);
        let _ = entry
            .callback
            .Call__(cx, &deadline, ExceptionHandling::Report);
    }

    /// The document is gone for good.
    pub(crate) fn clear(&self) {
        self.requested.borrow_mut().clear();
        self.runnable.borrow_mut().clear();
    }
}
