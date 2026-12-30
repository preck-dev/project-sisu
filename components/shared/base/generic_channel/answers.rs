// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Senders that a content process wrote into a message, and what the first process does with
//! them (F31 of `docs/design/process-broker.md`).
//!
//! A message of a content process often carries the sender for its answer. A thread of the first
//! process writes the answer into it, and a **send into a Unix socket whose buffer is full waits**
//! until the process reads. A process that keeps the receiving end and never reads would stop the
//! thread: the constellation's, the WebGL thread, the network, the first process's main thread,
//! each of which serves every page.
//!
//! So a thread of the first process that reads the messages of one content process (a gate) reads
//! them **inside a scope** ([`read_answers_through`]), and every sender that it reads is replaced,
//! as it is read, by a sender of the first process's own:
//!
//! * the first process's threads answer into the new sender, and the answer is read at once by a
//!   thread of the process's own (its router, [`AnswerScope::router`]) that does nothing but put
//!   it into a queue **that is never waited for** ([`AnswerOutbox::submit`]); a queue that is
//!   full drops the answer, and **closes the sender**, so that what waits for the answers sees the
//!   stream end and never a stream with a piece missing (a write that fails closes it too);
//! * another thread of the process's own (its writer) takes the answers out of the queue and
//!   writes each into the sender that the content process wrote. This is the one place that
//!   waits for the process, and it is a thread that serves that process only.
//!
//! The scope is a thread-local value, because a sender is read by the `Deserialize` of the types
//! of this module, wherever it is in the message: the one place that finds every sender of every
//! message without a list of the messages that carry one.
//!
//! **A message that the scope turns away is read whole.** A process may have only so many senders
//! that the first process answers into ([`AnswerScope::admit`]). The sender that is over the bound
//! is left as the process wrote it, the rest of the message is read as usual (every descriptor in
//! it is taken out, so that none is lost or left for a `Drop` that does not close it), and the
//! reader asks the guard ([`AnswerScopeGuard::turned_away`]) afterwards: the message is refused
//! whole, and may be answered (through the writer, never by the reading thread).

use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ipc_channel::SerDeError;
use ipc_channel::ipc::{self, IpcSender};
use ipc_channel::router::RouterProxy;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// A write that waits for the content process: one answer into one of its senders.
pub type AnswerJob = Box<dyn FnOnce() + Send + 'static>;

/// What a queued answer costs the first process besides its bytes: the job, the box and the
/// queue's own entry. So that a stream of answers of no size is bounded too.
pub const ANSWER_OVERHEAD: usize = 128;

/// Where answers wait for the thread that writes them into a content process's senders.
pub trait AnswerOutbox: Send + Sync {
    /// Put `job` into the queue, **without waiting**; `bytes` is what it holds in memory (the
    /// answer's size, and [`ANSWER_OVERHEAD`]). `false` if the queue holds too much already or has
    /// ended, or the first process has no descriptor for the `regions` pieces of shared memory
    /// that the answer keeps until it is written; the job is then dropped. Without room for the
    /// `regions` of a `lone` answer ([`note_lone_message`]) only that one is dropped, which is
    /// `true`: what comes after it is still sent. `carried` is `Some` for an answer whose
    /// descriptors stay counted after it is written, until the process has taken it.
    fn submit(
        &self,
        job: AnswerJob,
        bytes: usize,
        regions: usize,
        lone: bool,
        carried: Option<Carried>,
    ) -> bool;

    /// The same for what carries messages of a message port ([`note_port_message`]), with
    /// `regions` pieces of shared memory in it. These wait under a bound of their own: what was
    /// kept for a port is handed over at once, and may be far more than the other answers. Over
    /// that bound the job is dropped, which is `false`. Without room for its `regions` only that
    /// one is dropped, which is `true`: what comes after it is still sent.
    fn submit_port_messages(
        &self,
        job: AnswerJob,
        bytes: usize,
        regions: usize,
        carried: Option<Carried>,
    ) -> bool;

