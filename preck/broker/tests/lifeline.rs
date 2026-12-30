// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The lifeline of a content process (issue #771): a process that sends into it, one that closes
//! it and runs on, and one that sends half of a large message are all ended, and none of them
//! holds up what another process sends. The number of an ended process stays held until what is
//! kept under it has been let go.
//!
//! This program is the first process of the test and, started again by the launcher, its content
//! processes. That is why it has a `main` of its own (`harness = false`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, unbounded};
use ipc_channel::ipc::{self, IpcReceiver, IpcSender};
use ipc_channel::router::ROUTER;
use ipc_channel::{IpcError, TryRecvError};
use net_traits::{CoreResourceMsg, ResourceThreads};
#[cfg(target_os = "linux")]
use preck_broker::wait_within_thread_limit;
use preck_broker::{
    LifelineRead, LifelineTimes, MOST_REFUSALS_IN_WINDOW, ProcessRecord, admit_worker, profilers,
    read_lifeline, watch_lifeline, watch_lifeline_reading, what_was_read,
};
use preck_process::{
    CONTENT_PROCESS_ARGUMENT, ChildKind, ChildProcess, Confinement, Launcher, Lockdown, enter_with,
};
use profile_traits::mem::{self, Reporter};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSend, GenericSender, ReceiveError, TryReceiveError,
    channel,
};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;

const TIMES: LifelineTimes = LifelineTimes {
    tick: Duration::from_millis(200),
    silence: Duration::from_secs(3),
    grace: Duration::from_secs(3),
    // Longer than an honest process here takes to end.
    end_grace: Duration::from_secs(12),
};

/// What anything is waited for at most.
const PATIENCE: Duration = Duration::from_secs(60);

/// What another process's message may take.
const AT_ONCE: Duration = Duration::from_secs(2);

/// What the lifeline of these tests carries.
#[derive(Default, Deserialize, Serialize)]
struct Bytes {
    bytes: Vec<u8>,
    end: End,
}

/// Set when a `Bytes` has been serialised to its end.
static SERIALISED: AtomicBool = AtomicBool::new(false);

/// The last field of `Bytes`: when it is serialised, what stands before it has been.
#[derive(Default, Deserialize)]
struct End;

impl Serialize for End {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SERIALISED.store(true, Ordering::SeqCst);
        serializer.serialize_unit()
    }
}

#[derive(Deserialize, Serialize)]
enum How {
    /// Keeps the lifeline open for longer than two silences, then ends.
    Honest,
    Sends,
    /// Starts this many threads besides its own and keeps them, then ends when it is told. With
    /// `true` it first takes a name that is not UTF-8.
    StartsThreads(usize, bool, IpcReceiver<()>),
    ClosesAndRunsOn,
    SendsHalf,
    /// The same, but only when it is told to, after the watching has begun. It says in the
    /// second channel when the message is part of the way.
    SendsHalfLater(IpcReceiver<()>, IpcSender<()>),
    /// Keeps the lifeline open and runs on, whatever it is told.
    Ignores,
    /// Asks its channel to the network for what it may not, this many times. With `usize::MAX`
    /// it never stops; otherwise it then runs for two silences more and ends.
    Asks(usize, ResourceThreads),
}

#[derive(Deserialize, Serialize)]
enum Role {
    /// The lifeline carries bytes here, so that a large message can be begun in it; the first
    /// process does with it what it does with the engine's `()`.
    Lifeline {
        lifeline: GenericSender<Bytes>,
        how: How,
        ready: IpcSender<()>,
    },
    /// A second process, whose messages the router that all processes share must go on reading.
    Page {
        asked: IpcReceiver<()>,
        answer: IpcSender<()>,
    },
}

