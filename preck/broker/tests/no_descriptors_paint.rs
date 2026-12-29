// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The first process has no descriptors left (issue #1372): a content process's message for
//! painting that carries one cannot be taken. The process did nothing wrong, so the message is
//! refused but does not count towards ending it. `display_list.rs` holds the other half: what
//! the sender caused is counted.
//!
//! In a file of its own, with one test: it changes the limit of the whole process.

#![cfg(target_os = "linux")]

use std::fs::File;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::unbounded;
use embedder_traits::EventLoopWaker;
use ipc_channel::ipc;
use paint_api::{CrossProcessPaintApi, PaintMessage};
use preck_broker::ProcessRecord;
use servo_base::Epoch;
use servo_base::generic_channel::{self, GenericCallback, SendError};
use servo_base::id::{
    Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId,
};
use servo_config::opts::{self, Opts};
use servo_url::ServoUrl;
use webrender_api::{IdNamespace, ImageKey};

#[path = "support/descriptor_limit.rs"]
mod descriptor_limit;

const LONG: Duration = Duration::from_secs(30);

#[derive(Clone)]
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {}
}

/// The process's way to painting as the sending end, so that a failed send is seen.
fn raw(api: &CrossProcessPaintApi) -> GenericCallback<PaintMessage> {
    let (sender, receiver) = ipc::channel::<CrossProcessPaintApi>().expect("a channel");
    sender
        .send(api.clone())
        .expect("sending the way to painting");
    receiver
        .to_opaque()
        .to::<GenericCallback<PaintMessage>>()
        .recv()
        .expect("the sending end")
}

#[test]
fn a_message_that_the_first_process_cannot_take_is_not_counted() {
    // Before anything sends a descriptor.
    descriptor_limit::raise_to(descriptor_limit::ABOVE_THE_NEIGHBOURS);
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Opts::default()
    });
    PipelineNamespace::install(PipelineNamespaceId(900));
    let record = ProcessRecord::quiet("test content process".to_owned());
    let webview = WebViewId::new(PainterId::from(IdNamespace(1)));
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: Index::new(1).expect("an index"),
    };
    let url = ServoUrl::parse("http://www.own.example/").expect("an address");
    record.hold_pipeline(page, webview, &url);
    let (painting, port) = unbounded::<Result<PaintMessage, SendError>>();
    let api = preck_broker::admit_paint(&record, painting, Box::new(NoWaker));
    let epoch_arrives = |epoch: u32| {
        api.update_epoch(webview, page, Epoch(epoch));
        match port.recv_timeout(LONG) {
            Ok(Ok(PaintMessage::UpdateEpoch { epoch: got, .. })) => assert_eq!(got.0, epoch),
            _ => panic!("epoch {epoch} did not arrive"),
        }
    };
    epoch_arrives(1);

    // An honest message that carries a descriptor: the sending end for the answer. Both ends
    // are made now, because neither can be made without a free number.
    let painting_end = raw(&api);
    let (reply, _answer) = generic_channel::channel::<ImageKey>().expect("a channel");
    // No new descriptor from here on: every number under the limit is taken. What is open
    // stays usable.
    let mut taken = Vec::new();
    while let Ok(file) = File::open("/dev/null") {
        taken.push(file);
    }
    // As many as would end a process if they counted, within the time in which they would.
    // One at a time, so that no more than one descriptor is on its way.
    let deadline = Instant::now() + LONG;
    for sent in 1..=1000 {
        painting_end
            .send(PaintMessage::GenerateImageKey(webview, reply.clone()))
            .expect("sending");
        while record.refused() < sent {
            assert!(Instant::now() < deadline, "message {sent} was not refused");
            thread::sleep(Duration::from_millis(1));
        }
    }
    drop(taken);

    assert_eq!(record.refused(), 1000);
    let refusal = &record.refusals()[0];
    assert_eq!(
        (refusal.channel, refusal.message),
        ("paint", "(unreadable)")
    );
    assert!(
        refusal.reason.contains(ipc_channel::RECEIVERS_FAULT),
        "{}",
        refusal.reason
    );
    assert_eq!(record.why_to_end(LONG), None);
    // The gate goes on.
    epoch_arrives(2);
}