    /// The same for the end of a stream that lost a message ([`EndOfStream`]): it is queued
    /// whatever already waits. A sender has at most one, and the job holds the sender's count, so
    /// there are no more of them than the process may have senders. `false` if the queue has
    /// ended.
    fn submit_end(&self, job: AnswerJob, bytes: usize) -> bool;
}

/// What an answer puts in flight: the descriptors that are in its message until the receiver
/// takes it, which the kernel counts for the user of the process that wrote it.
pub struct Carried {
    /// Regions of shared memory and channels in the message, and the channel of its own that a
    /// message larger than one fragment is sent through.
    pub descriptors: usize,
    /// The length of those regions, which stay allocated while they are in flight.
    pub bytes: usize,
    /// Whether the receiver has taken everything that was written into the socket (or nobody is
    /// left to). It keeps what it needs for that, the sender itself, until it is dropped.
    pub taken: Box<dyn Fn() -> bool + Send>,
}

impl Carried {
    /// What an answer of the size `measured` puts in flight when it is written into `sender`,
    /// which is kept, with `keep`, until the answer is taken. `None` if it carries no
    /// descriptor, and everywhere but on Linux, which alone tells a sender what is unread.
    pub(crate) fn new<T: Serialize + Send + 'static>(
        sender: &IpcSender<T>,
        measured: &MeasuredAnswer,
        keep: Option<Arc<dyn Any + Send + Sync>>,
    ) -> Option<Carried> {
        if !cfg!(target_os = "linux") || measured.descriptors == 0 {
            return None;
        }
        let sender = sender.clone();
        Some(Carried {
            descriptors: measured.descriptors,
            bytes: measured.region_bytes,
            taken: Box::new(move || {
                let _keep = &keep;
                // A socket that cannot be asked holds nothing that could be waited for.
                sender.unread_bytes().map_or(true, |unread| unread == 0)
            }),
        })
    }
}

/// How a stream of answers of type `T` says that it was cut: an answer of it was dropped, a write
/// into it failed, or its channel closed before its end was seen. A content process may hold other
/// senders into the channel of a stream, and then it does not see the channel close when the first
/// process drops its own: it is told in a message instead.
pub struct EndOfStream<T> {
    /// The two messages that end, in an error, the request that `message` answers: the response,
    /// and the end.
    pub messages: fn(&T) -> (T, T),
    /// Whether a message is the response. If the process was given one, only the end is sent.
    pub is_response: fn(&T) -> bool,
    /// Whether a message is the end of its stream. A channel that closes before this one was
    /// cut, if it brought the response or an acceptance. (One that closes before them names no
    /// request that is known to be under way, and nothing is said.)
    pub is_end: fn(&T) -> bool,
    /// Whether a message says that the request was read and passed on. A second one says that no
    /// end is owed: the first process took the request over. It is not written.
    pub is_acceptance: fn(&T) -> bool,
}

impl<T> Clone for EndOfStream<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for EndOfStream<T> {}

/// What a scope gives for one sender that was read.
pub struct AnswerPlace {
    /// What counts the sender, and is dropped when the first process lets it go **and** no
    /// answer queued into it is left: every queued answer holds a copy.
    pub keep: Arc<dyn Any + Send + Sync>,
    /// Where its answers go.
    pub outbox: Arc<dyn AnswerOutbox>,
}

/// What a gate of one content process says about the senders of its messages.
pub trait AnswerScope: Send + Sync {
    /// A sender has been read: it may be answered through the first process, or why not (the
    /// process has too many already). In a read of a message, a sender that may not be answered
    /// turns the message away (see the module).
    fn admit(&self) -> Result<AnswerPlace, String>;

    /// The router that reads the answers of this process: a thread of the process's own, so that
    /// the work of reading them does not hold up what every process shares.
    fn router(&self) -> Result<&RouterProxy, String>;