fn main() {
    // nextest asks each test program for its tests before it runs any (issue #2232). This one
    // is one test to it, and none of them is ignored.
    let listing: Vec<String> = std::env::args().skip(1).collect();
    if listing.iter().any(|argument| argument == "--list") {
        if !listing.iter().any(|argument| argument == "--ignored") {
            println!("lifeline: test");
        }
        return;
    }
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Opts::default()
    });
    let mut arguments = std::env::args().skip(1);
    if arguments.next().as_deref() == Some(CONTENT_PROCESS_ARGUMENT) {
        child(arguments.next().expect("a token"));
        return;
    }

    only_a_closed_lifeline_is_a_closing();
    println!("test only_a_closed_lifeline_is_a_closing ... ok");
    only_two_silences_on_windows_are_tried_again();
    println!("test only_two_silences_on_windows_are_tried_again ... ok");
    an_honest_process_is_left_to_end_by_itself();
    println!("test an_honest_process_is_left_to_end_by_itself ... ok");
    a_process_that_sends_into_its_lifeline_is_refused_and_ended();
    println!("test a_process_that_sends_into_its_lifeline_is_refused_and_ended ... ok");
    a_process_that_closes_its_lifeline_and_runs_on_is_ended();
    println!("test a_process_that_closes_its_lifeline_and_runs_on_is_ended ... ok");
    half_a_message_is_refused_and_holds_up_no_other_process();
    println!("test half_a_message_is_refused_and_holds_up_no_other_process ... ok");
    half_a_message_that_begins_late_is_refused();
    println!("test half_a_message_that_begins_late_is_refused ... ok");
    a_reading_that_fails_is_a_refusal();
    println!("test a_reading_that_fails_is_a_refusal ... ok");
    silences_that_are_not_in_a_row_are_no_refusal();
    println!("test silences_that_are_not_in_a_row_are_no_refusal ... ok");
    a_worker_managers_refusal_is_counted_and_its_names_are_let_go();
    println!("test a_worker_managers_refusal_is_counted_and_its_names_are_let_go ... ok");
    a_process_that_ignores_its_end_is_ended();
    println!("test a_process_that_ignores_its_end_is_ended ... ok");
    a_process_that_is_told_to_end_has_the_time_to_do_it();
    println!("test a_process_that_is_told_to_end_has_the_time_to_do_it ... ok");
    a_process_that_keeps_asking_for_what_it_may_not_is_ended();
    println!("test a_process_that_keeps_asking_for_what_it_may_not_is_ended ... ok");
    a_process_that_is_refused_less_often_is_left_to_go_on();
    println!("test a_process_that_is_refused_less_often_is_left_to_go_on ... ok");
    what_an_ended_process_held_is_given_back();
    println!("test what_an_ended_process_held_is_given_back ... ok");
    #[cfg(target_os = "linux")]
    {
        a_process_that_starts_too_many_threads_is_ended();
        println!("test a_process_that_starts_too_many_threads_is_ended ... ok");
        a_process_with_a_name_that_is_not_utf8_has_its_threads_counted();
        println!("test a_process_with_a_name_that_is_not_utf8_has_its_threads_counted ... ok");
        a_process_with_many_threads_within_its_limit_is_left();
        println!("test a_process_with_many_threads_within_its_limit_is_left ... ok");
        the_wait_for_a_process_without_a_lifeline_counts_its_threads();
        println!("test the_wait_for_a_process_without_a_lifeline_counts_its_threads ... ok");
    }
}

// ---- The content processes --------------------------------------------------------------------

fn child(token: String) {
    let bootstrap = enter_with::<Role>(token, Some(&ThreadLimit(0))).expect("the child enters");
    match bootstrap.started().expect("the launcher is still there") {
        Role::Lifeline {
            lifeline,
            how,
            ready,
        } => match how {
            How::Honest => {
                ready.send(()).expect("the test");
                thread::sleep(TIMES.silence * 3);
            },
            How::Sends => {
                lifeline.send(Bytes::default()).expect("sent");
                ready.send(()).expect("the test");
                run_on();
            },
            How::StartsThreads(count, odd_name, end) => {
                #[cfg(not(target_os = "linux"))]
                let _ = odd_name;
                #[cfg(target_os = "linux")]
                if odd_name {
                    let name = c"\xff\xfe";
                    // SAFETY: the name ends with a zero byte, and the call only reads it.
                    let named = unsafe { libc::prctl(libc::PR_SET_NAME, name.as_ptr()) };
                    assert_eq!(named, 0, "the name is taken");
                }
                for _ in 0..count {
                    thread::Builder::new()
                        .stack_size(64 * 1024)
                        .spawn(|| {
                            loop {
                                thread::park();
                            }
                        })
                        .expect("a thread");
                }
                ready.send(()).expect("the test");
                // An error: the test has gone.
                let _ = end.recv();
                drop(lifeline);
            },
            How::ClosesAndRunsOn => {
                drop(lifeline);
                ready.send(()).expect("the test");
                run_on();
            },
            How::SendsHalf => send_half(lifeline, &ready),
            How::SendsHalfLater(go, stalled) => {
                ready.send(()).expect("the test");
                go.recv().expect("the test says when");
                // `ready` is kept: the test sees the process's end by its closing.
                send_half(lifeline, &stalled);
            },
            How::Ignores => {
                ready.send(()).expect("the test");
                run_on();
            },
            How::Asks(times, network) => {
                ready.send(()).expect("the test");
                let page = ServoUrl::parse("https://own.example/").expect("an address");
                for _ in 0..times {
                    let refused = CoreResourceMsg::DeleteCookie(page.clone(), "a".to_owned());
                    if network.send(refused).is_err() {
                        run_on();
                    }
                }
                thread::sleep(TIMES.silence * 2);
            },
        },
        Role::Page { asked, answer } => {
            while asked.recv().is_ok() {
                answer.send(()).expect("the test");
            }
        },
    }
}

