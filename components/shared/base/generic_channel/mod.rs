/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Enum wrappers to be able to select different channel implementations at runtime.

use std::cell::Cell;
use std::collections::VecDeque;
use std::fmt::Display;
use std::marker::PhantomData;
use std::panic::Location;
#[cfg(feature = "multiprocess")]
use std::sync::OnceLock;
use std::time::Duration;
use std::{fmt, io};

use crossbeam_channel::RecvTimeoutError;
/// Whom an unfinished message of a route counts against (issue #645): the process that writes the
/// channel. The router keeps a message whose rest has not come and reads its other channels, and
/// the bounds on what it keeps hold for each group, so that one process cannot push out the
/// messages of another.
pub use ipc_channel::ipc::Group as RouterGroup;
use ipc_channel::router::ROUTER;
use ipc_channel::{IpcError, SerDeError};
use malloc_size_of::{MallocSizeOf, MallocSizeOfOps};
use malloc_size_of_derive::MallocSizeOf;
use serde::de::{DeserializeOwned, VariantAccess};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

mod answers;
pub use answers::{
    ANSWER_OVERHEAD, AnswerJob, AnswerOutbox, AnswerPlace, AnswerScope, AnswerScopeGuard, Carried,
    EndOfStream, LaterScope, MeasuredAnswer, StreamOf, answer_size, forward_ipc_stream,
    measure_answer, note_held_region, note_lone_message, note_port_message, proxy_ipc_sender,
    proxy_ipc_stream, read_answers_through,
};
mod callback;
pub use callback::GenericCallback;
mod lazy_callback;
pub use lazy_callback::{CallbackSetter, LazyCallback, lazy_callback};
mod oneshot;
mod shared_memory;
pub use oneshot::{GenericOneshotReceiver, GenericOneshotSender, oneshot};
pub use shared_memory::{GenericSharedMemory, take_region_not_made};
mod generic_channelset;
pub use generic_channelset::{GenericReceiverSet, GenericSelectionResult};
mod buffered;
pub use buffered::GenericBufferedSender;

/// Cache for being in Ipc Mode
#[cfg(feature = "multiprocess")]
static USE_IPC: OnceLock<bool> = OnceLock::new();

/// Return if we should be in IPC Mode
#[cfg(feature = "multiprocess")]
pub fn use_ipc() -> bool {
    *USE_IPC.get_or_init(|| {
        servo_config::opts::get().multiprocess || servo_config::opts::get().force_ipc
    })
}

#[cfg(not(feature = "multiprocess"))]
pub fn use_ipc() -> bool {
    false
}

/// Abstraction of the ability to send a particular type of message cross-process.
/// This can be used to ease the use of GenericSender sub-fields.
pub trait GenericSend<T>
where
    T: serde::Serialize + for<'de> serde::Deserialize<'de>,
{
    /// send message T
    fn send(&self, _: T) -> SendResult;

    /// Send a message T and log any error (instead of returning it).
    ///
    /// In cases where channel closure is possible (because the receiver does not exist anymore),
    /// this convenience method can be used to ignore the result and log the error as a warning.
    #[track_caller]
    fn send_or_warn(&self, message: T) {
        if let Err(error) = self.send(message) {
            let location = Location::caller();
            log::warn!("Failed to send msg due to `{error}` at {location:?}");
        }
    }

    /// Send a message T and ignore the result
    ///
    /// In cases where channel closure is expected to happen intermittently, and the sender
    /// doesn't care about the result, this is a short form for `let _ = GenericSend::send();`,
    /// which makes the intent clearer.
    fn send_or_ignore(&self, message: T) {
        let _ = self.send(message);
    }

    /// get underlying sender
    fn sender(&self) -> GenericSender<T>;
}

/// A GenericSender that sends messages to a [GenericReceiver].
///
/// The sender supports sending messages cross-process, if servo is run in multiprocess mode.
pub struct GenericSender<T: Serialize>(GenericSenderVariants<T>);

/// The actual GenericSender variant.
///
/// This enum is private, so that outside code can't construct a GenericSender itself.
/// This ensures that users can't construct a crossbeam variant in multiprocess mode.
enum GenericSenderVariants<T: Serialize> {
    Ipc(ipc_channel::ipc::IpcSender<T>),
    /// A crossbeam-channel. To keep the API in sync with the Ipc variant when using a Router,
    /// which propagates the IPC error, the inner type is a Result.
    /// In the IPC case, the Router deserializes the message, which can fail, and sends
    /// the result to a crossbeam receiver.
    /// The crossbeam channel does not involve serializing, so we can't have this error,
    /// but replicating the API allows us to have one channel type as the receiver
    /// after routing the receiver .
    Crossbeam(crossbeam_channel::Sender<Result<T, SendError>>),
}

fn serialize_generic_sender_variants<T: Serialize, S: Serializer>(
    value: &GenericSenderVariants<T>,
    s: S,
) -> Result<S::Ok, S::Error> {
    match value {
        GenericSenderVariants::Ipc(sender) => {
            s.serialize_newtype_variant("GenericSender", 0, "Ipc", sender)
        },
        // All GenericSenders will be IPC channels in multi-process mode, so sending a
        // GenericChannel over existing IPC channels is no problem and won't fail.
        // In single-process mode, we can also send GenericSenders over other GenericSenders
        // just fine, since no serialization is required.
        // The only reason we need / want serialization is to support sending GenericSenders
        // over existing IPC channels **in single process mode**. This allows us to
        // incrementally port channels to the GenericChannel, without needing to follow a
        // top-to-bottom approach.
        // Long-term we can remove this branch in the code again and replace it with
        // unreachable, since likely all IPC channels would be GenericChannels.
        GenericSenderVariants::Crossbeam(sender) => {
            if use_ipc() {
                return Err(serde::ser::Error::custom(
                    "Crossbeam channel found in multiprocess mode!",
                ));
            } // We know everything is in one address-space, so we can "serialize" the sender by
            // sending a leaked Box pointer.
            let sender_clone_addr = Box::into_raw(Box::new(sender.clone())) as *mut _ as usize;
            s.serialize_newtype_variant("GenericSender", 1, "Crossbeam", &sender_clone_addr)
        },
    }
}

