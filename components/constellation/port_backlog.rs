// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The messages that wait for a port that is on its way (check 56, #728,
//! docs/design/process-broker/728-messages-for-a-port.md).

use std::collections::VecDeque;
#[cfg(feature = "multiprocess")]
use std::sync::Arc;

use servo_constellation_traits::PortMessageTask;

/// Who a message that is to wait is counted against.
#[derive(Clone)]
pub(crate) enum PortSender {
    /// A thread of this process: there is no boundary, and nothing is bounded.
    Unbounded,
    /// A content process: what it sends is counted against it.
    #[cfg(feature = "multiprocess")]
    Process(Arc<preck_broker::ProcessRecord>),
    /// A content process that is gone: nothing more of it is kept.
    #[cfg(feature = "multiprocess")]
    Gone,
}

impl std::fmt::Debug for PortSender {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            PortSender::Unbounded => "Unbounded",
            #[cfg(feature = "multiprocess")]
            PortSender::Process(_) => "Process",
            #[cfg(feature = "multiprocess")]
            PortSender::Gone => "Gone",
        })
    }
}

impl PortSender {
    /// Whose share of what may wait a message of this sender takes: that of `keeper`, the
    /// process that keeps the port on its way, if there is one. So a port that does not arrive
    /// takes nothing from what its sender posts to other ports.
    pub(crate) fn counted_against(self, keeper: Option<PortSender>) -> PortSender {
        keeper.unwrap_or(self)
    }
}

/// The messages that wait for one port, in the order that they came.
#[derive(Debug, Default)]
pub(crate) struct PortBacklog {
    tasks: VecDeque<PortMessageTask>,
    /// What the messages are counted as, given back with this.
    #[cfg(feature = "multiprocess")]
    held: Vec<preck_broker::HeldPortMessage>,
}

impl PortBacklog {
    /// Keep `task`, unless its sender has too much waiting already.
    pub(crate) fn push(&mut self, task: PortMessageTask, sender: &PortSender) {
        if self.count(&task, sender) {
            self.tasks.push_back(task);
        }
    }

    /// Put back before the others what a global was given and could not take. It is counted
    /// again, as what is pushed is: against `sender`, which is the process that keeps the port on
    /// its way, or the global's own if that is not known.
    pub(crate) fn put_back(&mut self, older: VecDeque<PortMessageTask>, sender: &PortSender) {
        let mut kept: VecDeque<_> = older
            .into_iter()
            .filter(|task| self.count(task, sender))
            .collect();
        kept.append(&mut self.tasks);
        self.tasks = kept;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }

    /// The messages, for the global that takes the port. They are no longer counted.
    pub(crate) fn into_tasks(self) -> VecDeque<PortMessageTask> {
        self.tasks
    }

    #[cfg(not(feature = "multiprocess"))]
    fn count(&mut self, _task: &PortMessageTask, _sender: &PortSender) -> bool {
        true
    }

    #[cfg(feature = "multiprocess")]
    fn count(&mut self, task: &PortMessageTask, sender: &PortSender) -> bool {
        let record = match sender {
            PortSender::Unbounded => return true,
            PortSender::Process(record) => record,
            PortSender::Gone => return false,
        };
        let (bytes, shared) = weight(task);
        match record.hold_port_message(bytes, shared) {
            Some(held) => {
                self.held.push(held);
                true
            },
            None => false,
        }
    }
}

/// How many pieces of shared memory one message to a global carries at the most: a message of
/// `ipc-channel` takes 64 descriptors, and its sender panics with more.
pub(crate) const MOST_SHARED_IN_ONE_MESSAGE: usize = 32;

/// Leave in `tasks` those that go with a transfer, in which there is `room` for that many pieces
/// of shared memory more, and give back the ones after them, which are sent one by one.
pub(crate) fn what_goes_after(
    tasks: &mut VecDeque<PortMessageTask>,
    room: &mut usize,
) -> VecDeque<PortMessageTask> {
    let fitting = tasks
        .iter()
        .take_while(|task| {
            let mut shared = 0;
            task.data.for_each_shared_memory(&mut |_| shared += 1);
            let fits = shared <= *room;
            if fits {
                *room -= shared;
            }
            fits
        })
        .count();
    if fitting < tasks.len() {
        // Nothing of a later port may go before these.
        *room = 0;
    }
    tasks.split_off(fitting)
}

/// The bytes that `task` holds, shared memory included, and how many pieces of shared memory,
/// those of the messages inside the ports that it carries included.
#[cfg(feature = "multiprocess")]
fn weight(task: &PortMessageTask) -> (usize, usize) {
    use malloc_size_of::MallocSizeOf;

    let mut bytes = size_of::<PortMessageTask>();
    profile_traits::mem::perform_memory_report(|ops| bytes += task.size_of(ops));
    let mut shared = 0;
    task.data.for_each_shared_memory(&mut |length| {
        bytes = bytes.saturating_add(length);
        shared += 1;
    });
    (bytes, shared)
}

#[cfg(all(test, feature = "multiprocess"))]
mod tests {
    use servo_base::id::{ImageBitmapId, MessagePortId, PipelineNamespace, PipelineNamespaceId};
    use servo_constellation_traits::{
        MessagePortImpl, SerializableImageBitmap, StructuredSerializedData,
    };
    use servo_url::ServoUrl;

