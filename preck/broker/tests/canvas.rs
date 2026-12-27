// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Check 33, the canvas thread (issue #400, F6 of `docs/design/process-broker.md`).
//!
//! The stand-in for the canvas thread is as unforgiving as the real one: it **panics** (here: counts
//! `bogus`) at a number that was never made or was destroyed, and a test that sends such a number
//! must find the count at zero. A canvas is made the way the engine makes one: the process asks
//! the constellation (`CreateCanvasPaintThread`), the message goes through the first process's rule,
//! the stand-in constellation answers into the reply that the rule put in, and the process takes
//! its gate and its canvas number from its own reply.

use std::cell::Cell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use euclid::default::{Rect, Size2D, Transform2D};
use paint_api::{ImageUpdate, PaintMessage, SerializableImageData};
use pixels::SharedSnapshot;
use preck_broker::canvas::{CreateReply, check, creation, rule as canvas_rule};
use preck_broker::constellation::rule;
use preck_broker::{
    MOST_CANVAS_AREA, MOST_CANVAS_PIXELS, MOST_CANVAS_SIDE, MOST_CANVASES, MOST_IMAGE_KEYS,
    MOST_PENDING_REPLIES, ProcessRecord,
};
use servo_base::Epoch;
use servo_base::generic_channel::{GenericReceiver, GenericSender, GenericSharedMemory, channel};
use servo_base::id::{PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId};
use servo_canvas_traits::canvas::{
    CanvasCommand, CanvasId, CanvasMsg, CompositionOptions, CompositionOrBlending,
    FillOrStrokeStyle, FillRule, LineCapStyle, LineJoinStyle, LineOptions, Path, ShadowOptions,
};
use servo_constellation_traits::ScriptToConstellationMessage;
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use style::color::AbsoluteColor;
use webrender_api::{IdNamespace, ImageDescriptor, ImageDescriptorFlags, ImageFormat, ImageKey};

/// What a process reads its answer to a request for a canvas from.
type Answers = GenericReceiver<Option<(GenericSender<CanvasMsg>, CanvasId)>>;

fn own() -> ServoUrl {
    ServoUrl::parse("http://www.own.example/page.html").expect("an address")
}

/// What the canvas thread has seen.
#[derive(Default)]
struct Seen {
    /// Each message, by the number it was for and the name of its command (each of a batch).
    commands: Vec<(u64, &'static str)>,
}

/// The canvas thread and the constellation, as stand-ins.
struct Canvas {
    /// The thread's sender, which is the one that every process held before.
    sender: GenericSender<CanvasMsg>,
    live: Arc<Mutex<HashSet<u64>>>,
    /// Messages for a number that is not live: the real thread panics at each.
    bogus: Arc<AtomicUsize>,
    seen: Arc<Mutex<Seen>>,
    next: AtomicU64,
}

fn name_of(command: &CanvasCommand) -> &'static str {
    match command {
        CanvasCommand::Recreate(_) => "Recreate",
        CanvasCommand::Destroy => "Destroy",
        CanvasCommand::SetImageKey(_) => "SetImageKey",
        CanvasCommand::DrawImage(..) => "DrawImage",
        CanvasCommand::DrawEmptyImage(..) => "DrawEmptyImage",
        CanvasCommand::DrawImageInOther(..) => "DrawImageInOther",
        CanvasCommand::ClearRect(..) => "ClearRect",
        CanvasCommand::ClipPath(..) => "ClipPath",
        CanvasCommand::PopClips(_) => "PopClips",
        CanvasCommand::FillPath(..) => "FillPath",
        CanvasCommand::FillText(..) => "FillText",
        CanvasCommand::StrokeText(..) => "StrokeText",
        CanvasCommand::FillRect(..) => "FillRect",
        CanvasCommand::GetImageData(..) => "GetImageData",
        CanvasCommand::PutImageData(..) => "PutImageData",
        CanvasCommand::StrokeRect(..) => "StrokeRect",
        CanvasCommand::StrokePath(..) => "StrokePath",
        CanvasCommand::UpdateImage(_) => "UpdateImage",
    }
}

impl Canvas {
    fn new() -> Canvas {
        let (sender, port) = channel::<CanvasMsg>().expect("a channel");
        let live = Arc::new(Mutex::new(HashSet::new()));
        let bogus = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(Seen::default()));
        {
            let (live, bogus, seen) = (Arc::clone(&live), Arc::clone(&bogus), Arc::clone(&seen));
            thread::spawn(move || {
                while let Ok((id, commands)) = port.recv() {
                    for command in commands {
                        run(id.0, command, &live, &bogus, &seen);
                    }
                }
            });
        }
        Canvas {
            sender,
            live,
            bogus,
            seen,
            next: AtomicU64::new(0),
        }
    }

    /// The constellation: it makes a canvas in the thread and answers into `reply`.
    fn answer(&self, reply: &CreateReply) -> CanvasId {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id);
        reply
            .send(Some((self.sender.clone(), CanvasId(id))))
            .expect("the first process's reply is read");
        CanvasId(id)
    }

    fn count(&self, id: u64, name: &str) -> usize {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .commands
            .iter()
            .filter(|seen| seen.0 == id && seen.1 == name)
            .count()
    }

    fn bogus(&self) -> usize {
        self.bogus.load(Ordering::SeqCst)
    }

    fn live(&self, id: u64) -> bool {
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&id)
    }
}