    /// This scope, to be had again later, **without keeping the process's router alive**: for
    /// what a route of that router holds. A route that owned the scope could be the last owner of
    /// the router it is a route of.
    fn later(&self) -> LaterScope;

    /// The [`EndOfStream`] of the type of answers `answers`, boxed, if it has one.
    fn end_of_stream(&self, answers: TypeId) -> Option<Box<dyn Any>>;
}

/// Gives the scope that [`AnswerScope::later`] was asked of, or `None` if the process's answers
/// are gone.
pub type LaterScope = Box<dyn Fn() -> Option<Arc<dyn AnswerScope>> + Send>;

thread_local! {
    static SCOPE: RefCell<Option<Arc<dyn AnswerScope>>> = const { RefCell::new(None) };
    /// Why the message that this thread is reading is turned away, if it is.
    static TURNED_AWAY: RefCell<Option<String>> = const { RefCell::new(None) };
    /// `Some` while this thread measures an answer ([`measure_answer`]): what the types in the
    /// answer have told of, which postcard does not see.
    static MEASURING: Cell<Option<Noted>> = const { Cell::new(None) };
}

/// Whether this thread is measuring an answer ([`answer_size`]) and not sending it. A type that
/// takes something out of itself when it is serialized (a receiver gives up its descriptor) must
/// not, then: the answer is sent after it has been measured.
pub(crate) fn measuring() -> bool {
    MEASURING.with(|measuring| measuring.get().is_some())
}

/// A region of shared memory of `len` bytes is in the answer that this thread is measuring. Its
/// message holds the region's index and not its bytes, but the first process holds the region
/// until the answer has been written, so the answer costs its length. Does nothing when the
/// thread is not measuring.
pub(crate) fn note_region(len: usize) {
    note(|noted| {
        noted.bytes = noted.bytes.saturating_add(len);
        noted.regions += 1;
        noted.unserialized += 1;
    });
}

/// A receiver is in the answer that this thread is measuring, and is not serialized: a
/// descriptor in the message that ipc-channel does not count (see [`measure_answer`]). Does
/// nothing when the thread is not measuring.
pub(crate) fn note_receiver() {
    note(|noted| noted.unserialized += 1);
}

/// A value in the answer that this thread is measuring is written as its bytes, and the first
/// process holds a region of shared memory for it until the answer has been written: one more
/// region, and no bytes, which postcard counts. Does nothing when the thread is not measuring.
pub fn note_held_region() {
    note(|noted| noted.regions += 1);
}

/// What this thread is measuring is an event of its own, which nothing that is sent later builds
/// on (a `postMessage`, a broadcast): if the first process has no room for its shared memory, it may be dropped
/// alone, and what comes after it is still sent. Does nothing when the thread is not measuring.
pub fn note_lone_message() {
    note(|noted| noted.lone = true);
}

/// A message of a message port is in what this thread is measuring. Does nothing when the thread
/// is not measuring.
pub fn note_port_message() {
    note(|noted| noted.port_message = true);
}

fn note(change: impl FnOnce(&mut Noted)) {
    MEASURING.with(|measuring| {
        if let Some(mut noted) = measuring.get() {
            change(&mut noted);
            measuring.set(Some(noted));
        }
    });
}

/// What the types in a measured answer tell of themselves.
#[derive(Clone, Copy, Default)]
struct Noted {
    bytes: usize,
    regions: usize,
    /// Descriptors of the message that the measure does not serialize (regions and receivers:
    /// it writes their place only).
    unserialized: usize,
    port_message: bool,
    lone: bool,
}

/// Ends the measure of [`answer_size`], also when a `Serialize` panics.
struct Measure;

impl Measure {
    fn begin() -> Measure {
        MEASURING.with(|measuring| measuring.set(Some(Noted::default())));
        Measure
    }

    fn end(self) -> Noted {
        MEASURING
            .with(|measuring| measuring.take())
            .unwrap_or_default()
    }
}

