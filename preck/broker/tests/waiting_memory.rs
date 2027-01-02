// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #719: how much of the first process's memory what one content process sends can take.
//!
//! The content process is a pretended one: it writes into a gate as fast as it can. What the
//! gate passes on goes to a reader of the first process that has fallen behind, made with
//! `route_for_processes` as the constellation's readers are, or the window's queue.

#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use embedder_traits::{
    ConsoleLogLevel, Cursor, CursorMetadata, EmbedderMsg, EventLoopWaker, Image, NamedCursor,
    REGION_WEIGHT_PER_GATE, ScriptToEmbedderChan, UNTAKEN_BYTES_OF_ALL, UNTAKEN_BYTES_PER_GATE,
    UNTAKEN_PER_GATE, WAITING_BYTES_FOR_THE_CONSTELLATION, WAITING_FOR_THE_CONSTELLATION,
    queue_for_processes, route_for_processes,
};
use net_traits::ResourceThreads;
use pixels::PixelFormat;
use preck_broker::{
    ProcessRecord, admit_service_worker_manager, admit_storage_threads, admit_with, gate,
};
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSend, GenericSharedMemory, channel,
    refuse_reader_threads,
};
use servo_base::id::{
    CursorId, Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId,
    ServiceWorkerRegistrationId, WebViewId,
};
use servo_config::opts::{self, Opts};
use servo_constellation_traits::{ServiceWorkerManagerMsg, service_worker_manager_channel};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use storage::{DataDirectory, new_private_storage_threads, new_storage_threads};
use storage_traits::StorageThreads;
use storage_traits::cache_storage::CacheStorageThreadMessage;
use storage_traits::client_storage::{
    ClientStorageThreadMessage, StorageIdentifier, StorageKey, StorageProxyMap, StorageType,
};
use webrender_api::IdNamespace;

#[path = "support/descriptor_limit.rs"]
mod descriptor_limit;

const MESSAGES: usize = 512;
const EACH: usize = 1 << 20;
/// The most messages that leave the sender while the constellation's reader takes none: those
/// that wait, the one in the hand of the reading thread, the one in the gate's, and what the
/// kernel's buffers of the two channels may hold of others.
const MOST_AHEAD: usize = WAITING_FOR_THE_CONSTELLATION + 8;
/// A message of which the constellation's reader holds only a few by their bytes.
const LARGE: usize = 8 << 20;
/// Those that wait, the one in the hand of the reading thread and of the gate, and two to spare.
/// The sockets hold no whole message of this size.
const MOST_LARGE_AHEAD: usize = WAITING_BYTES_FOR_THE_CONSTELLATION / LARGE + 4;
/// The same for the window, whose queue is bounded by bytes for messages this large.
const MOST_AHEAD_OF_THE_WINDOW: usize = UNTAKEN_BYTES_PER_GATE / EACH + 4;

fn several_processes() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // As high as it goes (#1851): a descriptor that waits in a socket counts for the whole
        // user, and Linux refuses to send one (`ETOOMANYREFS`) when that count is above the
        // sender's own limit. These tests leave hundreds waiting, so several runs of them at
        // once pass the engine's 8,192.
        descriptor_limit::raise_to(libc::rlim_t::MAX);
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        });
    });
}

