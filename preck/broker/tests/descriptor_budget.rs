// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! #532: one budget of descriptors for all content processes together. The tests count the
//! descriptors of the whole program, so they run one at a time.

#![cfg(target_os = "linux")]

use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use embedder_traits::{
    EmbedderMsg, EventLoopWaker, PermissionAnswer, PermissionFeature, PermissionSource,
};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::filemanager_thread::{FileManagerThreadMsg, GetTokenForFileReply};
use net_traits::request::{RedirectMode, Referrer, RequestBuilder, RequestMode};
use net_traits::{
    CoreResourceMsg, FetchChannels, FetchResponseMsg, ResourceThreads, WebSocketDomAction,
    WebSocketNetworkEvent,
};
use paint_api::PaintMessage;
use preck_broker::{
    AnswerBounds, DESCRIPTORS_OF_A_PROCESS, DESCRIPTORS_OF_A_SENDER, DescriptorBudget,
    GUARANTEED_DESCRIPTORS, MOST_PENDING_REPLIES, MOST_PREFETCHES, MOST_WEBSOCKETS, ProcessRecord,
    QUEUED_REGIONS_OF_A_PROCESS, admit_with, embedder, gate, gate_answering, paint, resource,
    storage,
};
use profile_traits::generic_callback::GenericCallback as ProfileCallback;
use profile_traits::time::ProfilerChan;
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSender, channel, lazy_callback, use_ipc,
};
use servo_base::id::{
    Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, TEST_PIPELINE_ID,
    TEST_WEBVIEW_ID, WebViewId,
};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use storage_traits::StorageThreads;
use storage_traits::client_storage::{
    ClientStorageThreadMessage, StorageIdentifier, StorageKey, StorageProxyMap, StorageType,
};
use uuid::Uuid;
use webrender_api::{IdNamespace, ImageKey};

#[path = "support/descriptor_limit.rs"]
mod descriptor_limit;
#[path = "support/never_ends.rs"]
mod never_ends;
use never_ends::never_ends;

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn ipc() -> MutexGuard<'static, ()> {
    static ONCE: Once = Once::new();
    let lock = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    ONCE.call_once(|| {
        descriptor_limit::raise();
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        });
    });
    assert!(use_ipc(), "the channels are between processes");
    lock
}

fn descriptors() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .expect("the descriptors of this program")
        .count()
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "waited for {what} for 30 seconds"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn own_url() -> ServoUrl {
    ServoUrl::parse("http://own.example/").expect("an address")
}

/// The process holds the page at [`own_url`] in the tab that its requests name: the rules of the
/// network let them pass (checks 8 and 42).
fn hold_the_tab(record: &ProcessRecord) {
    record.hold_url(&own_url());
    record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &own_url());
}

fn fetch(mode: RequestMode, callback: GenericCallback<FetchResponseMsg>) -> CoreResourceMsg {
    let own = own_url();
    let builder = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(own.clone()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(own.origin())
    .mode(mode);
    CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback))
}

/// A content process as far as its requests go: its gate to the network, the one sender that
/// all of its fetches carry, and the network's end, which holds each request that it is given.
struct Process {
    record: Arc<ProcessRecord>,
    gate: GenericSender<CoreResourceMsg>,
    callback: GenericCallback<FetchResponseMsg>,
    answers: GenericReceiver<FetchResponseMsg>,
    held: Arc<Mutex<Vec<CoreResourceMsg>>>,
}

impl Process {
    fn new(label: &str, budget: &Arc<DescriptorBudget>) -> Process {
        let record = ProcessRecord::quiet_with_budget(
            label,
            AnswerBounds::with_channels(1024),
            Arc::clone(budget),
        );
        let (target, port) = channel::<CoreResourceMsg>().expect("a channel");
        let held: Arc<Mutex<Vec<CoreResourceMsg>>> = Arc::default();
        let kept = Arc::clone(&held);
        thread::spawn(move || {
            while let Ok(message) = port.recv() {
                kept.lock().unwrap().push(message);
            }
        });
        let gate = gate_answering(
            &record,
            resource::CHANNEL,
            target,
            |_, message| Some(message),
            resource::turned_away,
        );
        let (callback, answers) =
            GenericCallback::<FetchResponseMsg>::new_blocking().expect("a callback");
        Process {
            record,
            gate,
            callback,
            answers,
            held,
        }
    }