impl<T: Serialize + Send + 'static> GenericSender<T> {
    /// What a message of the size `measured` puts in flight when it is sent into this sender
    /// (see [`Carried`]).
    pub fn carried(&self, measured: &MeasuredAnswer) -> Option<Carried> {
        match &self.0 {
            GenericSenderVariants::Ipc(sender) => Carried::new(sender, measured, None),
            GenericSenderVariants::Crossbeam(_) => None,
        }
    }
}

impl<T: Serialize> GenericSender<T> {
    /// A sender that leads nowhere, for when the channel that was wanted could not be made: a
    /// send fails, and in several processes it cannot be given to another process.
    pub fn dead() -> Self {
        let (sender, _) = crossbeam_channel::unbounded();
        GenericSender(GenericSenderVariants::Crossbeam(sender))
    }
}

impl<T: Serialize> Serialize for GenericSender<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        serialize_generic_sender_variants(&self.0, s)
    }
}

struct GenericSenderVisitor<T> {
    marker: PhantomData<T>,
}

impl<'de, T: Serialize + DeserializeOwned + Send + 'static> serde::de::Visitor<'de>
    for GenericSenderVisitor<T>
{
    type Value = GenericSenderVariants<T>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a GenericSender variant")
    }

    fn visit_enum<A>(self, data: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::EnumAccess<'de>,
    {
        #[derive(Deserialize)]
        enum GenericSenderVariantNames {
            Ipc,
            Crossbeam,
        }

        let (variant_name, variant_data): (GenericSenderVariantNames, _) = data.variant()?;

        match variant_name {
            GenericSenderVariantNames::Ipc => {
                let sender = variant_data.newtype_variant::<ipc_channel::ipc::IpcSender<T>>()?;
                // A thread of the first process that reads a content process's messages answers
                // into a sender of its own instead of the one the process wrote (F31).
                answers::intercept(sender)
                    .map(GenericSenderVariants::Ipc)
                    .map_err(serde::de::Error::custom)
            },
            GenericSenderVariantNames::Crossbeam => {
                if use_ipc() {
                    return Err(serde::de::Error::custom(
                        "Crossbeam channel found in multiprocess mode!",
                    ));
                }
                let addr = variant_data.newtype_variant::<usize>()?;
                let ptr = addr as *mut crossbeam_channel::Sender<Result<T, SendError>>;
                // SAFETY: We know we are in the same address space as the sender, so we can safely
                // reconstruct the Box.
                #[expect(unsafe_code)]
                let sender = unsafe { Box::from_raw(ptr) };
                Ok(GenericSenderVariants::Crossbeam(*sender))
            },
        }
    }
}

impl<'a, T: Serialize + DeserializeOwned + Send + 'static> Deserialize<'a> for GenericSender<T> {
    fn deserialize<D>(d: D) -> Result<GenericSender<T>, D::Error>
    where
        D: Deserializer<'a>,
    {
        d.deserialize_enum(
            "GenericSender",
            &["Ipc", "Crossbeam"],
            GenericSenderVisitor {
                marker: PhantomData,
            },
        )
        .map(|variant| GenericSender(variant))
    }
}

impl<T> Clone for GenericSender<T>
where
    T: Serialize,
{
    fn clone(&self) -> Self {
        match &self.0 {
            GenericSenderVariants::Ipc(chan) => {
                GenericSender(GenericSenderVariants::Ipc(chan.clone()))
            },
            GenericSenderVariants::Crossbeam(chan) => {
                GenericSender(GenericSenderVariants::Crossbeam(chan.clone()))
            },
        }
    }
}

impl<T: Serialize> fmt::Debug for GenericSender<T> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Sender(..)")
    }
}

impl<T: Serialize> GenericSender<T> {
    #[inline]
    pub fn send(&self, msg: T) -> SendResult {
        match &self.0 {
            GenericSenderVariants::Ipc(sender) => sender
                .send(msg)
                .map_err(|e| SendError::SerializationError(e.to_string())),
            GenericSenderVariants::Crossbeam(sender) => {
                sender.send(Ok(msg)).map_err(|_| SendError::Disconnected)
            },
        }
    }

    /// Send a message T and log any error (instead of returning it).
    ///
    /// In cases where channel closure is possible (because the receiver does not exist anymore),
    /// this convenience method can be used to ignore the result and log the error as a warning.
    #[inline]
    pub fn send_or_warn(&self, msg: T) {
        if let Err(error) = self.send(msg) {
            let location = Location::caller();
            log::warn!("Failed to send msg due to `{error}` at {location:?}");
        }
    }

    /// Send a message T and ignore the result
    ///
    /// In cases where channel closure is expected to happen intermittently, and the sender
    /// doesn't care about the result, this is a short form for `let _ = GenericSender::send();`,
    /// which makes the intent clearer.
    #[inline]
    pub fn send_or_ignore(&self, msg: T) {
        let _ = self.send(msg);
    }
}