/// `waiting_here` says how many messages the first process has taken in, from the count of those
/// that have left the sender. At most `most` may be there while nothing is read.
fn flood<T>(
    label: &str,
    (messages, most): (usize, usize),
    message: impl Fn() -> T + Send + 'static,
    waiting_here: impl Fn(usize) -> usize,
) where
    T: for<'de> serde::Deserialize<'de> + serde::Serialize + Send + 'static,
{
    several_processes();
    let record = ProcessRecord::quiet(label);
    let (target, port) = channel::<T>().expect("a channel");
    // The reader of the first process, which does not take anything for now.
    let waiting = route_for_processes(port, true).expect("a reading thread");
    let gate = gate(&record, "test", target, |_, message| Some(message));
    let sent = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&sent);
    let sender = thread::spawn(move || {
        for _ in 0..messages {
            if gate.send(message()).is_err() {
                break;
            }
            count.fetch_add(1, Ordering::SeqCst);
        }
    });
    thread::sleep(Duration::from_secs(3));
    let ahead = waiting_here(sent.load(Ordering::SeqCst));
    assert!(ahead >= 1, "{label}: nothing is counted");
    assert!(
        ahead <= most,
        "{label}: {ahead} messages are in the first process or gone while nobody read"
    );
    // The process waited and was not ended: every message arrives once the reader goes on.
    for _ in 0..messages {
        waiting
            .recv_timeout(Duration::from_secs(30))
            // "Disconnected": a send failed on the way, as it does at that limit.
            .expect("the next message (is the user's limit on descriptors in flight used up?)")
            .expect("a message that reads");
    }
    sender.join().expect("the sender");
    assert_eq!(record.refused(), 0);
}

#[test]
fn what_one_process_sends_in_messages_does_not_fill_the_first_processs_memory() {
    let bounds = (MESSAGES, MOST_AHEAD);
    flood("data", bounds, || "x".repeat(EACH), |sent| sent);
}

#[test]
fn large_messages_wait_for_the_constellation_by_their_bytes() {
    let bounds = (32, MOST_LARGE_AHEAD);
    flood("large data", bounds, || "x".repeat(LARGE), |sent| sent);
}

#[test]
fn small_messages_wait_for_the_constellation_by_their_number() {
    // Far more of these than 16 fit into the bound in bytes. A length that no other test maps.
    const SMALL: usize = 37 * 4096;
    flood(
        "small shared memory",
        (MESSAGES, MOST_AHEAD),
        || GenericSharedMemory::from_byte(1, SMALL),
        |_| mapped_regions(SMALL),
    );
}

#[test]
fn large_shared_memory_waits_for_the_constellation_by_its_bytes() {
    flood(
        "large shared memory",
        (32, MOST_LARGE_AHEAD),
        || GenericSharedMemory::from_byte(1, LARGE),
        |_| mapped_regions(LARGE),
    );
}

#[test]
fn a_reader_that_waits_for_room_goes_on_when_its_queue_is_dropped() {
    several_processes();
    let (target, port) = channel::<String>().expect("a channel");
    let waiting = route_for_processes(port, true).expect("a reading thread");
    let sender = thread::spawn(move || {
        for _ in 0..8 {
            if target.send("x".repeat(LARGE)).is_err() {
                break;
            }
        }
    });
    thread::sleep(Duration::from_secs(1));
    assert!(!sender.is_finished(), "nothing was held back");
    drop(waiting);
    let until = Instant::now() + Duration::from_secs(30);
    while !sender.is_finished() {
        assert!(Instant::now() < until, "the reader still waits");
        thread::sleep(Duration::from_millis(10));
    }
}

/// The shared memory regions of `length` bytes that are mapped here. A region is mapped when its message
/// is read, and the sender's own mapping goes when the message has left.
fn mapped_regions(length: usize) -> usize {
    std::fs::read_to_string("/proc/self/maps")
        .expect("the mappings")
        .lines()
        .filter(|line| {
            let mut words = line.split_whitespace();
            let range = words.next().and_then(|range| range.split_once('-'));
            let size = range.map(|(from, to)| {
                usize::from_str_radix(to, 16).unwrap_or(0) -
                    usize::from_str_radix(from, 16).unwrap_or(0)
            });
            size == Some(length) && line.contains("memfd:")
        })
        .count()
}

#[test]
fn what_one_process_sends_in_shared_memory_does_not_fill_the_first_processs_memory() {
    // Such a message is a few bytes and a descriptor: the kernel's buffers hold hundreds, which
    // are not the first process's memory until it reads them. So count what it has mapped.
    flood(
        "shared memory",
        (MESSAGES, MOST_AHEAD),
        || GenericSharedMemory::from_byte(1, EACH),
        |_| mapped_regions(EACH),
    );
}

#[derive(Clone)]
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {}
}