fn run(
    id: u64,
    command: CanvasCommand,
    live: &Mutex<HashSet<u64>>,
    bogus: &AtomicUsize,
    seen: &Mutex<Seen>,
) {
    if !live
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&id)
    {
        bogus.fetch_add(1, Ordering::SeqCst);
        return;
    }
    seen.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .commands
        .push((id, name_of(&command)));
    match command {
        CanvasCommand::Destroy => {
            live.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
        },
        CanvasCommand::DrawImageInOther(other, ..)
            if !live
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(&other.0) =>
        {
            bogus.fetch_add(1, Ordering::SeqCst);
        },
        _ => {},
    }
}

/// One content process that holds one page, whose window's painter is `own_painter`.
struct Process {
    record: Arc<ProcessRecord>,
    webview: WebViewId,
    pipeline: PipelineId,
    own_painter: PainterId,
}

thread_local! {
    static NAMESPACE_INSTALLED: Cell<bool> = const { Cell::new(false) };
}

fn process(namespace: u32) -> Process {
    process_in(namespace, namespace)
}

/// A process that holds a page of the window `window` (the namespace of its painter), whose pages
/// are numbered in `namespace`: two processes of one window are two of these with one `window`.
fn process_in(window: u32, namespace: u32) -> Process {
    // The namespace of ids is one for each thread, and each test runs on a thread of its own: the
    // thread is the content process's, and makes the numbers of its own.
    if !NAMESPACE_INSTALLED.replace(true) {
        PipelineNamespace::install(PipelineNamespaceId(9));
    }
    let record = ProcessRecord::quiet(format!("test {namespace}"));
    let own_painter = PainterId::from(IdNamespace(window));
    let webview = WebViewId::new(own_painter);
    let pipeline = PipelineId {
        namespace_id: PipelineNamespaceId(namespace),
        index: servo_base::id::Index::new(1).expect("an index"),
    };
    record.hold_url(&own());
    record.hold_pipeline(pipeline, webview, &own());
    Process {
        record,
        webview,
        pipeline,
        own_painter,
    }
}

impl Process {
    /// The process asks for a canvas; the first process's rule and the constellation answer. What
    /// the process is given: its gate and the canvas's number, or what it is refused.
    fn ask(
        &self,
        canvas: &Canvas,
        width: u64,
        height: u64,
    ) -> Option<(GenericSender<CanvasMsg>, CanvasId)> {
        let (reply, answers) =
            channel::<Option<(GenericSender<CanvasMsg>, CanvasId)>>().expect("a channel");
        let message = (
            self.webview,
            self.pipeline,
            ScriptToConstellationMessage::CreateCanvasPaintThread(
                Size2D::new(width, height),
                reply,
            ),
        );
        let (_, _, passed) = rule(&self.record, message)?;
        let ScriptToConstellationMessage::CreateCanvasPaintThread(_, interposed) = passed else {
            panic!("the message is the same one");
        };
        canvas.answer(&interposed);
        answers.recv().expect("an answer")
    }