impl<T: Serialize> MallocSizeOf for GenericSender<T> {
    fn size_of(&self, ops: &mut MallocSizeOfOps) -> usize {
        match &self.0 {
            GenericSenderVariants::Ipc(ipc_sender) => ipc_sender.size_of(ops),
            GenericSenderVariants::Crossbeam(sender) => sender.size_of(ops),
        }
    }
}

#[derive(Debug)]
pub enum SendError {
    Disconnected,
    SerializationError(String),
    /// The process that was to receive could not be started, and why.
    NotStarted(String),
}

impl From<IpcError> for SendError {
    fn from(value: IpcError) -> Self {
        match value {
            IpcError::SerializationError(ser_de_error) => {
                SendError::SerializationError(ser_de_error.to_string())
            },
            IpcError::Io(error) => {
                log::error!("IO Error in ipc {:?}", error);
                SendError::Disconnected
            },
            IpcError::Disconnected => SendError::Disconnected,
        }
    }
}

impl From<SerDeError> for SendError {
    fn from(value: SerDeError) -> Self {
        SendError::SerializationError(value.to_string())
    }
}

impl From<io::Error> for SendError {
    fn from(value: io::Error) -> Self {
        log::error!("IO Error in IPC {:?}", value);
        SendError::Disconnected
    }
}

impl Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

pub type SendResult = Result<(), SendError>;

#[derive(Debug)]
pub enum ReceiveError {
    DeserializationFailed(String),
    /// Io Error. May occur when using IPC.
    Io(std::io::Error),
    /// The channel was closed.
    Disconnected,
}

impl From<IpcError> for ReceiveError {
    fn from(e: IpcError) -> Self {
        match e {
            IpcError::Disconnected => ReceiveError::Disconnected,
            IpcError::Io(reason) => ReceiveError::Io(reason),
            IpcError::SerializationError(ser_de_error) => {
                ReceiveError::DeserializationFailed(ser_de_error.to_string())
            },
        }
    }
}

impl From<crossbeam_channel::RecvError> for ReceiveError {
    fn from(_: crossbeam_channel::RecvError) -> Self {
        ReceiveError::Disconnected
    }
}

impl fmt::Display for ReceiveError {
    fn fmt(&self, fmt: &mut fmt::Formatter) -> fmt::Result {
        match *self {
            ReceiveError::DeserializationFailed(ref error) => {
                write!(fmt, "deserialization error: {error}")
            },
            ReceiveError::Io(ref error) => write!(fmt, "io error: {error}"),
            ReceiveError::Disconnected => write!(fmt, "disconnected"),
        }
    }
}
impl From<std::io::Error> for ReceiveError {
    fn from(value: std::io::Error) -> Self {
        ReceiveError::Io(value)
    }
}

#[derive(Debug)]
pub enum TryReceiveError {
    Empty,
    ReceiveError(ReceiveError),
}

impl From<crossbeam_channel::RecvTimeoutError> for TryReceiveError {
    fn from(value: crossbeam_channel::RecvTimeoutError) -> Self {
        match value {
            RecvTimeoutError::Timeout => TryReceiveError::Empty,
            RecvTimeoutError::Disconnected => {
                TryReceiveError::ReceiveError(ReceiveError::Disconnected)
            },
        }
    }
}

impl From<ipc_channel::TryRecvError> for TryReceiveError {
    fn from(e: ipc_channel::TryRecvError) -> Self {
        match e {
            ipc_channel::TryRecvError::Empty => TryReceiveError::Empty,
            ipc_channel::TryRecvError::IpcError(inner) => {
                TryReceiveError::ReceiveError(inner.into())
            },
        }
    }
}

impl From<crossbeam_channel::TryRecvError> for TryReceiveError {
    fn from(e: crossbeam_channel::TryRecvError) -> Self {
        match e {
            crossbeam_channel::TryRecvError::Empty => TryReceiveError::Empty,
            crossbeam_channel::TryRecvError::Disconnected => {
                TryReceiveError::ReceiveError(ReceiveError::Disconnected)
            },
        }
    }
}

pub type RoutedReceiver<T> = crossbeam_channel::Receiver<Result<T, SendError>>;
pub type ReceiveResult<T> = Result<T, ReceiveError>;
pub type TryReceiveResult<T> = Result<T, TryReceiveError>;
pub type RoutedReceiverReceiveResult<T> =
    Result<Result<T, SendError>, crossbeam_channel::RecvError>;

pub fn to_receive_result<T>(receive_result: RoutedReceiverReceiveResult<T>) -> ReceiveResult<T> {
    match receive_result {
        Ok(Ok(msg)) => Ok(msg),
        Err(_crossbeam_recv_err) => Err(ReceiveError::Disconnected),
        Ok(Err(ipc_err)) => Err(ReceiveError::DeserializationFailed(ipc_err.to_string())),
    }
}

#[derive(MallocSizeOf)]
pub struct GenericReceiver<T>(GenericReceiverVariants<T>)
where
    T: for<'de> Deserialize<'de> + Serialize;

impl<T> std::fmt::Debug for GenericReceiver<T>
where
    T: for<'de> Deserialize<'de> + Serialize,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("GenericReceiver").finish()
    }
}

#[derive(MallocSizeOf)]
enum GenericReceiverVariants<T>
where
    T: for<'de> Deserialize<'de> + Serialize,
{
    Ipc(ipc_channel::ipc::IpcReceiver<T>),
    Crossbeam(RoutedReceiver<T>),
}