    use super::*;

    const WIDTH: u32 = 256;

    fn message(data: StructuredSerializedData) -> PortMessageTask {
        PortMessageTask {
            origin: ServoUrl::parse("https://example.com/").unwrap().origin(),
            data,
        }
    }

    fn pictures(number: usize) -> PortMessageTask {
        let bitmaps = (0..number)
            .map(|_| {
                let bitmap = SerializableImageBitmap {
                    bitmap_data: pixels::SharedSnapshot::cleared(euclid::Size2D::new(WIDTH, WIDTH)),
                };
                (ImageBitmapId::new(), bitmap)
            })
            .collect();
        message(StructuredSerializedData {
            transferred_image_bitmaps: Some(bitmaps),
            ..Default::default()
        })
    }

    #[test]
    fn a_picture_weighs_its_shared_memory_also_inside_a_port() {
        PipelineNamespace::install(PipelineNamespaceId(1));
        let pixel_bytes = (WIDTH * WIDTH * 4) as usize;

        let (bytes, shared) = weight(&pictures(2));
        assert_eq!(shared, 2);
        assert!(bytes >= 2 * pixel_bytes, "{bytes}");
        // The queue to the receiving process is told that it is a port's.
        let measured = servo_base::generic_channel::measure_answer(&message(Default::default()));
        assert!(measured.port_regions.is_some());
        // Pictures travel as bytes, counted once, and the queue holds a region for each.
        let measured = servo_base::generic_channel::measure_answer(&pictures(2));
        assert_eq!(measured.port_regions, Some(2));
        assert!(
            (2 * pixel_bytes..3 * pixel_bytes).contains(&measured.bytes),
            "{}",
            measured.bytes
        );

        // A port that is sent on with its buffer.
        let id = MessagePortId::new();
        let mut port = MessagePortImpl::new(id);
        port.complete_transfer(VecDeque::from([pictures(3)]));
        let (bytes, shared) = weight(&message(StructuredSerializedData {
            ports: Some([(id, port)].into_iter().collect()),
            ..Default::default()
        }));
        assert_eq!(shared, 3);
        assert!(bytes >= 3 * pixel_bytes, "{bytes}");

        let (bytes, shared) = weight(&message(StructuredSerializedData {
            serialized: vec![0; 10_000],
            ..Default::default()
        }));
        assert_eq!(shared, 0);
        assert!(bytes >= 10_000, "{bytes}");
    }

    #[test]
    fn a_transfer_takes_no_more_pictures_than_a_message_can() {
        PipelineNamespace::install(PipelineNamespaceId(1));
        let mut tasks: VecDeque<_> = (0..MOST_SHARED_IN_ONE_MESSAGE + 3)
            .map(|_| pictures(1))
            .collect();
        tasks.push_back(message(Default::default()));
        let mut room = MOST_SHARED_IN_ONE_MESSAGE;
        let after = what_goes_after(&mut tasks, &mut room);
        assert_eq!(tasks.len(), MOST_SHARED_IN_ONE_MESSAGE);
        // The ones after keep their order, a message without a picture too.
        assert_eq!(after.len(), 4);
        // And no picture of another port goes before them.
        let mut tasks = VecDeque::from([pictures(1)]);
        assert_eq!(what_goes_after(&mut tasks, &mut room).len(), 1);
        assert!(tasks.is_empty());
    }

    #[test]
    fn what_does_not_fit_is_not_kept() {
        PipelineNamespace::install(PipelineNamespaceId(1));
        let record = preck_broker::ProcessRecord::quiet("process");
        let sender = PortSender::Process(Arc::clone(&record));
        let mut backlog = PortBacklog::default();
        for _ in 0..preck_broker::MOST_WAITING_PORT_MESSAGES + 5 {
            backlog.push(message(Default::default()), &sender);
        }
        assert_eq!(record.refusals().len(), 5);

        // What is put back is counted again, and what no longer fits is dropped.
        let returned = VecDeque::from([message(Default::default())]);
        backlog.put_back(returned, &sender);
        backlog.push(message(Default::default()), &PortSender::Gone);
        assert_eq!(
            backlog.into_tasks().len(),
            preck_broker::MOST_WAITING_PORT_MESSAGES
        );
    }

    #[test]
    fn a_port_on_its_way_takes_from_the_share_of_who_keeps_it_there() {
        PipelineNamespace::install(PipelineNamespaceId(1));
        let poster = preck_broker::ProcessRecord::quiet("poster");
        let keeper = preck_broker::ProcessRecord::quiet("keeper");
        let from = PortSender::Process(Arc::clone(&poster));
        let kept_by_other = from
            .clone()
            .counted_against(Some(PortSender::Process(Arc::clone(&keeper))));
        let mut kept = PortBacklog::default();
        for _ in 0..preck_broker::MOST_WAITING_PORT_MESSAGES + 5 {
            kept.push(message(Default::default()), &kept_by_other);
        }
        assert_eq!(keeper.refusals().len(), 5);

        // Another port of the same poster still takes what it posts.
        let mut own = PortBacklog::default();
        own.push(message(Default::default()), &from.counted_against(None));
        assert_eq!(own.into_tasks().len(), 1);
        assert_eq!(poster.refusals().len(), 0);
    }
}
