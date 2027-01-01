// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! #719: what a content process sends to painting faster than painting takes it does not pile up
//! in the first process.

#![cfg(target_os = "linux")]

use std::sync::{Arc, Once};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, unbounded};
use embedder_traits::EventLoopWaker;
use ipc_channel::ipc;
use paint_api::{
    CrossProcessPaintApi, ImageUpdate, PaintMessage, PipelineExitSource, SerializableImageData,
};
use preck_broker::ProcessRecord;
use servo_base::Epoch;
use servo_base::generic_channel::{GenericCallback, GenericSharedMemory, SendError};
use servo_base::id::{
    Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId,
};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::units::DeviceIntSize;
use webrender_api::{IdNamespace, ImageDescriptor, ImageDescriptorFlags, ImageFormat, ImageKey};

/// The bytes of one picture.
const EACH: usize = 1 << 20;
const BOUND: usize = 32 << 20;
/// Pictures that `Gate:paint` passes on before it waits, two halves of 16 MiB, and one in hand.
const PASSED_ON: usize = 17;

#[derive(Clone)]
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {}
}

struct Process {
    record: Arc<ProcessRecord>,
    /// The sending end, as the process has it.
    sender: GenericCallback<PaintMessage>,
    painting: Receiver<Result<PaintMessage, SendError>>,
    webview: WebViewId,
    page: PipelineId,
    /// Kept so that the gate is not closed.
    _api: CrossProcessPaintApi,
}

fn process(bytes: usize, messages: usize) -> Process {
    static OPTS: Once = Once::new();
    OPTS.call_once(|| {
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        });
    });
    PipelineNamespace::install(PipelineNamespaceId(719));
    let record = ProcessRecord::quiet("painting");
    record.bound_painting_waits_for_testing(bytes, messages);
    let webview = WebViewId::new(PainterId::from(IdNamespace(21)));
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: Index::new(1).expect("an index"),
    };
    let url = ServoUrl::parse("http://own.example/").expect("an address");
    record.hold_pipeline(page, webview, &url);
    record.hold_image_keys((0..256).map(key));
    let (painting_sender, painting) = unbounded();
    let api = preck_broker::admit_paint(&record, painting_sender, Box::new(NoWaker));
    let (there, here) = ipc::channel::<CrossProcessPaintApi>().expect("a channel");
    there
        .send(api.clone())
        .expect("sending the way to painting");
    let sender = here
        .to_opaque()
        .to::<GenericCallback<PaintMessage>>()
        .recv()
        .expect("the sending end");
    Process {
        record,
        sender,
        painting,
        webview,
        page,
        _api: api,
    }
}

fn key(number: u32) -> ImageKey {
    ImageKey::new(IdNamespace(21), number)
}

impl Process {
    fn send(&self, message: PaintMessage) {
        self.sender.send(message).expect("the channel is open");
    }

    fn update(&self, update: ImageUpdate) {
        let painter = PainterId::from(IdNamespace(21));
        self.send(PaintMessage::UpdateImages(
            painter,
            std::iter::once(update).collect(),
        ));
    }

    fn add_picture(&self, number: u32) {
        let descriptor = ImageDescriptor {
            format: ImageFormat::BGRA8,
            size: DeviceIntSize::new(512, 512),
            stride: None,
            offset: 0,
            flags: ImageDescriptorFlags::empty(),
        };
        self.update(ImageUpdate::AddImage(
            key(number),
            descriptor,
            SerializableImageData::Raw(GenericSharedMemory::from_byte(0, EACH)),
            false,
        ));
    }

    fn epoch(&self, epoch: u32) {
        self.send(PaintMessage::UpdateEpoch {
            webview_id: self.webview,
            pipeline_id: self.page,
            epoch: Epoch(epoch),
        });
    }

    /// Wait until the router has read everything: no further refusal for a while.
    fn settled(&self, at_least: usize) {
        let end = Instant::now() + Duration::from_secs(60);
        let mut last = usize::MAX;
        loop {
            let refused = self.record.refused();
            if refused >= at_least && refused == last {
                return;
            }
            assert!(Instant::now() < end, "only {refused} refused");
            last = refused;
            thread::sleep(Duration::from_millis(500));
        }
    }