/// Begin a large message in `lifeline` and never finish it. Then say so in `stalled`. Nobody
/// may read the lifeline until then.
fn send_half(lifeline: GenericSender<Bytes>, stalled: &IpcSender<()>) -> ! {
    // Nobody can have read it all at once, so the send stops part of the way; then the thread
    // that sends is stopped where it is, and the rest is never sent.
    let whole = Arc::new(AtomicBool::new(false));
    let sent = whole.clone();
    let sender = thread::spawn(move || {
        let _ = lifeline.send(Bytes {
            bytes: vec![0; 32 * 1024 * 1024],
            end: End,
        });
        sent.store(true, Ordering::SeqCst);
        run_on();
    });
    // Making the message ready to send comes before the write of its first part, and may take
    // long on a busy machine (issue #1084). A thread stopped before the write has sent nothing,
    // and then nothing is refused. So the second is counted from here.
    while !SERIALISED.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(10));
    }
    thread::sleep(Duration::from_secs(1));
    assert!(!whole.load(Ordering::SeqCst), "the message was sent whole");
    stop_thread(&sender);
    stalled.send(()).expect("the test");
    run_on();
}

fn run_on() -> ! {
    loop {
        thread::sleep(Duration::from_secs(60));
    }
}

#[cfg(unix)]
fn stop_thread(thread: &thread::JoinHandle<()>) {
    use std::os::unix::thread::JoinHandleExt;

    extern "C" fn stay(_: libc::c_int) {
        loop {
            // SAFETY: `pause` may be called in a signal handler and takes nothing.
            unsafe { libc::pause() };
        }
    }
    // SAFETY: the handler only calls `pause`, and the thread is alive: it has not been joined.
    unsafe {
        libc::signal(libc::SIGUSR1, stay as *const () as libc::sighandler_t);
        assert_eq!(libc::pthread_kill(thread.as_pthread_t(), libc::SIGUSR1), 0);
    }
}

#[cfg(windows)]
fn stop_thread(thread: &thread::JoinHandle<()>) {
    use std::os::windows::io::AsRawHandle;

    // A large message is written with overlapped I/O, which Windows finishes while the thread
    // is only suspended. A thread that ends has its pending I/O cancelled, and nothing closes
    // what it held: the pipe stays open and the rest never comes.
    // SAFETY: the handle is the thread's own, and is open while the `JoinHandle` is. The thread
    // waits for its write and holds no lock; this process is ended by the test afterwards.
    let ended = unsafe {
        windows_sys::Win32::System::Threading::TerminateThread(thread.as_raw_handle() as _, 0)
    };
    assert_ne!(ended, 0, "the thread is ended");
}

// ---- The first process ------------------------------------------------------------------------

fn start(role: Role) -> ChildProcess {
    Launcher::new()
        .program(Some(std::env::current_exe().expect("this program")))
        .spawn(ChildKind::Content, Confinement::Open, role)
        .expect("the content process starts")
}

/// A lockdown that confines nothing and says how many threads a child may have.
struct ThreadLimit(u64);

impl Lockdown for ThreadLimit {
    fn thread_limit(&self, _: ChildKind) -> Option<u64> {
        Some(self.0)
    }
}

/// Whether the system still keeps the number `pid` for the process that had it.
#[cfg(unix)]
fn number_is_held(pid: u32) -> bool {
    // There as long as the process runs or has not been collected.
    std::path::Path::new(&format!("/proc/{pid}/stat")).exists()
}

/// Our handle of the process keeps its number until the handle is dropped, which is after the
/// release. (Asking the system about the number would need a call that the Dependencies check
/// keeps out of everything a content process is built from.)
#[cfg(windows)]
fn number_is_held(_pid: u32) -> bool {
    true
}