impl<T> GenericReceiver<T>
where
    T: for<'de> Deserialize<'de> + Serialize,
{
    /// A receiver that nothing is sent to, for when the channel that was wanted could not be
    /// made: every receive fails at once, as if the other end had gone.
    pub fn dead() -> Self {
        let (_, receiver) = crossbeam_channel::unbounded();
        GenericReceiver(GenericReceiverVariants::Crossbeam(receiver))
    }

    /// A receiver for a channel to another process, an IPC one in every mode. A plain
    /// `IpcReceiver` cannot be in an answer that the first process queues (see `answers`); this
    /// can.
    pub fn from_ipc(receiver: ipc_channel::ipc::IpcReceiver<T>) -> Self {
        GenericReceiver(GenericReceiverVariants::Ipc(receiver))
    }

    /// The IPC receiver, or `None` if the channel stays within this process.
    pub fn into_ipc(self) -> Option<ipc_channel::ipc::IpcReceiver<T>> {
        match self.0 {
            GenericReceiverVariants::Ipc(receiver) => Some(receiver),
            GenericReceiverVariants::Crossbeam(_) => None,
        }
    }

    #[inline]
    pub fn recv(&self) -> ReceiveResult<T> {
        match &self.0 {
            GenericReceiverVariants::Ipc(receiver) => Ok(receiver.recv()?),
            GenericReceiverVariants::Crossbeam(receiver) => {
                // `recv()` returns an error if the channel is disconnected
                let msg = receiver.recv()?;
                // `msg` must be `ok` because the corresponding [`GenericSender::Crossbeam`] will
                // unconditionally send an `Ok(T)`
                Ok(msg.expect("Infallible"))
            },
        }
    }

    #[inline]
    pub fn try_recv(&self) -> TryReceiveResult<T> {
        match &self.0 {
            GenericReceiverVariants::Ipc(receiver) => Ok(receiver.try_recv()?),
            GenericReceiverVariants::Crossbeam(receiver) => {
                let msg = receiver.try_recv()?;
                Ok(msg.expect("Infallible"))
            },
        }
    }

    /// Blocks up to the specific duration attempting to receive a message.
    #[inline]
    pub fn try_recv_timeout(&self, timeout: Duration) -> Result<T, TryReceiveError> {
        match &self.0 {
            GenericReceiverVariants::Ipc(ipc_receiver) => {
                ipc_receiver.try_recv_timeout(timeout).map_err(|e| e.into())
            },
            GenericReceiverVariants::Crossbeam(receiver) => match receiver.recv_timeout(timeout) {
                Ok(Ok(value)) => Ok(value),
                Ok(Err(_)) => unreachable!("Infallable"),
                Err(RecvTimeoutError::Disconnected) => {
                    Err(TryReceiveError::ReceiveError(ReceiveError::Disconnected))
                },
                Err(RecvTimeoutError::Timeout) => Err(TryReceiveError::Empty),
            },
        }
    }

    /// Whether part of a message from another process has arrived and not all of it: see
    /// `IpcReceiver::has_begun_message`.
    pub fn has_begun_message(&self) -> bool {
        match &self.0 {
            GenericReceiverVariants::Ipc(receiver) => receiver.has_begun_message(),
            GenericReceiverVariants::Crossbeam(_) => false,
        }
    }

    /// Route to a crossbeam receiver, preserving any errors.
    ///
    /// For `Crossbeam` receivers this is a no-op, while for `Ipc` receivers
    /// this creates a route.
    #[inline]
    pub fn route_preserving_errors(self) -> RoutedReceiver<T>
    where
        T: Send + 'static,
    {
        match self.0 {
            GenericReceiverVariants::Ipc(ipc_receiver) => {
                let (crossbeam_sender, crossbeam_receiver) = crossbeam_channel::unbounded();
                let crossbeam_sender_clone = crossbeam_sender;
                ROUTER.add_typed_route(
                    ipc_receiver,
                    Box::new(move |message| {
                        let _ = crossbeam_sender_clone.send(message.map_err(|e| e.into()));
                    }),
                );
                crossbeam_receiver
            },
            GenericReceiverVariants::Crossbeam(receiver) => receiver,
        }
    }

    /// Like [`route_preserving_errors`](Self::route_preserving_errors), but **the queue has an
    /// end**: at most `bound` messages wait in it.
    ///
    /// The router of `route_preserving_errors` reads every message that arrives, at once, into a
    /// queue with no end, and a message that carries a sender (a reply) is then a file descriptor
    /// of the reading process, for as long as it waits. A thread that is slow, or that waits for
    /// an answer that a peer never reads, then has a queue that the peer fills with descriptors
    /// until the process has none left. Here, for an `Ipc` receiver, a thread of its own reads
    /// one message at a time and waits when the queue is full, so what has not been taken yet is
    /// bytes in the kernel's buffer of the channel and costs the reading process nothing.
    ///
    /// For a `Crossbeam` receiver this is a no-op (nothing crosses a process boundary). On Windows
    /// the handles of a message that has not been taken are in the first process already, and
    /// their number is bounded by the `ipc-channel` fork (`MOST_IN_TRANSIT_FOR_A_CHILD`).
    pub fn route_bounded(self, bound: usize) -> RoutedReceiver<T>
    where
        T: Send + 'static,
    {
        self.route_waiting(bound, None)
            .unwrap_or_else(|closed| closed)
    }

    /// As [`route_bounded`](Self::route_bounded), and **at most `bytes` wait in the queue**, shared
    /// memory counted (#719). One message that is larger waits alone, so none is refused.
    /// `None` if the thread that reads the channel cannot be started.
    pub fn route_bounded_bytes(self, bound: usize, bytes: usize) -> Option<RoutedReceiver<T>>
    where
        T: Send + 'static,
    {
        self.route_waiting(bound, Some(bytes)).ok()
    }

    /// `Err` if the reading thread cannot be started: it holds a receiver that is closed.
    fn route_waiting(
        self,
        bound: usize,
        bytes: Option<usize>,
    ) -> Result<RoutedReceiver<T>, RoutedReceiver<T>>
    where
        T: Send + 'static,
    {
        match self.0 {
            GenericReceiverVariants::Ipc(ipc_receiver) => {
                let bound = bound.max(1);
                // With a bound in bytes, this thread waits for both bounds itself and the queue
                // has none: only a queue without one is empty once its receiver is dropped, so
                // that the wait ends. A bounded one keeps its messages and their number.
                let (crossbeam_sender, crossbeam_receiver) = match bytes {
                    Some(_) => crossbeam_channel::unbounded(),
                    None => crossbeam_channel::bounded(bound),
                };
                let mut builder = std::thread::Builder::new().name("RouteBounded".to_owned());
                if REFUSE_READER_THREADS.get() {
                    // No system has room for such a stack, so the start fails as a real one does.
                    builder = builder.stack_size(usize::MAX >> 1);
                }
                let spawned = builder.spawn(move || {
                    // The sizes of what was put into the queue last. This thread alone puts
                    // into it, so the last `len` of them are of what waits there.
                    let mut sizes = VecDeque::new();
                    loop {
                        let mut size = 0;
                        let message = match ipc_receiver.recv_sized() {
                            Ok((message, its_size)) => {
                                size = its_size;
                                Ok(message)
                            },
                            // Every sender is gone, or the socket is: the end.
                            Err(IpcError::Disconnected | IpcError::Io(_)) => break,
                            // A message that does not read as what the channel carries is
                            // passed on as the error that it is, as `route_preserving_errors`
                            // does, and the next one is read.
                            Err(error) => Err(error.into()),
                        };
                        if let Some(bytes) = bytes {
                            // A queue that is dropped discards what waits in it, so this ends.
                            let mut pause = Duration::from_micros(20);
                            loop {
                                while sizes.len() > crossbeam_sender.len() {
                                    sizes.pop_front();
                                }
                                let waiting: usize = sizes.iter().sum();
                                let full_of_bytes =
                                    waiting != 0 && waiting.saturating_add(size) > bytes;
                                if sizes.len() < bound && !full_of_bytes {
                                    break;
                                }
                                std::thread::sleep(pause);
                                // A reader takes a few small messages in a moment, and waits
                                // for more if this thread sleeps long.
                                let longest = if full_of_bytes { 16_000 } else { 1_000 };
                                pause = (pause * 2).min(Duration::from_micros(longest));
                            }
                            sizes.push_back(size);
                        }
                        if crossbeam_sender.send(message).is_err() {
                            break;
                        }
                    }
                });
                if let Err(error) = spawned {
                    log::error!("Could not start a thread to read a channel ({error})");
                    return Err(crossbeam_receiver);
                }
                Ok(crossbeam_receiver)
            },
            GenericReceiverVariants::Crossbeam(receiver) => Ok(receiver),
        }
    }
}