/// A content process's way to the embedder, made by `admit_with`, and the window's queue, which
/// nothing reads until the test does. The other value is the process's window.
struct Window {
    record: Arc<ProcessRecord>,
    to_window: Sender<EmbedderMsg>,
    queue: Receiver<EmbedderMsg>,
    process: ScriptToEmbedderChan,
    webview: WebViewId,
    page: PipelineId,
}

fn window() -> Window {
    several_processes();
    PipelineNamespace::install(PipelineNamespaceId(77));
    let record = ProcessRecord::quiet("window");
    record.set_own_namespace(PipelineNamespaceId(77));
    let webview = WebViewId::new(PainterId::from(IdNamespace(3)));
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(77),
        index: Index::new(1).expect("an index"),
    };
    let url = ServoUrl::parse("http://www.own.example/").expect("an address");
    record.hold_url(&url);
    record.hold_pipeline(page, webview, &url);
    let (to_window, queue) = unbounded();
    let admitted = admit_with(
        Arc::clone(&record),
        &ResourceThreads::new(channel().expect("a channel").0),
        &StorageThreads::new(
            channel().expect("a channel").0,
            channel().expect("a channel").0,
            channel().expect("a channel").0,
            channel().expect("a channel").0,
        ),
        to_window.clone(),
        Box::new(NoWaker),
    );
    Window {
        record,
        to_window,
        queue,
        process: admitted.script_to_embedder_sender,
        webview,
        page,
    }
}

/// Send `MESSAGES` status texts of 1 MiB, each starting with its number, and count those that
/// have left.
fn flood_the_window(
    process: ScriptToEmbedderChan,
    webview: WebViewId,
) -> (Arc<AtomicUsize>, thread::JoinHandle<()>) {
    let sent = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&sent);
    let sender = thread::spawn(move || {
        for number in 0..MESSAGES {
            let text = format!("{number:04}{}", "x".repeat(EACH));
            if process
                .send(EmbedderMsg::Status(webview, Some(text)))
                .is_err()
            {
                break;
            }
            count.fetch_add(1, Ordering::SeqCst);
        }
    });
    (sent, sender)
}

/// The next message of the window, without the gates' markers, which are dropped as the window
/// drops them.
fn next(queue: &Receiver<EmbedderMsg>) -> EmbedderMsg {
    loop {
        match queue
            .recv_timeout(Duration::from_secs(30))
            .expect("the next message")
        {
            EmbedderMsg::TakenByTheWindow(..) => {},
            message => return message,
        }
    }
}

#[test]
fn what_one_process_says_to_a_window_that_is_behind_does_not_pile_up() {
    let window = window();
    let (sent, sender) = flood_the_window(window.process.clone(), window.webview);
    thread::sleep(Duration::from_secs(3));
    let ahead = sent.load(Ordering::SeqCst);
    assert!(
        ahead <= MOST_AHEAD_OF_THE_WINDOW,
        "{ahead} messages of 1 MiB left the sender while the window read nothing"
    );
    // Its messages and two markers.
    assert!(
        window.queue.len() <= MOST_AHEAD_OF_THE_WINDOW,
        "{} wait",
        window.queue.len()
    );
    for number in 0..MESSAGES {
        let EmbedderMsg::Status(_, Some(text)) = next(&window.queue) else {
            panic!("a status text");
        };
        assert_eq!(text[..4], format!("{number:04}"));
    }
    sender.join().expect("the sender");
    assert_eq!(window.record.refused(), 0);
}