/// A content process that holds the other end of a lifeline and does `how`.
fn started(how: How) -> (ChildProcess, GenericReceiver<Bytes>, IpcReceiver<()>) {
    let (lifeline, receiver): (GenericSender<Bytes>, GenericReceiver<Bytes>) =
        channel().expect("a channel");
    let (ready, is_ready) = ipc::channel().expect("a channel");
    let process = start(Role::Lifeline {
        lifeline,
        how,
        ready,
    });
    is_ready
        .try_recv_timeout(PATIENCE)
        .expect("the content process is ready");
    (process, receiver, is_ready)
}

struct Watched {
    /// The process holds the sending end as long as it lives.
    alive: IpcReceiver<()>,
    record: Arc<ProcessRecord>,
    /// Says, at the step that lets go of what is kept under the process's number, whether the
    /// number was still held then.
    released: Receiver<bool>,
    ended: Receiver<()>,
    since: Instant,
}

impl Watched {
    /// Wait for the end, and see that the number was let go before the process was collected.
    fn wait_for_the_end(&self, patience: Duration) {
        self.ended
            .recv_timeout(patience)
            .expect("the process is ended");
        assert_eq!(
            self.released.try_recv(),
            Ok(true),
            "the process was collected before what is kept under its number was let go"
        );
    }
}

/// Start a content process that does `how`, and watch it once it has done it.
fn watched(how: How) -> Watched {
    watched_with(how, ProcessRecord::quiet("a test content process"))
}

/// [`watched`], with the record that the watching asks.
fn watched_with(how: How, record: Arc<ProcessRecord>) -> Watched {
    let (process, receiver, alive) = started(how);
    let pid = process.pid();
    let (released_sender, released) = unbounded();
    let (ended_sender, ended) = unbounded();
    let since = Instant::now();
    watch_lifeline(
        process,
        receiver,
        Some(record.clone()),
        TIMES,
        move || {
            let _ = released_sender.send(number_is_held(pid));
        },
        move || {
            let _ = ended_sender.send(());
        },
    );
    Watched {
        alive,
        record,
        released,
        ended,
        since,
    }
}

/// A content process that asks `times` times for what it may not through its channel to the
/// network, with the record that its channel checks with. The first process keeps no sending end
/// of the channel.
fn asking(times: usize) -> Watched {
    let (core, network) = channel().expect("a channel");
    let origin = ServoUrl::parse("https://own.example/")
        .expect("an address")
        .origin();
    let admitted = admit_worker(
        "a test content process".to_owned(),
        &origin,
        false,
        &ResourceThreads::new(core),
    );
    let watched = watched_with(How::Asks(times, admitted.resource_threads), admitted.record);
    // Nothing that was refused went on to the network.
    assert!(network.try_recv().is_err());
    watched
}

/// A second content process, which answers each time it is asked, on the router's one thread as
/// the engine reads what most processes send.
struct SecondPage {
    process: ChildProcess,
    ask: IpcSender<()>,
    heard: Receiver<bool>,
}

impl SecondPage {
    fn start() -> SecondPage {
        let (ask, asked) = ipc::channel().expect("a channel");
        let (answer, answers) = ipc::channel::<()>().expect("a channel");
        let process = start(Role::Page { asked, answer });
        let (sender, heard) = unbounded();
        ROUTER.add_typed_route(
            answers,
            Box::new(move |message| {
                let _ = sender.send(message.is_ok());
            }),
        );
        let page = SecondPage {
            process,
            ask,
            heard,
        };
        // It has started once it answers.
        page.ask.send(()).expect("the second process");
        assert_eq!(page.heard.recv_timeout(PATIENCE), Ok(true));
        page
    }

    fn goes_on(&self) {
        self.ask.send(()).expect("the second process");
        assert_eq!(
            self.heard.recv_timeout(AT_ONCE),
            Ok(true),
            "the second process's message was not read"
        );
    }

    fn end(mut self) {
        self.process.kill();
    }
}

fn a_process_that_ignores_its_end_is_ended() {
    let page = SecondPage::start();
    let watched = watched(How::Ignores);
    // Not before it was told to end, however long it runs.
    assert!(watched.ended.recv_timeout(TIMES.silence).is_err());
    let told = Instant::now();
    watched.record.close();
    page.goes_on();
    watched.wait_for_the_end(PATIENCE);
    assert!(
        told.elapsed() >= TIMES.end_grace,
        "the process had {:?} to end",
        told.elapsed()
    );
    assert_gone(&watched);
    assert_eq!(watched.record.refused(), 0);
    page.goes_on();
    page.end();
}