impl Drop for Measure {
    fn drop(&mut self) {
        MEASURING.with(|measuring| measuring.set(None));
    }
}

/// Whether messages of type `T` carry a plain `ipc_channel::ipc::IpcReceiver` (as `T` itself, or in
/// a type that it is made of: an `Option`, a `Vec`, a tuple, a `Result`). Serializing one takes the
/// descriptor out of it, so the answer cannot be measured, and an answer that is queued and then
/// written would arrive without it. The engine's own channels carry a
/// [`GenericReceiver`](super::GenericReceiver), which is measured without being touched; a plain
/// receiver is turned away, with the reason, as a sender over a bound is.
///
/// A receiver in a field of a type, which the name of the type does not show, is **not** found.
/// The engine has one such type: `BodyChunkRequest`, which carries the receiver of a redirected
/// request's body (`Extract`). It is not measured at all ([`proxy_ipc_stream`]), so
/// nothing takes the descriptor out of it. Any other type like it must be sent through that.
fn carries_ipc_receiver<T>() -> bool {
    std::any::type_name::<T>().contains("ipc_channel::ipc::IpcReceiver<")
}

/// Why a sender of a type that carries a plain `IpcReceiver` is not answered into.
const RECEIVER_REASON: &str = "an answer that carries an IpcReceiver cannot be queued: \
     serializing it to measure it takes its descriptor out (use a GenericReceiver)";

/// Ends the scope that [`read_answers_through`] began.
#[must_use = "the scope ends when this is dropped"]
pub struct AnswerScopeGuard {
    previous: Option<Arc<dyn AnswerScope>>,
}

impl AnswerScopeGuard {
    /// If a sender of the message that was read since the last call (or since the scope began) was
    /// turned away: why. The message is complete (every descriptor in it was taken out and is
    /// held by the value that was read, which is to be answered or dropped), and is **not to be
    /// passed on**.
    pub fn turned_away(&self) -> Option<String> {
        TURNED_AWAY.with(|reason| reason.borrow_mut().take())
    }
}

impl Drop for AnswerScopeGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        SCOPE.with(|scope| *scope.borrow_mut() = previous);
        TURNED_AWAY.with(|reason| *reason.borrow_mut() = None);
    }
}

/// Until the returned guard is dropped, every sender that this thread reads from a message (a
/// [`GenericSender`](super::GenericSender), a [`GenericCallback`](super::GenericCallback), a
/// [`GenericOneshotSender`](super::GenericOneshotSender)) is replaced by one that the first
/// process answers into without waiting (see the module). Only the reading thread is changed.
pub fn read_answers_through(scope: &Arc<dyn AnswerScope>) -> AnswerScopeGuard {
    let previous = SCOPE.with(|current| current.borrow_mut().replace(Arc::clone(scope)));
    TURNED_AWAY.with(|reason| *reason.borrow_mut() = None);
    AnswerScopeGuard { previous }
}

/// The scope of this thread, if it is reading a content process's messages.
fn current() -> Option<Arc<dyn AnswerScope>> {
    SCOPE.with(|scope| scope.borrow().clone())
}

/// A sender that the thread has just read: itself, if no scope is on, or the first process's
/// sender that answers into it without waiting. **Never an error**: a sender that the scope will
/// not admit is returned as it was written, and the message is marked as turned away; the reader
/// finishes reading it whole (see the module).
pub(crate) fn intercept<T>(sender: IpcSender<T>) -> Result<IpcSender<T>, String>
where
    T: Serialize + DeserializeOwned + Send + 'static,
{
    let Some(scope) = current() else {
        return Ok(sender);
    };
    if carries_ipc_receiver::<T>() {
        note_turned_away(RECEIVER_REASON.to_owned());
        return Ok(sender);
    }
    match scope.admit() {
        // No channel or router for the first process's own sender (it is out of descriptors):
        // the message is turned away whole, and not held to be one that the process wrote badly.
        Ok(place) => Ok(
            replace(&scope, place, sender, None).unwrap_or_else(|(reason, sender)| {
                note_turned_away(reason);
                sender
            }),
        ),
        Err(reason) => {
            note_turned_away(reason);
            Ok(sender)
        },
    }
}

