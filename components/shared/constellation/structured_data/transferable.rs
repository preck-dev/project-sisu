/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! This module contains implementations in script that are transferable as per
//! <https://html.spec.whatwg.org/multipage/#transferable-objects>. The implementations are here
//! instead of in script as they need to be passed through the Constellation.

use std::collections::VecDeque;

use malloc_size_of_derive::MallocSizeOf;
use serde::{Deserialize, Serialize};
use servo_base::id::MessagePortId;
use strum::EnumIter;

use crate::PortMessageTask;

#[derive(Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct TransformStreamData {
    pub readable: (MessagePortId, MessagePortImpl),
    pub writable: (MessagePortId, MessagePortImpl),
}

/// All the DOM interfaces that can be transferred.
#[derive(Clone, Copy, Debug, EnumIter)]
pub enum Transferrable {
    /// The `ImageBitmap` interface.
    ImageBitmap,
    /// The `MessagePort` interface.
    MessagePort,
    /// The `OffscreenCanvas` interface.
    OffscreenCanvas,
    /// The `ReadableStream` interface.
    ReadableStream,
    /// The `WritableStream` interface.
    WritableStream,
    /// The `TransformStream` interface.
    TransformStream,
}

#[derive(Debug, Deserialize, MallocSizeOf, Serialize)]
enum MessagePortState {
    /// <https://html.spec.whatwg.org/multipage/#detached>
    Detached,
    /// <https://html.spec.whatwg.org/multipage/#port-message-queue>
    /// The message-queue of this port is enabled,
    /// the boolean represents awaiting completion of a transfer.
    Enabled(bool),
    /// <https://html.spec.whatwg.org/multipage/#port-message-queue>
    /// The message-queue of this port is disabled,
    /// the boolean represents awaiting completion of a transfer.
    Disabled(bool),
}

#[derive(Debug, Deserialize, MallocSizeOf, Serialize)]
/// The data and logic backing the DOM managed MessagePort.
pub struct MessagePortImpl {
    /// The current state of the port.
    state: MessagePortState,

    /// <https://html.spec.whatwg.org/multipage/#entangle>
    entangled_port: Option<MessagePortId>,

    /// <https://html.spec.whatwg.org/multipage/#port-message-queue>
    message_buffer: Option<VecDeque<PortMessageTask>>,

    /// How many of the buffered messages the port had when it was last sent off by a global
    /// that had it in full. What waited for it meanwhile came after these (#1760).
    carried: usize,

    /// The UUID of this port.
    message_port_id: MessagePortId,
}

impl MessagePortImpl {
    /// Create a new messageport impl.
    pub fn new(port_id: MessagePortId) -> MessagePortImpl {
        MessagePortImpl {
            state: MessagePortState::Disabled(false),
            entangled_port: None,
            message_buffer: None,
            carried: 0,
            message_port_id: port_id,
        }
    }

    /// The messages that are buffered in the port.
    pub(crate) fn buffered_tasks(&self) -> impl Iterator<Item = &PortMessageTask> {
        self.message_buffer.iter().flatten()
    }

    /// Call `visit` with the port's own number and with those of the ports that the messages
    /// waiting inside it carry ([`StructuredSerializedData::for_each_port`]).
    pub fn for_each_port(&self, visit: &mut dyn FnMut(MessagePortId)) {
        visit(self.message_port_id);
        for task in self.buffered_tasks() {
            task.data.for_each_port(visit);
        }
    }

    /// Get the Id.
    pub fn message_port_id(&self) -> &MessagePortId {
        &self.message_port_id
    }

    /// Maybe get the Id of the entangled port.
    pub fn entangled_port_id(&self) -> Option<MessagePortId> {
        self.entangled_port
    }

    /// <https://html.spec.whatwg.org/multipage/#disentangle>
    pub fn disentangle(&mut self) -> Option<MessagePortId> {
        self.entangled_port.take()
    }

    /// <https://html.spec.whatwg.org/multipage/#entangle>
    pub fn entangle(&mut self, other_id: MessagePortId) {
        self.entangled_port = Some(other_id);
    }

    /// Is this port enabled?
    pub fn enabled(&self) -> bool {
        matches!(self.state, MessagePortState::Enabled(_))
    }

    /// Mark this port as having been shipped.
    /// <https://html.spec.whatwg.org/multipage/#has-been-shipped>
    ///
    /// Returns what a global that still waits for the transfer to be completed has taken in
    /// meanwhile. That is newer than what waits for the port elsewhere, which the next global
    /// is sent only on arrival, so it cannot travel in the port: the caller sends it there too.
    #[must_use]
    pub fn set_has_been_shipped(&mut self) -> VecDeque<PortMessageTask> {
        let mut taken_in = VecDeque::new();
        if matches!(
            self.state,
            MessagePortState::Enabled(true) | MessagePortState::Disabled(true)
        ) {
            if let Some(buffer) = self.message_buffer.as_mut() {
                taken_in = buffer.split_off(self.carried.min(buffer.len()));
            }
        } else {
            self.carried = self.message_buffer.as_ref().map_or(0, VecDeque::len);
        }
        match self.state {
            MessagePortState::Detached => {
                panic!("Messageport set_has_been_shipped called in detached state")
            },
            MessagePortState::Enabled(_) => self.state = MessagePortState::Enabled(true),
            MessagePortState::Disabled(_) => self.state = MessagePortState::Disabled(true),
        }
        taken_in
    }