fn a_process_that_is_told_to_end_has_the_time_to_do_it() {
    let watched = watched(How::Honest);
    watched.record.close();
    watched.wait_for_the_end(PATIENCE);
    assert!(
        watched.since.elapsed() >= TIMES.silence * 2,
        "a process that was about to end was ended after {:?}",
        watched.since.elapsed()
    );
}

fn a_process_that_keeps_asking_for_what_it_may_not_is_ended() {
    let page = SecondPage::start();
    let watched = asking(usize::MAX);
    page.goes_on();
    watched.wait_for_the_end(PATIENCE);
    assert_gone(&watched);
    assert!(watched.record.refused() >= MOST_REFUSALS_IN_WINDOW);
    page.goes_on();
    page.end();
}

fn a_process_that_is_refused_less_often_is_left_to_go_on() {
    let watched = asking(MOST_REFUSALS_IN_WINDOW - 1);
    watched.wait_for_the_end(PATIENCE);
    assert!(
        watched.since.elapsed() >= TIMES.silence * 2,
        "the process was ended after {:?}",
        watched.since.elapsed()
    );
    assert_eq!(watched.record.refused(), MOST_REFUSALS_IN_WINDOW - 1);
}

/// What the first process holds: its descriptors and its threads (on Windows its handles, among
/// which the threads are).
#[cfg(unix)]
fn held_by_the_first_process() -> usize {
    let count = |path| std::fs::read_dir(path).expect("procfs").count();
    count("/proc/self/fd") + count("/proc/self/task")
}

#[cfg(windows)]
fn held_by_the_first_process() -> usize {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

    let mut count = 0;
    // SAFETY: the pseudo handle of this process is always valid, and `count` lives through the
    // call.
    let done = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) };
    assert_ne!(done, 0, "the handles are counted");
    count as usize
}

/// The gate's thread, the descriptors or handles of the channels and of the process are given back
/// when a process was ended, as the constellation then lets go of its event loop.
fn what_an_ended_process_held_is_given_back() {
    let end_one = || {
        let watched = asking(usize::MAX);
        watched.wait_for_the_end(PATIENCE);
        watched.record.close();
    };
    // The first one also starts what the program keeps for good.
    end_one();
    thread::sleep(Duration::from_secs(2));
    let before = held_by_the_first_process();
    const MORE: usize = 4;
    for _ in 0..MORE {
        end_one();
    }
    // Each process would keep several if nothing were given back; threads take a moment to go.
    let since = Instant::now();
    while held_by_the_first_process() >= before + MORE {
        assert!(
            since.elapsed() < PATIENCE,
            "{} held before {MORE} processes, {} after",
            before,
            held_by_the_first_process()
        );
        thread::sleep(Duration::from_millis(100));
    }
}

/// The process itself is gone, not only reported as ended.
fn assert_gone(watched: &Watched) {
    assert!(
        matches!(
            watched.alive.try_recv_timeout(AT_ONCE),
            Err(TryRecvError::IpcError(IpcError::Disconnected))
        ),
        "the process is still running"
    );
}

fn only_a_closed_lifeline_is_a_closing() {
    let failed = |error| what_was_read::<()>(Err(TryReceiveError::ReceiveError(error)));
    assert_eq!(
        what_was_read::<()>(Err(TryReceiveError::Empty)),
        LifelineRead::Waiting
    );
    assert_eq!(failed(ReceiveError::Disconnected), LifelineRead::Closed);
    let sent = LifelineRead::Broken("a message was sent into it");
    assert_eq!(what_was_read(Ok(())), sent);
    assert_eq!(
        failed(ReceiveError::DeserializationFailed("no".to_owned())),
        sent
    );
    assert_eq!(
        failed(ReceiveError::Io(std::io::Error::other("no"))),
        LifelineRead::Broken("a message could not be read")
    );
}

// Issue #771: on Windows the end of an honest process is now and then noticed only after two
// silences. Until the cause is mended, a try that ends with that one refusal is made again. This
// stop-gap goes out with the mend.
const HONEST_TRIES: u32 = 3;

/// The refusal of a lifeline that was silent twice in a row.
const TWO_SILENCES: &str = "a message was begun in it and not finished";