    /// Ask for `count` things at once, and wait until each is held by the network or answered
    /// with a refusal. How many are held.
    fn ask(&self, count: usize) -> usize {
        let held_before = self.held.lock().unwrap().len();
        let refused_before = self.record.refused();
        // The gate reads no further while the process takes no answer, so the requests are sent
        // from a thread of their own and the answers are taken meanwhile.
        let (gate, callback) = (self.gate.clone(), self.callback.clone());
        let sender = thread::spawn(move || {
            for _ in 0..count {
                gate.send(fetch(RequestMode::CorsMode, callback.clone()))
                    .expect("the gate takes it");
            }
        });
        let mut answered = 0;
        wait_until("the gate to have read every request", || {
            while self.answers.try_recv().is_ok() {
                answered += 1;
            }
            self.held.lock().unwrap().len() - held_before + self.record.refused() - refused_before ==
                count
        });
        sender.join().expect("every request was sent");
        let held = self.held.lock().unwrap().len() - held_before;
        // A refused request is answered: an error, and its end.
        for _ in answered..2 * (count - held) {
            self.answers
                .try_recv_timeout(Duration::from_secs(10))
                .unwrap_or_else(|_| panic!("a refusal was not answered"));
        }
        held
    }
}

/// Three processes at their bounds take all that they can; the first process keeps its reserve,
/// and the next process still has what an honest page needs.
#[test]
fn check_532_processes_at_their_bounds_leave_the_reserve_and_room_for_others() {
    let _one = ipc();
    let budget = DescriptorBudget::for_limit(2048);
    let before = descriptors();
    let taken: Vec<Process> = (0..3)
        .map(|index| {
            let process = Process::new(&format!("taken-{index}"), &budget);
            let held = process.ask(768);
            assert!(held < 768, "process {index} was not refused at all");
            process
        })
        .collect();
    assert!(budget.used() <= budget.most(), "{}", budget.used());
    let honest = Process::new("honest", &budget);
    let held = honest.ask(64);
    assert!(held > 0, "the fourth process is given nothing");
    assert!(budget.used() <= budget.most(), "{}", budget.used());
    // What the budget counts is at least what the program holds: the reserve is not eaten. (This
    // program is each process too, with a few dozen descriptors of its own for each.)
    let grown = descriptors().saturating_sub(before);
    assert!(
        grown <= budget.used() + 4 * 32,
        "{grown} descriptors more, and the budget counts {}",
        budget.used()
    );
    // What the processes held comes back when their requests end.
    for process in taken.iter().chain([&honest]) {
        process.held.lock().unwrap().clear();
    }
    wait_until("the budget to be given back", || {
        budget.used() == 4 * DESCRIPTORS_OF_A_PROCESS
    });
}

/// Four frames of another site, with 768 fetches each: what does not fit is refused, one by one,
/// and every process goes on.
#[test]
fn check_532_four_processes_with_768_fetches_each() {
    let _one = ipc();
    let budget = DescriptorBudget::for_limit(8192);
    let frames: Vec<Process> = (0..4)
        .map(|index| Process::new(&format!("frame-{index}"), &budget))
        .collect();
    let held: Vec<usize> = frames.iter().map(|frame| frame.ask(768)).collect();
    assert!(budget.used() <= budget.most(), "{}", budget.used());
    assert!(
        held.iter()
            .all(|held| *held >= GUARANTEED_DESCRIPTORS / 4 / 2),
        "{held:?}"
    );
    // The gates live on.
    for frame in &frames {
        frame.held.lock().unwrap().clear();
    }
    wait_until("the budget to be given back", || {
        budget.used() == 4 * DESCRIPTORS_OF_A_PROCESS
    });
    for frame in &frames {
        assert_eq!(frame.ask(10), 10);
    }
}