    fn canvas(&self, canvas: &Canvas) -> (GenericSender<CanvasMsg>, CanvasId) {
        self.ask(canvas, 300, 150).expect("a canvas")
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "waited for {what} for 20 seconds"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

/// Send `commands` through `gate`, followed by a marker that the process may send, and wait until
/// the thread has seen the marker. What the gate passed on has reached the thread by then, and
/// what it did not has not.
fn send_all(
    gate: &GenericSender<CanvasMsg>,
    canvas: &Canvas,
    marker: CanvasId,
    messages: Vec<CanvasMsg>,
) {
    let before = canvas.count(marker.0, "PopClips");
    for message in messages {
        gate.send(message).expect("the gate is there");
    }
    gate.send((marker, vec![CanvasCommand::PopClips(0)]))
        .expect("the gate is there");
    wait_until("the marker", || canvas.count(marker.0, "PopClips") > before);
}

fn shadow() -> ShadowOptions {
    ShadowOptions {
        offset_x: 0.0,
        offset_y: 0.0,
        blur: 0.0,
        color: AbsoluteColor::TRANSPARENT_BLACK,
    }
}

fn composition() -> CompositionOptions {
    CompositionOptions {
        alpha: 1.0,
        composition_operation: CompositionOrBlending::default(),
    }
}

fn line() -> LineOptions {
    LineOptions {
        width: 1.0,
        cap_style: LineCapStyle::Butt,
        join_style: LineJoinStyle::Miter,
        miter_limit: 10.0,
        dash: Vec::new(),
        dash_offset: 0.0,
    }
}

fn style() -> FillOrStrokeStyle {
    FillOrStrokeStyle::Color(AbsoluteColor::BLACK)
}

fn rect32() -> Rect<f32> {
    Rect::new(
        euclid::default::Point2D::new(0.0, 0.0),
        Size2D::new(1.0, 1.0),
    )
}

fn rect64() -> Rect<f64> {
    Rect::new(
        euclid::default::Point2D::new(0.0, 0.0),
        Size2D::new(1.0, 1.0),
    )
}

/// One command of each kind that draws, or does anything to a canvas, for the canvas `other` to be
/// named in the ones that name a second.
fn every_command(other: CanvasId, key: ImageKey) -> Vec<CanvasCommand> {
    let (reply, _) = channel().expect("a channel");
    vec![
        CanvasCommand::Recreate(None),
        CanvasCommand::Recreate(Some(Size2D::new(10, 10))),
        CanvasCommand::SetImageKey(key),
        CanvasCommand::DrawImage(
            SharedSnapshot::cleared(Size2D::new(1, 1)),
            rect64(),
            rect64(),
            false,
            shadow(),
            composition(),
            Transform2D::identity(),
        ),
        CanvasCommand::DrawEmptyImage(
            Size2D::new(1, 1),
            rect64(),
            rect64(),
            shadow(),
            composition(),
            Transform2D::identity(),
        ),
        CanvasCommand::DrawImageInOther(
            other,
            rect64(),
            rect64(),
            false,
            shadow(),
            composition(),
            Transform2D::identity(),
        ),
        CanvasCommand::ClearRect(rect32(), Transform2D::identity()),
        CanvasCommand::ClipPath(Path::new(), FillRule::Nonzero, Transform2D::identity()),
        CanvasCommand::PopClips(1),
        CanvasCommand::FillPath(
            style(),
            Path::new(),
            FillRule::Nonzero,
            shadow(),
            composition(),
            Transform2D::identity(),
        ),
        CanvasCommand::FillText(
            rect64(),
            Vec::new(),
            style(),
            shadow(),
            composition(),
            Transform2D::identity(),
        ),
        CanvasCommand::StrokeText(
            rect64(),
            Vec::new(),
            style(),
            line(),
            shadow(),
            composition(),
            Transform2D::identity(),
        ),
        CanvasCommand::FillRect(
            rect32(),
            style(),
            shadow(),
            composition(),
            Transform2D::identity(),
        ),
        CanvasCommand::GetImageData(None, reply),
        CanvasCommand::PutImageData(
            Rect::new(euclid::default::Point2D::new(0, 0), Size2D::new(1, 1)),
            SharedSnapshot::cleared(Size2D::new(1, 1)),
        ),
        CanvasCommand::StrokeRect(
            rect32(),
            style(),
            line(),
            shadow(),
            composition(),
            Transform2D::identity(),
        ),
        CanvasCommand::StrokePath(
            Path::new(),
            style(),
            line(),
            shadow(),
            composition(),
            Transform2D::identity(),
        ),
        CanvasCommand::UpdateImage(None),
    ]
}

#[test]
fn check_33_every_command_is_for_a_canvas_that_the_first_process_made_for_the_process() {
    let thread = Canvas::new();
    let mine = process(3);
    let theirs = process(4);
    let (gate, own_id) = mine.canvas(&thread);
    // The canvas that the marker is for: what the thread has seen of it says that the gate has
    // gone through everything that was sent before.
    let (_, marker) = mine.canvas(&thread);
    let (their_gate, their_id) = theirs.canvas(&thread);
    assert_ne!(own_id, their_id);
    let key = ImageKey::new(IdNamespace(3), 1);
    // The key is one that the first process gave the process (the answer to its request for one).
    mine.record.hold_image_keys([key]);

    let commands = every_command(own_id, key).len();
    for index in 0..commands {
        let name = name_of(&every_command(own_id, key)[index]);
        // Another process's canvas, and a number that was never made: refused.
        for named in [their_id, CanvasId(9_999)] {
            let before = thread.count(named.0, name);
            send_all(
                &gate,
                &thread,
                marker,
                vec![(named, vec![every_command(own_id, key).swap_remove(index)])],
            );
            assert_eq!(
                thread.count(named.0, name),
                before,
                "{name} for the canvas {named:?} reached the thread"
            );
        }
        // The process's own: passed on.
        let before = thread.count(own_id.0, name);
        send_all(
            &gate,
            &thread,
            marker,
            vec![(own_id, vec![every_command(own_id, key).swap_remove(index)])],
        );
        assert_eq!(
            thread.count(own_id.0, name),
            before + 1,
            "{name} for its own canvas did not reach the thread"
        );
    }
    // The commands that name a second canvas name one of another process's.
    let before = thread.count(own_id.0, "DrawImageInOther");
    send_all(
        &gate,
        &thread,
        marker,
        vec![(
            own_id,
            vec![CanvasCommand::DrawImageInOther(
                their_id,
                rect64(),
                rect64(),
                false,
                shadow(),
                composition(),
                Transform2D::identity(),
            )],
        )],
    );
    assert_eq!(thread.count(own_id.0, "DrawImageInOther"), before);
    assert_eq!(thread.bogus(), 0, "the canvas thread would have panicked");
    // Two refusals for each command, and the one above.
    assert_eq!(mine.record.refused(), commands * 2 + 1);
    assert_eq!(
        theirs.record.refused(),
        0,
        "the other process was refused something"
    );
    drop(their_gate);
}

#[test]
fn check_33_a_canvas_that_is_destroyed_is_not_named_again() {
    let thread = Canvas::new();
    let mine = process(3);
    let (gate, id) = mine.canvas(&thread);
    let (_, marker) = mine.canvas(&thread);

    send_all(
        &gate,
        &thread,
        marker,
        vec![(id, vec![CanvasCommand::Destroy])],
    );
    assert!(!thread.live(id.0));
    assert!(!mine.record.holds_canvas(id.0));
    // Everything after the `Destroy` is for a number that the thread no longer has: the real
    // thread would panic at each.
    send_all(
        &gate,
        &thread,
        marker,
        vec![
            (id, vec![CanvasCommand::Destroy]),
            (id, vec![CanvasCommand::Recreate(None)]),
            (
                id,
                vec![CanvasCommand::ClearRect(rect32(), Transform2D::identity())],
            ),
            (
                marker,
                vec![CanvasCommand::DrawImageInOther(
                    id,
                    rect64(),
                    rect64(),
                    false,
                    shadow(),
                    composition(),
                    Transform2D::identity(),
                )],
            ),
        ],
    );
    assert_eq!(thread.bogus(), 0);
    assert_eq!(mine.record.canvases_held(), 1);
}

#[test]
fn check_33_a_batch_is_checked_command_by_command() {
    let thread = Canvas::new();
    let mine = process(3);
    let theirs = process(4);
    let (gate, id) = mine.canvas(&thread);
    let (_, marker) = mine.canvas(&thread);
    let (_, their_id) = theirs.canvas(&thread);

    // A batch that is all its own passes (that is how the engine sends its commands).
    send_all(
        &gate,
        &thread,
        marker,
        vec![(
            id,
            vec![
                CanvasCommand::ClearRect(rect32(), Transform2D::identity()),
                CanvasCommand::FillRect(
                    rect32(),
                    style(),
                    shadow(),
                    composition(),
                    Transform2D::identity(),
                ),
                CanvasCommand::DrawImageInOther(
                    marker,
                    rect64(),
                    rect64(),
                    false,
                    shadow(),
                    composition(),
                    Transform2D::identity(),
                ),
            ],
        )],
    );
    assert_eq!(thread.count(id.0, "ClearRect"), 1);
    assert_eq!(thread.count(id.0, "FillRect"), 1);

    // One command that names another process's canvas refuses the whole batch.
    send_all(
        &gate,
        &thread,
        marker,
        vec![(
            id,
            vec![
                CanvasCommand::ClearRect(rect32(), Transform2D::identity()),
                CanvasCommand::DrawImageInOther(
                    their_id,
                    rect64(),
                    rect64(),
                    false,
                    shadow(),
                    composition(),
                    Transform2D::identity(),
                ),
            ],
        )],
    );
    assert_eq!(
        thread.count(id.0, "ClearRect"),
        1,
        "the batch was passed on"
    );

    // A canvas that is destroyed in a batch is not named in the rest of it.
    send_all(
        &gate,
        &thread,
        marker,
        vec![(
            id,
            vec![
                CanvasCommand::Destroy,
                CanvasCommand::ClearRect(rect32(), Transform2D::identity()),
            ],
        )],
    );
    assert!(thread.live(id.0), "the batch was passed on");
    assert_eq!(thread.bogus(), 0);

    // A batch that destroys it, last, is passed on, and the process holds it no more.
    send_all(
        &gate,
        &thread,
        marker,
        vec![(
            id,
            vec![
                CanvasCommand::ClearRect(rect32(), Transform2D::identity()),
                CanvasCommand::Destroy,
            ],
        )],
    );
    assert!(!thread.live(id.0));
    assert!(!mine.record.holds_canvas(id.0));
    assert_eq!(thread.bogus(), 0);
}

#[test]
fn check_33_an_image_key_is_one_that_the_first_process_gave_the_process() {
    let thread = Canvas::new();
    // Two processes that hold pages of one window (a frame of another site is another process):
    // they share a painter, and so the namespace of every key of the window.
    let mine = process_in(3, 3);
    let theirs = process_in(3, 5);
    assert_eq!(mine.own_painter, theirs.own_painter);
    let (gate, id) = mine.canvas(&thread);
    let (their_gate, their_id) = theirs.canvas(&thread);
    let own_key = ImageKey::new(IdNamespace(3), 7);
    let their_key = ImageKey::new(IdNamespace(3), 8);
    let never_given = ImageKey::new(IdNamespace(3), 9);
    let other_window = ImageKey::new(IdNamespace(4), 7);
    assert_eq!(PainterId::from(own_key.0), mine.own_painter);
    mine.record.hold_image_keys([own_key]);
    theirs.record.hold_image_keys([their_key]);

    // A key of the same window that is another process's, one that nobody was given, and one of
    // another window: none reaches the thread. (The page of the other process would lose its
    // image: the thread updates the key that a canvas holds, and deletes it with the canvas.)
    for key in [their_key, never_given, other_window] {
        send_all(
            &gate,
            &thread,
            id,
            vec![(id, vec![CanvasCommand::SetImageKey(key)])],
        );
        assert!(check(&mine.record, &(id, vec![CanvasCommand::SetImageKey(key)])).is_err());
    }
    assert_eq!(
        thread.count(id.0, "SetImageKey"),
        0,
        "a key that is not the process's own was passed on"
    );
    // Its own is passed on, and so is the other process's own for the other process.
    send_all(
        &gate,
        &thread,
        id,
        vec![(id, vec![CanvasCommand::SetImageKey(own_key)])],
    );
    assert_eq!(thread.count(id.0, "SetImageKey"), 1);
    send_all(
        &their_gate,
        &thread,
        their_id,
        vec![(their_id, vec![CanvasCommand::SetImageKey(their_key)])],
    );
    assert_eq!(thread.count(their_id.0, "SetImageKey"), 1);
    send_all(
        &their_gate,
        &thread,
        their_id,
        vec![(their_id, vec![CanvasCommand::SetImageKey(own_key)])],
    );
    assert_eq!(thread.count(their_id.0, "SetImageKey"), 1);
    assert_eq!(thread.bogus(), 0);
}

/// An `UpdateImages` of the process that adds the image of `key`, or deletes it.
fn image_message(process: &Process, key: ImageKey, add: bool) -> PaintMessage {
    let update = if add {
        let flags = ImageDescriptorFlags::empty();
        let descriptor = ImageDescriptor::new(1, 1, ImageFormat::BGRA8, flags);
        let data = SerializableImageData::Raw(GenericSharedMemory::from_byte(0, 4));
        ImageUpdate::AddImage(key, descriptor, data, false)
    } else {
        ImageUpdate::DeleteImage(key)
    };
    PaintMessage::UpdateImages(process.own_painter, vec![update].into())
}

/// The keys that painting is told to wait for, when the process asks it to wait for `keys`.
fn waited_for(process: &Process, keys: &[ImageKey]) -> Vec<ImageKey> {
    let message = PaintMessage::DelayNewFrameForCanvas(
        process.webview,
        process.pipeline,
        Epoch(1),
        keys.to_vec(),
    );
    match preck_broker::paint::rule(&process.record, message) {
        Some(PaintMessage::DelayNewFrameForCanvas(_, _, _, keys)) => keys,
        _ => panic!("the message is passed on"),
    }
}

/// Issue #953: the thread adds, changes and deletes the image of a canvas's key, so nothing else
/// may use that key.
#[test]
fn check_33_an_image_key_is_for_one_canvas_and_for_nothing_else() {
    let thread = Canvas::new();
    let mine = process(3);
    let (gate, id) = mine.canvas(&thread);
    let (_, other) = mine.canvas(&thread);
    let (_, marker) = mine.canvas(&thread);
    let [first, second, added, twice] = [1, 2, 3, 4].map(|key| ImageKey::new(IdNamespace(3), key));
    mine.record.hold_image_keys([first, second, added, twice]);
    let send = |id, commands: Vec<CanvasCommand>| {
        let message = (id, commands);
        send_all(&gate, &thread, marker, vec![message]);
    };
    let paint = |message| preck_broker::paint::rule(&mine.record, message);

    // Painting waits for a canvas's image, before and after the canvas has it.
    assert_eq!(waited_for(&mine, &[first]), [first]);
    send(id, vec![CanvasCommand::SetImageKey(first)]);
    assert_eq!(waited_for(&mine, &[first]), [first]);
    assert_eq!(mine.record.refused(), 0, "{:?}", mine.record.refusals());

    // Not for the same canvas again, not for another, and not for a message to painting.
    send(id, vec![CanvasCommand::SetImageKey(first)]);
    send(other, vec![CanvasCommand::SetImageKey(first)]);
    assert!(paint(image_message(&mine, first, true)).is_none());
    assert!(paint(image_message(&mine, first, false)).is_none());
    assert_eq!(mine.record.refused(), 4);
    // Not one that the process has used for an image of its own, and not twice in one message.
    assert!(paint(image_message(&mine, added, true)).is_some());
    send(id, vec![CanvasCommand::SetImageKey(added)]);
    send(
        id,
        vec![
            CanvasCommand::SetImageKey(twice),
            CanvasCommand::SetImageKey(twice),
        ],
    );
    assert_eq!(mine.record.refused(), 6);
    assert_eq!(thread.count(id.0, "SetImageKey"), 1);
    assert_eq!(thread.count(other.0, "SetImageKey"), 0);

    // The thread deletes the image when the canvas gets another key, and when it is destroyed.
    send(id, vec![CanvasCommand::SetImageKey(second)]);
    assert_eq!(waited_for(&mine, &[first, second]), [second]);
    send(id, vec![CanvasCommand::Destroy]);
    assert!(waited_for(&mine, &[first, second]).is_empty());
    // One message that does both leaves none behind.
    send(
        other,
        vec![CanvasCommand::SetImageKey(twice), CanvasCommand::Destroy],
    );
    assert!(waited_for(&mine, &[twice]).is_empty());
    assert_eq!(mine.record.refused(), 6, "{:?}", mine.record.refusals());
}

/// The gate of the canvas thread and the one of painting are two threads: a key that both are
/// given at once is used by one of them.
#[test]
fn check_33_two_gates_do_not_use_one_image_key() {
    let thread = Canvas::new();
    let mine = process(3);
    let (_, id) = mine.canvas(&thread);
    let keys = || (0..20_000).map(|key| ImageKey::new(IdNamespace(3), key));
    mine.record.hold_image_keys(keys());
    // Both threads begin with a key at the same moment.
    let arrived = AtomicUsize::new(0);
    let meet = |round: usize| {
        arrived.fetch_add(1, Ordering::SeqCst);
        while arrived.load(Ordering::SeqCst) < 2 * (round + 1) {
            thread::yield_now();
        }
    };
    let for_each_key = |uses: &dyn Fn(ImageKey) -> bool| {
        let mut used = Vec::new();
        for (round, key) in keys().enumerate() {
            meet(round);
            used.push(uses(key));
        }
        used
    };
    let (canvas, painting) = thread::scope(|scope| {
        let canvas = scope.spawn(|| {
            for_each_key(&|key| {
                let message = (id, vec![CanvasCommand::SetImageKey(key)]);
                preck_broker::canvas::rule(&mine.record, message).is_some()
            })
        });
        let painting = scope.spawn(|| {
            for_each_key(&|key| {
                let message = image_message(&mine, key, true);
                preck_broker::paint::rule(&mine.record, message).is_some()
            })
        });
        (canvas.join().unwrap(), painting.join().unwrap())
    });
    for (key, (canvas, painting)) in canvas.into_iter().zip(painting).enumerate() {
        assert!(canvas != painting, "the key {key}: {canvas}, {painting}");
    }
}

/// The third order of issue #780: a message that names an image key is read after the keys were
/// emptied at the end of the process. For a key that the process held, it is dropped and not
/// counted; for any other, refused and counted.
#[test]
fn check_33_a_late_image_key_is_dropped_and_not_counted() {
    let thread = Canvas::new();
    let mine = process(3);
    let (gate, id) = mine.canvas(&thread);
    let (_, marker) = mine.canvas(&thread);
    let own_key = ImageKey::new(IdNamespace(3), 7);
    mine.record.hold_image_keys([own_key]);
    mine.record.close();
    // A second close (the collection after the constellation let go) forgets nothing.
    mine.record.close();

    send_all(
        &gate,
        &thread,
        marker,
        vec![
            (id, vec![CanvasCommand::SetImageKey(own_key)]),
            (id, vec![CanvasCommand::SetImageKey(own_key)]),
        ],
    );
    assert_eq!(thread.count(id.0, "SetImageKey"), 0, "passed on");
    assert_eq!(mine.record.refused(), 0, "{:?}", mine.record.refusals());

    let never_given = ImageKey::new(IdNamespace(3), 9);
    send_all(
        &gate,
        &thread,
        marker,
        vec![(id, vec![CanvasCommand::SetImageKey(never_given)])],
    );
    assert_eq!(thread.count(id.0, "SetImageKey"), 0);
    assert_eq!(mine.record.refused(), 1, "{:?}", mine.record.refusals());
}

#[test]
fn check_33_a_key_that_painting_answers_a_request_with_is_recorded_as_the_processs_own() {
    let mine = process(3);
    let (reply, answers) = channel::<ImageKey>().expect("a channel");
    let passed = preck_broker::paint::rule(
        &mine.record,
        PaintMessage::GenerateImageKey(mine.webview, reply),
    )
    .expect("the request is passed on");
    let PaintMessage::GenerateImageKey(_, interposed) = passed else {
        panic!("the message is the same one");
    };
    // Painting answers into the sender that the rule put in; the process is given the key after
    // the record has it.
    let key = ImageKey::new(IdNamespace(3), 42);
    assert!(!mine.record.holds_image_key(key));
    interposed.send(key).expect("painting answers");
    assert_eq!(answers.recv().expect("the answer"), key);
    assert!(
        mine.record.holds_image_key(key),
        "the key that the process was given is not on its record"
    );
    // A request for a web view that the process holds no page of is not passed on.
    let (reply, _) = channel::<ImageKey>().expect("a channel");
    let foreign = WebViewId::new(PainterId::from(IdNamespace(8)));
    assert!(
        preck_broker::paint::rule(&mine.record, PaintMessage::GenerateImageKey(foreign, reply))
            .is_none()
    );
}

#[test]
fn check_33_the_keys_that_are_recorded_are_bounded_and_not_kept_when_the_process_ends() {
    let mine = process(3);
    mine.record.hold_image_keys(
        (0..MOST_IMAGE_KEYS as u32 + 10).map(|n| ImageKey::new(IdNamespace(3), n)),
    );
    assert!(
        mine.record
            .holds_image_key(ImageKey::new(IdNamespace(3), 0))
    );
    assert!(
        !mine
            .record
            .holds_image_key(ImageKey::new(IdNamespace(3), MOST_IMAGE_KEYS as u32 + 5)),
        "keys past the bound were recorded"
    );
    mine.record.close();
    assert!(
        !mine
            .record
            .holds_image_key(ImageKey::new(IdNamespace(3), 0))
    );
    // A process that has ended holds none, not even one that it is given late.
    mine.record
        .hold_image_keys([ImageKey::new(IdNamespace(3), 1)]);
    assert!(
        !mine
            .record
            .holds_image_key(ImageKey::new(IdNamespace(3), 1))
    );
}

#[path = "support/never_ends.rs"]
mod never_ends;

#[test]
fn check_50_a_page_that_asks_for_too_many_canvases_does_not_end_its_process() {
    let thread = Canvas::new();
    let mine = process(3);
    never_ends::never_ends(&mine.record, || {
        assert!(mine.ask(&thread, 65_536, 1).is_none());
    });
    let other = process(5);
    let mut held = Vec::new();
    for _ in 0..MOST_CANVASES {
        held.push(other.ask(&thread, 1, 1).expect("a canvas within the bound"));
    }
    never_ends::never_ends(&other.record, || {
        assert!(other.ask(&thread, 1, 1).is_none());
    });

    // Nor for answers that are still on their way.
    let waiting = process(7);
    let ask = || {
        let (reply, answers) =
            channel::<Option<(GenericSender<CanvasMsg>, CanvasId)>>().expect("a channel");
        let message = (
            waiting.webview,
            waiting.pipeline,
            ScriptToConstellationMessage::CreateCanvasPaintThread(Size2D::new(1, 1), reply),
        );
        (rule(&waiting.record, message), answers)
    };
    let unanswered: Vec<_> = (0..MOST_PENDING_REPLIES).map(|_| ask()).collect();
    never_ends::never_ends(&waiting.record, || assert!(ask().0.is_none()));
    drop(unanswered);
}

#[test]
fn check_33_the_size_and_the_number_of_canvases_are_bounded() {
    let thread = Canvas::new();
    let mine = process(3);

    // A canvas that the script would not make: too wide, or more pixels than it allows.
    assert!(mine.ask(&thread, 65_536, 1).is_none());
    assert!(mine.ask(&thread, 1, 65_536).is_none());
    assert!(mine.ask(&thread, 32_768, 8_193).is_none());
    assert!(mine.ask(&thread, u64::MAX, u64::MAX).is_none());
    assert_eq!(mine.record.canvases_held(), 0);
    assert_eq!(
        thread.live.lock().unwrap().len(),
        0,
        "the first process asked the thread for none"
    );

    // The pixels of all of a process's canvases together are bounded, and the next one is refused.
    let (width, height) = (16_384u64, 8_192u64);
    assert!(
        width * height * 2 <= MOST_CANVAS_AREA,
        "one canvas may be twice as large"
    );
    let canvases = (MOST_CANVAS_PIXELS / (width * height)) as usize;
    let mut gates = Vec::new();
    for _ in 0..canvases {
        gates.push(
            mine.ask(&thread, width, height)
                .expect("a canvas within the bound"),
        );
    }
    assert_eq!(mine.record.canvas_pixels_held(), MOST_CANVAS_PIXELS);
    assert!(
        mine.ask(&thread, 1, 1).is_none(),
        "a canvas past the pixels that a process may hold"
    );
    // A resize past it is refused as well, though one canvas may be that large; and one that
    // makes a canvas smaller is not.
    let (gate, id) = &gates[0];
    send_all(
        gate,
        &thread,
        *id,
        vec![(
            *id,
            vec![CanvasCommand::Recreate(Some(Size2D::new(
                width,
                height * 2,
            )))],
        )],
    );
    assert_eq!(thread.count(id.0, "Recreate"), 0);
    send_all(
        gate,
        &thread,
        *id,
        vec![(
            *id,
            vec![CanvasCommand::Recreate(Some(Size2D::new(100, 100)))],
        )],
    );
    assert_eq!(thread.count(id.0, "Recreate"), 1);
    assert_eq!(
        mine.record.canvas_pixels_held(),
        MOST_CANVAS_PIXELS - width * height + 10_000
    );
    // A resize to a size that the script would not make.
    send_all(
        gate,
        &thread,
        *id,
        vec![(
            *id,
            vec![CanvasCommand::Recreate(Some(Size2D::new(65_536, 1)))],
        )],
    );
    assert_eq!(thread.count(id.0, "Recreate"), 1);
    // The room that a canvas gives back when it is destroyed is given again.
    let marker = gates[1].1;
    send_all(
        gate,
        &thread,
        marker,
        vec![(*id, vec![CanvasCommand::Destroy])],
    );
    assert!(mine.ask(&thread, 1, 1).is_some());
    assert_eq!(thread.bogus(), 0);

    // The number of canvases.
    let other = process(5);
    let mut held = Vec::new();
    for _ in 0..MOST_CANVASES {
        held.push(other.ask(&thread, 1, 1).expect("a canvas within the bound"));
    }
    assert_eq!(other.record.canvases_held(), MOST_CANVASES);
    assert!(
        other.ask(&thread, 1, 1).is_none(),
        "more canvases than a process may have"
    );
}

#[test]
fn check_33_a_canvas_at_the_largest_side_or_area_is_allowed_and_one_larger_is_not() {
    let mine = process(3);
    let pixels = |width, height| creation(&mine.record, width, height).ok();

    assert_eq!(pixels(MOST_CANVAS_SIDE, 1), Some(MOST_CANVAS_SIDE));
    assert_eq!(pixels(MOST_CANVAS_SIDE + 1, 1), None);
    assert_eq!(pixels(1, MOST_CANVAS_SIDE), Some(MOST_CANVAS_SIDE));
    assert_eq!(pixels(1, MOST_CANVAS_SIDE + 1), None);

    let (width, height) = (32_768, 8_192);
    assert_eq!(width * height, MOST_CANVAS_AREA);
    assert_eq!(pixels(width, height), Some(MOST_CANVAS_AREA));
    assert_eq!(pixels(width, height + 1), None);
}

#[test]
fn check_33_a_resize_may_fill_what_a_process_may_hold_and_not_one_pixel_more() {
    let thread = Canvas::new();
    let mine = process(3);
    // One canvas of half of what a process may hold, and two of one pixel.
    mine.ask(&thread, 32_768, 8_192).expect("a canvas");
    let (_, resized) = mine.ask(&thread, 1, 1).expect("a canvas");
    let (gate, third) = mine.ask(&thread, 1, 1).expect("a canvas");
    assert_eq!(MOST_CANVAS_PIXELS, 2 * 32_768 * 8_192);
    let resize = (
        resized,
        vec![CanvasCommand::Recreate(Some(Size2D::new(32_768, 8_192)))],
    );

    // With the third canvas the resize is one pixel too many.
    assert!(check(&mine.record, &resize).is_err());
    // Without it, the canvases hold exactly what they may.
    send_all(
        &gate,
        &thread,
        resized,
        vec![(third, vec![CanvasCommand::Destroy])],
    );
    assert!(check(&mine.record, &resize).is_ok());
    send_all(&gate, &thread, resized, vec![resize]);
    assert_eq!(thread.count(resized.0, "Recreate"), 1);
    assert_eq!(mine.record.canvas_pixels_held(), MOST_CANVAS_PIXELS);
}

#[test]
fn check_33_a_refusal_names_the_command() {
    let mine = process(3);
    let key = ImageKey::new(IdNamespace(3), 1);
    let never_made = CanvasId(9_999);
    let commands = every_command(never_made, key);
    for command in commands {
        let name = name_of(&command);
        let refused =
            check(&mine.record, &(never_made, vec![command])).expect_err("not its canvas");
        assert_eq!(refused.message, name);
    }
}

#[test]
fn check_33_the_first_process_waits_for_a_bounded_number_of_answers() {
    let thread = Canvas::new();
    let mine = process(3);
    // The constellation does not answer: each request is a thread of the first process.
    let mut unanswered: Vec<(Answers, CreateReply)> = Vec::new();
    for _ in 0..MOST_PENDING_REPLIES {
        let (reply, answers) = channel().expect("a channel");
        let message = (
            mine.webview,
            mine.pipeline,
            ScriptToConstellationMessage::CreateCanvasPaintThread(Size2D::new(1, 1), reply),
        );
        let (_, _, passed) = rule(&mine.record, message).expect("a request within the bound");
        let ScriptToConstellationMessage::CreateCanvasPaintThread(_, interposed) = passed else {
            panic!("the same message");
        };
        unanswered.push((answers, interposed));
    }
    assert_eq!(mine.record.pending_replies(), MOST_PENDING_REPLIES);
    // One more is refused, and its reply is dropped with it: the page's wait ends.
    let (reply, answers) =
        channel::<Option<(GenericSender<CanvasMsg>, CanvasId)>>().expect("a channel");
    let message = (
        mine.webview,
        mine.pipeline,
        ScriptToConstellationMessage::CreateCanvasPaintThread(Size2D::new(1, 1), reply),
    );
    assert!(rule(&mine.record, message).is_none());
    assert!(
        answers.recv().is_err(),
        "the reply of a refused request was kept"
    );
    assert_eq!(mine.record.pending_replies(), MOST_PENDING_REPLIES);

    // When the constellation answers, the threads end, and the process may ask again.
    for (answers, interposed) in unanswered {
        thread.answer(&interposed);
        let _ = answers.recv().expect("an answer");
    }
    wait_until("the threads to end", || mine.record.pending_replies() == 0);
    assert!(mine.ask(&thread, 1, 1).is_some());
}

#[test]
fn check_33_what_the_process_held_is_destroyed_when_the_process_ends() {
    let thread = Canvas::new();
    let mine = process(3);
    let theirs = process(4);
    let (gate, id) = mine.canvas(&thread);
    let (_, second) = mine.canvas(&thread);
    let (their_gate, their_id) = theirs.canvas(&thread);
    let (_, destroyed) = mine.canvas(&thread);
    send_all(
        &gate,
        &thread,
        id,
        vec![(destroyed, vec![CanvasCommand::Destroy])],
    );

    // The constellation lets go of the process, and the process ends: every copy of its gate goes.
    mine.record.close();
    drop(gate);
    wait_until("the canvases of the process to be destroyed", || {
        !thread.live(id.0) && !thread.live(second.0)
    });
    assert_eq!(mine.record.canvases_held(), 0);
    assert!(
        thread.live(their_id.0),
        "another process's canvas was destroyed"
    );
    assert_eq!(thread.bogus(), 0, "a canvas was destroyed twice");
    drop(their_gate);
}

#[test]
fn check_33_a_canvas_that_is_made_after_the_process_is_gone_is_destroyed() {
    let thread = Canvas::new();
    let mine = process(3);
    let (reply, answers) =
        channel::<Option<(GenericSender<CanvasMsg>, CanvasId)>>().expect("a channel");
    let message = (
        mine.webview,
        mine.pipeline,
        ScriptToConstellationMessage::CreateCanvasPaintThread(Size2D::new(1, 1), reply),
    );
    let (_, _, passed) = rule(&mine.record, message).expect("a request");
    let ScriptToConstellationMessage::CreateCanvasPaintThread(_, interposed) = passed else {
        panic!("the same message");
    };
    // The process is collected while the constellation makes the canvas.
    mine.record.close();
    let id = thread.answer(&interposed);
    assert!(
        answers.recv().expect("an answer").is_none(),
        "a gone process was given a canvas"
    );
    wait_until("the canvas to be destroyed", || !thread.live(id.0));
    assert_eq!(mine.record.canvases_held(), 0);
}

/// The decision to end the process (check 50) can fall while the rule of a `Destroy` runs. The
/// rule has then taken the canvas off the record, so the thread must still hear of it: nothing
/// else would destroy it (#1334).
#[test]
fn check_50_a_canvas_destroyed_as_the_process_is_found_out_is_destroyed() {
    let p = process(7);
    let canvas = Canvas::new();
    let (_gate, id) = p.canvas(&canvas);
    // The canvas gate's loop and rule, with the decision put between the two.
    let gate = preck_broker::gate(
        &p.record,
        "canvas",
        canvas.sender.clone(),
        |record, message| {
            let message = canvas_rule(record, message);
            for _ in 0..preck_broker::MOST_REFUSALS_IN_WINDOW {
                record.refuse("test", "test", "on purpose".to_owned());
            }
            message
        },
    );
    gate.send((id, vec![CanvasCommand::Destroy]))
        .expect("the gate is there");
    wait_until("the canvas to go", || !canvas.live(id.0));
    assert_eq!(p.record.canvases_held(), 0);
    assert_eq!(canvas.bogus(), 0);
}