    /// Handle the completion of the transfer,
    /// this is data received from the constellation.
    pub fn complete_transfer(&mut self, tasks: VecDeque<PortMessageTask>) {
        match self.state {
            MessagePortState::Detached => return,
            MessagePortState::Enabled(_) => self.state = MessagePortState::Enabled(false),
            MessagePortState::Disabled(_) => self.state = MessagePortState::Disabled(false),
        }

        // Note: these are the tasks that were buffered while the transfer was ongoing,
        // hence they need to execute after those that the port was sent off with, and before
        // those that have reached this global since.
        // The global will call `start` if we are enabled,
        // which will add tasks on the event-loop to dispatch incoming messages.
        match self.message_buffer {
            Some(ref mut incoming_buffer) => {
                let newer = incoming_buffer.split_off(self.carried.min(incoming_buffer.len()));
                incoming_buffer.extend(tasks);
                incoming_buffer.extend(newer);
            },
            None => self.message_buffer = Some(tasks),
        }
        self.carried = 0;
    }

    /// A message was received from our entangled port,
    /// returns an optional task to be dispatched.
    pub fn handle_incoming(&mut self, task: PortMessageTask) -> Option<PortMessageTask> {
        let should_dispatch = match self.state {
            MessagePortState::Detached => return None,
            MessagePortState::Enabled(in_transfer) => !in_transfer,
            MessagePortState::Disabled(_) => false,
        };

        if should_dispatch {
            Some(task)
        } else {
            match self.message_buffer {
                Some(ref mut buffer) => {
                    buffer.push_back(task);
                },
                None => {
                    let mut queue = VecDeque::new();
                    queue.push_back(task);
                    self.message_buffer = Some(queue);
                },
            }
            None
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-messageport-start>
    /// returns an optional queue of tasks that were buffered while the port was disabled.
    pub fn start(&mut self) -> Option<VecDeque<PortMessageTask>> {
        match self.state {
            MessagePortState::Detached => return None,
            MessagePortState::Enabled(_) => {},
            MessagePortState::Disabled(in_transfer) => {
                self.state = MessagePortState::Enabled(in_transfer);
            },
        }
        if let MessagePortState::Enabled(true) = self.state {
            return None;
        }
        self.message_buffer.take()
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-messageport-close>
    pub fn close(&mut self) {
        // Step 1
        self.state = MessagePortState::Detached;
    }
}

#[derive(Debug, Deserialize, MallocSizeOf, Serialize)]
/// A struct supporting the transfer of OffscreenCanvas, which loosely
/// corresponds to the dataHolder in
/// <https://html.spec.whatwg.org/multipage/#the-offscreencanvas-interface:offscreencanvas-16>
pub struct TransferableOffscreenCanvas {
    pub width: u64,
    pub height: u64,
}

#[cfg(test)]
mod tests {
    use servo_base::id::{PipelineNamespace, PipelineNamespaceId};
    use servo_url::ServoUrl;

    use super::*;
    use crate::StructuredSerializedData;

    /// A message that is told from others by its origin.
    fn message(host: &str) -> PortMessageTask {
        PortMessageTask {
            origin: ServoUrl::parse(&format!("https://{host}/"))
                .unwrap()
                .origin(),
            data: StructuredSerializedData::default(),
        }
    }

    #[test]
    fn what_waited_goes_between_what_the_port_was_sent_off_with_and_what_came_since() {
        PipelineNamespace::install(PipelineNamespaceId(1));
        let mut port = MessagePortImpl::new(MessagePortId::new());

        assert!(port.handle_incoming(message("first")).is_none());
        assert!(port.set_has_been_shipped().is_empty());
        assert!(port.handle_incoming(message("newer")).is_none());
        port.complete_transfer(VecDeque::from([message("waited")]));

        let got: Vec<_> = port
            .start()
            .into_iter()
            .flatten()
            .map(|task| task.origin)
            .collect();
        let expected = ["first", "waited", "newer"].map(|host| message(host).origin);
        assert_eq!(got, expected);
    }

    #[test]
    fn what_a_global_took_in_while_it_waited_does_not_travel_in_the_port() {
        PipelineNamespace::install(PipelineNamespaceId(2));
        let mut port = MessagePortImpl::new(MessagePortId::new());
        let origins = |tasks: VecDeque<PortMessageTask>| -> Vec<_> {
            tasks.into_iter().map(|task| task.origin).collect()
        };

        assert!(port.handle_incoming(message("first")).is_none());
        assert!(port.set_has_been_shipped().is_empty());
        // The next global, which waits for its completion, takes one in and sends the port on.
        assert!(port.handle_incoming(message("local")).is_none());
        let taken_in = port.set_has_been_shipped();
        assert_eq!(origins(taken_in), [message("local").origin]);

        port.complete_transfer(VecDeque::from([message("waited")]));
        let got = origins(port.start().unwrap_or_default());
        assert_eq!(got, ["first", "waited"].map(|host| message(host).origin));
    }
}