/// The message that this thread is reading is turned away (the first reason is kept).
fn note_turned_away(reason: String) {
    TURNED_AWAY.with(|turned| {
        turned.borrow_mut().get_or_insert(reason);
    });
}

/// The first process's own sender that answers into `sender`, a sender that a content process
/// wrote, without waiting for the process (see the module). For a sender that the thread did not
/// read inside a scope: one that is a plain `IpcSender` in a message (the body of a request), which
/// a [`GenericSender`](super::GenericSender) is not, and so the scope does not find it. An error
/// if the scope will not admit it.
pub fn proxy_ipc_sender<T>(
    scope: &Arc<dyn AnswerScope>,
    sender: IpcSender<T>,
) -> Result<IpcSender<T>, String>
where
    T: Serialize + DeserializeOwned + Send + 'static,
{
    if carries_ipc_receiver::<T>() {
        return Err(RECEIVER_REASON.to_owned());
    }
    let place = scope.admit()?;
    replace(scope, place, sender, None).map_err(|(reason, _)| reason)
}

/// How a stream of messages that may carry a plain `IpcReceiver` in a field is counted and
/// followed ([`proxy_ipc_stream`]): the type of a request's body stream, `BodyChunkRequest`, whose
/// `Extract` carries the receiver of the stream that a redirected request gets.
pub struct StreamOf<T> {
    /// What any message of the type holds in memory besides descriptors (and a region of shared
    /// memory: the type must hold none). Each is counted as this, plus [`ANSWER_OVERHEAD`], and is
    /// **never serialized** before it is written: that would take a receiver's descriptor out,
    /// and the message would arrive without it (a redirected POST would lose its body).
    pub bytes: usize,
    /// The descriptors that a message carries once it has been followed.
    pub descriptors: fn(&T) -> usize,
    /// Called for each message before it is queued, on the process's router. A message that
    /// carries the other end of another stream puts the first process between that stream and
    /// the process ([`forward_ipc_stream`]) and returns the message with the end that the process
    /// is to get; the sender that the stream writes into is then not left as the network wrote
    /// it, where the thread that writes into it would wait for the process. The scope is asked
    /// for only when it is needed, and is `None` if the process's answers are gone. An error
    /// closes the stream.
    pub follow: fn(&LaterScope, T) -> Result<T, String>,
}

impl<T> Clone for StreamOf<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for StreamOf<T> {}

/// Like [`proxy_ipc_sender`], for a stream of messages that may carry a plain `IpcReceiver` in a
/// field (see [`StreamOf`]).
pub fn proxy_ipc_stream<T>(
    scope: &Arc<dyn AnswerScope>,
    sender: IpcSender<T>,
    stream: StreamOf<T>,
) -> Result<IpcSender<T>, String>
where
    T: Serialize + DeserializeOwned + Send + 'static,
{
    let place = scope.admit()?;
    let (ours, answers) = ipc::channel::<T>()
        .map_err(|error| format!("the first process could not make a channel: {error}"))?;
    route(scope, place, answers, sender, Some(stream)).map_err(|(reason, _)| reason)?;
    Ok(ours)
}

/// Read `from`, a receiver that the first process holds the sending end of (the stream of a
/// redirected request: the network writes into it), at once, on the process's router, and write
/// what arrives into `to` through the process's queue, as a stream made by [`proxy_ipc_stream`]
/// does. Counted as a sender of the process; an error (the scope will not admit it) drops both
/// ends.
pub fn forward_ipc_stream<T>(
    scope: &Arc<dyn AnswerScope>,
    from: ipc::IpcReceiver<T>,
    to: IpcSender<T>,
    stream: StreamOf<T>,
) -> Result<(), String>
where
    T: Serialize + DeserializeOwned + Send + 'static,
{
    let place = scope.admit()?;
    route(scope, place, from, to, Some(stream)).map_err(|(reason, _)| reason)
}