thread_local! {
    static REFUSE_READER_THREADS: Cell<bool> = const { Cell::new(false) };
}

/// For tests: while set, the calling thread cannot start the thread that reads a channel for
/// [`GenericReceiver::route_bounded`] and [`GenericReceiver::route_bounded_bytes`].
#[doc(hidden)]
pub fn refuse_reader_threads(refuse: bool) {
    REFUSE_READER_THREADS.set(refuse);
}

impl<T> Serialize for GenericReceiver<T>
where
    T: for<'de> Deserialize<'de> + Serialize,
{
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match &self.0 {
            GenericReceiverVariants::Ipc(receiver) => {
                if answers::measuring() {
                    // Serializing a receiver takes its descriptor out of it. The answer that is
                    // being measured is sent afterwards, so a measure serializes the place of the
                    // descriptor (an index, as in the message) and leaves the receiver as it is.
                    answers::note_receiver();
                    return s.serialize_newtype_variant("GenericReceiver", 0, "Ipc", &0usize);
                }
                s.serialize_newtype_variant("GenericReceiver", 0, "Ipc", receiver)
            },
            GenericReceiverVariants::Crossbeam(receiver) => {
                if use_ipc() {
                    return Err(serde::ser::Error::custom(
                        "Crossbeam channel found in multiprocess mode!",
                    ));
                } // We know everything is in one address-space, so we can "serialize" the receiver by
                // sending a leaked Box pointer.
                let receiver_clone_addr =
                    Box::into_raw(Box::new(receiver.clone())) as *mut _ as usize;
                s.serialize_newtype_variant("GenericReceiver", 1, "Crossbeam", &receiver_clone_addr)
            },
        }
    }
}

struct GenericReceiverVisitor<T> {
    marker: PhantomData<T>,
}
impl<'de, T> serde::de::Visitor<'de> for GenericReceiverVisitor<T>
where
    T: for<'a> Deserialize<'a> + Serialize,
{
    type Value = GenericReceiver<T>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a GenericReceiver variant")
    }

    fn visit_enum<A>(self, data: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::EnumAccess<'de>,
    {
        #[derive(Deserialize)]
        enum GenericReceiverVariantNames {
            Ipc,
            Crossbeam,
        }

        let (variant_name, variant_data): (GenericReceiverVariantNames, _) = data.variant()?;

        match variant_name {
            GenericReceiverVariantNames::Ipc => variant_data
                .newtype_variant::<ipc_channel::ipc::IpcReceiver<T>>()
                .map(|receiver| GenericReceiver(GenericReceiverVariants::Ipc(receiver))),
            GenericReceiverVariantNames::Crossbeam => {
                if use_ipc() {
                    return Err(serde::de::Error::custom(
                        "Crossbeam channel found in multiprocess mode!",
                    ));
                }
                let addr = variant_data.newtype_variant::<usize>()?;
                let ptr = addr as *mut RoutedReceiver<T>;
                // SAFETY: We know we are in the same address space as the sender, so we can safely
                // reconstruct the Box.
                #[expect(unsafe_code)]
                let receiver = unsafe { Box::from_raw(ptr) };
                Ok(GenericReceiver(GenericReceiverVariants::Crossbeam(
                    *receiver,
                )))
            },
        }
    }
}