/// The first process watches the answer of every request (checks 8 and 12), whatever its mode:
/// that is two descriptors more than the request's sender.
#[test]
fn check_532_what_watches_an_answer_is_in_the_budget() {
    let _one = ipc();
    let budget = DescriptorBudget::for_limit(8192);
    let record = ProcessRecord::quiet_with_budget(
        "watched",
        AnswerBounds::with_channels(8),
        Arc::clone(&budget),
    );
    hold_the_tab(&record);
    let (target, port) = channel::<CoreResourceMsg>().expect("a channel");
    let gate = gate_answering(
        &record,
        resource::CHANNEL,
        target,
        resource::rule,
        resource::turned_away,
    );
    for (mode, cost) in [(RequestMode::CorsMode, 6), (RequestMode::NoCors, 6)] {
        let (callback, _answers) =
            GenericCallback::<FetchResponseMsg>::new_blocking().expect("a callback");
        gate.send(fetch(mode, callback)).expect("the gate takes it");
        let passed = port
            .try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("the request was not passed on"));
        assert_eq!(record.answers().descriptors(), cost);
        drop(passed);
        wait_until("the request to be let go of", || {
            record.answers().descriptors() == 0
        });
    }
}

/// #744: the constellation closes the record of a process that it does not start. That ends the
/// gates that were made for it, and all that was charged for them comes back.
#[test]
fn check_744_a_process_that_is_not_started_gives_back_its_descriptors() {
    let _one = ipc();
    let budget = DescriptorBudget::for_limit(8192);
    let start = budget.used();
    let record = ProcessRecord::quiet_with_budget(
        "not-started",
        AnswerBounds::with_channels(8),
        Arc::clone(&budget),
    );
    let (resources, _requests) = channel().expect("a channel");
    let (client_storage, _client) = channel().expect("a channel");
    let (indexed_db, _indexed) = channel().expect("a channel");
    let (web_storage, _web) = channel().expect("a channel");
    let (cache_storage, _cache) = channel().expect("a channel");
    let (embedder_chan, _embedder) = crossbeam_channel::unbounded();
    drop(admit_with(
        Arc::clone(&record),
        &ResourceThreads::new(resources),
        &StorageThreads::new(client_storage, indexed_db, web_storage, cache_storage),
        embedder_chan,
        Box::new(NoWaker),
    ));
    record.close();
    drop(record);
    wait_until("all of it to be given back", || budget.used() == start);
}

/// Many processes (cross-site frames), each waiting for as many answers as one may: what the
/// first process makes for them is in the budget, so the budget's count stands for what the
/// program really holds, with the gates of each process in its
/// [`DESCRIPTORS_OF_A_PROCESS`].
#[test]
fn check_532_what_fifty_processes_wait_for_is_in_the_budget() {
    let _one = ipc();
    const PROCESSES: usize = 50;
    /// The channels that a content process has gates for from the start (`admit`).
    const GATES: [&str; 11] = [
        "resource",
        "client-storage",
        "indexed-db",
        "web-storage",
        "cache-storage",
        "constellation",
        "memory-profiler",
        "time-profiler",
        "hang-monitor",
        "fonts",
        "namespace",
    ];
    // This program is each process too: the sending ends of its gates and the reply that its
    // requests carry. And a little for the program itself.
    const SLACK: usize = PROCESSES * (GATES.len() + 2) + 64;

    let budget = DescriptorBudget::for_limit(8192);
    let (target, _port) = channel::<u32>().expect("a channel");
    let before = descriptors();
    let processes: Vec<_> = (0..PROCESSES)
        .map(|index| {
            let record = ProcessRecord::quiet_with_budget(
                format!("frame-{index}"),
                AnswerBounds::with_channels(1024),
                Arc::clone(&budget),
            );
            let webview = TEST_WEBVIEW_ID;
            let pipeline = PipelineId {
                namespace_id: PipelineNamespaceId(1),
                index: Index::new(1).expect("an index"),
            };
            record.hold_pipeline(pipeline, webview, &own_url());
            let gates: Vec<_> = GATES
                .iter()
                .map(|name| gate(&record, name, target.clone(), |_, message| Some(message)))
                .collect();
            (record, gates)
        })
        .collect();
    let grown = descriptors().saturating_sub(before);
    assert!(
        grown <= budget.used() + SLACK,
        "{grown} descriptors more for the gates, and the budget counts {}",
        budget.used()
    );

    let mut waiting = Vec::new();
    for (record, _) in &processes {
        let (reply, answer) = channel::<ImageKey>().expect("a channel");
        for _ in 0..MOST_PENDING_REPLIES {
            let message = PaintMessage::GenerateImageKey(TEST_WEBVIEW_ID, reply.clone());
            // The last processes may be refused some: each costs three descriptors.
            waiting.extend(paint::rule(record, message));
        }
        // One more than may wait: it is refused.
        let over = PaintMessage::GenerateImageKey(TEST_WEBVIEW_ID, reply);
        assert!(paint::rule(record, over).is_none());
        drop(answer);
    }
    assert!(budget.used() <= budget.most(), "{}", budget.used());
    let grown = descriptors().saturating_sub(before);
    assert!(
        grown <= budget.used() + SLACK,
        "{grown} descriptors more, and the budget counts {}",
        budget.used()
    );

    drop(waiting);
    wait_until("the replies to be given back", || {
        budget.used() == PROCESSES * DESCRIPTORS_OF_A_PROCESS
    });
    drop(processes);
    wait_until("the processes to be given back", || budget.used() == 0);
}