#[test]
fn large_messages_of_several_processes_for_the_window_share_one_room() {
    const PROCESSES: usize = 4;
    const EACH_PROCESS: usize = 3;
    // Two of these fit in the room, a third does not.
    const TEXT: usize = UNTAKEN_BYTES_OF_ALL / 8 * 3;
    // Each in a thread of its own, which `window` gives its namespace.
    let windows: Vec<Window> = (0..PROCESSES)
        .map(|_| thread::spawn(window).join().expect("a window"))
        .collect();
    let senders: Vec<_> = windows
        .iter()
        .map(|window| {
            let process = window.process.clone();
            let webview = window.webview;
            thread::spawn(move || {
                for _ in 0..EACH_PROCESS {
                    process
                        .send(EmbedderMsg::Status(webview, Some("x".repeat(TEXT))))
                        .expect("the gate takes it");
                }
            })
        })
        .collect();
    thread::sleep(Duration::from_secs(3));
    let waiting: usize = windows
        .iter()
        .map(|window| std::iter::from_fn(|| window.queue.try_recv().ok()).collect::<Vec<_>>())
        .collect::<Vec<_>>()
        .iter()
        .map(|taken| {
            taken
                .iter()
                .filter(|message| matches!(message, EmbedderMsg::Status(..)))
                .count()
        })
        .sum();
    assert_eq!(waiting, 2, "large messages that waited for the window");
    // What was taken gave its room back, and every process gets on.
    let mut heard = waiting;
    let until = Instant::now() + Duration::from_secs(60);
    while heard < PROCESSES * EACH_PROCESS {
        for window in &windows {
            while let Ok(message) = window.queue.try_recv() {
                heard += usize::from(matches!(message, EmbedderMsg::Status(..)));
            }
        }
        assert!(Instant::now() < until, "{heard} heard");
        thread::sleep(Duration::from_millis(10));
    }
    for sender in senders {
        sender.join().expect("the sender");
    }
    // The room is given in the order in which it was asked for. Here and not in a test of its own:
    // there is one room for the whole test process.
    // A marker comes just behind its message, and holds room until it is taken.
    thread::sleep(Duration::from_secs(1));
    for window in &windows {
        while window.queue.try_recv().is_ok() {}
    }
    let say = |window: &Window, length: usize| {
        window
            .process
            .send(EmbedderMsg::Status(
                window.webview,
                Some("x".repeat(length)),
            ))
            .expect("the gate takes it");
        thread::sleep(Duration::from_secs(1));
    };
    // The whole queue is taken: the marker behind a message gives its room back.
    let said = |window: &Window| {
        std::iter::from_fn(|| window.queue.try_recv().ok())
            .filter(|message| matches!(message, EmbedderMsg::Status(..)))
            .count() >
            0
    };
    // The first is not taken, the second is larger than the room, the third would fit.
    say(&windows[0], TEXT);
    say(&windows[1], UNTAKEN_BYTES_OF_ALL + 1);
    say(&windows[2], TEXT);
    assert!(!said(&windows[2]), "it went past one that asked before it");
    assert!(said(&windows[0]));
    thread::sleep(Duration::from_secs(2));
    assert!(said(&windows[1]));
    thread::sleep(Duration::from_secs(2));
    assert!(said(&windows[2]));
}

#[test]
fn small_pictures_that_wait_for_the_window_are_few() {
    let window = window();
    let process = window.process.clone();
    let webview = window.webview;
    let cursor = CursorId::new();
    let url = ServoUrl::parse("http://www.own.example/c.png").expect("an address");
    let metadata = CursorMetadata {
        url: url.into_url(),
        hotspot: (0, 0),
    };
    let sender = thread::spawn(move || {
        for _ in 0..MESSAGES {
            let picture = Image::new(
                1,
                1,
                Arc::new(GenericSharedMemory::from_byte(1, 1)),
                0..1,
                PixelFormat::K8,
            );
            process
                .send(EmbedderMsg::RegisterCursor(
                    webview,
                    cursor,
                    picture,
                    metadata.clone(),
                ))
                .expect("the gate takes it");
        }
    });
    thread::sleep(Duration::from_secs(3));
    // Each holds a descriptor of the first process. The bound's worth and two markers.
    let most = UNTAKEN_BYTES_PER_GATE / REGION_WEIGHT_PER_GATE + 4;
    assert!(
        window.queue.len() <= most,
        "{} pictures wait for the window",
        window.queue.len()
    );
    for _ in 0..MESSAGES {
        assert!(matches!(
            next(&window.queue),
            EmbedderMsg::RegisterCursor(..)
        ));
    }
    sender.join().expect("the sender");
    assert_eq!(window.record.refused(), 0);
}

