// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the engine does for stopping a load (rules NG1 to NG3 of
//! `docs/design/ux/broken-site.md`, and Escape of `docs/design/ux/commands.md`).

use servo::{InputEvent, KeyboardEvent};

use super::Engine;

impl Engine {
    /// Stops what the shown page is loading, as the person asks: a page that has not arrived is
    /// given up and the page shown stays, and the page shown stops loading what it still loads.
    pub fn stop(&self) {
        let view = self.view();
        view.webview.stop();
        view.shared.message.stopped();
        self.forget_escape();
    }

    /// A press of Escape was for the load that there was when it was made. Called for every new
    /// load, so that a page that answers late does not stop it.
    pub(super) fn forget_escape(&self) {
        let shared = &self.view().shared;
        shared.escape.set(None);
        shared.escape_unused.set(false);
    }

    /// The address of the page that the shown tab waits for, if it waits for one.
    pub fn pending_url(&self) -> Option<String> {
        self.view().shared.pending.borrow().clone()
    }

    /// The address of the page that the tab with this number waits for.
    pub fn pending_url_of(&self, index: usize) -> Option<String> {
        self.views.get(index)?.shared.pending.borrow().clone()
    }

    /// Gives the page a press of Escape while it loads. The page has the first say: whether it
    /// left the key alone is told by [`Engine::take_unused_escape`].
    pub fn escape_key(&self, event: KeyboardEvent) {
        let view = self.view();
        let id = view.webview.notify_input_event(InputEvent::Keyboard(event));
        view.shared.escape.set(Some(id));
    }

    /// Whether the shown page has answered a press of Escape given by [`Engine::escape_key`]
    /// without using it. True once for each such press.
    pub fn take_unused_escape(&self) -> bool {
        self.view().shared.escape_unused.take()
    }
}