/// `message` as the first process has it when the router has read it: what it carries is a
/// descriptor of its own.
fn read_from_a_process(message: PaintMessage) -> PaintMessage {
    let (sender, receiver) = channel::<PaintMessage>().expect("a channel");
    sender.send(message).expect("it is sent");
    receiver.recv().expect("it is read")
}

fn image_key_request(webview: WebViewId) -> PaintMessage {
    let (reply, _) = channel::<ImageKey>().expect("a channel");
    read_from_a_process(PaintMessage::GenerateImageKey(webview, reply))
}

/// The requests for keys that painting has not answered are in the budget: two processes that
/// send them without end leave the first process its reserve, and a third process its keys (the
/// figures of the second review of #645).
#[test]
fn check_532_key_requests_that_wait_are_in_the_budget() {
    let _one = ipc();
    PipelineNamespace::install(PipelineNamespaceId(532));
    let painter = PainterId::from(IdNamespace(21));
    let webview = WebViewId::new(painter);
    let budget = DescriptorBudget::for_limit(8192);
    let process = |label: &str| {
        let record = ProcessRecord::quiet_with_budget(
            label,
            AnswerBounds::with_channels(1024),
            Arc::clone(&budget),
        );
        let pipeline = PipelineId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(1).expect("an index"),
        };
        record.hold_pipeline(pipeline, webview, &own_url());
        record
    };
    let first = process("first");
    let second = process("second");
    let third = process("third");
    // What painting has not taken yet: its queue has no end.
    let mut waiting = Vec::new();

    let (before, counted) = (descriptors(), budget.used());
    for record in [&first, &second] {
        for _ in 0..MOST_PENDING_REPLIES {
            waiting.push(paint::rule(record, image_key_request(webview)).expect("it is passed on"));
        }
    }
    let grown = descriptors().saturating_sub(before);
    let counted = budget.used() - counted;
    assert!(
        grown <= counted + 16,
        "{grown} descriptors more for image keys, and the budget counts {counted}"
    );

    for record in [&first, &second] {
        for _ in 0..1024 {
            waiting.extend(paint::rule(record, image_key_request(webview)));
        }
        assert!(record.refused() > 0, "it was not stopped");
    }
    let grown = descriptors().saturating_sub(before);
    assert!(budget.used() <= budget.most(), "{}", budget.used());
    assert!(
        grown <= budget.used() + 64,
        "{grown} descriptors more, and the budget counts {}",
        budget.used()
    );

    assert!(paint::rule(&third, image_key_request(webview)).is_some());
}

/// A process that holds the page at [`own_url`], its gate to the network with the rules of the
/// network, and the network's end.
fn with_the_rules(
    label: &str,
    budget: &Arc<DescriptorBudget>,
) -> (
    Arc<ProcessRecord>,
    GenericSender<CoreResourceMsg>,
    GenericSender<CoreResourceMsg>,
    GenericReceiver<CoreResourceMsg>,
) {
    let record = ProcessRecord::quiet_with_budget(
        label,
        AnswerBounds::with_channels(1024),
        Arc::clone(budget),
    );
    hold_the_tab(&record);
    let (target, port) = channel::<CoreResourceMsg>().expect("a channel");
    let gate = gate_answering(
        &record,
        resource::CHANNEL,
        target.clone(),
        resource::rule,
        resource::turned_away,
    );
    (record, gate, target, port)
}

