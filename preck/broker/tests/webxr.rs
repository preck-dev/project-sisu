// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Check 38, the WebXR registry (issue #400, F41 of `docs/design/process-broker.md`).
//!
//! The stand-in for the main thread's registry reads what reaches it, as the real one does, and
//! answers each request with an answer that only it gives (`Error::UnsupportedFeature("stand-in")`),
//! so that a request that it answered and one that the gate refused can be told apart: the gate
//! answers a refusal with `Error::NoMatchingDevice`. A process uses the registry the way a page's
//! script does (`Registry::supports_session`, `request_session`, `set_device_change_callback`...).

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use embedder_traits::EventLoopWaker;
use euclid::{Rect, RigidTransform3D, Transform3D};
use preck_broker::webxr::{
    LONGEST_FEATURE, MOST_CALLBACKS, MOST_FEATURES, MOST_MOCK_DEVICES, MOST_REQUESTS,
    MOST_SESSIONS, Prefs, REQUEST_WINDOW, Shared, State, admit_observed, check,
};
use preck_broker::{
    AnswerBounds, DESCRIPTORS_OF_A_CHANNEL, DescriptorBudget, MOST_PENDING_REPLIES, ProcessRecord,
    UserInput, WRITE_WINDOW,
};
use profile_traits::generic_callback::GenericCallback;
use servo_base::generic_channel::{self, GenericReceiver, GenericSender};
use servo_base::id::{PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::IdNamespace;
use webxr_api::{
    Error, MockDeviceInit, MockDeviceMsg, MockViewInit, MockViewsInit, Registry, RegistryMsg,
    Session, SessionInit, SessionMode,
};

fn own() -> ServoUrl {
    ServoUrl::parse("http://www.own.example/page.html").expect("an address")
}

/// What the stand-in for the registry has seen, in the order that it came.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Seen {
    Supports,
    Request,
    Simulate,
    Set(PipelineId),
    Remove(PipelineId),
}

struct Main {
    registry: Registry,
    seen: Arc<Mutex<Vec<Seen>>>,
    /// How many times the main thread was woken.
    woken: Arc<AtomicUsize>,
    /// How many times it was woken when no request was in its channel yet.
    early: Arc<AtomicUsize>,
    /// While it is set, the stand-in keeps the requests that have an answer (the registry is
    /// slow, or keeps them for later) instead of answering them.
    hold: Arc<AtomicBool>,
    /// The requests kept, oldest first.
    held: Arc<Mutex<VecDeque<RegistryMsg>>>,
    /// The callbacks for `devicechange` that the stand-in was given. A removal does not drop
    /// them: a mark that was already on its way, or a registry that is late to drop one, still
    /// reaches the gate.
    changes: Arc<Mutex<HashMap<PipelineId, servo_base::generic_channel::GenericCallback<()>>>>,
}

/// The waker of the stand-in. The stand-in reads **only when it is woken**, as the main thread
/// does, and at each wake it reads what is in its channel: a wake that comes before the gate has
/// put the request there (a lost wake, for a main thread that sleeps) finds nothing, and is
/// counted as early. The waker runs on the gate's own thread (the channels are in this process's
/// memory in this test), so what it finds is what the gate had put there when it woke it.
#[derive(Clone)]
struct ReadingWaker {
    receiver: Arc<Mutex<GenericReceiver<RegistryMsg>>>,
    read: mpsc::Sender<RegistryMsg>,
    woken: Arc<AtomicUsize>,
    early: Arc<AtomicUsize>,
}

impl EventLoopWaker for ReadingWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        self.woken.fetch_add(1, Ordering::SeqCst);
        let receiver = self.receiver.lock().unwrap_or_else(PoisonError::into_inner);
        let mut found = false;
        while let Ok(message) = receiver.try_recv() {
            found = true;
            let _ = self.read.send(message);
        }
        if !found {
            self.early.fetch_add(1, Ordering::SeqCst);
        }
    }
}

