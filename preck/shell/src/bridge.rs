// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The join between the windows that Iced made and the accessibility interface of the system,
//! one adapter for each window.
//!
//! On Windows this is AccessKit's adapter for UI Automation, attached to the window from
//! outside: Iced is not changed and does not know. The adapter takes over the window's message
//! handler for the one message that asks "what is in this window?" (`WM_GETOBJECT`), and passes
//! everything else on. The tree it answers with is the one `access.rs` builds.
//!
//! On other systems there is no adapter yet; the window works as before and nothing reads it.
//!
//! This is piece 1 of `docs/design/accessibility-route.md`, section 5.3. The code follows the
//! probe of the trial (`docs/design/accessibility-route/probe/src/bridge.rs`), which was run on
//! Windows.

use std::sync::{Mutex, OnceLock};

use accesskit::{ActionRequest, TreeUpdate};
use iced::futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::window::{self, Window};

/// What comes from the system's side.
#[derive(Clone, Debug)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum FromPlatform {
    /// An assistive tool asked for the tree for the first time.
    Activated,
    /// An assistive tool asked for something to be done: press this, focus that, set a value.
    Action(ActionRequest),
}

/// What became of a set of tree updates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Published {
    /// There is no adapter on this thread (or on this system).
    NoAdapter,
    /// The adapter has them ready, but no assistive tool has asked yet.
    Waiting,
    /// The adapter took them and told the system what changed.
    Sent,
}

// The adapter speaks from wherever the system calls it. What it says goes through one channel,
// made when it is first needed and read by a subscription of the window.
type Channel = (
    UnboundedSender<(window::Id, FromPlatform)>,
    Mutex<Option<UnboundedReceiver<(window::Id, FromPlatform)>>>,
);
static CHANNEL: OnceLock<Channel> = OnceLock::new();

fn channel() -> &'static Channel {
    CHANNEL.get_or_init(|| {
        let (sender, receiver) = mpsc::unbounded();
        (sender, Mutex::new(Some(receiver)))
    })
}

/// What the system asks of the windows, one after the other, each with the window it is for.
pub fn events() -> impl Stream<Item = (window::Id, FromPlatform)> {
    iced::stream::channel(16, async |mut output| {
        let receiver = channel().1.lock().ok().and_then(|mut slot| slot.take());
        if let Some(mut receiver) = receiver {
            while let Some(event) = receiver.next().await {
                if output.send(event).await.is_err() {
                    break;
                }
            }
        }
    })
}

/// Whether the window must be hidden until [`install`] has run. AccessKit's adapter must be
/// attached before the window is first shown, and on Windows it panics if it is not.
pub const HIDE_UNTIL_INSTALLED: bool = cfg!(windows);

/// Attaches the adapter to the window. Call it on the thread that owns the window, before the
/// window is shown for the first time: AccessKit's adapter requires both. Says whether there is
/// an adapter now; on a system that has none yet it says no, and the window works as it did.
pub fn install(id: window::Id, window: &dyn Window) -> Result<bool, String> {
    platform::install(id, window)
}

/// Takes the adapter of a window that has been closed away.
pub fn remove(id: window::Id) {
    platform::remove(id);
}

/// Gives the adapter the latest trees, the window's first. Call it on the thread that owns the
/// window.
pub fn publish(id: window::Id, updates: Vec<TreeUpdate>) -> Published {
    platform::publish(id, updates)
}

/// Gives the adapter trees of the page, which the engine sent, in the order it sent them. Call
/// it on the thread that owns the window, after the window's own tree with the node that they
/// hang from has been given (`publish`): a tree of a page that no node of the window holds
/// stops AccessKit.
pub fn publish_page(id: window::Id, updates: Vec<TreeUpdate>) -> Published {
    platform::publish_page(id, updates)
}

#[cfg(windows)]
mod platform {
    use std::cell::RefCell;
    use std::collections::{HashMap, HashSet};
    use std::ffi::c_void;

    use accesskit::{ActionHandler, ActionRequest, ActivationHandler, TreeUpdate};
    use accesskit_windows::{HWND, SubclassingAdapter};
    use iced::window::raw_window_handle::RawWindowHandle;
    use iced::window::{self, Window};

    use super::{FromPlatform, Published, channel};
    use crate::tree_gate::{self, Gate};

    thread_local! {
        static ADAPTERS: RefCell<HashMap<window::Id, SubclassingAdapter>> = RefCell::default();
        /// The latest trees of each window, for the moment an assistive tool first asks.
        static LATEST: RefCell<HashMap<window::Id, Vec<TreeUpdate>>> = RefCell::default();
        /// The windows whose adapter has been given the window's own tree.
        static STARTED: RefCell<HashSet<window::Id>> = RefCell::default();
        /// The shape of the trees that each window's adapter holds (`tree_gate.rs`).
        static GATES: RefCell<HashMap<window::Id, Gate>> = RefCell::default();
    }