fn request() -> RequestBuilder {
    let own = own_url();
    RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(own.clone()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(own.origin())
    .mode(RequestMode::CorsMode)
}

/// A prefetch carries no sender. The first process gives the network one of its own, so that it
/// is counted, and passes on only a few at once.
#[test]
fn check_532_prefetches_are_counted_and_bounded() {
    let _one = ipc();
    let budget = DescriptorBudget::for_limit(8192);
    let (record, gate, _target, port) = with_the_rules("reads-ahead", &budget);
    let prefetch = || CoreResourceMsg::Fetch(request(), FetchChannels::Prefetch);
    for _ in 0..5000 {
        gate.send(prefetch()).expect("the gate takes it");
    }
    let mut held = Vec::new();
    while let Ok(message) = port.try_recv_timeout(Duration::from_secs(2)) {
        assert!(matches!(
            message,
            CoreResourceMsg::Fetch(_, FetchChannels::ResponseMsg(_))
        ));
        held.push(message);
    }
    assert_eq!(held.len(), MOST_PREFETCHES);
    assert_eq!(
        record.answers().descriptors(),
        MOST_PREFETCHES * DESCRIPTORS_OF_A_SENDER
    );
    // A dropped prefetch is a hint that was not taken, and no refusal.
    assert_eq!(record.refused(), 0);
    drop(held);
    wait_until("the prefetches to be given back", || {
        budget.used() == DESCRIPTORS_OF_A_PROCESS
    });
    gate.send(prefetch()).expect("the gate takes it");
    assert!(port.try_recv_timeout(Duration::from_secs(10)).is_ok());
}

#[test]
fn check_532_websockets_are_bounded() {
    let _one = ipc();
    let budget = DescriptorBudget::unlimited();
    let (record, gate, _target, port) = with_the_rules("sockets", &budget);
    let mut held = Vec::new();
    let mut events = Vec::new();
    for _ in 0..MOST_WEBSOCKETS + 1 {
        let (event_sender, event_receiver) =
            ProfileCallback::<WebSocketNetworkEvent>::new_blocking(ProfilerChan(None))
                .expect("a callback");
        let (_to_network, action_receiver) = lazy_callback::<WebSocketDomAction>();
        let message = CoreResourceMsg::Fetch(
            request().mode(RequestMode::WebSocket {
                protocols: Vec::new(),
                original_url: own_url(),
            }),
            FetchChannels::WebSocket {
                event_sender,
                action_receiver,
            },
        );
        gate.send(message).expect("the gate takes it");
        events.push(event_receiver);
        if held.len() < MOST_WEBSOCKETS {
            held.push(
                port.try_recv_timeout(Duration::from_secs(10))
                    .unwrap_or_else(|_| panic!("the WebSocket was not passed on")),
            );
        }
    }
    wait_until("the one too many to be refused", || record.refused() == 1);
    assert!(port.try_recv().is_err());
    assert!(matches!(
        events[MOST_WEBSOCKETS].recv(),
        Ok(WebSocketNetworkEvent::Fail)
    ));
}

/// The requests of a process that has ended are cancelled, so that it cannot fill the budget,
/// end, and come back to a share of its own.
#[test]
fn check_532_the_requests_of_a_process_that_ended_are_cancelled() {
    let _one = ipc();
    let budget = DescriptorBudget::for_limit(8192);
    let (record, gate, target, port) = with_the_rules("ended", &budget);
    record.cancel_at_close(target);
    let (callback, _answers) =
        GenericCallback::<FetchResponseMsg>::new_blocking().expect("a callback");
    let mut ids = Vec::new();
    for index in 0..10 {
        let builder = request()
            .keep_alive(index == 0)
            .pipeline_id(Some(TEST_PIPELINE_ID));
        ids.push(builder.id);
        gate.send(CoreResourceMsg::Fetch(
            builder,
            FetchChannels::ResponseMsg(callback.clone()),
        ))
        .expect("the gate takes it");
        port.try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("the request was not passed on"));
    }
    record.close();
    let Ok(CoreResourceMsg::Cancel(cancelled)) = port.try_recv_timeout(Duration::from_secs(10))
    else {
        panic!("nothing was cancelled");
    };
    // The `keepalive` request has a moment more.
    assert_eq!(cancelled, ids[1..]);
}