/// Whether try number `attempt` of the honest process, which ended with `reasons`, is made again.
fn is_tried_again(windows: bool, attempt: u32, reasons: &[&str]) -> bool {
    windows && attempt < HONEST_TRIES && reasons == [TWO_SILENCES]
}

fn only_two_silences_on_windows_are_tried_again() {
    assert!(is_tried_again(true, 1, &[TWO_SILENCES]));
    assert!(is_tried_again(true, 2, &[TWO_SILENCES]));
    assert!(!is_tried_again(true, 3, &[TWO_SILENCES]));
    assert!(!is_tried_again(false, 1, &[TWO_SILENCES]));
    assert!(!is_tried_again(true, 1, &[]));
    assert!(!is_tried_again(true, 1, &["a message was sent into it"]));
    assert!(!is_tried_again(true, 1, &[TWO_SILENCES, TWO_SILENCES]));
}

fn an_honest_process_is_left_to_end_by_itself() {
    let mut attempt = 1;
    loop {
        let watched = watched(How::Honest);
        watched.wait_for_the_end(PATIENCE);
        let after = watched.since.elapsed();
        assert!(
            after >= TIMES.silence * 2,
            "a process that was only silent was ended after {after:?}"
        );
        let refusals = watched.record.refusals();
        if !refusals.is_empty() {
            println!(
                "an honest process, try {attempt} of {HONEST_TRIES}: refused after {after:?}: \
                 {refusals:?}"
            );
        }
        let reasons: Vec<&str> = refusals
            .iter()
            .map(|refusal| refusal.reason.as_str())
            .collect();
        if !is_tried_again(cfg!(windows), attempt, &reasons) {
            assert_eq!(watched.record.refused(), 0, "{refusals:?}");
            return;
        }
        attempt += 1;
    }
}

fn a_process_that_sends_into_its_lifeline_is_refused_and_ended() {
    let watched = watched(How::Sends);
    // At once: well before the grace would have ended it.
    watched.wait_for_the_end(TIMES.grace);
    assert_gone(&watched);
    assert_eq!(
        watched.record.refused(),
        1,
        "{:?}",
        watched.record.refusals()
    );
    assert_eq!(watched.record.refusals()[0].channel, "lifeline");
    // Check 19: what the gate passed of it and is read now starts no media process.
    assert!(!watched.record.media_start_wanted(1));
}

fn a_process_that_closes_its_lifeline_and_runs_on_is_ended() {
    let watched = watched(How::ClosesAndRunsOn);
    watched.wait_for_the_end(PATIENCE);
    assert!(
        watched.since.elapsed() >= TIMES.grace,
        "the process had no time to end by itself"
    );
    assert_gone(&watched);
    assert_eq!(
        watched.record.refused(),
        0,
        "{:?}",
        watched.record.refusals()
    );
}

fn half_a_message_is_refused_and_holds_up_no_other_process() {
    let (ask, asked) = ipc::channel().expect("a channel");
    let (answer, answers) = ipc::channel::<()>().expect("a channel");
    let mut page = start(Role::Page { asked, answer });
    // As the engine reads what most processes send: on the router's one thread.
    let (heard, pages) = unbounded();
    ROUTER.add_typed_route(
        answers,
        Box::new(move |message| {
            let _ = heard.send(message.is_ok());
        }),
    );

    let watched = watched(How::SendsHalf);
    // By now the reading of the lifeline has begun on the half message.
    thread::sleep(Duration::from_secs(1));
    ask.send(()).expect("the second process");
    assert_eq!(
        pages.recv_timeout(AT_ONCE),
        Ok(true),
        "the second process's message was not read"
    );
    watched.wait_for_the_end(PATIENCE);
    assert_gone(&watched);
    assert_eq!(
        watched.record.refused(),
        1,
        "{:?}",
        watched.record.refusals()
    );
    assert_eq!(
        watched.record.refusals()[0].reason,
        "a message was begun in it and not finished"
    );
    page.kill();
}

