// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A display list whose data a content process announces and does not send (issue #645): the
//! window's thread, which paints for every page, must not wait for it.
//!
//! The process is a pretended one: it has the way to painting that the first process gives a
//! content process, and writes into it what it likes. The window's thread is a stand-in that does
//! with each message what `Painter::handle_new_display_list` does: where a message names channels
//! instead of carrying the data, it waits for the data on them.

use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use app_units::Au;
use crossbeam_channel::{Receiver, unbounded};
use embedder_traits::{EventLoopWaker, ViewportDetails};
#[cfg(target_os = "linux")]
use fonts_traits::{
    FontIdentifier, LocalFontIdentifier, ProcessFontRequest, SystemFontServiceMessage,
    SystemFontServiceProxySender,
};
use ipc_channel::ipc;
#[cfg(windows)]
use paint_api::DisplayListDataReceiver;
#[cfg(target_os = "linux")]
use paint_api::ImageUpdate;
use paint_api::display_list::{
    AxesScrollSensitivity, DisplayListDepth, MOST_NESTED, Nesting, PaintDisplayListInfo, ScrollType,
};
use paint_api::viewport_description::ViewportDescription;
use paint_api::{
    CrossProcessPaintApi, PaintMessage, SerializableDisplayListPayload, SerializableImageData,
};
use preck_broker::paint::MOST_WAITING_WITH_CHANNELS;
use preck_broker::{
    AnswerBounds, DescriptorBudget, MOST_PENDING_REPLIES, MOST_REFUSALS_IN_WINDOW, ProcessRecord,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use servo_base::Epoch;
use servo_base::generic_channel::{
    self, GenericCallback, GenericSender, GenericSharedMemory, SendError,
};
use servo_base::id::{
    Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId,
};
use servo_config::opts::{self, Opts};
use servo_url::ServoUrl;
#[cfg(target_os = "linux")]
use stylo_atoms::Atom;
#[cfg(target_os = "linux")]
use webrender_api::units::DeviceIntSize;
use webrender_api::units::{LayoutPoint, LayoutRect, LayoutSize};
use webrender_api::{
    AlphaType, BuiltDisplayList, BuiltDisplayListDescriptor, ColorF, CommonItemProperties,
    DisplayItem, DisplayListBuilder, FilterOp, FontInstanceKey, FontInstanceOptions,
    FontInstancePlatformOptions, FontKey, GlyphInstance, GlyphOptions, IdNamespace,
    ImageDescriptor, ImageDescriptorFlags, ImageFormat, ImageKey, ImageRendering,
    MAX_TEXT_RUN_LENGTH, MixBlendMode, PrimitiveFlags, RasterSpace, SnapshotInfo, SpaceAndClipInfo,
    StackingContextFlags, TransformStyle,
};

#[path = "support/descriptor_limit.rs"]
mod descriptor_limit;
#[cfg(windows)]
#[path = "support/open_handles.rs"]
mod open_handles;

/// Held by each test that makes the first process hold thousands of descriptors: together they
/// would pass the limit, and one of them counts them.
fn many_descriptors() -> MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Longer than the first process waits for a display list's data, and some room.
const LONG: Duration = Duration::from_secs(30);
/// How long the first process waits for one part of a display list's data.
const DATA_WAIT: Duration = Duration::from_secs(5);
/// What another process's message may take while one process is silent.
const AT_ONCE: Duration = Duration::from_secs(2);

fn in_several_processes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // As the first process does when it starts in several processes.
        descriptor_limit::raise();
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        })
    });
}

#[derive(Clone)]
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {}
}

/// What the window's thread has handled.
#[derive(Debug, PartialEq)]
enum Painted {
    /// A display list: its epoch and the bytes of its items.
    DisplayList(u32, Vec<u8>),
    UpdateEpoch(u32),
    Other,
}

/// The window's thread.
fn window() -> (
    crossbeam_channel::Sender<Result<PaintMessage, SendError>>,
    Receiver<Painted>,
) {
    let (painting, port) = unbounded::<Result<PaintMessage, SendError>>();
    let (report, painted) = unbounded();
    thread::spawn(move || {
        while let Ok(Ok(message)) = port.recv() {
            let handled = match message {
                PaintMessage::SendDisplayList {
                    display_list_info_receiver,
                    display_list_data_receiver,
                    ..
                } => {
                    let (Ok(info), Ok(data)) = (
                        display_list_info_receiver.recv(),
                        display_list_data_receiver.recv(),
                    ) else {
                        continue;
                    };
                    Painted::DisplayList(info.epoch.0, data.items_data)
                },
                PaintMessage::UpdateEpoch { epoch, .. } => Painted::UpdateEpoch(epoch.0),
                PaintMessage::DisplayListReceived {
                    display_list_info,
                    display_list_data,
                    ..
                } => Painted::DisplayList(display_list_info.epoch.0, display_list_data.items_data),
                _ => Painted::Other,
            };
            if report.send(handled).is_err() {
                break;
            }
        }
    });
    (painting, painted)
}

/// A content process that holds one page.
struct Process {
    record: Arc<ProcessRecord>,
    /// The way to painting that the process was given.
    api: CrossProcessPaintApi,
    webview: WebViewId,
    page: PipelineId,
}

fn process(
    number: u32,
    painting: &crossbeam_channel::Sender<Result<PaintMessage, SendError>>,
) -> Process {
    process_with_budget(number, painting, &DescriptorBudget::unlimited())
}

fn process_with_budget(
    number: u32,
    painting: &crossbeam_channel::Sender<Result<PaintMessage, SendError>>,
    budget: &Arc<DescriptorBudget>,
) -> Process {
    in_several_processes();
    // A thread may install a namespace only once, and a test makes two processes.
    thread_local! {
        static NAMESPACE: () = PipelineNamespace::install(PipelineNamespaceId(900));
    }
    NAMESPACE.with(|_| {});
    let record = ProcessRecord::quiet_with_budget(
        format!("test content process {number}"),
        AnswerBounds::default(),
        Arc::clone(budget),
    );
    let webview = WebViewId::new(PainterId::from(IdNamespace(number)));
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(number),
        index: Index::new(1).expect("an index"),
    };
    let url = ServoUrl::parse("http://www.own.example/").expect("an address");
    record.hold_pipeline(page, webview, &url);
    let api = preck_broker::admit_paint(&record, painting.clone(), Box::new(NoWaker));
    Process {
        record,
        api,
        webview,
        page,
    }
}

/// The process's way to painting as a process that does not keep to `CrossProcessPaintApi` has
/// it: the sending end, to write any message into.
fn raw(api: &CrossProcessPaintApi) -> GenericCallback<PaintMessage> {
    raw_as(api)
}

/// [`raw`], to write what is a `T`.
fn raw_as<T: DeserializeOwned + Serialize + Send + 'static>(
    api: &CrossProcessPaintApi,
) -> GenericCallback<T> {
    let (sender, receiver) = ipc::channel::<CrossProcessPaintApi>().expect("a channel");
    sender
        .send(api.clone())
        .expect("sending the way to painting");
    receiver
        .to_opaque()
        .to::<GenericCallback<T>>()
        .recv()
        .expect("the sending end")
}

fn info(process: &Process, epoch: u32) -> PaintDisplayListInfo {
    info_of(process.page, epoch)
}

fn info_of(page: PipelineId, epoch: u32) -> PaintDisplayListInfo {
    PaintDisplayListInfo::new(
        ViewportDetails::default(),
        LayoutRect::zero(),
        page.into(),
        Epoch(epoch),
        AxesScrollSensitivity {
            x: ScrollType::InputEvents,
            y: ScrollType::InputEvents,
        },
        false,
    )
}

fn empty_list(process: &Process) -> BuiltDisplayList {
    list_of(process.page, 0, &[])
}

/// A display list for `page` with so many rectangles, which embeds the pages `embedded`.
fn list_of(page: PipelineId, rectangles: usize, embedded: &[PipelineId]) -> BuiltDisplayList {
    let place = SpaceAndClipInfo::root_scroll(page.into());
    let bounds = LayoutRect::zero();
    let mut builder = DisplayListBuilder::new(page.into());
    builder.begin();
    for _ in 0..rectangles {
        let common = CommonItemProperties::new(bounds, place);
        builder.push_rect(&common, bounds, ColorF::BLACK);
    }
    for named in embedded {
        builder.push_iframe(bounds, bounds, &place, (*named).into(), true);
    }
    builder.end().1
}

fn descriptor(process: &Process) -> BuiltDisplayListDescriptor {
    empty_list(process).into_data().1
}

/// The sending ends of the channels that a message announces data on. While they are held, the
/// data can still come.
struct Announced {
    info: GenericSender<PaintDisplayListInfo>,
    data: GenericSender<SerializableDisplayListPayload>,
}