/// What a process sends after its record is closed is on no list of the close, so none of its
/// requests is passed on, except a few honest `keepalive` ones (issue #1061, `tests/late.rs`).
/// A prefetch carries no sender, so the closed answers do not turn it away.
#[test]
fn check_532_a_closed_record_passes_no_request() {
    let _one = ipc();
    let budget = DescriptorBudget::for_limit(8192);
    let (record, gate, target, port) = with_the_rules("closed", &budget);
    record.cancel_at_close(target);
    record.close();
    // The close itself says that the page of the unknown numbers is gone (#1325).
    assert!(matches!(
        port.try_recv_timeout(Duration::from_secs(10)),
        Ok(CoreResourceMsg::ForgetPreloadsOfPage(_))
    ));
    for _ in 0..200 {
        gate.send(CoreResourceMsg::Fetch(request(), FetchChannels::Prefetch))
            .expect("the gate takes it");
    }
    assert!(port.try_recv_timeout(Duration::from_secs(2)).is_err());
    assert_eq!(record.answers().descriptors(), 0);
    assert_eq!(record.refused(), 0);
}

/// The record can be closed between the rules and the send: the `Cancel` of the close is then
/// ahead of the request, and one more follows it.
#[test]
fn check_532_a_request_passed_on_while_the_record_closes_is_cancelled() {
    let _one = ipc();
    let budget = DescriptorBudget::for_limit(8192);
    let (record, _gate, target, port) = with_the_rules("closing", &budget);
    record.cancel_at_close(target.clone());
    let gate = resource::gate(&record, target, |record, message| {
        let passed = resource::rule(record, message);
        record.close();
        passed
    });
    let (callback, _answers) =
        GenericCallback::<FetchResponseMsg>::new_blocking().expect("a callback");
    let builder = request();
    let id = builder.id;
    gate.send(CoreResourceMsg::Fetch(
        builder,
        FetchChannels::ResponseMsg(callback),
    ))
    .expect("the gate takes it");
    let next = || {
        port.try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("nothing more arrived"))
    };
    assert!(matches!(next(), CoreResourceMsg::Cancel(ids) if ids == [id]));
    assert!(matches!(next(), CoreResourceMsg::ForgetPreloadsOfPage(_)));
    assert!(matches!(next(), CoreResourceMsg::Fetch(..)));
    assert!(matches!(next(), CoreResourceMsg::Cancel(ids) if ids == [id]));
}

/// A waker that wakes nothing: `admit_with` needs one for the process's way to the embedder.
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(NoWaker)
    }

    fn wake(&self) {}
}

/// [`DESCRIPTORS_OF_A_PROCESS`] is what `admit` really takes, gates and their threads.
#[test]
fn check_532_a_process_takes_no_more_at_its_start_than_it_is_charged() {
    let _one = ipc();
    let budget = DescriptorBudget::for_limit(8192);
    let resource_threads = ResourceThreads::new(channel().expect("a channel").0);
    let storage_threads = StorageThreads::new(
        channel().expect("a channel").0,
        channel().expect("a channel").0,
        channel().expect("a channel").0,
        channel().expect("a channel").0,
    );
    let (embedder, _port) = crossbeam_channel::unbounded::<EmbedderMsg>();
    let before = descriptors();
    let admitted = admit_with(
        ProcessRecord::quiet_with_budget(
            "one",
            AnswerBounds::with_channels(1024),
            Arc::clone(&budget),
        ),
        &resource_threads,
        &storage_threads,
        embedder,
        Box::new(NoWaker),
    );
    let grown = descriptors().saturating_sub(before);
    assert_eq!(budget.used(), DESCRIPTORS_OF_A_PROCESS);
    assert!(
        grown <= DESCRIPTORS_OF_A_PROCESS - QUEUED_REGIONS_OF_A_PROCESS,
        "{grown} descriptors more"
    );
    drop(admitted);
}