/// What a message holds in memory while it waits in a content process's queue: its serialized size,
/// which is what the writer sends, the length of every region of shared memory in it (the message
/// holds only the region's index, and the first process holds the region until the answer is
/// written: [`note_region`]), and [`ANSWER_OVERHEAD`]. For an answer and, since the second review
/// of #511, for a message that the first process sends to a process (`EventLoop::send`).
///
/// Measuring serializes the answer (a shared memory region as its place only, so that none is
/// copied), and serializing a sender puts a copy of its descriptor into a list of the thread that
/// the next `send` takes. The measure takes that
/// list out again (`take_serialized_descriptors` of the fork, which closes the copies), so that
/// no descriptor is left in the list and none is sent with a later
/// message of the thread. A [`GenericReceiver`](super::GenericReceiver) is **not** taken out of
/// the answer by the measure ([`measuring`]); a plain `IpcReceiver` would be, and is turned away
/// where the answer's sender is read ([`carries_ipc_receiver`]).
pub fn answer_size<T: Serialize>(answer: &T) -> usize {
    measure_answer(answer).bytes
}

/// What [`measure_answer`] finds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MeasuredAnswer {
    /// The answer's [`answer_size`].
    pub bytes: usize,
    /// `Some` if the answer carries messages of a message port: its pieces of shared memory.
    pub port_regions: Option<usize>,
    /// The regions of shared memory that the first process holds for the answer.
    pub regions: usize,
    /// Whether it may be dropped alone ([`note_lone_message`]).
    pub lone: bool,
    /// The descriptors that are in the message while it is unread (see [`Carried`]).
    pub descriptors: usize,
    /// The length of the regions among them.
    pub region_bytes: usize,
}

/// [`answer_size`], and whether the answer is one for [`AnswerOutbox::submit_port_messages`].
pub fn measure_answer<T: Serialize>(answer: &T) -> MeasuredAnswer {
    // What an earlier serialization of this thread left is not this answer's.
    ipc::take_serialized_descriptors();
    let measure = Measure::begin();
    let size = postcard::serialize_with_flavor(answer, postcard::ser_flavors::Size::default())
        .unwrap_or(0);
    let noted = measure.end();
    // Every channel and region that the measure serialized, whatever type holds it. This lets
    // go of them.
    let serialized = ipc::take_serialized_descriptors();
    // The channel of its own that a large message is sent through. Below 4 KiB no send buffer
    // splits a message, and the limit is then not asked for (the first question opens a
    // socket).
    let fragmented =
        size > 4096 && size > ipc_channel::platform::OsIpcSender::get_max_fragment_size();
    MeasuredAnswer {
        descriptors: serialized + noted.unserialized + usize::from(fragmented),
        region_bytes: noted.bytes,
        bytes: size
            .saturating_add(noted.bytes)
            .saturating_add(ANSWER_OVERHEAD),
        port_regions: noted.port_message.then_some(noted.regions),
        regions: noted.regions,
        lone: noted.lone,
    }
}

/// The sender that the first process's threads answer into instead of `sender`. An error gives
/// `sender` back.
fn replace<T>(
    scope: &Arc<dyn AnswerScope>,
    place: AnswerPlace,
    sender: IpcSender<T>,
    stream: Option<StreamOf<T>>,
) -> Result<IpcSender<T>, (String, IpcSender<T>)>
where
    T: Serialize + DeserializeOwned + Send + 'static,
{
    let (ours, answers) = match ipc::channel::<T>() {
        Ok(channel) => channel,
        Err(error) => {
            let reason = format!("the first process could not make a channel: {error}");
            return Err((reason, sender));
        },
    };
    route(scope, place, answers, sender, stream)?;
    Ok(ours)
}