    /// Gives the adapter one update, if it fits what the adapter holds (issue #2275). Says
    /// whether the adapter took it.
    fn hand_over(id: window::Id, update: TreeUpdate) -> bool {
        let checked = GATES.with_borrow_mut(|gates| gates.entry(id).or_default().check(&update));
        let fits = match checked {
            Ok(fits) => fits,
            Err(why) => {
                // An adapter that holds no tree yet is most likely asleep, and misses nothing.
                // In the self-check the window's tree can then point at a page that only the
                // reader has; that is not worth a line at every change.
                if started(id) {
                    tree_gate::left_out(&why);
                }
                return false;
            },
        };
        let mut used = false;
        let events = ADAPTERS.with_borrow_mut(|adapters| {
            adapters.get_mut(&id).and_then(|adapter| {
                adapter.update_if_active(|| {
                    used = true;
                    update
                })
            })
        });
        if used {
            GATES.with_borrow_mut(|gates| gates.entry(id).or_default().note(fits));
        }
        // Outside the borrow: telling the system can make it ask the window something at once,
        // on this same thread.
        if let Some(events) = events {
            events.raise();
        }
        used
    }

    fn started(id: window::Id) -> bool {
        STARTED.with_borrow(|started| started.contains(&id))
    }

    fn start(id: window::Id) {
        STARTED.with_borrow_mut(|started| started.insert(id));
    }

    fn has_adapter(id: window::Id) -> bool {
        ADAPTERS.with_borrow(|adapters| adapters.contains_key(&id))
    }

    fn notify(id: window::Id, event: FromPlatform) {
        let _ = channel().0.unbounded_send((id, event));
    }

    struct Activation(window::Id);

    impl ActivationHandler for Activation {
        fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
            // Only the window's own tree can be handed over here. Any tree of a page is sent
            // right after, when the window hears `Activated` and publishes again.
            let first = LATEST.with_borrow(|latest| {
                latest
                    .get(&self.0)
                    .and_then(|updates| updates.first().cloned())
            });
            // The adapter's trees begin with this one.
            let first = first.filter(|update| {
                let mut gate = Gate::default();
                let fits = gate.admit(update);
                if fits {
                    GATES.with_borrow_mut(|gates| gates.insert(self.0, gate));
                }
                fits
            });
            if first.is_some() {
                start(self.0);
            }
            notify(self.0, FromPlatform::Activated);
            first
        }
    }

    struct Actions(window::Id);

    impl ActionHandler for Actions {
        fn do_action(&mut self, request: ActionRequest) {
            notify(self.0, FromPlatform::Action(request));
        }
    }

    pub fn install(id: window::Id, window: &dyn Window) -> Result<bool, String> {
        let handle = window
            .window_handle()
            .map_err(|error| format!("the window has no handle: {error}"))?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Err("the window is not a Win32 window".to_owned());
        };
        let hwnd = HWND(handle.hwnd.get() as *mut c_void);
        // Panics if the window is already visible, which is why the window is opened hidden.
        let adapter = SubclassingAdapter::new(hwnd, Activation(id), Actions(id));
        ADAPTERS.with_borrow_mut(|adapters| adapters.insert(id, adapter));
        Ok(true)
    }

    pub fn remove(id: window::Id) {
        LATEST.with_borrow_mut(|latest| latest.remove(&id));
        STARTED.with_borrow_mut(|started| started.remove(&id));
        GATES.with_borrow_mut(|gates| gates.remove(&id));
        // Dropped outside the borrow: taking an adapter away can call back into the program.
        let adapter = ADAPTERS.with_borrow_mut(|adapters| adapters.remove(&id));
        drop(adapter);
    }

    pub fn publish(id: window::Id, updates: Vec<TreeUpdate>) -> Published {
        LATEST.with_borrow_mut(|latest| latest.insert(id, updates.clone()));
        if !has_adapter(id) {
            return Published::NoAdapter;
        }

        let mut sent = false;
        for (index, update) in updates.into_iter().enumerate() {
            // The trees of a page may only follow the window's tree, which holds the node they
            // hang from.
            if index > 0 && !started(id) {
                break;
            }
            let used = hand_over(id, update);
            if used && index == 0 {
                start(id);
            }
            sent |= used;
        }
        if sent {
            Published::Sent
        } else {
            Published::Waiting
        }
    }

    /// Trees of the page, after the window's own tree has been used. They are not kept for a
    /// later assistive tool: the window makes its own tree again when one asks, and the engine
    /// is asked for the page's tree again then.
    pub fn publish_page(id: window::Id, updates: Vec<TreeUpdate>) -> Published {
        if !has_adapter(id) {
            return Published::NoAdapter;
        }
        if !started(id) {
            return Published::Waiting;
        }
        let mut sent = false;
        for update in updates {
            sent |= hand_over(id, update);
        }
        if sent {
            Published::Sent
        } else {
            Published::Waiting
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use accesskit::TreeUpdate;
    use iced::window::{self, Window};

    use super::Published;

    pub fn install(_id: window::Id, _window: &dyn Window) -> Result<bool, String> {
        Ok(false)
    }

    pub fn remove(_id: window::Id) {}

    pub fn publish(_id: window::Id, _updates: Vec<TreeUpdate>) -> Published {
        Published::NoAdapter
    }

    pub fn publish_page(_id: window::Id, _updates: Vec<TreeUpdate>) -> Published {
        Published::NoAdapter
    }
}