/// `admit` tells the record where its requests go, so that a process that ends takes them with it.
#[test]
fn check_532_an_admitted_process_takes_its_requests_with_it() {
    let _one = ipc();
    let (core, port) = channel::<CoreResourceMsg>().expect("a channel");
    let storage_threads = StorageThreads::new(
        channel().expect("a channel").0,
        channel().expect("a channel").0,
        channel().expect("a channel").0,
        channel().expect("a channel").0,
    );
    let (embedder, _embedder_port) = crossbeam_channel::unbounded::<EmbedderMsg>();
    let admitted = admit_with(
        ProcessRecord::quiet_with_budget(
            "admitted",
            AnswerBounds::with_channels(8),
            DescriptorBudget::for_limit(8192),
        ),
        &ResourceThreads::new(core),
        &storage_threads,
        embedder,
        Box::new(NoWaker),
    );
    hold_the_tab(&admitted.record);
    let (callback, _answers) =
        GenericCallback::<FetchResponseMsg>::new_blocking().expect("a callback");
    let builder = request();
    let id = builder.id;
    admitted
        .resource_threads
        .core_thread
        .send(CoreResourceMsg::Fetch(
            builder,
            FetchChannels::ResponseMsg(callback),
        ))
        .expect("the gate takes it");
    port.try_recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("the request was not passed on"));
    admitted.record.close();
    assert!(matches!(
        port.try_recv_timeout(Duration::from_secs(10)),
        Ok(CoreResourceMsg::Cancel(ids)) if ids == [id]
    ));
}

/// The content process stops counting a request that it hears nothing of, so the first process
/// says that it has passed a request on, to whoever asks for that, before the network answers.
#[test]
fn check_532_a_passed_request_is_acknowledged() {
    let _one = ipc();
    let budget = DescriptorBudget::for_limit(8192);
    let (_record, gate, _target, port) = with_the_rules("accepted", &budget);
    let ask = |wants_acceptance: bool| {
        let (callback, answers) =
            GenericCallback::<FetchResponseMsg>::new_blocking().expect("a callback");
        let mut builder = request();
        builder.wants_acceptance = wants_acceptance;
        let id = builder.id;
        gate.send(CoreResourceMsg::Fetch(
            builder,
            FetchChannels::ResponseMsg(callback),
        ))
        .expect("the gate takes it");
        let passed = port
            .try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("the request was not passed on"));
        (id, answers, passed)
    };
    let (id, answers, _passed) = ask(true);
    assert!(matches!(
        answers.try_recv_timeout(Duration::from_secs(10)),
        Ok(FetchResponseMsg::Accepted(accepted)) if accepted == id
    ));
    let (_, answers, _passed) = ask(false);
    assert!(answers.try_recv_timeout(Duration::from_secs(1)).is_err());
}

/// A navigation whose answer cannot be watched is answered with an error: passed on unwatched,
/// its redirect would be refused and the page would load by halves.
#[test]
fn check_532_a_navigation_that_cannot_be_watched_is_refused() {
    let _one = ipc();
    // Room for the process and the sender of one request, and not for what watches it.
    let budget = DescriptorBudget::for_limit(69);
    assert_eq!(
        budget.most(),
        DESCRIPTORS_OF_A_PROCESS + DESCRIPTORS_OF_A_SENDER
    );
    let (record, gate, _target, port) = with_the_rules("navigates", &budget);
    let pipeline = PipelineId {
        namespace_id: PipelineNamespaceId(7),
        index: Index::new(1).expect("an index"),
    };
    record.hold_pipeline(pipeline, TEST_WEBVIEW_ID, &own_url());
    record.name_page(pipeline, &own_url());
    let (callback, answers) =
        GenericCallback::<FetchResponseMsg>::new_blocking().expect("a callback");
    let builder = request()
        .mode(RequestMode::Navigate)
        .redirect_mode(RedirectMode::Manual)
        .pipeline_id(Some(pipeline));
    gate.send(CoreResourceMsg::Fetch(
        builder,
        FetchChannels::ResponseMsg(callback),
    ))
    .expect("the gate takes it");
    assert!(matches!(
        answers.try_recv_timeout(Duration::from_secs(10)),
        Ok(FetchResponseMsg::ProcessResponse(_, Err(_)))
    ));
    assert!(port.try_recv().is_err());
    let refusals = record.refusals();
    assert!(
        refusals[0].reason.contains("could not be checked"),
        "{refusals:?}"
    );
}