impl<'a, T> Deserialize<'a> for GenericReceiver<T>
where
    T: for<'de> Deserialize<'de> + Serialize,
{
    fn deserialize<D>(d: D) -> Result<GenericReceiver<T>, D::Error>
    where
        D: Deserializer<'a>,
    {
        d.deserialize_enum(
            "GenericReceiver",
            &["Ipc", "Crossbeam"],
            GenericReceiverVisitor {
                marker: PhantomData,
            },
        )
    }
}

/// Private helper function to create a crossbeam based channel.
///
/// Do NOT make this function public!
fn new_generic_channel_crossbeam<T>() -> (GenericSender<T>, GenericReceiver<T>)
where
    T: Serialize + for<'de> serde::Deserialize<'de>,
{
    let (tx, rx) = crossbeam_channel::unbounded();
    (
        GenericSender(GenericSenderVariants::Crossbeam(tx)),
        GenericReceiver(GenericReceiverVariants::Crossbeam(rx)),
    )
}

fn new_generic_channel_ipc<T>() -> Result<(GenericSender<T>, GenericReceiver<T>), std::io::Error>
where
    T: Serialize + for<'de> serde::Deserialize<'de>,
{
    ipc_channel::ipc::channel().map(|(tx, rx)| {
        (
            GenericSender(GenericSenderVariants::Ipc(tx)),
            GenericReceiver(GenericReceiverVariants::Ipc(rx)),
        )
    })
}

/// Sends a message over IPC to nobody, so that the calling thread's storage for sending exists from
/// now on. A thread that runs Boa does this before anything else (issue #1449).
///
/// What Boa's collector has left when a thread ends, it frees from the destructor of a thread-local,
/// and the `Drop` of a DOM object may send over IPC (a canvas, a WebGL context, a window's layout).
/// Thread-locals are destroyed in the reverse order of their first use. So `ipc-channel`'s must be
/// used before the heap is, or the send panics, inside a destructor, and the process aborts.
pub fn use_ipc_thread_storage() {
    if let Ok((sender, _receiver)) = ipc_channel::ipc::channel::<()>() {
        let _ = sender.send(());
    }
}

/// Creates a Servo channel that can select different channel implementations based on multiprocess
/// mode or not. If the scenario doesn't require message to pass process boundary, a simple
/// crossbeam channel is preferred.
pub fn channel<T>() -> Option<(GenericSender<T>, GenericReceiver<T>)>
where
    T: for<'de> Deserialize<'de> + Serialize,
{
    if use_ipc() {
        new_generic_channel_ipc().ok()
    } else {
        Some(new_generic_channel_crossbeam())
    }
}

#[cfg(test)]
mod thread_storage_tests {
    use std::cell::RefCell;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::{Arc, Mutex};

    use super::use_ipc_thread_storage;

    /// Sends over IPC when dropped, as the `Drop` of a DOM object may, and notes if it could.
    struct SendsWhenDropped(Arc<Mutex<Option<bool>>>);

    impl Drop for SendsWhenDropped {
        fn drop(&mut self) {
            let sent = catch_unwind(AssertUnwindSafe(|| {
                let (sender, _receiver) = ipc_channel::ipc::channel::<()>().unwrap();
                sender.send(()).unwrap();
            }));
            *self.0.lock().unwrap() = Some(sent.is_ok());
        }
    }

    thread_local! {
        /// Stands for a Boa heap: what it holds is dropped while the thread ends.
        static HEAP: RefCell<Option<SendsWhenDropped>> = const { RefCell::new(None) };
    }

    /// Runs a thread that uses the heap and then sends a message, as a script thread does, and
    /// says if the send from the heap's destructor worked.
    fn send_at_thread_end() -> Option<bool> {
        let result = Arc::new(Mutex::new(None));
        let in_thread = result.clone();
        std::thread::spawn(move || {
            use_ipc_thread_storage();
            HEAP.with(|heap| *heap.borrow_mut() = Some(SendsWhenDropped(in_thread)));
            let (sender, _receiver) = ipc_channel::ipc::channel::<()>().unwrap();
            sender.send(()).unwrap();
        })
        .join()
        .unwrap();
        *result.lock().unwrap()
    }

    #[test]
    fn a_drop_at_thread_end_can_send_after_use_ipc_thread_storage() {
        assert_eq!(send_at_thread_end(), Some(true));
    }
}

#[cfg(test)]
mod single_process_channel_tests {
    //! These unit-tests test that ipc_channel and crossbeam_channel Senders and Receivers
    //! can be sent over each other without problems in single-process mode.
    //! In multiprocess mode we exclusively use `ipc_channel` anyway, which is ensured due
    //! to `channel()` being the only way to construct `GenericSender` and Receiver pairs.
    use crate::generic_channel::{new_generic_channel_crossbeam, new_generic_channel_ipc};