/// Send a `SendDisplayList` and nothing after it.
fn announce(process: &Process) -> Announced {
    let (info, info_receiver) = generic_channel::channel().expect("a channel");
    let (data, data_receiver) = generic_channel::channel().expect("a channel");
    raw(&process.api)
        .send(PaintMessage::SendDisplayList {
            webview_id: process.webview,
            display_list_descriptor: descriptor(process),
            display_list_info_receiver: info_receiver,
            display_list_data_receiver: data_receiver.into(),
        })
        .expect("sending");
    Announced { info, data }
}

fn payload(bytes: &[u8]) -> SerializableDisplayListPayload {
    SerializableDisplayListPayload {
        items_data: bytes.to_vec(),
        spatial_tree: Vec::new(),
    }
}

fn next(painted: &Receiver<Painted>, within: Duration) -> Painted {
    painted
        .recv_timeout(within)
        .expect("the window's thread is waiting")
}

/// Issue #645, point 1: a process announces a display list and sends nothing. The window's thread
/// handles what other processes send, and the silent process loses its display list and goes on.
fn silent_after(send: impl FnOnce(&Process, &Announced)) {
    let (painting, painted) = window();
    let silent = process(1, &painting);
    let other = process(2, &painting);

    let announced = announce(&silent);
    send(&silent, &announced);
    silent
        .api
        .update_epoch(silent.webview, silent.page, Epoch(7));
    // Time for the message to get to painting, if it goes there before its data.
    thread::sleep(Duration::from_millis(200));
    other.api.update_epoch(other.webview, other.page, Epoch(3));

    assert_eq!(next(&painted, AT_ONCE), Painted::UpdateEpoch(3));
    assert_eq!(next(&painted, LONG), Painted::UpdateEpoch(7));
    assert_eq!(silent.record.refused(), 1);
    assert_eq!(other.record.refused(), 0);
    drop(announced);
}

#[test]
fn a_display_list_that_is_announced_and_never_sent_does_not_stop_the_window() {
    silent_after(|_, _| {});
}

#[test]
fn a_display_list_without_its_data_does_not_stop_the_window() {
    silent_after(|process, announced| {
        announced.info.send(info(process, 1)).expect("sending");
    });
}

/// Issue #1372: bytes that are no message are refused and counted, as on the other gates, and
/// count towards ending the process (check 50). The log's bound is the record's, as for every
/// refusal.
#[test]
fn a_message_that_cannot_be_read_is_refused_and_counted() {
    let (painting, painted) = window();
    let process = process(1, &painting);
    // A number where an enum has a few variants.
    let unreadable = raw_as::<u32>(&process.api);
    unreadable.send(u32::MAX).expect("sending");
    refused_within(&process.record, 1, AT_ONCE);
    let refusal = &process.record.refusals()[0];
    assert_eq!(
        (refusal.channel, refusal.message),
        ("paint", "(unreadable)")
    );
    assert_eq!(process.record.why_to_end(LONG), None);

    // The gate goes on, and what it could not read did not get to painting.
    process
        .api
        .update_epoch(process.webview, process.page, Epoch(7));
    assert_eq!(next(&painted, AT_ONCE), Painted::UpdateEpoch(7));

    // With the first one, the 1,000 refusals that end a process.
    for _ in 1..1000 {
        unreadable.send(u32::MAX).expect("sending");
    }
    refused_within(&process.record, 1000, LONG);
    assert!(process.record.why_to_end(LONG).is_some());
}

/// The form that carries the data is the first process's own: a process that writes it is
/// refused.
#[test]
fn a_content_process_may_not_send_what_the_first_process_makes() {
    let (painting, painted) = window();
    let process = process(1, &painting);
    raw(&process.api)
        .send(PaintMessage::DisplayListReceived {
            webview_id: process.webview,
            display_list_descriptor: descriptor(&process),
            display_list_info: Box::new(info(&process, 1)),
            display_list_data: payload(b"items"),
            display_list_depth: DisplayListDepth::default(),
        })
        .expect("sending");
    process
        .api
        .update_epoch(process.webview, process.page, Epoch(2));
    assert_eq!(next(&painted, LONG), Painted::UpdateEpoch(2));
    assert_eq!(process.record.refused(), 1);
}

/// What a process that keeps to the rules sends arrives whole and in the order that it was sent,
/// also a list that is far larger than a channel's buffer.
#[test]
fn a_display_list_arrives_before_what_was_sent_after_it() {
    let (painting, painted) = window();
    let honest = process(1, &painting);
    let list = list_of(honest.page, 100_000, &[]);
    let items = list.items_data().to_vec();
    assert!(items.len() > 4_000_000, "{} bytes", items.len());
    let paint_info = info(&honest, 5);
    let api = honest.api.clone();
    let (webview, page) = (honest.webview, honest.page);
    let sender = thread::spawn(move || {
        api.send_display_list(webview, &paint_info, list);
        api.update_epoch(webview, page, Epoch(6));
    });

    assert_eq!(next(&painted, LONG), Painted::DisplayList(5, items));
    assert_eq!(next(&painted, LONG), Painted::UpdateEpoch(6));
    assert_eq!(honest.record.refused(), 0);
    sender.join().expect("the sender");
}

/// Data that comes late but within the limit is taken.
#[test]
fn a_display_list_that_is_a_second_late_is_painted() {
    let (painting, painted) = window();
    let slow = process(1, &painting);
    let announced = announce(&slow);
    thread::sleep(Duration::from_secs(1));
    announced.info.send(info(&slow, 2)).expect("sending");
    thread::sleep(Duration::from_secs(1));
    announced.data.send(payload(b"items")).expect("sending");
    assert_eq!(
        next(&painted, LONG),
        Painted::DisplayList(2, b"items".to_vec())
    );
    assert_eq!(slow.record.refused(), 0);
}

/// Send a display list as `CrossProcessPaintApi::send_display_list` does, with bytes of the
/// test's own as its items.
fn send_list(process: &Process, list: PaintDisplayListInfo, items: &[u8]) {
    let announced = announce(process);
    // The information and the data may find the other end gone: the list was refused.
    let _ = announced.info.send(list);
    let _ = announced.data.send(payload(items));
}