/// What a closed process leaves at the network counts against the next process of its site, so
/// that the site does not start again with a share of its own.
#[test]
fn check_532_a_site_gets_no_new_share_while_its_old_requests_live() {
    let _one = ipc();
    let budget = DescriptorBudget::for_limit(2048);
    let process = |label: &str, url: &str| {
        let process = Process::new(label, &budget);
        process
            .record
            .hold_url(&ServoUrl::parse(url).expect("an address"));
        process
    };
    let first = process("first", "http://own.example/");
    assert!(first.ask(768) > 0);
    first.record.close();
    let second = process("second", "http://own.example/");
    assert_eq!(second.ask(64), 0, "the old requests still live");
    let other = process("other", "http://other.example/");
    assert!(other.ask(64) > 0, "another site has its share");
    other.held.lock().unwrap().clear();
    // The network lets go of what the first process asked for.
    first.held.lock().unwrap().clear();
    wait_until("the budget to be given back", || {
        budget.used() == 3 * DESCRIPTORS_OF_A_PROCESS
    });
    assert_eq!(second.ask(64), 64);
}

/// With the budget full, a page's script can ask for these without end: each is refused, and none
/// of the refusals counts towards the end of the process (check 50).
#[test]
fn check_532_what_a_full_budget_refuses_never_ends_a_process() {
    let _one = ipc();
    PipelineNamespace::install(PipelineNamespaceId(533));
    let webview = WebViewId::new(PainterId::from(IdNamespace(21)));
    let pipeline = PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: Index::new(1).expect("an index"),
    };
    // What the process is charged at its start is more than there is: the budget is full.
    let refused_for_the_budget = |name: &str, ask: &dyn Fn(&Arc<ProcessRecord>)| {
        let record = ProcessRecord::quiet_with_budget(
            name,
            AnswerBounds::with_channels(8),
            DescriptorBudget::for_limit(40),
        );
        record.hold_url(&own_url());
        record.hold_pipeline(pipeline, webview, &own_url());
        never_ends(&record, || ask(&record));
        for refusal in record.refusals() {
            assert_eq!(refusal.message, name);
            assert!(
                refusal.reason.contains("the content processes together"),
                "{}",
                refusal.reason
            );
        }
    };

    refused_for_the_budget("GetTokenForFile", &|record| {
        let (reply, _answer) = channel::<GetTokenForFileReply>().expect("a channel");
        let message = CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(
            Uuid::new_v4(),
            reply,
        ));
        assert!(resource::rule(record, message).is_none());
    });
    refused_for_the_budget("GenerateImageKey", &|record| {
        let (reply, _answer) = channel::<ImageKey>().expect("a channel");
        let message = PaintMessage::GenerateImageKey(webview, reply);
        assert!(paint::rule(record, message).is_none());
    });
    refused_for_the_budget("ObtainBottleMap", &|record| {
        let (sender, _answer) = channel::<Result<StorageProxyMap, String>>().expect("a channel");
        let message = ClientStorageThreadMessage::ObtainBottleMap {
            storage_type: StorageType::Local,
            webview: None,
            storage_key: StorageKey::new(own_url().origin()).expect("a storage key"),
            storage_identifier: StorageIdentifier::LocalStorage,
            sender,
        };
        assert!(storage::client_storage_rule(record, message).is_none());
    });
    refused_for_the_budget("RequestPermission", &|record| {
        let (callback, _answer) =
            GenericCallback::<PermissionAnswer>::new_blocking().expect("a callback");
        let message = EmbedderMsg::RequestPermission(
            webview,
            PermissionFeature::Notifications,
            PermissionSource {
                origin: "http://own.example".to_owned(),
                is_frame: false,
                pipeline_id: pipeline,
            },
            callback,
        );
        assert!(embedder::rule(record, message).is_none());
    });
}