/// The sender in `target`, unless a write into it has failed. A copy, so that nobody waits for the
/// lock while the writer waits for the process.
fn current_sender<T: Serialize>(target: &Mutex<Option<IpcSender<T>>>) -> Option<IpcSender<T>> {
    target
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Write the end of a stream that was cut ([`EndOfStream`]). A failure is a process that is gone.
fn send_end<T: Serialize>(sender: &IpcSender<T>, (response, end): (T, T), responded: &AtomicBool) {
    if !responded.load(Ordering::Relaxed) {
        let _ = sender.send(response);
    }
    let _ = sender.send(end);
}

/// What the route of a stream holds. It is dropped when the channel that it reads has closed, and
/// then ends a stream that was not ended ([`EndOfStream`]).
struct Route<T: Serialize + Send + 'static> {
    /// `None` once an answer has been dropped: the stream is closed there (see [`route`]). The
    /// sender inside is `None` once a write into it has failed.
    target: Option<Arc<Mutex<Option<IpcSender<T>>>>>,
    /// What ends the stream, from its response or acceptance until its end.
    owed: Option<(T, T)>,
    /// Whether a message has said that the request was passed on.
    accepted: bool,
    /// Whether the process has been written the response of this stream.
    responded: Arc<AtomicBool>,
    keep: Arc<dyn Any + Send + Sync>,
    outbox: Arc<dyn AnswerOutbox>,
}

impl<T: Serialize + Send + 'static> Route<T> {
    /// Queue `ending` behind what waits to be written into the stream.
    fn submit_end(&self, ending: (T, T)) {
        let Some(sender) = &self.target else {
            return;
        };
        let bytes = measure_answer(&ending.0).bytes + measure_answer(&ending.1).bytes;
        let write = Arc::clone(sender);
        let written = Arc::clone(&self.responded);
        let held = Arc::clone(&self.keep);
        self.outbox.submit_end(
            Box::new(move || {
                let _held = held;
                // `None` if a write failed, which has sent the end itself.
                if let Some(sender) = current_sender(&write) {
                    send_end(&sender, ending, &written);
                }
            }),
            bytes,
        );
    }
}

impl<T: Serialize + Send + 'static> Drop for Route<T> {
    fn drop(&mut self) {
        if let Some(ending) = self.owed.take() {
            self.submit_end(ending);
        }
    }
}