#[test]
fn a_document_that_is_announced_first_is_heard_before_what_its_page_says() {
    let window = window();
    window
        .to_window
        .send(EmbedderMsg::NotifyNewDocument(window.webview, window.page))
        .expect("the window's queue");
    window
        .process
        .send(EmbedderMsg::Status(window.webview, None))
        .expect("the gate takes it");
    assert!(matches!(
        next(&window.queue),
        EmbedderMsg::NotifyNewDocument(..)
    ));
    assert!(matches!(next(&window.queue), EmbedderMsg::Status(..)));
}

#[test]
fn a_gate_that_waits_for_the_window_goes_on_when_the_windows_queue_is_dropped() {
    let window = window();
    let (sent, sender) = flood_the_window(window.process.clone(), window.webview);
    thread::sleep(Duration::from_secs(1));
    assert!(sent.load(Ordering::SeqCst) <= MOST_AHEAD_OF_THE_WINDOW);
    drop(window.queue);
    let until = Instant::now() + Duration::from_secs(60);
    while !sender.is_finished() {
        assert!(Instant::now() < until, "the gate still waits");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(sent.load(Ordering::SeqCst), MESSAGES);
}

#[test]
fn what_a_service_worker_manager_says_does_not_pile_up() {
    const SAID: usize = 4096;
    several_processes();
    PipelineNamespace::install(PipelineNamespaceId(78));
    let record = ProcessRecord::quiet("manager");
    let origin = ServoUrl::parse("https://www.own.example/")
        .expect("an address")
        .origin();
    let (target, waiting) = service_worker_manager_channel(true).expect("a channel");
    let gate = admit_service_worker_manager(&record, &origin, target);
    let registration_id = ServiceWorkerRegistrationId::new();
    let sender = thread::spawn(move || {
        for _ in 0..SAID {
            gate.send(ServiceWorkerManagerMsg::UpdateFound {
                registration_id,
                origin: origin.clone(),
            })
            .expect("the gate takes it");
        }
    });
    thread::sleep(Duration::from_secs(3));
    assert!(!waiting.is_empty(), "nothing arrived");
    assert!(
        waiting.len() <= WAITING_FOR_THE_CONSTELLATION,
        "{} messages wait for the constellation",
        waiting.len()
    );
    for _ in 0..SAID {
        waiting
            .recv_timeout(Duration::from_secs(30))
            .expect("the next message")
            .expect("a message that reads");
    }
    sender.join().expect("the sender");
    assert_eq!(record.refused(), 0);
}

#[test]
fn a_manager_channel_that_cannot_be_read_is_not_made() {
    several_processes();
    refuse_reader_threads(true);
    let refused = service_worker_manager_channel(true);
    refuse_reader_threads(false);
    assert!(
        refused.is_none(),
        "a channel that nothing reads was handed out"
    );
    assert!(service_worker_manager_channel(true).is_some());
}

/// Requests of the first process to a storage thread, whose answers nothing reads until the end:
/// the thread waits in one of them and so is behind.
const STALLS: usize = 2048;
const MESSAGES_FOR_STORAGE: usize = 64;

/// The storage threads of a browser, and what a process that holds the site of `url` is given of
/// them.
fn storage_of_a_process(url: &ServoUrl) -> (Arc<ProcessRecord>, StorageThreads, StorageThreads) {
    several_processes();
    let record = ProcessRecord::quiet("storage");
    record.hold_url(url);
    record.grant_bottle(1);
    // The private threads, which keep everything in memory and so need the directory no longer.
    let directory = DataDirectory::temporary_with_fallback(None);
    let (threads, _public) = new_storage_threads(profile::mem::Profiler::create(), &directory);
    let admitted = admit_storage_threads(&record, &threads);
    (record, threads, admitted)
}

/// Large messages stay with the sender while the thread is behind, and all are answered after.
fn flood_storage<T, A>(
    record: &ProcessRecord,
    stalled: GenericReceiver<T>,
    send: impl Fn() -> bool + Send + 'static,
    answers: GenericReceiver<A>,
) where
    T: for<'de> serde::Deserialize<'de> + serde::Serialize,
    A: for<'de> serde::Deserialize<'de> + serde::Serialize,
{
    let sent = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&sent);
    let sender = thread::spawn(move || {
        for _ in 0..MESSAGES_FOR_STORAGE {
            if !send() {
                break;
            }
            count.fetch_add(1, Ordering::SeqCst);
        }
    });
    // Until no more leaves the sender. A fixed time would say little: a message of many small
    // parts is read so slowly in a test build that few get through even without a limit.
    let mut ahead = 0;
    loop {
        thread::sleep(Duration::from_secs(3));
        let now = sent.load(Ordering::SeqCst);
        if now == ahead {
            break;
        }
        ahead = now;
    }
    assert!(
        ahead <= MOST_AHEAD,
        "{ahead} messages of 1 MiB left the sender while the storage thread was behind"
    );
    for _ in 0..STALLS {
        stalled
            .try_recv_timeout(Duration::from_secs(30))
            .ok()
            .expect("an answer to the first process");
    }
    for _ in 0..MESSAGES_FOR_STORAGE {
        answers
            .try_recv_timeout(Duration::from_secs(30))
            .ok()
            .expect("an answer to the process");
    }
    sender.join().expect("the sender");
    assert_eq!(record.refused(), 0);
}