    #[test]
    fn generic_crossbeam_can_send() {
        let (tx, rx) = new_generic_channel_crossbeam();
        tx.send(5).expect("Send failed");
        let val = rx.recv().expect("Receive failed");
        assert_eq!(val, 5);
    }

    #[test]
    fn generic_crossbeam_ping_pong() {
        let (tx, rx) = new_generic_channel_crossbeam();
        let (tx2, rx2) = new_generic_channel_crossbeam();

        tx.send(tx2).expect("Send failed");

        std::thread::scope(|s| {
            s.spawn(move || {
                let reply_sender = rx.recv().expect("Receive failed");
                reply_sender.send(42).expect("Sending reply failed");
            });
        });
        let res = rx2.recv().expect("Receive of reply failed");
        assert_eq!(res, 42);
    }

    #[test]
    fn generic_ipc_ping_pong() {
        let (tx, rx) = new_generic_channel_ipc().unwrap();
        let (tx2, rx2) = new_generic_channel_ipc().unwrap();

        tx.send(tx2).expect("Send failed");

        std::thread::scope(|s| {
            s.spawn(move || {
                let reply_sender = rx.recv().expect("Receive failed");
                reply_sender.send(42).expect("Sending reply failed");
            });
        });
        let res = rx2.recv().expect("Receive of reply failed");
        assert_eq!(res, 42);
    }

    #[test]
    fn send_crossbeam_sender_over_ipc_channel() {
        let (tx, rx) = new_generic_channel_ipc().unwrap();
        let (tx2, rx2) = new_generic_channel_crossbeam();

        tx.send(tx2).expect("Send failed");

        std::thread::scope(|s| {
            s.spawn(move || {
                let reply_sender = rx.recv().expect("Receive failed");
                reply_sender.send(42).expect("Sending reply failed");
            });
        });
        let res = rx2.recv().expect("Receive of reply failed");
        assert_eq!(res, 42);
    }

    #[test]
    fn send_generic_ipc_channel_over_crossbeam() {
        let (tx, rx) = new_generic_channel_crossbeam();
        let (tx2, rx2) = new_generic_channel_ipc().unwrap();

        tx.send(tx2).expect("Send failed");

        std::thread::scope(|s| {
            s.spawn(move || {
                let reply_sender = rx.recv().expect("Receive failed");
                reply_sender.send(42).expect("Sending reply failed");
            });
        });
        let res = rx2.recv().expect("Receive of reply failed");
        assert_eq!(res, 42);
    }

    #[test]
    fn send_crossbeam_receiver_over_ipc_channel() {
        let (tx, rx) = new_generic_channel_ipc().unwrap();
        let (tx2, rx2) = new_generic_channel_crossbeam();

        tx.send(rx2).expect("Send failed");
        tx2.send(42).expect("Send failed");

        std::thread::scope(|s| {
            s.spawn(move || {
                let another_receiver = rx.recv().expect("Receive failed");
                let res = another_receiver.recv().expect("Receive failed");
                assert_eq!(res, 42);
            });
        });
    }

    #[test]
    fn test_timeout_ipc() {
        let (tx, rx) = new_generic_channel_ipc().unwrap();
        let timeout_duration = std::time::Duration::from_secs(3);
        std::thread::spawn(move || {
            std::thread::sleep(timeout_duration - std::time::Duration::from_secs(1));
            assert!(tx.send(()).is_ok());
        });
        let received = rx.try_recv_timeout(timeout_duration);
        assert!(received.is_ok());
    }

    #[test]
    fn test_timeout_crossbeam() {
        let (tx, rx) = new_generic_channel_crossbeam();
        let timeout_duration = std::time::Duration::from_secs(3);
        std::thread::spawn(move || {
            std::thread::sleep(timeout_duration - std::time::Duration::from_secs(1));
            assert!(tx.send(()).is_ok());
        });
        let received = rx.try_recv_timeout(timeout_duration);
        assert!(received.is_ok());
    }
}

/// This tests need to be in here because they use the 'new_generic_channel_..' methods
#[cfg(test)]
mod generic_receiversets_tests {
    use std::time::Duration;

    use crate::generic_channel::generic_channelset::{
        GenericSelectionResult, create_crossbeam_receiver_set, create_ipc_receiver_set,
    };
    use crate::generic_channel::{new_generic_channel_crossbeam, new_generic_channel_ipc};