impl Main {
    fn new() -> Main {
        let (sender, receiver) = generic_channel::channel::<RegistryMsg>().expect("a channel");
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let for_thread = Arc::clone(&seen);
        let (read, handed) = mpsc::channel::<RegistryMsg>();
        let hold = Arc::new(AtomicBool::new(false));
        let held: Arc<Mutex<VecDeque<RegistryMsg>>> = Arc::default();
        let changes: Arc<
            Mutex<HashMap<PipelineId, servo_base::generic_channel::GenericCallback<()>>>,
        > = Arc::default();
        let (for_hold, for_held, for_changes) =
            (Arc::clone(&hold), Arc::clone(&held), Arc::clone(&changes));
        thread::spawn(move || {
            // What was seen is written down before the answer is sent, so that a test that has
            // the answer has the note.
            let note = |seen: Seen| {
                for_thread
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(seen);
            };
            // The stand-in handles what the waker has taken out of the channel.
            while let Ok(message) = handed.recv() {
                let keeps = for_hold.load(Ordering::SeqCst) &&
                    matches!(
                        message,
                        RegistryMsg::SupportsSession(..) |
                            RegistryMsg::RequestSession(..) |
                            RegistryMsg::SimulateDeviceConnection(..)
                    );
                if keeps {
                    note(match &message {
                        RegistryMsg::SupportsSession(..) => Seen::Supports,
                        RegistryMsg::RequestSession(..) => Seen::Request,
                        _ => Seen::Simulate,
                    });
                    for_held
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push_back(message);
                    continue;
                }
                match message {
                    RegistryMsg::SupportsSession(_, dest) => {
                        note(Seen::Supports);
                        let _ = dest.send(Err(Error::UnsupportedFeature("stand-in".to_owned())));
                    },
                    RegistryMsg::RequestSession(_, _, dest) => {
                        note(Seen::Request);
                        let _ = dest.send(Err(Error::UnsupportedFeature("stand-in".to_owned())));
                    },
                    RegistryMsg::SimulateDeviceConnection(_, dest) => {
                        note(Seen::Simulate);
                        let _ = dest.send(Err(Error::UnsupportedFeature("stand-in".to_owned())));
                    },
                    RegistryMsg::SetDeviceChangeCallback(pipeline, callback) => {
                        for_changes
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .insert(pipeline, callback);
                        note(Seen::Set(pipeline))
                    },
                    RegistryMsg::RemoveDeviceChangeCallbacks(pipeline) => {
                        note(Seen::Remove(pipeline))
                    },
                }
            }
        });
        // The main thread's registry as the first process has it: its sender is the stand-in's,
        // and it wakes the stand-in's waker, which reads.
        let woken = Arc::new(AtomicUsize::new(0));
        let early = Arc::new(AtomicUsize::new(0));
        let waker = ReadingWaker {
            receiver: Arc::new(Mutex::new(receiver)),
            read,
            woken: Arc::clone(&woken),
            early: Arc::clone(&early),
        };
        Main {
            registry: Registry::with_waker(sender, Box::new(waker)).expect("a registry"),
            seen,
            woken,
            early,
            hold,
            held,
            changes,
        }
    }

    /// From now on, keep the requests that have an answer instead of answering them.
    fn hold(&self) {
        self.hold.store(true, Ordering::SeqCst);
    }

    fn held(&self) -> usize {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Answer the oldest request that is kept, as the stand-in answers the others.
    fn answer_held(&self) {
        let message = self
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
            .expect("a request that is kept");
        match message {
            RegistryMsg::SupportsSession(_, dest) => {
                let _ = dest.send(Err(Error::UnsupportedFeature("stand-in".to_owned())));
            },
            RegistryMsg::RequestSession(_, _, dest) => {
                let _ = dest.send(Err(Error::UnsupportedFeature("stand-in".to_owned())));
            },
            RegistryMsg::SimulateDeviceConnection(_, dest) => {
                let _ = dest.send(Err(Error::UnsupportedFeature("stand-in".to_owned())));
            },
            _ => unreachable!("only requests with an answer are kept"),
        }
    }

    /// Let go of the oldest request that is kept without answering it: the registry drops the
    /// callback.
    fn drop_held(&self) {
        let message = self
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
            .expect("a request that is kept");
        drop(message);
    }

    /// The device of `pipeline` changed: the stand-in sends into the callback that it was given,
    /// whether or not the page has removed it since.
    fn device_changed(&self, pipeline: PipelineId) {
        let callback = self
            .changes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&pipeline)
            .cloned()
            .expect("a callback for the page");
        let _ = callback.send(());
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn count(&self, what: &Seen) -> usize {
        self.seen().iter().filter(|seen| *seen == what).count()
    }
}

struct Process {
    record: Arc<ProcessRecord>,
    registry: Registry,
    painter: PainterId,
    page: PipelineId,
    shared: Shared,
}

thread_local! {
    static NAMESPACE_INSTALLED: Cell<bool> = const { Cell::new(false) };
}

fn page(namespace: u32, index: u32) -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(namespace),
        index: servo_base::id::Index::new(index).expect("an index"),
    }
}

/// A process that holds one page of the window `namespace` (the namespace of its painter), whose
/// registry is a gate to `main`; the test API is on where `test_api` says so.
fn process(main: &Main, namespace: u32, test_api: bool) -> Process {
    process_with(
        main,
        namespace,
        Prefs {
            test_api,
            assume_user_intent: false,
        },
    )
}

/// As [`process`], with the first process's preferences as `prefs` says.
fn process_with(main: &Main, namespace: u32, prefs: Prefs) -> Process {
    // The namespace of ids is one for each thread, and each test runs on a thread of its own.
    if !NAMESPACE_INSTALLED.replace(true) {
        PipelineNamespace::install(PipelineNamespaceId(9));
    }
    process_of(
        main,
        ProcessRecord::quiet(format!("test {namespace}")),
        namespace,
        prefs,
    )
}