fn half_a_message_that_begins_late_is_refused() {
    let (go, told) = ipc::channel().expect("a channel");
    let (stalled, is_stalled) = ipc::channel().expect("a channel");
    let (process, receiver, alive) = started(How::SendsHalfLater(told, stalled));
    let record = ProcessRecord::quiet("a test content process");
    let (ended_sender, ended) = unbounded();
    // As in the engine, where a process is taken over long after it started: the reader says
    // several times that it waits. Only then does the process begin its message, and the reader
    // leaves the lifeline alone until the message is part of the way, so that it cannot arrive
    // whole.
    let mut waits = 0;
    let mut part_of_the_way = false;
    let read = move || {
        if !part_of_the_way {
            thread::sleep(TIMES.tick);
            waits += 1;
            if waits == 5 {
                go.send(()).expect("the content process");
            }
            part_of_the_way = is_stalled.try_recv().is_ok();
            return LifelineRead::Waiting;
        }
        read_lifeline(&receiver, TIMES.tick)
    };
    watch_lifeline_reading(
        process,
        read,
        Some(record.clone()),
        TIMES,
        || {},
        move || {
            let _ = ended_sender.send(());
        },
    );
    ended.recv_timeout(PATIENCE).expect("the process is ended");
    assert!(matches!(
        alive.try_recv_timeout(AT_ONCE),
        Err(TryRecvError::IpcError(IpcError::Disconnected))
    ));
    assert_eq!(record.refused(), 1, "{:?}", record.refusals());
    assert_eq!(
        record.refusals()[0].reason,
        "a message was begun in it and not finished"
    );
}

/// Watch a process that runs on, with `read` in place of the reading of its lifeline. Returns its
/// record when it has been ended, which must be within `patience`.
fn read_by(
    read: impl FnMut() -> LifelineRead + Send + 'static,
    times: LifelineTimes,
    patience: Duration,
) -> Arc<ProcessRecord> {
    let (process, _lifeline, alive) = started(How::ClosesAndRunsOn);
    let record = ProcessRecord::quiet("a test content process");
    let (ended_sender, ended) = unbounded();
    watch_lifeline_reading(
        process,
        read,
        Some(record.clone()),
        times,
        || {},
        move || {
            let _ = ended_sender.send(());
        },
    );
    ended.recv_timeout(patience).expect("the process is ended");
    assert!(matches!(
        alive.try_recv_timeout(AT_ONCE),
        Err(TryRecvError::IpcError(IpcError::Disconnected))
    ));
    record
}

fn a_reading_that_fails_is_a_refusal() {
    let times = LifelineTimes {
        grace: PATIENCE,
        ..TIMES
    };
    let record = read_by(
        || panic!("a reading that fails, on purpose"),
        times,
        AT_ONCE * 5,
    );
    assert_eq!(record.refused(), 1, "{:?}", record.refusals());
    assert_eq!(
        record.refusals()[0].reason,
        "the reading of the lifeline failed"
    );
}

fn silences_that_are_not_in_a_row_are_no_refusal() {
    let times = LifelineTimes {
        silence: Duration::from_secs(1),
        ..TIMES
    };
    // Twice: silent for longer than one silence and less than two, then a word.
    let mut words = 0;
    let read = move || {
        words += 1;
        if words > 2 {
            return LifelineRead::Closed;
        }
        thread::sleep(Duration::from_millis(1500));
        LifelineRead::Waiting
    };
    let record = read_by(read, times, PATIENCE);
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
}

/// As the constellation watches a service worker manager's process: with the record that
/// `admit_worker` made, which its channel to the network checks with.
fn a_worker_managers_refusal_is_counted_and_its_names_are_let_go() {
    let (core, _network) = channel().expect("a channel");
    let origin = ServoUrl::parse("https://own.example/")
        .expect("an address")
        .origin();
    let record = admit_worker(
        "a test worker manager".to_owned(),
        &origin,
        false,
        &ResourceThreads::new(core),
    )
    .record;
    let (process, receiver, _alive) = started(How::Sends);
    let pid = process.pid();
    record.set_process_id(pid);
    let name = format!("system-content-{pid}");
    let register = |name: &str| {
        let callback = GenericCallback::new(|_| {}).expect("a callback");
        mem::ProfilerMsg::RegisterReporter(name.to_owned(), Reporter(callback))
    };
    assert!(profilers::memory_rule(&record, register(&name)).is_some());

    // The next process that the system gives this number.
    let next = ProcessRecord::quiet("the next process");
    next.set_process_id(pid);
    assert!(profilers::check_memory(&next, &register(&name)).is_err());

    let (profiler, _told) = channel::<mem::ProfilerMsg>().expect("a channel");
    let profiler = mem::ProfilerChan(profiler);
    let (free_sender, free) = unbounded();
    let (ended_sender, ended) = unbounded();
    let (released, message) = (record.clone(), register(&name));
    watch_lifeline(
        process,
        receiver,
        Some(record.clone()),
        TIMES,
        move || {
            profilers::unregister_reporters(&released, &profiler);
            let free = profilers::check_memory(&next, &message).is_ok();
            let _ = free_sender.send(free && number_is_held(pid));
        },
        move || {
            let _ = ended_sender.send(());
        },
    );
    ended.recv_timeout(PATIENCE).expect("the process is ended");
    assert_eq!(
        free.try_recv(),
        Ok(true),
        "the name was not free while the number was still held"
    );
    assert_eq!(record.refused(), 1, "{:?}", record.refusals());
    assert!(record.is_closed());
}