    #[test]
    fn test_ipc_side1() {
        let (snd1, recv1) = new_generic_channel_ipc().unwrap();
        let (snd2, recv2) = new_generic_channel_ipc().unwrap();

        // We keep the senders alive till all threads are done
        let snd1_c = snd1.clone();
        let snd2_c = snd2.clone();
        let mut set = create_ipc_receiver_set();
        let recv1_select_index = set.add(recv1);
        let _recv2_select_index = set.add(recv2);

        std::thread::spawn(move || {
            snd1_c.send(10).unwrap();
        });
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            let _ = snd2_c.send(20); // this might error with closed channel
        });

        let select_result = set.selector().select();
        let channel_result = select_result.first().unwrap();
        assert_eq!(
            *channel_result,
            GenericSelectionResult::MessageReceived(recv1_select_index, 10)
        );
    }

    #[test]
    fn test_ipc_side2() {
        let (snd1, recv1) = new_generic_channel_ipc().unwrap();
        let (snd2, recv2) = new_generic_channel_ipc().unwrap();

        // We keep the senders alive till all threads are done
        let snd1_c = snd1.clone();
        let snd2_c = snd2.clone();
        let mut set = create_ipc_receiver_set();
        let _recv1_select_index = set.add(recv1);
        let recv2_select_index = set.add(recv2);

        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            let _ = snd1_c.send(10);
        });
        std::thread::spawn(move || {
            snd2_c.send(20).unwrap();
        });

        let select_result = set.selector().select();
        let channel_result = select_result.first().unwrap();
        assert_eq!(
            *channel_result,
            GenericSelectionResult::MessageReceived(recv2_select_index, 20)
        );
    }

    #[test]
    fn test_crossbeam_side1() {
        let (snd1, recv1) = new_generic_channel_crossbeam();
        let (snd2, recv2) = new_generic_channel_crossbeam();

        // We keep the senders alive till all threads are done
        let snd1_c = snd1.clone();
        let snd2_c = snd2.clone();
        let mut set = create_crossbeam_receiver_set();
        let recv1_select_index = set.add(recv1);
        let _recv2_select_index = set.add(recv2);

        std::thread::spawn(move || {
            snd1_c.send(10).unwrap();
        });
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            let _ = snd2_c.send(20);
        });

        let select_result = set.selector().select();
        let channel_result = select_result.first().unwrap();
        assert_eq!(
            *channel_result,
            GenericSelectionResult::MessageReceived(recv1_select_index, 10)
        );
    }

    #[test]
    fn test_crossbeam_side2() {
        let (snd1, recv1) = new_generic_channel_crossbeam();
        let (snd2, recv2) = new_generic_channel_crossbeam();

        // We keep the senders alive till all threads are done
        let snd1_c = snd1.clone();
        let snd2_c = snd2.clone();
        let mut set = create_crossbeam_receiver_set();
        let _recv1_select_index = set.add(recv1);
        let recv2_select_index = set.add(recv2);

        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            let _ = snd1_c.send(10);
        });
        std::thread::spawn(move || {
            snd2_c.send(20).unwrap();
        });

        let select_result = set.selector().select();
        let channel_result = select_result.first().unwrap();
        assert_eq!(
            *channel_result,
            GenericSelectionResult::MessageReceived(recv2_select_index, 20)
        );
    }

    #[test]
    fn test_ipc_no_crash_on_disconnect() {
        // Test that we do not crash if a channel gets disconnected.
        // Channel 2 gets disconnected because snd2 gets moved into the thread and then falls out of scope
        let (snd1, recv1) = new_generic_channel_ipc().unwrap();
        let (snd2, recv2) = new_generic_channel_ipc().unwrap();

        // We keep the senders alive till all threads are done
        let snd1_c = snd1.clone();
        let mut set = create_ipc_receiver_set();
        let _recv1_select_index = set.add(recv1);
        let recv2_select_index = set.add(recv2);

        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            let _ = snd1_c.send(10);
        });
        std::thread::spawn(move || {
            snd2.send(20).unwrap();
        });
        std::thread::sleep(Duration::from_secs(1));
        let select_result = set.selector().select();
        let channel_result = select_result.first().unwrap();
        assert_eq!(
            *channel_result,
            GenericSelectionResult::MessageReceived(recv2_select_index, 20)
        );
    }

    #[test]
    fn test_crossbeam_no_crash_on_disconnect() {
        // Channel 2 gets disconnected because snd2 gets moved into the thread and then falls out of scope
        let (snd1, recv1) = new_generic_channel_crossbeam();
        let (snd2, recv2) = new_generic_channel_crossbeam();

        // We keep the senders alive till all threads are done
        let snd1_c = snd1.clone();
        let mut set = create_crossbeam_receiver_set();
        let _recv1_select_index = set.add(recv1);
        let recv2_select_index = set.add(recv2);

        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            let _ = snd1_c.send(10);
        });
        std::thread::spawn(move || {
            snd2.send(20).unwrap();
        });
        std::thread::sleep(Duration::from_secs(1));
        let select_result = set.selector().select();
        let channel_result = select_result.first().unwrap();
        assert_eq!(
            *channel_result,
            GenericSelectionResult::MessageReceived(recv2_select_index, 20)
        );
    }

    #[test]
    fn test_ipc_disconnect_correct_message() {
        // Test that we do not crash if a channel gets disconnected.
        let (snd1, recv1) = new_generic_channel_ipc().unwrap();
        let (snd2, recv2) = new_generic_channel_ipc().unwrap();

        // We keep the senders alive till all threads are done
        let snd1_c = snd1.clone();
        let mut set = create_ipc_receiver_set();
        let _recv1_select_index = set.add(recv1);
        let recv2_select_index = set.add(recv2);

        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            let _ = snd1_c.send(10);
        });
        std::thread::spawn(move || {
            drop(snd2);
        });

        let select_result = set.selector().select();
        let channel_result = select_result.first().unwrap();
        assert_eq!(
            *channel_result,
            GenericSelectionResult::ChannelClosed(recv2_select_index)
        );
    }

    #[test]
    fn test_crossbeam_disconnect_correct_messaget() {
        let (snd1, recv1) = new_generic_channel_crossbeam();
        let (snd2, recv2) = new_generic_channel_crossbeam();

        // We keep the senders alive till all threads are done
        let snd1_c = snd1.clone();
        let mut set = create_crossbeam_receiver_set();
        let _recv1_select_index = set.add(recv1);
        let recv2_select_index = set.add(recv2);

        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            let _ = snd1_c.send(10);
        });
        std::thread::spawn(move || {
            drop(snd2);
        });

        let select_result = set.selector().select();
        let channel_result = select_result.first().unwrap();
        assert_eq!(
            *channel_result,
            GenericSelectionResult::ChannelClosed(recv2_select_index)
        );
    }
}