/// Read `answers` on the process's router, and write each answer into `sender` through the
/// process's queue (see the module). `stream` is `Some` for a stream of messages that carries
/// receivers: see [`StreamOf`].
fn route<T>(
    scope: &Arc<dyn AnswerScope>,
    place: AnswerPlace,
    answers: ipc::IpcReceiver<T>,
    sender: IpcSender<T>,
    stream: Option<StreamOf<T>>,
) -> Result<(), (String, IpcSender<T>)>
where
    T: Serialize + DeserializeOwned + Send + 'static,
{
    let router = match scope.router() {
        Ok(router) => router,
        Err(reason) => return Err((reason, sender)),
    };
    let AnswerPlace { keep, outbox } = place;
    // The route must not own the scope: see `AnswerScope::later`.
    let follow = stream.map(|stream| (stream, scope.later()));
    // The route is on the process's own router: it is read at once, and what it does with each
    // answer does not wait. It ends, and `keep` is dropped, when every copy of the sending end
    // of `answers` is gone.
    let end = scope
        .end_of_stream(TypeId::of::<T>())
        .and_then(|end| end.downcast::<EndOfStream<T>>().ok());
    let mut state = Route {
        target: Some(Arc::new(Mutex::new(Some(sender)))),
        owed: None,
        accepted: false,
        responded: Arc::new(AtomicBool::new(false)),
        keep,
        outbox,
    };
    // Whether the end of the stream has been read, or none is owed.
    let mut ended = false;
    router.add_typed_route(
        answers,
        Box::new(move |received: Result<T, SerDeError>| {
            let Ok(answer) = received else {
                return;
            };
            // After the first answer that was dropped, every later one is dropped as well. A
            // stream that has a piece missing is a wrong stream that nothing can tell from a
            // right one; one that stops, and whose channel closes, is an error.
            let Some(sender) = &state.target else {
                return;
            };
            if let Some(end) = &end &&
                (end.is_acceptance)(&answer) &&
                std::mem::replace(&mut state.accepted, true)
            {
                ended = true;
                state.owed = None;
                return;
            }
            if sender
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_none()
            {
                state.owed = None;
                state.target = None;
                return;
            }
            let (answer, measured) = match &follow {
                Some((stream, later)) => match (stream.follow)(later, answer) {
                    Ok(answer) => {
                        let measured = MeasuredAnswer {
                            bytes: stream.bytes.saturating_add(ANSWER_OVERHEAD),
                            port_regions: None,
                            regions: 0,
                            lone: false,
                            descriptors: (stream.descriptors)(&answer),
                            region_bytes: 0,
                        };
                        (answer, measured)
                    },
                    Err(reason) => {
                        log::warn!("a stream of the process is closed: {reason}");
                        state.target = None;
                        return;
                    },
                },
                None => {
                    let measured = measure_answer(&answer);
                    (answer, measured)
                },
            };
            // What ends the stream, if this answer is not written, and the same again for one
            // that is not queued: the answer itself goes into the job.
            let ending = end.as_ref().map(|end| (end.messages)(&answer));
            let lost = end.as_ref().map(|end| (end.messages)(&answer));
            let is_response = end.as_ref().is_some_and(|end| (end.is_response)(&answer));
            ended |= end.as_ref().is_some_and(|end| (end.is_end)(&answer));
            let under_way = state.accepted || is_response || state.owed.is_some();
            state.owed = end
                .as_ref()
                .filter(|_| under_way && !ended)
                .map(|end| (end.messages)(&answer));
            let carried = sender
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(|sender| Carried::new(sender, &measured, Some(Arc::clone(&state.keep))));
            let write = Arc::clone(sender);
            let written = Arc::clone(&state.responded);
            // Each queued answer holds the count of the sender, and the descriptor with it, until
            // it has been written or dropped.
            let held = Arc::clone(&state.keep);
            let job: AnswerJob = Box::new(move || {
                let _held = held;
                let Some(sender) = current_sender(&write) else {
                    return;
                };
                // A process that is gone, or that closed the channel, is an error that nobody is
                // told of: the answer had nobody to read it. But a write can also fail while the
                // process is there: on Windows a large answer that is not taken in time is given
                // up (`preck_process::LARGE_SEND_LIMIT`). So the stream ends here, and the
                // answers that are queued behind are not written.
                if sender.send(answer).is_err() {
                    *write.lock().unwrap_or_else(PoisonError::into_inner) = None;
                    // The end is small, and is taken where a large message was given up.
                    if let Some(ending) = ending {
                        send_end(&sender, ending, &written);
                    }
                } else if is_response {
                    written.store(true, Ordering::Relaxed);
                }
            });
            let queued = match measured.port_regions {
                Some(regions) => {
                    state
                        .outbox
                        .submit_port_messages(job, measured.bytes, regions, carried)
                },
                None => state.outbox.submit(
                    job,
                    measured.bytes,
                    measured.regions,
                    measured.lone,
                    carried,
                ),
            };
            if !queued {
                // The answers already queued are written, and then the channel closes: the
                // sender that the process wrote is dropped here and by the last of them. A stream
                // that has an end says so first, behind what is queued.
                if let Some(ending) = lost {
                    state.submit_end(ending);
                }
                state.owed = None;
                state.target = None;
            }
        }),
    );
    Ok(())
}