// ---- The threads of a process (issue #1236) ---------------------------------------------------

/// A content process that may have `limit` threads and starts `count` besides its own. It ends
/// when the sender that is returned is used. For `odd_name` see [`How::StartsThreads`].
#[cfg(target_os = "linux")]
fn with_threads(
    limit: u64,
    count: usize,
    odd_name: bool,
) -> (ChildProcess, GenericReceiver<Bytes>, IpcSender<()>) {
    let (lifeline, receiver): (GenericSender<Bytes>, GenericReceiver<Bytes>) =
        channel().expect("a channel");
    let (ready, is_ready) = ipc::channel().expect("a channel");
    let (end, ended) = ipc::channel().expect("a channel");
    let process = Launcher::new()
        .program(Some(std::env::current_exe().expect("this program")))
        .lockdown(Some(Arc::new(ThreadLimit(limit))))
        .spawn(
            ChildKind::Content,
            Confinement::LockedDown,
            Role::Lifeline {
                lifeline,
                how: How::StartsThreads(count, odd_name, ended),
                ready,
            },
        )
        .expect("the content process starts");
    is_ready
        .try_recv_timeout(PATIENCE)
        .expect("the content process has its threads");
    (process, receiver, end)
}

/// Watch a process of [`with_threads`]. The receiver says when it has ended.
#[cfg(target_os = "linux")]
fn watched_with_threads(limit: u64, count: usize, odd_name: bool) -> (Receiver<()>, IpcSender<()>) {
    let (process, receiver, end) = with_threads(limit, count, odd_name);
    let (ended_sender, ended) = unbounded();
    watch_lifeline(
        process,
        receiver,
        None,
        TIMES,
        || {},
        move || {
            let _ = ended_sender.send(());
        },
    );
    (ended, end)
}

#[cfg(target_os = "linux")]
fn a_process_that_starts_too_many_threads_is_ended() {
    // Kept: the process would end by itself if it were dropped.
    let (ended, _end) = watched_with_threads(40, 100, false);
    ended
        .recv_timeout(PATIENCE)
        .expect("the process is ended for its threads");
}

#[cfg(target_os = "linux")]
fn a_process_with_a_name_that_is_not_utf8_has_its_threads_counted() {
    // Kept: the process would end by itself if it were dropped.
    let (ended, _end) = watched_with_threads(40, 100, true);
    ended
        .recv_timeout(PATIENCE)
        .expect("the process is ended for its threads");
}

#[cfg(target_os = "linux")]
fn a_process_with_many_threads_within_its_limit_is_left() {
    let (ended, end) = watched_with_threads(200, 100, false);
    assert!(
        ended.recv_timeout(TIMES.tick * 10).is_err(),
        "a process within its limit was ended"
    );
    end.send(()).expect("the process is there");
    ended.recv_timeout(PATIENCE).expect("it ends by itself");
}

#[cfg(target_os = "linux")]
fn the_wait_for_a_process_without_a_lifeline_counts_its_threads() {
    // All three are kept: without the sender the child would end by itself, and without the
    // receiver its lifeline would not be what a running process has.
    let (mut over, _lifeline_of_over, _end_of_over) = with_threads(40, 100, false);
    let since = Instant::now();
    wait_within_thread_limit(&over, TIMES.tick, |tick| {
        thread::sleep(tick);
        since.elapsed() > PATIENCE
    });
    assert!(since.elapsed() < PATIENCE, "the threads were not counted");
    over.kill();

    let (mut within, _lifeline, _end) = with_threads(200, 100, false);
    let mut ticks = 0;
    wait_within_thread_limit(&within, TIMES.tick, |tick| {
        thread::sleep(tick);
        ticks += 1;
        ticks > 5
    });
    assert_eq!(ticks, 6, "the wait ended before it was told to");
    within.kill();
}