#[test]
fn what_one_process_sends_to_client_storage_does_not_pile_up() {
    let url = ServoUrl::parse("https://www.own.example/").expect("an address");
    let (record, threads, admitted) = storage_of_a_process(&url);
    let (stall, stalled) = channel().expect("a channel");
    thread::spawn(move || {
        for _ in 0..STALLS {
            GenericSend::send(
                &threads,
                ClientStorageThreadMessage::DatabaseOrigins {
                    sender: stall.clone(),
                },
            )
            .expect("the control channel takes it");
        }
    });
    thread::sleep(Duration::from_secs(1));
    let (reply, answers) = channel().expect("a channel");
    // A large origin of the site that the process holds: a page's process sends no other
    // message of client storage that has a size of its own.
    let large =
        ServoUrl::parse(&format!("https://{}.own.example/", "x".repeat(EACH))).expect("an address");
    let storage_key = StorageKey::new(large.origin()).expect("a storage key");
    let send = move || {
        GenericSend::send(
            &admitted,
            ClientStorageThreadMessage::ObtainBottleMap {
                storage_type: StorageType::Local,
                webview: None,
                storage_key: storage_key.clone(),
                storage_identifier: StorageIdentifier::LocalStorage,
                sender: reply.clone(),
            },
        )
        .is_ok()
    };
    flood_storage(&record, stalled, send, answers);
}

#[test]
fn what_one_process_sends_to_cache_storage_does_not_pile_up() {
    let url = ServoUrl::parse("https://www.own.example/").expect("an address");
    let (record, threads, admitted) = storage_of_a_process(&url);
    let (stall, stalled) = GenericCallback::new_blocking().expect("a callback");
    let storage_key = StorageKey::new(url.origin()).expect("a storage key");
    let key = storage_key.clone();
    thread::spawn(move || {
        for _ in 0..STALLS {
            GenericSend::send(
                &threads,
                CacheStorageThreadMessage::CacheNames {
                    storage_key: key.clone(),
                    callback: stall.clone(),
                },
            )
            .expect("the control channel takes it");
        }
    });
    thread::sleep(Duration::from_secs(1));
    let (reply, answers) = GenericCallback::new_blocking().expect("a callback");
    let proxy = StorageProxyMap {
        bottle_id: 1,
        handle: admitted.client_storage_handle(),
    };
    // 1 MiB on the wire: each unit takes one byte.
    let cache_name: Arc<[u16]> = vec![u16::from(b'x'); EACH].into();
    let send = move || {
        GenericSend::send(
            &admitted,
            CacheStorageThreadMessage::HasCache {
                cache_name: cache_name.clone(),
                callback: reply.clone(),
                proxy: proxy.clone(),
                storage_key: storage_key.clone(),
            },
        )
        .is_ok()
    };
    flood_storage(&record, stalled, send, answers);
}

