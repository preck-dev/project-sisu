// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How the objects of a WebGL context give their graphics memory back (issue #1671).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use script_bindings::script_runtime::during_gc_collection;
use servo_canvas_traits::webgl::{WebGLCommand, WebGLMsgSender};

use crate::dom::send_to_drawing_thread;
use crate::dom::webgl::webglrenderingcontext::{Operation, capture_webgl_backtrace};

/// Sends the commands of one context's objects, also those of their `Drop`.
///
/// The collector runs that `Drop`, where the context cannot be asked for (it may be freed already)
/// and nothing is to be sent (issue #1449). So the context and its objects share this, which is
/// not the collector's. What a `Drop` wants deleted waits here until the global's next
/// `perform_a_dom_garbage_collection_checkpoint`, or until the context makes another object.
pub(crate) struct WebGLObjectSender {
    sender: WebGLMsgSender,
    /// The context's objects went with it, and the first process refuses a command for a context
    /// that is gone.
    context_is_gone: Cell<bool>,
    waiting: RefCell<Vec<WebGLCommand>>,
}

impl WebGLObjectSender {
    pub(crate) fn new(sender: WebGLMsgSender) -> Rc<Self> {
        Rc::new(Self {
            sender,
            context_is_gone: Cell::new(false),
            waiting: Default::default(),
        })
    }

    pub(crate) fn send(&self, command: WebGLCommand, fallibility: Operation) {
        if self.context_is_gone.get() {
            return;
        }
        if during_gc_collection() {
            self.waiting.borrow_mut().push(command);
            return;
        }
        let result =
            send_to_drawing_thread(|| self.sender.send(command, capture_webgl_backtrace()));
        // The context finds out at its own next send or answer that it is lost.
        if let Err(error) = result &&
            matches!(fallibility, Operation::Infallible)
        {
            warn!("Could not send to the WebGL thread: {error}");
        }
    }

    /// Sends what was freed since the last time. Not to be called while the collector frees.
    pub(crate) fn send_waiting(&self) {
        for command in self.waiting.take() {
            self.send(command, Operation::Fallible);
        }
    }

    /// From now on nothing is sent. For the `Drop` of the context.
    pub(crate) fn context_goes(&self) {
        self.context_is_gone.set(true);
        self.waiting.take();
    }
}