    /// Painting takes what comes until the epoch `last`: the keys of the pictures added and
    /// deleted.
    fn take_until(&self, last: u32) -> (Vec<ImageKey>, Vec<ImageKey>) {
        let (mut added, mut deleted) = (Vec::new(), Vec::new());
        loop {
            match self.painting.recv_timeout(Duration::from_secs(60)) {
                Ok(Ok(PaintMessage::UpdateImages(_, updates))) => {
                    for update in updates {
                        match update {
                            ImageUpdate::AddImage(key, ..) => added.push(key),
                            ImageUpdate::DeleteImage(key) => deleted.push(key),
                            _ => panic!("another update"),
                        }
                    }
                },
                Ok(Ok(PaintMessage::UpdateEpoch { epoch, .. })) if epoch.0 == last => {
                    return (added, deleted);
                },
                // Dropping it is the answer.
                Ok(Ok(PaintMessage::TakenByPainting(..))) => {},
                Ok(Ok(PaintMessage::UpdateEpoch { .. })) => {},
                _ => panic!("the epoch {last} did not arrive"),
            }
        }
    }
}

#[test]
fn pictures_that_painting_does_not_take_are_bounded() {
    let process = process(BOUND, 1 << 20);
    for number in 0..100 {
        process.add_picture(number);
    }
    process.settled(100 - BOUND / EACH - PASSED_ON);
    // Only a part of them is in painting's queue, with the markers.
    assert!(process.painting.len() <= PASSED_ON + 2);
    // What gives something back is not dropped, and this is the oldest picture. A small message
    // still fits beside the pictures, so leave no room at all while it is read.
    let refused = process.record.refused();
    process.record.bound_painting_waits_for_testing(BOUND, 0);
    // An empty one gives nothing back and is dropped: `take_until` fails at it.
    process.send(PaintMessage::RemoveFonts(
        PainterId::from(IdNamespace(21)),
        Vec::new(),
        Vec::new(),
    ));
    process.update(ImageUpdate::DeleteImage(key(0)));
    process.settled(refused + 2);
    process
        .record
        .bound_painting_waits_for_testing(BOUND, 1 << 20);
    process.epoch(1);
    let (added, deleted) = process.take_until(1);
    assert!(
        (BOUND / EACH - 1..=BOUND / EACH + PASSED_ON).contains(&added.len()),
        "{} pictures waited",
        added.len()
    );
    assert_eq!(added.len() + refused, 100);
    assert_eq!(deleted, [key(0)]);
    // The process lives, and what is taken is not counted any more.
    assert_eq!(process.record.why_to_end(Duration::ZERO), None);
    for number in 100..130 {
        process.add_picture(number);
        process.epoch(number);
        assert_eq!(process.take_until(number).0, [key(number)]);
    }
    // A page that has gone gives back all that it had.
    process.record.bound_painting_waits_for_testing(BOUND, 0);
    process.send(PaintMessage::PipelineExited(
        process.webview,
        process.page,
        PipelineExitSource::Script,
    ));
    loop {
        match process.painting.recv_timeout(Duration::from_secs(60)) {
            Ok(Ok(PaintMessage::PipelineExited(..))) => break,
            Ok(Ok(PaintMessage::TakenByPainting(..))) => {},
            _ => panic!("the exit of the page did not arrive"),
        }
    }
}

#[test]
fn small_messages_that_painting_does_not_take_are_bounded_in_number() {
    const SENT: usize = 20_000;
    const BOUND_OF_MESSAGES: usize = 100;
    /// Two halves of 8,192, and one in hand.
    const PASSED_ON: usize = 8193;
    let process = process(1 << 30, BOUND_OF_MESSAGES);
    for epoch in 0..SENT {
        // No faster than the gate passes them on, until it waits.
        if epoch % 50 == 0 {
            thread::sleep(Duration::from_millis(2));
        }
        process.epoch(epoch as u32);
    }
    process.settled(SENT - BOUND_OF_MESSAGES - PASSED_ON);
    assert!(process.painting.len() <= PASSED_ON + 2);
}

#[test]
fn a_page_whose_pictures_are_taken_loses_none() {
    // More in all than may wait at a time.
    let process = process(BOUND, 1 << 20);
    for number in 0..100 {
        process.add_picture(number);
        process.epoch(number);
        assert_eq!(process.take_until(number).0, [key(number)]);
    }
    assert_eq!(process.record.refused(), 0);
}
