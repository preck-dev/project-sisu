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
use embedder_traits::{EventLoopWaker, ViewportDetails};
use ipc_channel::ipc;
use paint_api::display_list::{
    AxesScrollSensitivity, PaintDisplayListInfo, ScrollTreeNode, ScrollType,
};
use paint_api::{
    CrossProcessPaintApi, ImageUpdate, PaintMessage, PipelineExitSource,
    SerializableDisplayListPayload, SerializableImageData,
};
use preck_broker::{PaintingTotal, ProcessRecord};
use servo_base::Epoch;
use servo_base::generic_channel::{self, GenericCallback, GenericSharedMemory, SendError, channel};
use servo_base::id::{
    Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId,
};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::units::{DeviceIntSize, LayoutRect, LayoutVector2D};
use webrender_api::{
    DisplayListBuilder, ExternalScrollId, FontInstanceKey, FontKey, IdNamespace, ImageDescriptor,
    ImageDescriptorFlags, ImageFormat, ImageKey,
};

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
    let record = ProcessRecord::quiet("painting");
    record.bound_painting_waits_for_testing(bytes, messages);
    process_of(record)
}

/// The same for a record that the test has made.
fn process_of(record: Arc<ProcessRecord>) -> Process {
    // Once for each thread of a test, which may make more than one process.
    thread_local!(static NAMESPACE: () = PipelineNamespace::install(PipelineNamespaceId(719)));
    NAMESPACE.with(|()| ());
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

    /// Painting takes all that comes until nothing is counted as waiting.
    fn drain(&self) {
        let end = Instant::now() + Duration::from_secs(60);
        while self.record.painting_waits_for_testing().1 != 0 {
            // Dropping what is taken lets the gate go on.
            let _ = self.painting.recv_timeout(Duration::from_millis(50));
            assert!(Instant::now() < end, "the queue was not emptied");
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
fn what_waits_for_painting_of_all_processes_is_bounded_and_each_has_its_least() {
    const ALL: usize = 32 << 20;
    const LEAST: usize = 4 << 20;
    // Each picture is a little more than `EACH`, so one less than these fit.
    const OF_ALL: usize = ALL / EACH - 1;
    const OF_ONE: usize = LEAST / EACH - 1;
    let total = PaintingTotal::of(ALL, LEAST);
    // The first makes the options that every record needs.
    let _options = process(BOUND, 1);
    let shared = || {
        let record = ProcessRecord::quiet_with_painting_total("painting", Arc::clone(&total));
        process_of(record)
    };
    // Two halves of 8 MiB go to painting, and then the gate waits: all that follows is queued.
    let block = |process: &Process| {
        for number in 0..16 {
            process.add_picture(number);
        }
        process.counted(0);
    };
    let fill = |process: &Process, waiting: usize| {
        let refused = process.record.refused();
        for number in 16..116 {
            process.add_picture(number);
        }
        process.settled(refused + 100 - waiting);
        assert_eq!(process.record.painting_waits_for_testing().1, waiting);
    };
    let (first, second) = (shared(), shared());
    block(&first);
    block(&second);
    fill(&first, OF_ALL);
    // The total is full, and the second still has its least.
    fill(&second, OF_ONE);
    assert!(total.waiting_for_testing() <= ALL + LEAST);
    // What painting takes is free again.
    first.drain();
    second.drain();
    assert_eq!(total.waiting_for_testing(), 0);
    let third = shared();
    block(&third);
    fill(&third, OF_ALL);
    // And so is what waited of a process that has gone.
    drop(third);
    let end = Instant::now() + Duration::from_secs(60);
    while total.waiting_for_testing() != 0 {
        assert!(
            Instant::now() < end,
            "{} bytes",
            total.waiting_for_testing()
        );
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_small_computer_gives_painting_a_quarter_of_its_memory() {
    const GIB: usize = 1 << 30;
    let bounds =
        |memory: Option<u64>| PaintingTotal::for_a_computer_with(memory).bounds_for_testing();
    assert_eq!(bounds(None), (2 * GIB, GIB));
    assert_eq!(bounds(Some(32 << 30)), (2 * GIB, GIB));
    assert_eq!(bounds(Some(8 << 30)), (2 * GIB, GIB));
    assert_eq!(bounds(Some(4 << 30)), (GIB, GIB / 2));
    assert_eq!(bounds(Some(1 << 30)), (GIB / 4, GIB / 8));

    // A process's own bound is what the total says: on a computer with 1 GiB, 128 MiB.
    // The first makes the options that every record needs.
    let _options = process(BOUND, 1);
    let record = ProcessRecord::quiet_with_painting_total(
        "small computer",
        PaintingTotal::for_a_computer_with(Some(1 << 30)),
    );
    assert_eq!(record.painting_bound_for_testing(), GIB / 8);
}

#[test]
fn what_cannot_reach_the_gate_is_not_counted() {
    let total = PaintingTotal::of(64 << 20, 1 << 20);
    // The first makes the options that every record needs.
    let _options = process(BOUND, 1);
    let mut process = process_of(ProcessRecord::quiet_with_painting_total(
        "gone",
        Arc::clone(&total),
    ));
    // Painting has gone, and with the first message the thread of the gate ends, as if it had
    // never been started.
    process.painting = unbounded().1;
    process.add_picture(1);
    thread::sleep(Duration::from_millis(500));
    for number in 2..20 {
        process.add_picture(number);
    }
    thread::sleep(Duration::from_millis(500));
    assert_eq!(process.record.painting_waits_for_testing(), (0, 0));
    assert_eq!(total.waiting_for_testing(), 0);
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
fn display_lists_count_by_what_their_information_holds() {
    const LISTS: usize = 40;
    const NODES: usize = 10_000;
    /// The bytes that the gate passes on before it puts a marker.
    const HALF: usize = 8 << 20;
    let process = process(1 << 30, 1 << 20);
    let (view, page) = (process.webview, process.page);
    let way = process.sender.clone();
    // Sending waits for the gate, which waits for painting.
    let sending = thread::spawn(move || {
        for epoch in 0..LISTS {
            send_display_list(&way, view, page, epoch as u32, NODES);
        }
    });
    let mut passed_on = 0;
    loop {
        thread::sleep(Duration::from_secs(2));
        let now = process.painting.len();
        if now != 0 && now == passed_on {
            break;
        }
        passed_on = now;
    }
    // Two halves, each of which may be one list over, and the markers.
    let each_half = HALF / (NODES * size_of::<ScrollTreeNode>()) + 1;
    assert!(
        passed_on <= 2 * each_half + 2,
        "{passed_on} messages are with painting"
    );
    // Painting takes them: none was dropped.
    for epoch in 0..LISTS {
        match process.next() {
            PaintMessage::DisplayListReceived {
                display_list_info, ..
            } => assert_eq!(display_list_info.epoch.0, epoch as u32),
            arrived => panic!("{}", <&str>::from(&arrived)),
        }
    }
    sending.join().expect("all lists were sent");
    assert_eq!(process.record.refused(), 0);
}

/// A display list with no items, whose information has so many more scroll frames.
fn send_display_list(
    way: &GenericCallback<PaintMessage>,
    webview: WebViewId,
    page: PipelineId,
    epoch: u32,
    nodes: usize,
) {
    let mut builder = DisplayListBuilder::new(page.into());
    builder.begin();
    let (data, descriptor) = builder.end().1.into_data();
    let mut information = PaintDisplayListInfo::new(
        ViewportDetails::default(),
        LayoutRect::zero(),
        page.into(),
        Epoch(epoch),
        AxesScrollSensitivity {
            x: ScrollType::InputEvents,
            y: ScrollType::InputEvents,
        },
        false,
    );
    let parent = information.root_scroll_node_id;
    let node = information.scroll_tree.nodes[parent.index].info.clone();
    for _ in 0..nodes {
        information
            .scroll_tree
            .add_scroll_tree_node(Some(parent), node.clone());
    }
    let (information_sender, display_list_info_receiver) =
        generic_channel::channel().expect("a channel");
    let (data_sender, data_receiver) = generic_channel::channel().expect("a channel");
    way.send(PaintMessage::SendDisplayList {
        webview_id: webview,
        display_list_descriptor: descriptor,
        display_list_info_receiver,
        display_list_data_receiver: data_receiver.into(),
    })
    .expect("the channel is open");
    information_sender.send(information).expect("sending");
    data_sender
        .send(SerializableDisplayListPayload {
            items_data: data.items_data,
            spatial_tree: data.spatial_tree,
        })
        .expect("sending");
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

/// The kinds of message, to make sure that a new one is put in `messages`.
fn listed(message: &PaintMessage) {
    match message {
        // Sent by `every_kind_arrives_as_itself_and_only_what_is_awaited_passes_a_full_queue`.
        PaintMessage::PipelineExited(..) |
        PaintMessage::SendInitialTransaction(..) |
        PaintMessage::ScrollNodeToOffset(..) |
        PaintMessage::ScrollNodeByKey(..) |
        PaintMessage::SmoothScrollNode(..) |
        PaintMessage::StopScrollGlide(..) |
        PaintMessage::ScrollViewportByKey(..) |
        PaintMessage::UpdateEpoch { .. } |
        PaintMessage::UpdateProperties { .. } |
        PaintMessage::GenerateFrame(..) |
        PaintMessage::GenerateImageKey(..) |
        PaintMessage::GenerateImageKeysForPipeline(..) |
        PaintMessage::UpdateImages(..) |
        PaintMessage::DelayNewFrameForCanvas(..) |
        PaintMessage::AddFont(..) |
        PaintMessage::AddFontInstance(..) |
        PaintMessage::RemoveFonts(..) |
        PaintMessage::Viewport(..) => {},
        // Its data has a channel of its own: `tests/display_list.rs`.
        PaintMessage::SendDisplayList { .. } => {},
        // Only the first process sends these.
        PaintMessage::ChangeRunningAnimationsState(..) |
        PaintMessage::SetFrameTreeForWebView(..) |
        PaintMessage::SetThrottled(..) |
        PaintMessage::NewWebRenderFrameReady(..) |
        PaintMessage::DisplayListReceived { .. } |
        PaintMessage::GenerateFontKeys(..) |
        PaintMessage::AddSystemFont(..) |
        PaintMessage::FontsOfEndedProcess(..) |
        PaintMessage::CollectMemoryReport(..) |
        PaintMessage::ScreenshotReadinessReponse(..) |
        PaintMessage::TakenByPainting(..) => panic!("no process sends this"),
    }
}

impl Process {
    /// One message of each kind, and whether it goes on over a full bound.
    fn messages(&self) -> Vec<(PaintMessage, bool)> {
        let painter = PainterId::from(IdNamespace(21));
        let (view, page) = (self.webview, self.page);
        let numbered: webrender_api::PipelineId = page.into();
        let node = ExternalScrollId(0, numbered);
        let offset = LayoutVector2D::new(0., 1.);
        let font = FontKey::new(IdNamespace(21), 1);
        let instance = FontInstanceKey::new(IdNamespace(21), 1);
        self.record.hold_font_key(font);
        self.record.hold_font_instance_key(instance);
        let (reply, _answer) = channel::<ImageKey>().expect("a channel");
        vec![
            (PaintMessage::SendInitialTransaction(view, numbered), false),
            (
                PaintMessage::ScrollNodeToOffset(view, numbered, offset, node),
                false,
            ),
            (
                PaintMessage::ScrollNodeByKey(view, page, node, offset, false, 1),
                false,
            ),
            (
                PaintMessage::SmoothScrollNode(view, page, node, offset, 1),
                false,
            ),
            (
                PaintMessage::StopScrollGlide(view, page, node, offset),
                true,
            ),
            (
                PaintMessage::ScrollViewportByKey(view, offset, false, 1),
                false,
            ),
            (
                PaintMessage::UpdateEpoch {
                    webview_id: view,
                    pipeline_id: page,
                    epoch: Epoch(1),
                },
                false,
            ),
            (
                PaintMessage::UpdateProperties {
                    webview_id: view,
                    pipeline_id: page,
                    list_number: 1,
                    update: Default::default(),
                },
                false,
            ),
            (PaintMessage::GenerateFrame(vec![painter, painter]), true),
            (PaintMessage::GenerateImageKey(view, reply), false),
            (
                PaintMessage::GenerateImageKeysForPipeline(view, page, 1),
                true,
            ),
            (
                PaintMessage::UpdateImages(painter, Default::default()),
                false,
            ),
            (
                PaintMessage::DelayNewFrameForCanvas(view, page, Epoch(1), vec![key(1)]),
                true,
            ),
            (
                PaintMessage::AddFont(
                    painter,
                    font,
                    Arc::new(GenericSharedMemory::from_byte(0, 16)),
                    0,
                ),
                false,
            ),
            (
                PaintMessage::AddFontInstance(
                    painter,
                    instance,
                    font,
                    12.,
                    Default::default(),
                    Default::default(),
                    Vec::new(),
                ),
                false,
            ),
            (
                PaintMessage::RemoveFonts(painter, Vec::new(), Vec::new()),
                false,
            ),
            (PaintMessage::Viewport(view, Default::default()), false),
            (
                PaintMessage::PipelineExited(view, page, PipelineExitSource::Script),
                true,
            ),
        ]
    }

    /// What painting takes next, the gate's markers left out.
    fn next(&self) -> PaintMessage {
        loop {
            match self.painting.recv_timeout(Duration::from_secs(60)) {
                Ok(Ok(PaintMessage::TakenByPainting(..))) => {},
                Ok(Ok(message)) => return message,
                _ => panic!("nothing arrived"),
            }
        }
    }

    /// Send epochs that painting does not take, until the gate waits with `left` of them.
    fn block_the_gate(&self, left: usize) {
        // Two halves of 8,192 are passed on, and then the gate waits.
        for epoch in 0..8192 + left {
            if epoch % 50 == 0 {
                thread::sleep(Duration::from_millis(2));
            }
            self.epoch(epoch as u32);
        }
        self.counted(left);
    }

    /// Wait until `messages` are counted as waiting, and no more arrive.
    fn counted(&self, messages: usize) {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            thread::sleep(Duration::from_millis(200));
            if self.record.painting_waits_for_testing().1 == messages {
                return;
            }
            assert!(
                Instant::now() < end,
                "{:?} wait",
                self.record.painting_waits_for_testing()
            );
        }
    }
}

#[test]
fn every_kind_arrives_as_itself_and_only_what_is_awaited_passes_a_full_queue() {
    let process = process(BOUND, 1 << 20);
    for (message, _) in process.messages() {
        listed(&message);
        let name: &str = (&message).into();
        process.send(message);
        let arrived = process.next();
        assert_eq!(<&str>::from(&arrived), name);
    }
    assert_eq!(process.record.refused(), 0);

    process.record.bound_painting_waits_for_testing(BOUND, 0);
    let (mut awaited, mut dropped) = (Vec::new(), 0);
    for (message, goes_on) in process.messages() {
        if goes_on {
            awaited.push(<&str>::from(&message));
        } else {
            dropped += 1;
        }
        process.send(message);
    }
    process.settled(dropped);
    assert_eq!(process.record.refused(), dropped);
    for name in awaited {
        match process.next() {
            // No picture is waited for, and a window is named once.
            PaintMessage::DelayNewFrameForCanvas(.., keys) => assert!(keys.is_empty()),
            PaintMessage::GenerateFrame(painters) => assert_eq!(painters.len(), 1),
            arrived => assert_eq!(<&str>::from(&arrived), name),
        }
    }
}

#[test]
fn what_is_awaited_has_a_bound_of_its_own() {
    let process = process(BOUND, 0);
    process.record.bound_painting_waits_beyond_for_testing(0);
    process.send(PaintMessage::GenerateFrame(vec![PainterId::from(
        IdNamespace(21),
    )]));
    process.settled(1);
    assert!(process.painting.is_empty());
}

#[test]
fn a_waiting_message_counts_by_its_size_in_memory() {
    const DELETED: usize = 100;
    let process = process(1 << 30, 1 << 20);
    process.block_the_gate(1);
    for number in 0..DELETED {
        process.add_picture(number as u32);
    }
    process.counted(1 + DELETED);
    let before = process.record.painting_waits_for_testing().0;
    process.send(PaintMessage::UpdateImages(
        PainterId::from(IdNamespace(21)),
        (0..DELETED)
            .map(|number| ImageUpdate::DeleteImage(key(number as u32)))
            .collect(),
    ));
    process.counted(2 + DELETED);
    let counted = process.record.painting_waits_for_testing().0 - before;
    assert!(
        counted >= DELETED * size_of::<ImageUpdate>(),
        "{counted} bytes"
    );
    assert_eq!(process.record.refused(), 0);
}