#[test]
fn storage_threads_whose_channel_for_processes_cannot_be_read_are_not_started() {
    several_processes();
    refuse_reader_threads(true);
    let refused = new_private_storage_threads(profile::mem::Profiler::create(), 1);
    refuse_reader_threads(false);
    assert!(
        refused.is_none(),
        "threads that no gate can reach were started"
    );
    assert!(new_private_storage_threads(profile::mem::Profiler::create(), 2).is_some());
}

#[test]
fn the_queue_behind_the_namespace_gates_has_an_end() {
    let (queue, _unread) = queue_for_processes::<()>();
    assert_eq!(queue.capacity(), Some(WAITING_FOR_THE_CONSTELLATION));
}

fn log_line(webview: WebViewId) -> EmbedderMsg {
    EmbedderMsg::ShowConsoleApiMessage(Some(webview), ConsoleLogLevel::Log, "x".repeat(100))
}

#[test]
fn a_page_that_logs_much_is_not_held_to_a_few_lines_a_round_of_the_window() {
    const LINES: usize = 10_000;
    let window = window();
    let process = window.process.clone();
    let webview = window.webview;
    let began = Instant::now();
    let sender = thread::spawn(move || {
        for _ in 0..LINES {
            process.send(log_line(webview)).expect("the gate takes it");
        }
    });
    let mut heard = 0;
    while heard < LINES {
        // A round of a window that paints: all that waits, then the next frame.
        while let Ok(message) = window.queue.try_recv() {
            if matches!(message, EmbedderMsg::ShowConsoleApiMessage(..)) {
                heard += 1;
            }
        }
        thread::sleep(Duration::from_millis(16));
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "{heard} of {LINES} lines in 5 s"
        );
    }
    sender.join().expect("the sender");
    assert_eq!(window.record.refused(), 0);
}

/// Fill the gate of a window that reads nothing with `message`, so that some stay in the
/// channel; take the page away with `go`; read everything 11 s later.
fn read_late(message: fn(WebViewId) -> EmbedderMsg, go: fn(&ProcessRecord, PipelineId)) {
    const SENT: usize = UNTAKEN_PER_GATE + 88;
    let window = window();
    // The 11 s below and 30 s to read in, counted from before the first send.
    let until = Instant::now() + Duration::from_secs(12 + 30);
    let process = window.process.clone();
    let webview = window.webview;
    // Not on this thread: a send that finds the channel full sleeps until most of it has been
    // read, and the gate reads on only as this thread reads the window.
    let sender = thread::spawn(move || {
        for _ in 0..SENT {
            process
                .send(message(webview))
                .expect("the channel takes it");
        }
    });
    thread::sleep(Duration::from_secs(1));
    go(&window.record, window.page);
    thread::sleep(Duration::from_secs(11));
    let mut heard = 0;
    while heard + window.record.refused() < SENT {
        match window.queue.recv_timeout(Duration::from_millis(100)) {
            Ok(EmbedderMsg::TakenByTheWindow(..)) | Err(_) => {},
            Ok(_) => heard += 1,
        }
        assert!(Instant::now() < until, "{heard} heard");
    }
    sender.join().expect("the sender");
    assert!(window.record.refused() > 0, "nothing was judged late");
    assert_eq!(window.record.counted_refusals(), 0);
}

#[test]
fn what_waited_for_the_window_is_not_counted_against_a_page_that_has_closed() {
    read_late(log_line, |record, page| record.release_pipeline(page));
}

#[test]
fn what_waited_for_the_window_is_not_counted_against_a_page_that_was_left() {
    read_late(
        |webview| EmbedderMsg::SetCursor(webview, Cursor::Named(NamedCursor::Pointer)),
        |record, page| record.leave_tab(page),
    );
}