/// As [`process_with`], with the process's record.
fn process_of(main: &Main, record: Arc<ProcessRecord>, namespace: u32, prefs: Prefs) -> Process {
    let painter = PainterId::from(IdNamespace(namespace));
    record.hold_url(&own());
    let page = page(namespace, 1);
    record.hold_pipeline(page, WebViewId::new(painter), &own());
    let (registry, shared) = admit_observed(&record, &main.registry, move || prefs);
    Process {
        record,
        registry,
        painter,
        page,
        shared,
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

/// How a request was answered.
#[derive(Debug, Eq, PartialEq)]
enum Answer {
    /// The stand-in answered it: the gate passed it on.
    Passed,
    /// The gate answered that no device matches: it was refused.
    Refused,
    Other(String),
}

fn answer_of(error: &Error) -> Answer {
    match error {
        Error::UnsupportedFeature(what) if what == "stand-in" => Answer::Passed,
        Error::NoMatchingDevice => Answer::Refused,
        other => Answer::Other(format!("{other:?}")),
    }
}

fn session_init(painter: PainterId) -> SessionInit {
    SessionInit {
        required_features: vec!["local-floor".to_owned()],
        optional_features: Vec::new(),
        first_person_observer_view: false,
        painter_id: painter,
    }
}

fn device_init() -> MockDeviceInit {
    MockDeviceInit {
        floor_origin: None,
        supports_inline: true,
        supports_vr: true,
        supports_ar: false,
        viewer_origin: None,
        views: MockViewsInit::Mono(MockViewInit {
            transform: RigidTransform3D::identity(),
            projection: Transform3D::identity(),
            viewport: Rect::zero(),
            fov: None,
        }),
        supported_features: Vec::new(),
        world: None,
    }
}

impl Process {
    fn supports(&mut self) -> Receiver<Answer> {
        let (sender, receiver) = channel();
        let callback = GenericCallback::new(move |message: Result<Result<(), Error>, _>| {
            let _ = sender.send(match message {
                Ok(Ok(())) => Answer::Other("supported".to_owned()),
                Ok(Err(error)) => answer_of(&error),
                Err(error) => Answer::Other(format!("{error:?}")),
            });
        })
        .expect("a callback");
        self.registry
            .supports_session(SessionMode::Inline, callback);
        receiver
    }

    fn request(&mut self, init: SessionInit) -> Receiver<Answer> {
        self.request_in(SessionMode::Inline, init)
    }

    fn request_in(&mut self, mode: SessionMode, init: SessionInit) -> Receiver<Answer> {
        let (sender, receiver) = channel();
        let callback = GenericCallback::new(move |message: Result<Result<Session, Error>, _>| {
            let _ = sender.send(match message {
                Ok(Ok(_)) => Answer::Other("a session".to_owned()),
                Ok(Err(error)) => answer_of(&error),
                Err(error) => Answer::Other(format!("{error:?}")),
            });
        })
        .expect("a callback");
        self.registry.request_session(mode, init, callback);
        receiver
    }

    fn simulate(&mut self, init: MockDeviceInit) -> Receiver<Answer> {
        let (sender, receiver) = channel();
        let callback = GenericCallback::new(
            move |message: Result<Result<GenericSender<MockDeviceMsg>, Error>, _>| {
                let _ = sender.send(match message {
                    Ok(Ok(_)) => Answer::Other("a device".to_owned()),
                    Ok(Err(error)) => answer_of(&error),
                    Err(error) => Answer::Other(format!("{error:?}")),
                });
            },
        )
        .expect("a callback");
        self.registry.simulate_device_connection(init, callback);
        receiver
    }

    fn set_callback(&mut self, pipeline: PipelineId) {
        let callback = servo_base::generic_channel::GenericCallback::new(|_: Result<(), _>| {})
            .expect("a callback");
        self.registry.set_device_change_callback(pipeline, callback);
    }
}

fn next(receiver: &Receiver<Answer>) -> Answer {
    receiver
        .recv_timeout(Duration::from_secs(20))
        .expect("an answer within 20 seconds")
}

/// Send a request that the gate passes on and the stand-in marks, so that a test knows that
/// everything that was sent before it has been read by the gate.
fn flush(process: &mut Process, main: &Main) {
    let before = main.count(&Seen::Remove(process.page));
    process
        .registry
        .remove_device_change_callbacks(process.page);
    // The stand-in sees a removal for the process's own page, which passes.
    wait_until("the marker", || {
        main.count(&Seen::Remove(process.page)) > before
    });
}

#[test]
fn check_38_a_page_asks_what_it_needs_and_the_request_goes_on() {
    let main = Main::new();
    let mut mine = process(&main, 3, false);

    assert_eq!(next(&mine.supports()), Answer::Passed);
    assert_eq!(
        next(&mine.request(session_init(mine.painter))),
        Answer::Passed
    );
    mine.set_callback(mine.page);
    wait_until("the callback", || main.count(&Seen::Set(mine.page)) == 1);
    mine.registry.remove_device_change_callbacks(mine.page);
    wait_until("the removal", || main.count(&Seen::Remove(mine.page)) == 1);
    assert_eq!(mine.record.refused(), 0);
    assert!(mine.record.has_passed("webxr"));
}

#[test]
fn check_38_a_session_is_for_a_window_that_the_process_holds_a_page_of() {
    let main = Main::new();
    let mut mine = process(&main, 3, false);
    let theirs = PainterId::from(IdNamespace(4));

    // Another window's painter, and one that nobody has.
    assert_eq!(next(&mine.request(session_init(theirs))), Answer::Refused);
    assert_eq!(
        next(&mine.request(session_init(PainterId::from(IdNamespace(777))))),
        Answer::Refused
    );
    assert_eq!(mine.record.refused(), 2);
    // Its own window's still goes on.
    assert_eq!(
        next(&mine.request(session_init(mine.painter))),
        Answer::Passed
    );
    assert_eq!(main.count(&Seen::Request), 1);
}

/// Ask `count` times and return the answers, with at most 16 requests unanswered at a time: a
/// process may have `MOST_PENDING_REPLIES` (32) of its requests waiting for an answer, and a
/// request past that is refused for that reason, which is not what these tests look at.
fn ask_in_waves(count: usize, mut ask: impl FnMut() -> Receiver<Answer>) -> Vec<Answer> {
    let mut answers = Vec::new();
    let mut remaining = count;
    while remaining > 0 {
        let wave: Vec<Receiver<Answer>> = (0..remaining.min(16)).map(|_| ask()).collect();
        remaining -= wave.len();
        answers.extend(wave.iter().map(next));
    }
    answers
}

#[path = "support/never_ends.rs"]
mod never_ends;

#[test]
fn check_38_a_process_may_make_only_so_many_requests_in_a_minute() {
    let main = Main::new();
    let mut mine = process(&main, 3, false);

    let mut passed = 0;
    let mut refused = 0;
    for answer in ask_in_waves(MOST_REQUESTS + 5, || mine.supports()) {
        match answer {
            Answer::Passed => passed += 1,
            Answer::Refused => refused += 1,
            other => panic!("an answer that nothing gives: {other:?}"),
        }
    }
    assert_eq!((passed, refused), (MOST_REQUESTS, 5));
    assert_eq!(main.count(&Seen::Supports), MOST_REQUESTS);
    assert_eq!(mine.record.refused(), 5);
    // The sessions count with them: a request is refused for the same reason.
    assert_eq!(
        next(&mine.request(session_init(mine.painter))),
        Answer::Refused
    );
    // And another process has its own count.
    let mut other = process(&main, 4, false);
    assert_eq!(next(&other.supports()), Answer::Passed);
    never_ends::never_ends(&mine.record.clone(), || {
        assert_eq!(next(&mine.supports()), Answer::Refused);
    });
}

#[test]
fn check_38_a_mock_device_is_made_only_where_the_test_api_is_on() {
    let main = Main::new();
    let mut off = process(&main, 3, false);
    assert_eq!(next(&off.simulate(device_init())), Answer::Refused);
    assert_eq!(main.count(&Seen::Simulate), 0);
    assert_eq!(off.record.refused(), 1);

    let mut on = process(&main, 4, true);
    assert_eq!(next(&on.simulate(device_init())), Answer::Passed);
    assert_eq!(main.count(&Seen::Simulate), 1);
    assert_eq!(on.record.refused(), 0);
}

#[test]
fn check_38_a_process_makes_only_so_many_mock_devices() {
    let main = Main::new();
    let mut mine = process(&main, 3, true);
    let passed = ask_in_waves(MOST_MOCK_DEVICES + 3, || mine.simulate(device_init()))
        .into_iter()
        .filter(|answer| *answer == Answer::Passed)
        .count();
    assert_eq!(passed, MOST_MOCK_DEVICES);
    assert_eq!(main.count(&Seen::Simulate), MOST_MOCK_DEVICES);
    assert_eq!(mine.record.refused(), 3);
}

#[test]
fn check_38_the_names_of_features_are_bounded() {
    let main = Main::new();
    let mut mine = process(&main, 3, true);

    let mut many = session_init(mine.painter);
    many.required_features = vec!["x".to_owned(); MOST_FEATURES + 1];
    assert_eq!(next(&mine.request(many)), Answer::Refused);
    let mut long = session_init(mine.painter);
    long.optional_features = vec!["x".repeat(LONGEST_FEATURE + 1)];
    assert_eq!(next(&mine.request(long)), Answer::Refused);
    let mut mock = device_init();
    mock.supported_features = vec!["x".repeat(LONGEST_FEATURE + 1)];
    assert_eq!(next(&mine.simulate(mock)), Answer::Refused);
    assert_eq!(main.count(&Seen::Request) + main.count(&Seen::Simulate), 0);

    // At the limits, they go on.
    let mut most = session_init(mine.painter);
    most.required_features = vec!["x".repeat(LONGEST_FEATURE); MOST_FEATURES];
    assert_eq!(next(&mine.request(most)), Answer::Passed);
}

#[test]
fn check_38_a_process_names_only_its_own_pages_for_a_callback() {
    let main = Main::new();
    let mut mine = process(&main, 3, false);
    let theirs = process(&main, 4, false);

    // Another process's page: neither a callback for it, nor the removal of its callback.
    mine.set_callback(theirs.page);
    mine.registry.remove_device_change_callbacks(theirs.page);
    // A page that nobody has made.
    mine.set_callback(page(500, 1));
    mine.registry.remove_device_change_callbacks(page(500, 1));
    flush(&mut mine, &main);
    assert_eq!(mine.record.refused(), 4);
    assert_eq!(
        main.seen(),
        vec![Seen::Remove(mine.page)],
        "only the marker reached the registry"
    );

    // Its own page: the callback, once.
    mine.set_callback(mine.page);
    mine.set_callback(mine.page);
    flush(&mut mine, &main);
    assert_eq!(main.count(&Seen::Set(mine.page)), 1);
    assert_eq!(mine.record.refused(), 5);
}

#[test]
fn check_38_a_process_has_only_so_many_callbacks() {
    // Each callback is a descriptor of the first process until the page is closed: as few as the
    // pages of one process need, as for the reporters of check 31 (64).
    const { assert!(MOST_CALLBACKS <= 64) };
    let main = Main::new();
    let mut mine = process(&main, 3, false);
    let webview = WebViewId::new(mine.painter);
    for index in 2..=(MOST_CALLBACKS as u32 + 3) {
        mine.record.hold_pipeline(page(3, index), webview, &own());
    }
    mine.set_callback(mine.page);
    for index in 2..=(MOST_CALLBACKS as u32 + 3) {
        mine.set_callback(page(3, index));
    }
    flush(&mut mine, &main);
    let set = main
        .seen()
        .iter()
        .filter(|seen| matches!(seen, Seen::Set(_)))
        .count();
    assert_eq!(set, MOST_CALLBACKS);
    assert_eq!(mine.record.refused(), 3);
    // A callback that was removed leaves room. The marker of the `flush` above was already a
    // removal of this page, so the stand-in has seen it once and this is the second: wait for
    // the count to go up by one, and not for a count that the marker alone has (a gate that
    // is quick has made it two before the first look, and `== 1` then never comes true).
    let removals = main.count(&Seen::Remove(mine.page));
    mine.registry.remove_device_change_callbacks(mine.page);
    // Read before the next request, so that the marker below is a third removal.
    wait_until("the removal", || {
        main.count(&Seen::Remove(mine.page)) == removals + 1
    });
    mine.set_callback(page(3, MOST_CALLBACKS as u32 + 3));
    flush(&mut mine, &main);
    assert_eq!(
        main.count(&Seen::Set(page(3, MOST_CALLBACKS as u32 + 3))),
        1
    );
}

/// Each callback for `devicechange` is a channel of the first process (#532).
#[test]
fn check_532_callbacks_for_devicechange_are_in_the_budget() {
    let main = Main::new();
    let mut mine = process(&main, 3, false);
    mine.record
        .hold_pipeline(page(3, 2), WebViewId::new(mine.painter), &own());
    let before = mine.record.answers().descriptors();
    mine.set_callback(mine.page);
    mine.set_callback(page(3, 2));
    wait_until("the callbacks", || main.count(&Seen::Set(page(3, 2))) == 1);
    // The stand-in keeps the callbacks, as the registry does.
    assert_eq!(
        mine.record.answers().descriptors() - before,
        2 * DESCRIPTORS_OF_A_CHANNEL
    );

    // With no descriptor left for the process, a callback is refused and not passed on.
    let record = ProcessRecord::quiet_with_budget(
        "no room",
        AnswerBounds::default(),
        DescriptorBudget::for_limit(0),
    );
    let mut other = process_of(
        &main,
        record,
        4,
        Prefs {
            test_api: false,
            assume_user_intent: false,
        },
    );
    other.set_callback(other.page);
    wait_until("the refusal", || other.record.refused() == 1);
    assert_eq!(main.count(&Seen::Set(other.page)), 0);
}

#[test]
fn check_38_the_callbacks_of_a_process_that_has_ended_are_removed() {
    let main = Main::new();
    let mut mine = process(&main, 3, false);
    let webview = WebViewId::new(mine.painter);
    mine.record.hold_pipeline(page(3, 2), webview, &own());
    mine.record.hold_pipeline(page(3, 3), webview, &own());
    mine.set_callback(mine.page);
    mine.set_callback(page(3, 2));
    mine.set_callback(page(3, 3));
    // One page was closed, and removed its own.
    mine.registry.remove_device_change_callbacks(page(3, 2));
    wait_until("the removal", || main.count(&Seen::Remove(page(3, 2))) == 1);
    assert_eq!(main.count(&Seen::Set(mine.page)), 1);
    assert_eq!(main.count(&Seen::Set(page(3, 3))), 1);

    // The process ends: every sender of its registry is gone.
    let record = Arc::clone(&mine.record);
    let page_one = mine.page;
    drop(mine);
    wait_until("the removals at the end", || {
        main.count(&Seen::Remove(page_one)) == 1 && main.count(&Seen::Remove(page(3, 3))) == 1
    });
    // The page that had removed its own callback is not removed twice.
    assert_eq!(main.count(&Seen::Remove(page(3, 2))), 1);
    assert_eq!(record.refused(), 0);
}

/// The decision to end a process may fall while the rule of a removal runs. The rule has then
/// taken the callback off what the gate removes as it ends, so the registry must still hear of
/// the removal: nothing else would remove it (#1334).
#[test]
fn check_38_a_callback_removed_as_the_process_is_found_out_is_removed() {
    let main = Main::new();
    let mut mine = process(&main, 3, false);
    mine.set_callback(mine.page);
    wait_until("the callback", || main.count(&Seen::Set(mine.page)) == 1);
    assert_eq!(mine.shared.callbacks(), vec![mine.page]);

    // The WebXR gate's loop and rule, with the decision put between the two.
    let shared = mine.shared.clone();
    let gate = preck_broker::gate(
        &mine.record,
        "webxr",
        main.registry.sender(),
        move |record, message| {
            let message = preck_broker::webxr::rule(record, &shared, Prefs::default(), message);
            for _ in 0..preck_broker::MOST_REFUSALS_IN_WINDOW {
                record.refuse("test", "test", "on purpose".to_owned());
            }
            message
        },
    );
    gate.send(RegistryMsg::RemoveDeviceChangeCallbacks(mine.page))
        .expect("the gate is there");
    wait_until("the removal", || {
        // This gate wakes nothing, and the stand-in reads only when it is woken.
        main.registry.wake();
        main.count(&Seen::Remove(mine.page)) == 1
    });
    assert_eq!(mine.shared.callbacks(), Vec::new());
}

#[test]
fn check_38_a_process_that_asks_nothing_has_no_refusals() {
    // A page that closes without ever having a navigator.xr removes its callbacks all the same.
    let main = Main::new();
    let mut mine = process(&main, 3, false);
    mine.registry.remove_device_change_callbacks(mine.page);
    flush(&mut mine, &main);
    assert_eq!(mine.record.refused(), 0);
}

#[test]
fn check_38_the_count_of_requests_is_for_a_minute() {
    // Through `check`, with the time that it is given, so that a minute need not pass.
    let main = Main::new();
    let mine = process(&main, 3, false);
    let supports = || {
        RegistryMsg::SupportsSession(
            SessionMode::Inline,
            GenericCallback::new(|_: Result<Result<(), Error>, _>| {}).expect("a callback"),
        )
    };
    let mut state = State::default();
    let start = Instant::now();
    for _ in 0..MOST_REQUESTS {
        assert!(
            check(
                &mine.record,
                &mut state,
                Prefs::default(),
                start,
                &supports()
            )
            .is_ok()
        );
    }
    let refused = check(
        &mine.record,
        &mut state,
        Prefs::default(),
        start,
        &supports(),
    )
    .expect_err("a request over the limit");
    assert_eq!(refused.message, "SupportsSession");
    // Just before the requests leave the window it is still refused; when they have left, the
    // process may make as many again, and no more.
    let almost = start + REQUEST_WINDOW - Duration::from_millis(1);
    assert!(
        check(
            &mine.record,
            &mut state,
            Prefs::default(),
            almost,
            &supports()
        )
        .is_err()
    );
    let later = start + REQUEST_WINDOW;
    for _ in 0..MOST_REQUESTS {
        assert!(
            check(
                &mine.record,
                &mut state,
                Prefs::default(),
                later,
                &supports()
            )
            .is_ok()
        );
    }
    assert!(
        check(
            &mine.record,
            &mut state,
            Prefs::default(),
            later,
            &supports()
        )
        .is_err()
    );
}

#[test]
fn check_38_the_main_thread_is_woken_for_a_request_that_was_passed_on_and_for_no_other() {
    let main = Main::new();
    let mut mine = process(&main, 3, false);
    let woken = || main.woken.load(Ordering::SeqCst);

    // A request that passes: the process's own registry wakes nothing (it has no waker), the gate
    // wakes the main thread once the request is in its channel.
    assert_eq!(next(&mine.supports()), Answer::Passed);
    wait_until("the wake", || woken() == 1);
    assert_eq!(next(&mine.supports()), Answer::Passed);
    wait_until("the second wake", || woken() == 2);

    // A request that is refused is not passed on, so there is nothing to wake the main thread for.
    assert_eq!(
        next(&mine.request(session_init(PainterId::from(IdNamespace(777))))),
        Answer::Refused
    );
    assert_eq!(next(&mine.supports()), Answer::Passed);
    wait_until("the third wake", || woken() == 3);
    thread::sleep(Duration::from_millis(100));
    assert_eq!(woken(), 3, "a refused request woke the main thread");

    // When the process ends the gate removes what it still held, and wakes the main thread to
    // read it.
    mine.set_callback(mine.page);
    wait_until("the callback", || main.count(&Seen::Set(mine.page)) == 1);
    wait_until("the fourth wake", || woken() == 4);
    let page = mine.page;
    drop(mine);
    wait_until("the removal at the end", || {
        main.count(&Seen::Remove(page)) == 1
    });
    wait_until("the wake at the end", || woken() == 5);
    assert_eq!(
        main.early.load(Ordering::SeqCst),
        0,
        "the main thread was woken before the request that it was woken for was in its channel"
    );
}

fn act() -> UserInput {
    UserInput {
        activation: true,
        ..UserInput::default()
    }
}

#[test]
fn check_38_an_immersive_session_needs_an_act_of_the_person_in_a_page_of_its_window() {
    let main = Main::new();
    let mut mine = process(&main, 3, false);
    let immersive = |mine: &mut Process, mode| {
        let init = session_init(mine.painter);
        next(&mine.request_in(mode, init))
    };

    // No act at all, for either kind of immersive session; an inline one needs none.
    assert_eq!(
        immersive(&mut mine, SessionMode::ImmersiveVR),
        Answer::Refused
    );
    assert_eq!(
        immersive(&mut mine, SessionMode::ImmersiveAR),
        Answer::Refused
    );
    assert_eq!(immersive(&mut mine, SessionMode::Inline), Answer::Passed);
    assert_eq!(mine.record.refused(), 2);
    assert_eq!(main.count(&Seen::Request), 1);

    // A command of the window (copy, paste) is not an act that asks for a session.
    mine.record.note_input(
        mine.page,
        UserInput {
            command: true,
            ..UserInput::default()
        },
    );
    assert_eq!(
        immersive(&mut mine, SessionMode::ImmersiveVR),
        Answer::Refused
    );

    // An act on a page of another window (another painter) is not one on this window.
    let other_webview = WebViewId::new(PainterId::from(IdNamespace(4)));
    let other_page = page(4, 1);
    mine.record.hold_pipeline(other_page, other_webview, &own());
    mine.record.note_input(other_page, act());
    assert_eq!(
        immersive(&mut mine, SessionMode::ImmersiveVR),
        Answer::Refused
    );

    // An act on a page of its own window: the request goes on.
    mine.record.note_input(mine.page, act());
    assert_eq!(
        immersive(&mut mine, SessionMode::ImmersiveVR),
        Answer::Passed
    );
    assert_eq!(
        immersive(&mut mine, SessionMode::ImmersiveAR),
        Answer::Passed
    );

    // When the window of the act is over, it is refused again.
    mine.record.note_input_at(
        mine.page,
        act(),
        Instant::now() - WRITE_WINDOW - Duration::from_secs(1),
    );
    assert_eq!(
        immersive(&mut mine, SessionMode::ImmersiveVR),
        Answer::Refused
    );
}

/// The person clicks on a link, and the next page is shown: the click is no act for a session of
/// the page that was left (check 44).
#[test]
fn check_38_an_act_on_a_page_that_was_left_does_not_ask_for_an_immersive_session() {
    let main = Main::new();
    let mut mine = process(&main, 3, false);
    let immersive = |mine: &mut Process| {
        let init = session_init(mine.painter);
        next(&mine.request_in(SessionMode::ImmersiveVR, init))
    };
    mine.record.note_input(mine.page, act());
    assert_eq!(immersive(&mut mine), Answer::Passed);
    mine.record.leave_tab(mine.page);
    assert_eq!(immersive(&mut mine), Answer::Refused);

    // Nor for the process's page that took its place.
    let webview = WebViewId::new(mine.painter);
    mine.record.hold_pipeline(page(3, 2), webview, &own());
    assert_eq!(immersive(&mut mine), Answer::Refused);

    // The person goes back at once.
    mine.record.enter_tab(mine.page);
    assert_eq!(immersive(&mut mine), Answer::Passed);
}

#[test]
fn check_38_an_immersive_session_needs_no_act_where_the_first_process_assumes_intent() {
    let main = Main::new();
    let mut mine = process_with(
        &main,
        3,
        Prefs {
            test_api: false,
            assume_user_intent: true,
        },
    );
    let init = session_init(mine.painter);
    assert_eq!(
        next(&mine.request_in(SessionMode::ImmersiveVR, init)),
        Answer::Passed
    );
    assert_eq!(mine.record.refused(), 0);
}

#[test]
fn check_38_a_process_has_only_so_many_sessions_at_once() {
    // Through `check`: a request that passes is a session that the registry is making, until it
    // answers.
    let main = Main::new();
    let mine = process(&main, 3, false);
    let request = || {
        RegistryMsg::RequestSession(
            SessionMode::Inline,
            session_init(mine.painter),
            GenericCallback::new(|_: Result<Result<Session, Error>, _>| {}).expect("a callback"),
        )
    };
    let mut state = State::default();
    let now = Instant::now();
    for _ in 0..MOST_SESSIONS {
        assert!(check(&mine.record, &mut state, Prefs::default(), now, &request()).is_ok());
    }
    let refused = check(&mine.record, &mut state, Prefs::default(), now, &request())
        .expect_err("a session over the limit");
    assert_eq!(refused.message, "RequestSession");
}

/// Ask the registry (which keeps its answers: `main.hold()` was called) until the gate passes the
/// request on, which is when the stand-in has one more request in hand than `held`. A request
/// that the gate refuses is answered at once, and is asked again a moment later: the thread that
/// waited for an answer that has just come ends a moment after it sends it.
fn asked_until_it_passes(
    main: &Main,
    held: usize,
    mut ask: impl FnMut() -> Receiver<Answer>,
) -> Receiver<Answer> {
    let start = Instant::now();
    loop {
        let receiver = ask();
        match receiver.recv_timeout(Duration::from_millis(200)) {
            // Passed on and kept by the stand-in: no answer yet.
            Err(RecvTimeoutError::Timeout) => {
                wait_until("the stand-in to have the request", || main.held() > held);
                return receiver;
            },
            Ok(Answer::Refused) => {
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "refused for 5 seconds"
                );
                thread::sleep(Duration::from_millis(20));
            },
            Ok(other) => panic!("another answer: {other:?}"),
            Err(RecvTimeoutError::Disconnected) => panic!("the callback was dropped"),
        }
    }
}

#[test]
fn check_38_a_process_has_only_so_many_replies_that_are_not_answered() {
    // Each reply that the registry has not given is a thread of the first process that waits for
    // it (the answer is forwarded from a thread of the gate, so that a process that does not read
    // stops that thread and not the main thread): a process may have a bounded number.
    const { assert!(MOST_PENDING_REPLIES < MOST_REQUESTS) };
    let main = Main::new();
    main.hold();
    let mut mine = process(&main, 3, false);
    let asked: Vec<Receiver<Answer>> = (0..MOST_PENDING_REPLIES).map(|_| mine.supports()).collect();
    wait_until("the registry to hold them", || {
        main.held() == MOST_PENDING_REPLIES
    });
    assert_eq!(mine.record.refused(), 0);

    // One more is refused, and answered as a refusal: it never reaches the registry.
    assert_eq!(next(&mine.supports()), Answer::Refused);
    assert_eq!(mine.record.refused(), 1);
    assert_eq!(main.held(), MOST_PENDING_REPLIES);

    // The registry answers one: its thread ends, and a further request passes again.
    main.answer_held();
    assert_eq!(next(&asked[0]), Answer::Passed);
    let again = asked_until_it_passes(&main, MOST_PENDING_REPLIES - 1, || mine.supports());
    assert_eq!(main.held(), MOST_PENDING_REPLIES);

    // And the one after that is refused once more.
    assert_eq!(next(&mine.supports()), Answer::Refused);
    while main.held() > 0 {
        main.answer_held();
    }
    for receiver in asked.iter().skip(1).chain([&again]) {
        assert_eq!(next(receiver), Answer::Passed);
    }
}

#[test]
fn check_38_a_request_for_a_session_that_is_refused_for_want_of_a_reply_is_not_counted() {
    // `check` counts a request for a session before it is passed on. One that is refused after
    // that, because the process has all its replies in use, must give the count back, or the
    // process loses its sessions after a few of them.
    let main = Main::new();
    main.hold();
    let mut mine = process(&main, 3, false);
    let asked: Vec<Receiver<Answer>> = (0..MOST_PENDING_REPLIES).map(|_| mine.supports()).collect();
    wait_until("the registry to hold them", || {
        main.held() == MOST_PENDING_REPLIES
    });
    assert_eq!(mine.shared.sessions(), 0);
    for _ in 0..=MOST_SESSIONS {
        let init = session_init(mine.painter);
        assert_eq!(next(&mine.request(init)), Answer::Refused);
        assert_eq!(
            mine.shared.sessions(),
            0,
            "a request that was refused is counted as a session"
        );
    }
    assert_eq!(main.held(), MOST_PENDING_REPLIES);

    // The replies are given, and a request for a session passes, and is a session until the
    // registry answers.
    while main.held() > 0 {
        main.answer_held();
    }
    for receiver in &asked {
        assert_eq!(next(receiver), Answer::Passed);
    }
    let init = session_init(mine.painter);
    let session = asked_until_it_passes(&main, 0, || mine.request(init.clone()));
    assert_eq!(mine.shared.sessions(), 1);
    main.answer_held();
    assert_eq!(next(&session), Answer::Passed);
    wait_until("the session to be uncounted", || {
        mine.shared.sessions() == 0
    });
}

#[test]
fn check_38_a_request_for_a_session_that_the_registry_drops_is_not_counted() {
    // The registry may drop the callback of a request without answering it (the first process
    // is closing, or the request was never made): the page's promise sees the channel close, and
    // the request is no longer a session that is being made.
    let main = Main::new();
    main.hold();
    let mut mine = process(&main, 3, false);
    for round in 0..=MOST_SESSIONS {
        let init = session_init(mine.painter);
        let receiver = asked_until_it_passes(&main, 0, || mine.request(init.clone()));
        assert_eq!(mine.shared.sessions(), 1, "round {round}");
        main.drop_held();
        wait_until("the dropped request to be uncounted", || {
            mine.shared.sessions() == 0
        });
        assert!(
            matches!(
                receiver.recv_timeout(Duration::from_secs(5)),
                Err(RecvTimeoutError::Disconnected)
            ),
            "the process's callback was answered, or is still held"
        );
    }
    assert_eq!(mine.record.refused(), 0);
}

#[test]
fn check_38_a_callback_that_was_removed_is_not_told_of_a_device_change() {
    let main = Main::new();
    let mut mine = process(&main, 3, false);
    let (told, hear) = channel();
    let callback = servo_base::generic_channel::GenericCallback::new(move |_: Result<(), _>| {
        let _ = told.send(());
    })
    .expect("a callback");
    mine.registry
        .set_device_change_callback(mine.page, callback);
    wait_until("the callback", || main.count(&Seen::Set(mine.page)) == 1);

    // The page has its callback: a change is told.
    main.device_changed(mine.page);
    hear.recv_timeout(Duration::from_secs(5))
        .expect("the callback is told of a change");

    // The page removes it. A change that the registry still sends (a mark on its way, or a
    // callback that it is late to drop) reaches the gate, and is not passed on to the process.
    mine.registry.remove_device_change_callbacks(mine.page);
    wait_until("the removal", || main.count(&Seen::Remove(mine.page)) == 1);
    main.device_changed(mine.page);
    main.device_changed(mine.page);
    assert!(
        hear.recv_timeout(Duration::from_millis(500)).is_err(),
        "a callback that was removed was told of a device change"
    );
    assert_eq!(mine.record.refused(), 0);
    let _ = &mut mine;
}