/// Poll until the record has at least `count` refusals.
fn refused_within(record: &ProcessRecord, count: usize, within: Duration) {
    let start = Instant::now();
    while record.refused() < count {
        assert!(
            start.elapsed() < within,
            "{} of {count} refusals after {within:?}",
            record.refused()
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// The rule runs before the queue of the process's thread: a message that it refuses does not
/// wait, with what it holds, behind a list whose data is missing.
#[test]
fn a_refused_message_does_not_wait_behind_a_silent_display_list() {
    let (painting, _painted) = window();
    let silent = process(1, &painting);
    let announced = announce(&silent);
    silent.api.viewport(
        WebViewId::new(PainterId::from(IdNamespace(2))),
        ViewportDescription::default(),
    );
    refused_within(&silent.record, 1, Duration::from_secs(1));
    drop(announced);
}

#[cfg(target_os = "linux")]
fn open_descriptors() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .expect("the descriptors")
        .count()
}

/// Announce a display list whose sending ends are dropped at once: only what the first process
/// holds of it stays.
fn announce_and_leave(process: &Process, way: &GenericCallback<PaintMessage>) {
    let (_, info_receiver) = generic_channel::channel().expect("a channel");
    let (_, data_receiver) = generic_channel::channel().expect("a channel");
    way.send(PaintMessage::SendDisplayList {
        webview_id: process.webview,
        display_list_descriptor: descriptor(process),
        display_list_info_receiver: info_receiver,
        display_list_data_receiver: data_receiver.into(),
    })
    .expect("sending");
}

/// Behind a silent list only so many messages with channels wait: the rest are refused at once,
/// and their descriptors closed. Another process's list is painted meanwhile.
#[test]
fn only_so_many_display_lists_of_a_process_wait() {
    let _alone = many_descriptors();
    let (painting, painted) = window();
    let flooding = process(1, &painting);
    let other = process(2, &painting);
    let way = raw(&flooding.api);
    let announced = announce(&flooding);
    #[cfg(target_os = "linux")]
    let before = open_descriptors();
    let start = Instant::now();
    let sent = 2_000;
    for _ in 0..sent {
        announce_and_leave(&flooding, &way);
    }
    // The silent list is one of those that wait.
    let refused = sent - (MOST_WAITING_WITH_CHANNELS - 1);
    refused_within(&flooding.record, refused, AT_ONCE);
    // Without a bound there are thousands more. The margin is for the tests that run beside.
    #[cfg(target_os = "linux")]
    {
        let after = open_descriptors();
        assert!(
            after < before + 2 * MOST_WAITING_WITH_CHANNELS + 200,
            "{before} descriptors before, {after} after"
        );
    }
    send_list(&other, info(&other, 4), b"other");
    assert_eq!(
        next(&painted, AT_ONCE),
        Painted::DisplayList(4, b"other".to_vec())
    );
    assert!(
        start.elapsed() < DATA_WAIT,
        "the silent list was given up before the checks were made"
    );
    assert_eq!(flooding.record.refused(), refused);
    assert_eq!(other.record.refused(), 0);
    drop(announced);
}

/// Requests for keys carry a channel as well. Behind a silent list, `asked` of them are sent, of
/// which the rules let `waiting` wait, and then more lists than may wait: those that wait take
/// their places among the messages with channels.
fn keys_that_wait_take_places(
    asked: usize,
    waiting: usize,
    ask: impl Fn(&Process) -> PaintMessage,
) {
    let _alone = many_descriptors();
    let (painting, _painted) = window();
    let flooding = process(1, &painting);
    let way = raw(&flooding.api);
    let announced = announce(&flooding);
    for _ in 0..asked {
        way.send(ask(&flooding)).expect("sending");
    }
    let sent = MOST_WAITING_WITH_CHANNELS;
    for _ in 0..sent {
        announce_and_leave(&flooding, &way);
    }
    // The silent list and the requests leave the other lists the rest of the places.
    let lists = MOST_WAITING_WITH_CHANNELS - 1 - waiting;
    let refused = (asked - waiting) + (sent - lists);
    refused_within(&flooding.record, refused, AT_ONCE);
    // Time for any refusal past those.
    thread::sleep(Duration::from_millis(200));
    assert_eq!(flooding.record.refused(), refused);
    drop(announced);
}

/// Of the requests for image keys only the replies that may be pending wait (check 33).
#[test]
fn requests_for_image_keys_that_wait_count_with_the_display_lists() {
    keys_that_wait_take_places(40, MOST_PENDING_REPLIES, |process| {
        let (reply, _) = generic_channel::channel().expect("a channel");
        PaintMessage::GenerateImageKey(process.webview, reply)
    });
}

/// The most descriptors that `docs/design/process-broker.md` 5.7a says one process's waiting
/// messages make the first process hold.
#[cfg(target_os = "linux")]
const MOST_HELD_BY_WAITING: usize = 2_100;

/// The dearest mix that may wait: as many requests for image keys as the rules let wait, which
/// hold three descriptors each, and lists in the other places.
#[cfg(target_os = "linux")]
#[test]
fn waiting_messages_hold_no_more_descriptors_than_5_7a_says() {
    let _alone = many_descriptors();
    let (painting, _painted) = window();
    let flooding = process(1, &painting);
    let way = raw(&flooding.api);
    let announced = announce(&flooding);
    let before = open_descriptors();
    let start = Instant::now();
    let image_keys = MOST_PENDING_REPLIES;
    for _ in 0..image_keys {
        let (reply, _) = generic_channel::channel().expect("a channel");
        way.send(PaintMessage::GenerateImageKey(flooding.webview, reply))
            .expect("sending");
    }
    // The silent list has one of the places.
    for _ in 0..MOST_WAITING_WITH_CHANNELS - 1 - image_keys {
        announce_and_leave(&flooding, &way);
    }
    // A message that the rule refuses: once it is, all before it wait.
    flooding.api.viewport(
        WebViewId::new(PainterId::from(IdNamespace(2))),
        ViewportDescription::default(),
    );
    refused_within(&flooding.record, 1, AT_ONCE);
    let after = open_descriptors();
    assert!(
        start.elapsed() < DATA_WAIT,
        "the silent list was given up before the checks were made"
    );
    assert_eq!(flooding.record.refused(), 1, "a message did not wait");
    // The margin is for the tests that run beside.
    assert!(
        after <= before + MOST_HELD_BY_WAITING + 200,
        "{before} descriptors before, {after} after"
    );
    drop(announced);
}

/// The count goes down as the lists are read: a process that keeps to the rules and sends many
/// lists one after the other loses none.
#[test]
fn a_thousand_display_lists_in_a_row_are_all_painted() {
    let _alone = many_descriptors();
    let (painting, painted) = window();
    let honest = process(1, &painting);
    // WebRender's builder puts bytes into a list with nothing in it.
    let items = empty_list(&honest).into_data().0.items_data;
    // Twice: together they are more than may wait, so each list that is read must give up its
    // place.
    for _ in 0..2 {
        for epoch in 0..1_000 {
            honest.api.send_display_list(
                honest.webview,
                &info(&honest, epoch),
                empty_list(&honest),
            );
        }
        for epoch in 0..1_000 {
            assert_eq!(
                next(&painted, LONG),
                Painted::DisplayList(epoch, items.clone())
            );
        }
    }
    assert_eq!(honest.record.refused(), 0);
}

/// F19 (a): the pipeline that a display list is drawn at is in its information, and must be a
/// page of the process, not one that another process holds in the same web view.
#[test]
fn a_display_list_for_another_processes_page_is_refused() {
    let (painting, painted) = window();
    let sender = process(1, &painting);
    let other = process(2, &painting);
    let url = ServoUrl::parse("http://www.other.example/").expect("an address");
    other.record.hold_pipeline(other.page, sender.webview, &url);

    let mut foreign = info(&sender, 1);
    foreign.pipeline_id = other.page.into();
    send_list(&sender, foreign, b"foreign");
    send_list(&sender, info(&sender, 2), b"own");

    assert_eq!(
        next(&painted, LONG),
        Painted::DisplayList(2, b"own".to_vec())
    );
    assert_eq!(sender.record.refused(), 1);
}

/// Check 44 (issue #802): the page that a list is for comes with its information, so what the
/// window shows is asked again when the list is there. The process has another page in the window
/// all the time, so the message itself passes.
#[test]
fn a_display_list_for_a_page_that_was_left_is_not_painted() {
    let (painting, painted) = window();
    let process = process(1, &painting);
    let url = ServoUrl::parse("http://www.own.example/next").expect("an address");
    let next_page = PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: Index::new(2).expect("an index"),
    };
    process
        .record
        .hold_pipeline(next_page, process.webview, &url);
    let arrived = |epoch| {
        // Something after the list that is always painted: the list has been dealt with then.
        process
            .api
            .update_epoch(process.webview, next_page, Epoch(epoch));
        next(&painted, LONG)
    };

    // The page is left while the data of its list is on the way: the list is late, not refused.
    let announced = announce(&process);
    process.record.leave_tab(process.page);
    announced
        .info
        .send(info(&process, 1))
        .expect("the information");
    announced.data.send(payload(b"late")).expect("the data");
    assert_eq!(arrived(11), Painted::UpdateEpoch(11));
    assert_eq!(process.record.refused(), 0);

    // In the session history for longer than the grace.
    process.record.enter_tab(process.page);
    process
        .record
        .leave_tab_at(process.page, Instant::now() - Duration::from_secs(11));
    send_list(&process, info(&process, 2), b"history");
    assert_eq!(arrived(12), Painted::UpdateEpoch(12));
    assert_eq!(process.record.refused(), 1);

    // The person goes back.
    process.record.enter_tab(process.page);
    send_list(&process, info(&process, 3), b"back");
    assert_eq!(
        next(&painted, LONG),
        Painted::DisplayList(3, b"back".to_vec())
    );
    assert_eq!(process.record.refused(), 1);
}

/// The namespace of the numbers that the process makes for its frames, in the tests of what a list
/// embeds.
const OWN_NAMESPACE: PipelineNamespaceId = PipelineNamespaceId(700);

fn numbered(namespace: PipelineNamespaceId, index: u32) -> PipelineId {
    PipelineId {
        namespace_id: namespace,
        index: Index::new(index).expect("an index"),
    }
}

/// A process that makes numbers of its own, and the window's thread.
fn process_with_frames() -> (Process, Receiver<Painted>) {
    let (painting, painted) = window();
    let process = process(1, &painting);
    process.record.set_own_namespace(OWN_NAMESPACE);
    (process, painted)
}

/// Send a display list for `page` that embeds `embedded`, as layout does.
fn send_embedding(process: &Process, page: PipelineId, epoch: u32, embedded: &[PipelineId]) {
    send_embedding_as(process, page, epoch, embedded, embedded);
}

/// The same, with the embedded pages that the information names given apart.
fn send_embedding_as(
    process: &Process,
    page: PipelineId,
    epoch: u32,
    embedded: &[PipelineId],
    in_the_information: &[PipelineId],
) {
    let mut paint_info = info_of(page, epoch);
    let node = paint_info.root_scroll_node_id;
    for named in in_the_information {
        paint_info
            .iframes
            .insert((*named).into(), (node, LayoutRect::zero()));
    }
    process
        .api
        .send_display_list(process.webview, &paint_info, list_of(page, 3, embedded));
}

/// Whether the display list with `epoch`, the last thing that the process sent, is painted.
fn is_painted(process: &Process, painted: &Receiver<Painted>, epoch: u32) -> bool {
    process
        .api
        .update_epoch(process.webview, process.page, Epoch(epoch));
    match next(painted, LONG) {
        Painted::DisplayList(of, _) => {
            assert_eq!(of, epoch);
            assert_eq!(next(painted, LONG), Painted::UpdateEpoch(epoch));
            true
        },
        other => {
            assert_eq!(other, Painted::UpdateEpoch(epoch));
            false
        },
    }
}

#[test]
fn check_18_a_display_list_embeds_only_the_frames_of_its_page() {
    let (process, painted) = process_with_frames();
    let url = ServoUrl::parse("http://www.own.example/").expect("an address");
    // A frame of the page: its page is another process's.
    let frame = numbered(OWN_NAMESPACE, 1);
    process.record.hold_frame(process.page, frame);
    process.record.give_away_pipeline(frame);
    // Another page of the process in the same tab, and a frame of that.
    let second = numbered(OWN_NAMESPACE, 2);
    process.record.hold_pipeline(second, process.webview, &url);
    let of_second = numbered(OWN_NAMESPACE, 3);
    process.record.hold_frame(second, of_second);
    // Numbers of the process's own that are in no frame of it: the page of one is in another
    // process, and that of the other is closed.
    let given_away = numbered(OWN_NAMESPACE, 4);
    process.record.give_away_pipeline(given_away);
    let closed = numbered(OWN_NAMESPACE, 5);
    process.record.hold_pipeline(closed, process.webview, &url);
    process.record.release_pipeline(closed);
    // Nothing of this process.
    let foreign = numbered(PipelineNamespaceId(2), 1);

    send_embedding(&process, process.page, 1, &[frame]);
    assert!(is_painted(&process, &painted, 1));
    assert_eq!(process.record.refused(), 0);

    let start = Instant::now();
    for (epoch, (what, embedded)) in (2..).zip([
        ("another process's page", vec![foreign]),
        ("a page of the process that is no frame", vec![second]),
        ("a frame of another page", vec![of_second]),
        ("a number that it gave away", vec![given_away]),
        ("a page that is closed", vec![closed]),
        ("one of them is no frame", vec![frame, foreign]),
        ("a frame, twice", vec![frame, frame]),
    ]) {
        send_embedding(&process, process.page, epoch, &embedded);
        assert!(!is_painted(&process, &painted, epoch), "{what}");
        assert_eq!(process.record.refused() as u32, epoch - 1, "{what}");
    }
    // The first process knows all of these, and waits for nothing.
    assert!(start.elapsed() < DATA_WAIT);
}

#[test]
fn check_18_a_display_list_that_embeds_itself_is_refused() {
    let (process, painted) = process_with_frames();
    let url = ServoUrl::parse("http://www.own.example/").expect("an address");
    let frame = numbered(OWN_NAMESPACE, 1);
    process.record.hold_frame(process.page, frame);
    process.record.hold_pipeline(frame, process.webview, &url);

    let start = Instant::now();
    send_embedding(&process, process.page, 1, &[process.page]);
    assert!(!is_painted(&process, &painted, 1));
    assert_eq!(process.record.refused(), 1);
    // Through its frame.
    send_embedding(&process, process.page, 2, &[frame]);
    assert!(is_painted(&process, &painted, 2));
    send_embedding(&process, frame, 3, &[process.page]);
    assert!(!is_painted(&process, &painted, 3));
    assert_eq!(process.record.refused(), 2);
    // A number that the constellation has not heard of.
    let unknown = numbered(OWN_NAMESPACE, 2);
    send_embedding(&process, unknown, 4, &[unknown]);
    assert!(!is_painted(&process, &painted, 4));
    assert_eq!(process.record.refused(), 3);
    assert!(start.elapsed() < DATA_WAIT);
}

/// Painting reads the embedded pages in the information, and WebRender those in the items.
#[test]
fn check_18_the_information_names_the_pages_that_the_items_embed() {
    let (process, painted) = process_with_frames();
    let (one, two) = (numbered(OWN_NAMESPACE, 1), numbered(OWN_NAMESPACE, 2));
    process.record.hold_frame(process.page, one);
    process.record.hold_frame(process.page, two);
    for (epoch, (items, information)) in (1..).zip([
        (vec![one], vec![]),
        (vec![], vec![one]),
        (vec![one], vec![two]),
        (vec![one], vec![one, two]),
    ]) {
        send_embedding_as(&process, process.page, epoch, &items, &information);
        assert!(!is_painted(&process, &painted, epoch), "{epoch}");
        assert_eq!(process.record.refused() as u32, epoch);
    }
}

/// The process tells the constellation of a new frame on another channel, which may be slower.
#[test]
fn check_18_a_frame_that_the_constellation_hears_of_a_moment_later_is_embedded() {
    let (process, painted) = process_with_frames();
    let frame = numbered(OWN_NAMESPACE, 1);
    send_embedding(&process, process.page, 1, &[frame]);
    thread::sleep(Duration::from_millis(300));
    assert!(painted.is_empty());
    process.record.hold_frame(process.page, frame);
    assert_eq!(process.record.refused(), 0);
    let start = Instant::now();
    assert!(is_painted(&process, &painted, 1));
    assert!(start.elapsed() < AT_ONCE, "it is woken");
    assert_eq!(process.record.refused(), 0);

    // It hears that the frame is another page's.
    let other = numbered(OWN_NAMESPACE, 2);
    send_embedding(&process, process.page, 2, &[other]);
    thread::sleep(Duration::from_millis(300));
    process.record.hold_frame(numbered(OWN_NAMESPACE, 9), other);
    assert!(!is_painted(&process, &painted, 2));
    assert_eq!(process.record.refused(), 1);
}

#[test]
fn check_18_a_frame_that_the_constellation_never_hears_of_is_refused() {
    let (process, painted) = process_with_frames();
    send_embedding(&process, process.page, 1, &[numbered(OWN_NAMESPACE, 1)]);
    assert!(!is_painted(&process, &painted, 1));
    assert_eq!(process.record.refused(), 1);
}

/// The page of a frame is closed and another takes its place, and the page that it is in may never
/// hear of that: a script that sends the frame to a third address in between has it wait for that
/// one. The constellation says nothing of a frame's page when it closes it, so what a page may
/// embed does not depend on the time.
#[test]
fn check_18_a_page_whose_frame_was_closed_is_painted() {
    let (process, painted) = process_with_frames();
    let url = ServoUrl::parse("http://www.own.example/").expect("an address");
    // One that this process held itself, closed 11 seconds ago, and one of another process.
    let own = numbered(OWN_NAMESPACE, 1);
    process.record.hold_frame(process.page, own);
    process.record.hold_pipeline(own, process.webview, &url);
    process
        .record
        .release_pipeline_at(own, Instant::now() - Duration::from_secs(11));
    let foreign = numbered(PipelineNamespaceId(2), 1);
    process.record.hold_frame(process.page, foreign);
    // The pages that took their places.
    for index in 2..4 {
        let next = numbered(PipelineNamespaceId(2), index);
        process.record.forget_frame(next);
        process.record.hold_frame(process.page, next);
    }
    send_embedding(&process, process.page, 1, &[own, foreign]);
    assert!(is_painted(&process, &painted, 1));
    assert_eq!(process.record.refused(), 0);
}

/// A process may use the number of a closed page again. The new page is not in the old one's frame.
#[test]
fn check_18_a_number_that_is_used_again_is_not_in_its_old_frame() {
    let (process, painted) = process_with_frames();
    let foreign = numbered(PipelineNamespaceId(2), 1);
    process.record.hold_frame(process.page, foreign);
    process.record.forget_frame(foreign);
    send_embedding(&process, process.page, 1, &[foreign]);
    assert!(!is_painted(&process, &painted, 1));
    assert_eq!(process.record.refused(), 1);

    // In a frame of another page of the same process. When the first page closes, that stays.
    let second = numbered(PipelineNamespaceId(1), 2);
    let url = ServoUrl::parse("http://www.own.example/").expect("an address");
    process.record.hold_pipeline(second, process.webview, &url);
    process.record.hold_frame(process.page, foreign);
    process.record.hold_frame(second, foreign);
    send_embedding(&process, process.page, 2, &[foreign]);
    assert!(!is_painted(&process, &painted, 2));
    assert_eq!(process.record.refused(), 2);
    process.record.release_pipeline(process.page);
    assert!(process.record.holds_frame(second, foreign));
}

/// The process may not have heard that a page is closed. Its list is of no use, and no offence.
#[test]
fn check_18_a_list_with_frames_for_a_page_that_is_gone_is_dropped_and_not_counted() {
    let url = ServoUrl::parse("http://www.own.example/").expect("an address");
    let (process, painted) = process_with_frames();
    let (page, frame, unknown) = (
        numbered(PipelineNamespaceId(1), 2),
        numbered(PipelineNamespaceId(2), 1),
        numbered(OWN_NAMESPACE, 2),
    );
    process.record.hold_pipeline(page, process.webview, &url);
    process.record.hold_frame(page, frame);
    // It left its tab, and the constellation makes no frame in it any more.
    process.record.leave_tab(page);
    send_embedding(&process, page, 1, &[unknown]);
    assert!(!is_painted(&process, &painted, 1));
    // It is closed while its list waits, and then before the list comes.
    send_embedding(&process, page, 2, &[unknown]);
    thread::sleep(Duration::from_millis(300));
    let start = Instant::now();
    process.record.release_pipeline(page);
    assert!(!is_painted(&process, &painted, 2));
    send_embedding(&process, page, 3, &[frame]);
    assert!(!is_painted(&process, &painted, 3));
    assert!(start.elapsed() < AT_ONCE);
    // The page is itself in a frame that the constellation never made.
    send_embedding(&process, unknown, 4, &[numbered(OWN_NAMESPACE, 3)]);
    assert!(!is_painted(&process, &painted, 4));
    // The process itself ends while its list waits. What it says after that is not passed on, so
    // the message that follows the list is sent before.
    send_embedding(&process, process.page, 5, &[unknown]);
    process
        .api
        .update_epoch(process.webview, process.page, Epoch(5));
    thread::sleep(Duration::from_millis(300));
    let start = Instant::now();
    process.record.close();
    assert_eq!(next(&painted, LONG), Painted::UpdateEpoch(5));
    assert!(start.elapsed() < AT_ONCE);
    assert_eq!(process.record.refused(), 0);
}

/// A process may use the number of a closed page again for another.
#[test]
fn check_18_a_page_has_none_of_the_frames_of_an_earlier_one_with_its_number() {
    let (process, painted) = process_with_frames();
    let url = ServoUrl::parse("http://www.own.example/").expect("an address");
    let page = numbered(OWN_NAMESPACE, 1);
    let frame = numbered(PipelineNamespaceId(2), 1);
    process.record.hold_pipeline(page, process.webview, &url);
    process.record.hold_frame(page, frame);
    process.record.release_pipeline(page);
    process.record.hold_pipeline(page, process.webview, &url);
    send_embedding(&process, page, 1, &[frame]);
    assert!(!is_painted(&process, &painted, 1));
    assert_eq!(process.record.refused(), 1);
}

#[test]
fn check_18_a_display_list_asks_for_nothing_that_layout_never_makes() {
    let (process, painted) = process_with_frames();
    for (epoch, snapshot) in [(1, None), (2, Some(SnapshotInfo::default()))] {
        let page = process.page.into();
        let mut builder = DisplayListBuilder::new(page);
        builder.begin();
        builder.push_stacking_context(
            SpaceAndClipInfo::root_scroll(page).spatial_id,
            PrimitiveFlags::default(),
            None,
            TransformStyle::Flat,
            MixBlendMode::Normal,
            &[],
            &[],
            RasterSpace::Screen,
            StackingContextFlags::empty(),
            snapshot,
        );
        builder.pop_stacking_context();
        let list = builder.end().1;
        process
            .api
            .send_display_list(process.webview, &info(&process, epoch), list);
        assert_eq!(is_painted(&process, &painted, epoch), snapshot.is_none());
        assert_eq!(process.record.refused() as u32, epoch - 1);
    }
}

/// The gate goes on after such a list, and reads no other list of the
/// process.
#[test]
fn a_display_list_that_cannot_be_read_is_refused_and_no_other_is_read() {
    let (painting, painted) = window();
    let broken = process(1, &painting);
    let other = process(2, &painting);
    send_list(&broken, info(&broken, 1), &[0xff; 4096]);
    assert!(!is_painted(&broken, &painted, 1));
    assert_eq!(broken.record.refused(), 1);
    send_list(&broken, info(&broken, 2), b"items");
    assert!(!is_painted(&broken, &painted, 2));
    assert_eq!(broken.record.refused(), 2);
    send_list(&other, info(&other, 3), b"items");
    assert!(is_painted(&other, &painted, 3));
    assert_eq!(other.record.refused(), 0);
}

/// A page's script can nest as deeply as it likes. Its list is refused, but the process, which
/// other pages may share, does not end for it (check 50), as it does for a list that layout never
/// makes.
#[test]
fn check_18_a_list_that_is_too_deep_does_not_end_the_process() {
    let (process, painted) = process_with_frames();
    let page = process.page.into();
    let send = |epoch, pushes: usize, pops: usize| {
        let mut builder = DisplayListBuilder::new(page);
        builder.begin();
        for _ in 0..pushes {
            builder.push_stacking_context(
                SpaceAndClipInfo::root_scroll(page).spatial_id,
                PrimitiveFlags::default(),
                None,
                TransformStyle::Flat,
                MixBlendMode::Normal,
                &[],
                &[],
                RasterSpace::Screen,
                StackingContextFlags::empty(),
                None,
            );
        }
        for _ in 0..pops {
            builder.pop_stacking_context();
        }
        let list = builder.end().1;
        process
            .api
            .send_display_list(process.webview, &info(&process, epoch), list);
    };
    // One more that counts ends the process.
    for _ in 1..MOST_REFUSALS_IN_WINDOW {
        process
            .record
            .refuse("paint", "SendDisplayList", "a test".to_owned());
    }
    let grace = Duration::from_secs(60);
    send(1, MOST_NESTED + 1, MOST_NESTED + 1);
    assert!(!is_painted(&process, &painted, 1));
    assert_eq!(process.record.refused(), MOST_REFUSALS_IN_WINDOW);
    assert_eq!(process.record.why_to_end(grace), None);
    send(2, 0, 1);
    // The process is not listened to from here on, so nothing that it sends could be waited for.
    assert!(painted.recv_timeout(Duration::from_secs(1)).is_err());
    assert_eq!(process.record.refused(), MOST_REFUSALS_IN_WINDOW + 1);
    assert!(process.record.why_to_end(grace).is_some());
}

/// Painting adds up how deep the pages in each other go, so the gate tells it how deep each list is
/// and where in it the embedded pages are.
#[test]
fn check_18_painting_is_told_how_deep_a_list_goes() {
    let (painting, port) = unbounded::<Result<PaintMessage, SendError>>();
    let process = process(1, &painting);
    process.record.set_own_namespace(OWN_NAMESPACE);
    let frame = numbered(OWN_NAMESPACE, 1);
    process.record.hold_frame(process.page, frame);
    let page = process.page.into();
    let place = SpaceAndClipInfo::root_scroll(page);
    let mut builder = DisplayListBuilder::new(page);
    builder.begin();
    for index in 0..3 {
        if index == 2 {
            builder.push_iframe(
                LayoutRect::zero(),
                LayoutRect::zero(),
                &place,
                frame.into(),
                true,
            );
        }
        builder.push_stacking_context(
            place.spatial_id,
            PrimitiveFlags::default(),
            None,
            TransformStyle::Flat,
            MixBlendMode::Normal,
            &[],
            &[],
            RasterSpace::Screen,
            StackingContextFlags::empty(),
            None,
        );
    }
    for _ in 0..3 {
        builder.pop_stacking_context();
    }
    let mut paint_info = info(&process, 1);
    let node = paint_info.root_scroll_node_id;
    paint_info
        .iframes
        .insert(frame.into(), (node, LayoutRect::zero()));
    process
        .api
        .send_display_list(process.webview, &paint_info, builder.end().1);
    let message = port.recv_timeout(LONG).expect("a message");
    let Ok(PaintMessage::DisplayListReceived {
        display_list_depth, ..
    }) = message
    else {
        panic!("not a display list");
    };
    // Every page has two spatial nodes of its own.
    let nested = |stacking_contexts| Nesting {
        stacking_contexts,
        spatial_nodes: 2,
        clips: 0,
    };
    // The frame is a clip.
    let around = Nesting {
        clips: 1,
        ..nested(2)
    };
    let expected = DisplayListDepth {
        deepest: nested(3),
        embedded: vec![(frame.into(), around)],
        // The stacking contexts and the page.
        walks: 4,
        // The frame's clip.
        work: 1,
    };
    assert_eq!(display_list_depth, expected);
}

/// A list, or its information, that breaks a rule of its own (issue #1014; each rule is tried in
/// `src/display_list/tests.rs`) is refused and counted. Its bytes could be read, so the next list
/// of the process is looked at, and nothing changes for another process.
#[test]
fn check_18_a_list_that_is_not_whole_is_refused_and_the_next_is_painted() {
    let (painting, painted) = window();
    let broken = process(1, &painting);
    let other = process(2, &painting);
    let page = broken.page.into();
    let mut builder = DisplayListBuilder::new(page);
    builder.begin();
    builder.pop_stacking_context();
    let list = builder.end().1;
    broken
        .api
        .send_display_list(broken.webview, &info(&broken, 1), list);
    assert!(!is_painted(&broken, &painted, 1));
    assert_eq!(broken.record.refused(), 1);

    let mut circle = info(&broken, 2);
    let root = circle.root_reference_frame_id;
    circle.scroll_tree.nodes[1].children.push(root);
    broken
        .api
        .send_display_list(broken.webview, &circle, list_of(broken.page, 3, &[]));
    assert!(!is_painted(&broken, &painted, 2));
    assert_eq!(broken.record.refused(), 2);

    for (process, epoch) in [(&broken, 3), (&other, 4)] {
        let list = list_of(process.page, 3, &[]);
        process
            .api
            .send_display_list(process.webview, &info(process, epoch), list);
        assert!(is_painted(process, &painted, epoch));
    }
    assert_eq!(broken.record.refused(), 2);
    assert_eq!(other.record.refused(), 0);
}

/// Text with a font instance of its own for each entry: the instance, the number of glyphs and
/// whether the run is drawn with options (which makes its item longer). A rectangle stands before
/// each run and after the last, so that what stays of the list has to stay whole.
fn text_list(page: PipelineId, runs: &[(FontInstanceKey, usize, bool)]) -> BuiltDisplayList {
    let place = SpaceAndClipInfo::root_scroll(page.into());
    let bounds = LayoutRect::zero();
    let common = CommonItemProperties::new(bounds, place);
    let mut builder = DisplayListBuilder::new(page.into());
    builder.begin();
    for (key, glyphs, with_options) in runs {
        builder.push_rect(&common, bounds, ColorF::BLACK);
        let glyphs: Vec<GlyphInstance> = (0..*glyphs)
            .map(|index| GlyphInstance {
                index: index as u32,
                point: LayoutPoint::zero(),
            })
            .collect();
        let options = with_options.then(GlyphOptions::default);
        builder.push_text(&common, bounds, &glyphs, *key, ColorF::BLACK, options);
    }
    builder.push_rect(&common, bounds, ColorF::BLACK);
    builder.end().1
}

/// The items that `runs` of [`text_list`] come to with the runs that `stays` says no to taken
/// out, rectangles and all the rest where they were.
fn items_without(
    page: PipelineId,
    runs: &[(FontInstanceKey, usize, bool)],
    stays: impl Fn(FontInstanceKey) -> bool,
) -> Vec<u8> {
    let kept: Vec<_> = runs
        .iter()
        .map(|&(key, glyphs, options)| (key, if stays(key) { glyphs } else { 0 }, options))
        .collect();
    // `push_text` writes nothing for a run of no glyphs.
    text_list(page, &kept).items_data().to_vec()
}

/// Send `list` for `process` and return the bytes of its items as the window's thread has them.
fn painted_items(
    process: &Process,
    painted: &Receiver<Painted>,
    list: BuiltDisplayList,
) -> Vec<u8> {
    let (payload, descriptor) = list.into_data();
    let (info_sender, info_receiver) = generic_channel::channel().expect("a channel");
    let (data_sender, data_receiver) = generic_channel::channel().expect("a channel");
    raw(&process.api)
        .send(PaintMessage::SendDisplayList {
            webview_id: process.webview,
            display_list_descriptor: descriptor,
            display_list_info_receiver: info_receiver,
            display_list_data_receiver: data_receiver.into(),
        })
        .expect("sending");
    info_sender.send(info(process, 1)).expect("sending");
    data_sender
        .send(SerializableDisplayListPayload {
            items_data: payload.items_data,
            spatial_tree: payload.spatial_tree,
        })
        .expect("sending");
    match next(painted, LONG) {
        Painted::DisplayList(_, items) => items,
        other => panic!("a display list, not {other:?}"),
    }
}

fn instance_key(number: u32) -> FontInstanceKey {
    FontInstanceKey::new(IdNamespace(1), number)
}

#[test]
fn check_18_a_display_list_keeps_only_the_text_of_the_instances_of_its_process() {
    let (painting, painted) = window();
    let own_process = process(1, &painting);
    let other = process(2, &painting);
    let (own, deleted, theirs, unknown) = (
        instance_key(1),
        instance_key(2),
        instance_key(3),
        instance_key(4),
    );
    // The key that a refused request is answered with.
    let none = instance_key(u32::MAX);
    let font = FontKey::new(IdNamespace(1), 1);
    own_process.record.hold_font_key(font);
    own_process.record.hold_font_instance_key(own);
    own_process.record.hold_font_instance_key(deleted);
    other.record.hold_font_instance_key(theirs);
    // A page may still draw with an instance that it has deleted: the process adds a font and
    // an instance of it, and deletes the instance.
    let api = &own_process.api;
    api.add_font(
        font,
        Arc::new(GenericSharedMemory::from_bytes(b"a font")),
        0,
    );
    api.add_font_instance(
        deleted,
        font,
        16.0,
        FontInstanceOptions::default(),
        FontInstancePlatformOptions::default(),
        Vec::new(),
    );
    api.remove_unused_font_resources(
        PainterId::from(own_process.webview),
        Vec::new(),
        vec![deleted],
    );
    for _ in 0..3 {
        assert_eq!(next(&painted, LONG), Painted::Other);
    }
    assert_eq!(own_process.record.refused(), 0);

    // A run that is longer than one item holds is two items.
    let runs = [
        (theirs, 3, false),
        (own, 5, true),
        (unknown, MAX_TEXT_RUN_LENGTH + 1, true),
        (deleted, 1, false),
        (none, 2, false),
        (theirs, 1, true),
        (own, MAX_TEXT_RUN_LENGTH + 1, false),
    ];
    let allowed = |key| key == own || key == deleted || key == none;
    let page = own_process.page;
    assert_eq!(
        painted_items(&own_process, &painted, text_list(page, &runs)),
        items_without(page, &runs, allowed)
    );
    // One count for the list, however many runs it lost.
    assert_eq!(
        own_process.record.refused(),
        1,
        "{:?}",
        own_process.record.refusals()
    );

    // A list with its own instances only is passed on as it is, and counted for nothing.
    let honest = [(own, 4, true), (none, 1, false), (deleted, 2, false)];
    assert_eq!(
        painted_items(&own_process, &painted, text_list(page, &honest)),
        text_list(page, &honest).items_data()
    );
    assert_eq!(own_process.record.refused(), 1);
    assert_eq!(other.record.refused(), 0);
}

/// A list with one picture of `key`.
fn image_list(page: PipelineId, key: ImageKey) -> BuiltDisplayList {
    let place = SpaceAndClipInfo::root_scroll(page.into());
    let bounds = LayoutRect::from_size(LayoutSize::new(1.0, 1.0));
    let common = CommonItemProperties::new(bounds, place);
    let mut builder = DisplayListBuilder::new(page.into());
    builder.begin();
    builder.push_image(
        &common,
        bounds,
        ImageRendering::Auto,
        AlphaType::PremultipliedAlpha,
        key,
        ColorF::WHITE,
    );
    builder.end().1
}

/// Issue #1421: a list may name each key that its process was given, also one whose image it has
/// not added yet or has just deleted, and no other.
#[test]
fn check_18_a_display_list_names_only_the_images_of_its_process() {
    let (painting, painted) = window();
    let own_process = process(1, &painting);
    let other = process(2, &painting);
    let key = |number| ImageKey::new(IdNamespace(1), number);
    let (added, deleted, unused, theirs, unknown) = (key(1), key(2), key(3), key(4), key(5));
    own_process.record.hold_image_keys([added, deleted, unused]);
    other.record.hold_image_keys([theirs]);
    for image in [added, deleted] {
        own_process.api.add_image(
            image,
            ImageDescriptor::new(1, 1, ImageFormat::BGRA8, ImageDescriptorFlags::empty()),
            SerializableImageData::Raw(GenericSharedMemory::from_bytes(&[0; 4])),
            false,
        );
    }
    own_process.api.delete_image(deleted);
    for _ in 0..3 {
        assert_eq!(next(&painted, LONG), Painted::Other);
    }

    let page = own_process.page;
    for image in [added, deleted, unused] {
        let list = image_list(page, image);
        let items = list.items_data().to_vec();
        assert_eq!(painted_items(&own_process, &painted, list), items);
    }
    assert_eq!(own_process.record.refused(), 0);

    for (count, image) in [theirs, unknown].into_iter().enumerate() {
        let (payload, descriptor) = image_list(page, image).into_data();
        let (info_sender, info_receiver) = generic_channel::channel().expect("a channel");
        let (data_sender, data_receiver) = generic_channel::channel().expect("a channel");
        raw(&own_process.api)
            .send(PaintMessage::SendDisplayList {
                webview_id: own_process.webview,
                display_list_descriptor: descriptor,
                display_list_info_receiver: info_receiver,
                display_list_data_receiver: data_receiver.into(),
            })
            .expect("sending");
        info_sender.send(info(&own_process, 1)).expect("sending");
        data_sender
            .send(SerializableDisplayListPayload {
                items_data: payload.items_data,
                spatial_tree: payload.spatial_tree,
            })
            .expect("sending");
        refused_within(&own_process.record, count + 1, LONG);
    }
    // Neither of the two reached the window: the next list that does is this one.
    let list = image_list(page, added);
    let items = list.items_data().to_vec();
    assert_eq!(painted_items(&own_process, &painted, list), items);
    assert_eq!(own_process.record.refused(), 2);
    assert_eq!(other.record.refused(), 0);
}

/// The gate reads the list again as painting will read it.
#[test]
fn check_18_the_gate_reads_a_display_list_again_after_text_was_taken_out() {
    let (painting, painted) = window();
    let process = process(1, &painting);
    let list = text_list(process.page, &[(instance_key(1), 50, false)]);
    // Without the rectangle and the zeroes after the text.
    let mut builder = DisplayListBuilder::new(process.page.into());
    builder.begin();
    let zeroes = builder.end().1.items_data().len();
    let mut after = DisplayListBuilder::new(process.page.into());
    after.begin();
    let place = SpaceAndClipInfo::root_scroll(process.page.into());
    let common = CommonItemProperties::new(LayoutRect::zero(), place);
    after.push_rect(&common, LayoutRect::zero(), ColorF::BLACK);
    let rectangle = after.end().1.items_data().len() - zeroes;
    let items = &list.items_data()[..list.items_data().len() - zeroes - rectangle];

    send_list(&process, info(&process, 1), items);
    assert!(!is_painted(&process, &painted, 1));
    assert_eq!(
        process.record.refused(),
        1,
        "{:?}",
        process.record.refusals()
    );
}

/// An array of the list belongs to the item after it. With the text between them taken out it
/// belongs to another one, so the gate holds the list to its rules (#1014) once more. The next list
/// of the process is looked at.
#[test]
fn check_18_a_display_list_is_whole_after_text_was_taken_out() {
    let (painting, painted) = window();
    let process = process(1, &painting);
    let own = instance_key(1);
    process.record.hold_font_instance_key(own);
    let page = process.page.into();
    let place = SpaceAndClipInfo::root_scroll(page);
    let bounds = LayoutRect::zero();
    // More filters than a stacking context may have, before the text and not before the context.
    let list = |key| {
        let mut builder = DisplayListBuilder::new(page);
        builder.begin();
        builder.push_item(&DisplayItem::SetFilterOps);
        builder.push_iter(vec![FilterOp::Invert(1.0); MOST_NESTED]);
        let common = CommonItemProperties::new(bounds, place);
        let glyphs = [GlyphInstance::default()];
        builder.push_text(&common, bounds, &glyphs, key, ColorF::BLACK, None);
        builder.push_stacking_context(
            place.spatial_id,
            PrimitiveFlags::default(),
            None,
            TransformStyle::Flat,
            MixBlendMode::Normal,
            &[],
            &[],
            RasterSpace::Screen,
            StackingContextFlags::empty(),
            None,
        );
        builder.pop_stacking_context();
        builder.end().1
    };
    for (epoch, key, is_whole) in [(1, own, true), (2, instance_key(2), false), (3, own, true)] {
        process
            .api
            .send_display_list(process.webview, &info(&process, epoch), list(key));
        assert_eq!(is_painted(&process, &painted, epoch), is_whole, "{epoch}");
    }
    assert_eq!(process.record.refused(), 1);
}

/// The instance of a system font is the service's own, and every process that asks for it may
/// draw with it: one that did not ask may not.
#[cfg(target_os = "linux")]
#[test]
fn check_18_a_display_list_keeps_the_text_of_a_system_font_that_its_process_asked_for() {
    let (painting, painted) = window();
    let asked = process(1, &painting);
    let also_asked = process(2, &painting);
    let did_not = process(3, &painting);
    let system = instance_key(7);
    let (service, port) =
        generic_channel::channel::<SystemFontServiceMessage>().expect("a channel");
    thread::spawn(move || {
        while let Ok(message) = port.recv() {
            if let SystemFontServiceMessage::ForProcess(
                _,
                ProcessFontRequest::GetFontInstance(.., reply),
            ) = message
            {
                let _ = reply.send(system);
            }
        }
    });
    let ask = |process: &Process| {
        let gated = preck_broker::admit_font_service(
            &process.record,
            &SystemFontServiceProxySender(service.clone()),
        );
        let (reply, answer) = generic_channel::channel().expect("a channel");
        gated
            .0
            .send(SystemFontServiceMessage::GetFontInstance(
                PainterId::from(process.webview),
                FontIdentifier::Local(LocalFontIdentifier {
                    path: Atom::from("/usr/share/fonts/a.ttf"),
                    face_index: 0,
                    named_instance_index: 0,
                }),
                Au::from_px(16),
                FontInstanceOptions::default(),
                FontInstancePlatformOptions::default(),
                Vec::new(),
                reply,
            ))
            .expect("the gate takes it");
        assert_eq!(answer.try_recv_timeout(LONG).ok(), Some(system));
    };
    ask(&asked);
    ask(&also_asked);

    let runs = [(system, 3, false)];
    for process in [&asked, &also_asked] {
        let list = text_list(process.page, &runs);
        let items = list.items_data().to_vec();
        assert_eq!(painted_items(process, &painted, list), items);
        assert_eq!(process.record.refused(), 0);
    }
    let page = did_not.page;
    assert_eq!(
        painted_items(&did_not, &painted, text_list(page, &runs)),
        items_without(page, &runs, |_| false)
    );
    assert_eq!(did_not.record.refused(), 1);
}

/// How long the window's thread is busy with taking a display list's data, and how long a list
/// takes from the sender to the window's thread. How much of that the gate takes to go through it
/// is in the figures of `src/display_list/tests.rs`. Run by hand, with `--release`:
/// `cargo test --release -p preck-broker --test display_list figures -- --ignored --nocapture`
#[test]
#[ignore = "prints figures"]
fn figures() {
    in_several_processes();
    // Rectangles; then pieces of text of 40 glyphs, a rectangle before each, with an instance
    // that the process was given and with one that it was not.
    for (rectangles, texts, given) in [
        (250usize, 0usize, true),
        (6_000, 0, true),
        (60_000, 0, true),
        (0, 100, true),
        (0, 1_000, true),
        (0, 10_000, true),
        (0, 1_000, false),
    ] {
        let (painting, port) = unbounded::<Result<PaintMessage, SendError>>();
        let sender_process = process(1, &painting);
        let api = sender_process.api.clone();
        let (webview, page) = (sender_process.webview, sender_process.page);
        let paint_info = info(&sender_process, 1);
        if given {
            sender_process
                .record
                .hold_font_instance_key(instance_key(1));
        }
        let list = if texts == 0 {
            list_of(page, rectangles, &[])
        } else {
            text_list(page, &vec![(instance_key(1), 40, false); texts])
        };
        let size = list.items_data().len();
        let lists = 300;
        let (go, ready) = unbounded::<Instant>();
        let (done, finished) = unbounded::<()>();
        thread::spawn(move || {
            for _ in 0..lists {
                let list = list.clone();
                go.send(Instant::now()).expect("the window");
                api.send_display_list(webview, &paint_info, list);
                // One at a time, as frames are.
                finished.recv().expect("the window");
            }
        });
        let mut busy = Vec::new();
        let mut whole = Vec::new();
        for _ in 0..lists {
            let message = port.recv().expect("a message").expect("readable");
            let arrived = Instant::now();
            match message {
                PaintMessage::SendDisplayList {
                    display_list_info_receiver,
                    display_list_data_receiver,
                    ..
                } => {
                    display_list_info_receiver.recv().expect("info");
                    display_list_data_receiver.recv().expect("data");
                },
                PaintMessage::DisplayListReceived { .. } => {},
                _ => panic!("another message"),
            }
            busy.push(arrived.elapsed());
            whole.push(ready.recv().expect("the sender").elapsed());
            done.send(()).expect("the sender");
        }
        busy.sort();
        whole.sort();
        println!(
            "{rectangles} rectangles, {texts} texts (given: {given}), {size} bytes: the window's thread {:?} median, {:?} 95th; sender to window {:?} median, {:?} 95th",
            busy[lists / 2],
            busy[lists * 95 / 100],
            whole[lists / 2],
            whole[lists * 95 / 100],
        );
    }
}

/// Issue #1285: the items of a very long page's list are not copied through the channel, so
/// sending them does not wait for the reader. They arrive as they were sent.
#[test]
fn the_items_of_a_long_display_list_are_sent_without_waiting_for_the_reader() {
    in_several_processes();
    // As much as a very long page's list has, and nothing that repeats at a block's length.
    let items: Vec<u8> = (0..8_000_000u32).map(|n| (n % 251) as u8).collect();
    let (sender, receiver) = generic_channel::channel().expect("a channel");
    let (sent, when_sent) = unbounded();
    let message = payload(&items);
    let sending = thread::spawn(move || {
        sender.send(message).expect("sending");
        sent.send(()).expect("telling");
    });

    when_sent
        .recv_timeout(AT_ONCE)
        .expect("the send waits for the reader");
    let received: SerializableDisplayListPayload = receiver.recv().expect("receiving");
    assert!(received.items_data == items, "the items are not as sent");
    sending.join().expect("the sender");
}

/// Items long enough to go in shared memory.
#[cfg(windows)]
fn long_items() -> SerializableDisplayListPayload {
    payload(&vec![7; 100_000])
}

/// Poll until this program has no more than `bound` handles.
#[cfg(windows)]
fn handles_fall_to(bound: usize) {
    let start = Instant::now();
    while open_handles::count() > bound {
        assert!(
            start.elapsed() < LONG,
            "{} handles, at most {bound} are allowed",
            open_handles::count()
        );
        thread::sleep(Duration::from_millis(50));
    }
}

/// Issue #1285: a list for a page that has gone is not read, and leaves no shared memory behind.
#[cfg(windows)]
#[test]
fn lists_for_a_page_that_has_gone_leave_no_handles_behind() {
    let _alone = many_descriptors();
    let (painting, _painted) = window();
    let process = process(1, &painting);
    let gone = PipelineId {
        namespace_id: process.page.namespace_id,
        index: Index::new(2).expect("an index"),
    };
    let url = ServoUrl::parse("http://www.own.example/").expect("an address");
    process.record.hold_pipeline(gone, process.webview, &url);
    process
        .record
        .release_pipeline_at(gone, Instant::now() - Duration::from_secs(11));
    let lists = 500;
    let before = open_handles::count();
    // The lists wait behind a silent one until all of their data is written.
    let silent = announce(&process);
    for _ in 0..lists {
        let announced = announce(&process);
        announced.info.send(info_of(gone, 1)).expect("sending");
        announced.data.send(long_items()).expect("sending");
    }
    assert!(open_handles::count() >= before + lists, "nothing is held");
    drop(silent);
    refused_within(&process.record, lists, LONG);
    // The margin is for the tests that run beside.
    handles_fall_to(before + lists / 2);
}

/// The data may be sent after the information has shown that the list is not wanted: the gate
/// still takes it, so that nothing is written to a receiver that closes under it.
#[cfg(windows)]
#[test]
fn the_data_of_a_list_for_a_page_that_has_gone_is_still_taken() {
    let (painting, _painted) = window();
    let process = process(1, &painting);
    let announced = announce(&process);
    let never_made = PipelineId {
        namespace_id: process.page.namespace_id,
        index: Index::new(77).expect("an index"),
    };
    announced
        .info
        .send(info_of(never_made, 1))
        .expect("sending");
    refused_within(&process.record, 1, AT_ONCE);
    thread::sleep(Duration::from_millis(200));
    announced
        .data
        .send(long_items())
        .expect("the receiver is closed");
}

/// However a list is dropped, on the router thread too: data that has arrived is thrown away.
#[cfg(windows)]
#[test]
fn a_receiver_that_is_dropped_leaves_no_handles_behind() {
    let _alone = many_descriptors();
    in_several_processes();
    let lists = 500;
    let before = open_handles::count();
    let sent: Vec<_> = (0..lists)
        .map(|_| {
            let (sender, receiver) = generic_channel::channel().expect("a channel");
            sender.send(long_items()).expect("sending");
            (sender, DisplayListDataReceiver::from(receiver))
        })
        .collect();
    assert!(open_handles::count() >= before + lists, "nothing is held");
    drop(sent);
    handles_fall_to(before + lists / 2);
}

/// A display list that is the last thing held against its process (check 50) is not painted,
/// though it would pass without its text (issue #1334).
#[test]
fn a_display_list_that_breaks_the_rules_for_the_last_time_is_not_painted() {
    let (painting, painted) = window();
    let process = process(1, &painting);
    for _ in 1..preck_broker::MOST_REFUSALS_IN_WINDOW {
        process
            .record
            .refuse("test", "test", "on purpose".to_owned());
    }
    let list = text_list(process.page, &[(instance_key(4), 1, false)]);
    let (payload, descriptor) = list.into_data();
    let (info_sender, info_receiver) = generic_channel::channel().expect("a channel");
    let (data_sender, data_receiver) = generic_channel::channel().expect("a channel");
    raw(&process.api)
        .send(PaintMessage::SendDisplayList {
            webview_id: process.webview,
            display_list_descriptor: descriptor,
            display_list_info_receiver: info_receiver,
            display_list_data_receiver: data_receiver.into(),
        })
        .expect("sending");
    info_sender.send(info(&process, 1)).expect("sending");
    data_sender
        .send(SerializableDisplayListPayload {
            items_data: payload.items_data,
            spatial_tree: payload.spatial_tree,
        })
        .expect("sending");
    assert!(painted.recv_timeout(Duration::from_secs(1)).is_err());
    assert_eq!(
        process.record.refused(),
        preck_broker::MOST_REFUSALS_IN_WINDOW
    );
}

/// A message with one picture of one pixel, in a region of its own.
#[cfg(target_os = "linux")]
fn picture(process: &Process, number: u32) -> PaintMessage {
    let painter = PainterId::from(process.webview);
    let descriptor = ImageDescriptor {
        format: ImageFormat::BGRA8,
        size: DeviceIntSize::new(1, 1),
        stride: None,
        offset: 0,
        flags: ImageDescriptorFlags::empty(),
    };
    // An `AddImage`: an update of a key that no image was added under is refused by the rules.
    let update = ImageUpdate::AddImage(
        ImageKey::new(IdNamespace::from(painter), number),
        descriptor,
        SerializableImageData::Raw(GenericSharedMemory::from_bytes(&[0; 4])),
        false,
    );
    PaintMessage::UpdateImages(painter, [update].into_iter().collect())
}

/// Wait until the first process has read all that was sent: it refuses, or holds, no more.
#[cfg(target_os = "linux")]
fn all_read(record: &ProcessRecord) {
    let state = || (record.refused(), record.answers().descriptors());
    let start = Instant::now();
    let (mut last, mut since) = (state(), Instant::now());
    while since.elapsed() < Duration::from_millis(500) {
        assert!(start.elapsed() < LONG, "it does not stop");
        thread::sleep(Duration::from_millis(20));
        if state() != last {
            (last, since) = (state(), Instant::now());
        }
    }
}

/// #744: with painting not reading, what one process's messages make the first process hold is in
/// its share of the budget, pictures and display lists alike, and another process still draws.
#[cfg(target_os = "linux")]
#[test]
fn check_744_what_waits_for_painting_is_within_the_share() {
    let _alone = many_descriptors();
    let (painting, port) = unbounded::<Result<PaintMessage, SendError>>();
    let budget = DescriptorBudget::for_limit(8192);
    // The share of one process that is alone: the half of the budget that is for whoever asks.
    let share = budget.most() / 2;
    let flooding = process_with_budget(1, &painting, &budget);
    let other = process_with_budget(2, &painting, &budget);
    flooding
        .record
        .hold_image_keys((0..5_000).map(|number| ImageKey::new(IdNamespace(1), number)));
    other
        .record
        .hold_image_keys([ImageKey::new(IdNamespace(2), 0)]);
    let way = raw(&flooding.api);
    // Behind a list whose data does not come the lists wait, each with its two receivers.
    let idle = flooding.record.answers().descriptors();
    let silent = announce(&flooding);
    for _ in 0..100 {
        announce_and_leave(&flooding, &way);
    }
    let start = Instant::now();
    while flooding.record.answers().descriptors() < idle + 200 {
        assert!(start.elapsed() < AT_ONCE, "waiting lists are not counted");
        thread::sleep(Duration::from_millis(20));
    }
    drop(silent);
    while flooding.record.answers().descriptors() > idle {
        assert!(start.elapsed() < LONG, "their count is not given back");
        thread::sleep(Duration::from_millis(20));
    }
    let before = open_descriptors();
    for number in 0..5_000 {
        way.send(picture(&flooding, number)).expect("sending");
        announce_and_leave(&flooding, &way);
    }
    all_read(&flooding.record);
    let grown = open_descriptors().saturating_sub(before);
    // The margin is for the tests that run beside.
    assert!(grown <= share + 200, "{grown} descriptors more");
    assert!(flooding.record.answers().descriptors() <= share);
    // The pictures wait, and are counted.
    assert!(flooding.record.answers().descriptors() > share / 2);
    assert!(flooding.record.refused() > 0, "nothing was refused");

    raw(&other.api).send(picture(&other, 0)).expect("sending");
    let its_own = PainterId::from(other.webview);
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < LONG, "the other's picture did not pass");
        if let Ok(Ok(PaintMessage::UpdateImages(painter, _))) = port.recv_timeout(AT_ONCE) &&
            painter == its_own
        {
            break;
        }
    }
    assert_eq!(other.record.refused(), 0);

    // Painting takes what waited, and it is all given back.
    while port.try_recv().is_ok() {}
    let start = Instant::now();
    while flooding.record.answers().descriptors() > 0 {
        assert!(start.elapsed() < LONG, "not given back");
        thread::sleep(Duration::from_millis(20));
        while port.try_recv().is_ok() {}
    }
}
