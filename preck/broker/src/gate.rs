// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A channel of a content process's own.
//!
//! Servo gives every content process copies of the same sending ends: the one to the network, the
//! ones to storage. The thread that receives cannot tell which process a message came from, and
//! so it cannot refuse a process anything (gap G7 of `docs/design/process-split.md`).
//!
//! A gate is a channel made for one process. The content process gets its sending end, in place
//! of the one that all of them shared. In the first process, a thread of the gate receives each
//! message, asks a rule whether this process may send it, and passes it on to the channel that
//! the network or storage reads, or answers a refusal.
//!
//! **Every sender that a message of the process carries is replaced as the gate reads it**, by a
//! sender that the first process answers into without waiting for the process (F31,
//! [`crate::answers`]): the threads that answer behind a gate (the constellation, the network,
//! storage, the fonts, painting, WebGL, the canvas) never wait for a process that does not read.

use std::any::Any;
use std::sync::Arc;
use std::thread;

use crossbeam_channel::{Receiver, bounded};
use net_traits::CoreResourceMsg;
use net_traits::blob_url_store::BlobUrlTransferGuard;
use preck_media::MediaProcessRequest;
use profile_traits::generic_callback::GenericCallback as ProfileCallback;
use profile_traits::mem;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{self, AnswerJob, GenericCallback, GenericSender};
use servo_canvas_traits::canvas::{CanvasCommand, CanvasMsg};
use servo_canvas_traits::webgl::WebGLMsg;
use webxr_api::RegistryMsg;

use crate::answers::PROCESS_HAS_ENDED;
use crate::budget::HeldDescriptors;
use crate::record::ProcessRecord;

/// Whether `message`, once its rule has passed it, has to reach its target even from a process
/// that has broken the rules since (#1334): the rule has taken something off the record, so the
/// clean-up at the end of the process no longer knows of it, and whoever holds it would keep it.
/// **A rule that takes something off the record, or off what the gate itself gives back when it
/// ends, names its message here** (painting has its own look, in `paint.rs`).
fn gives_back(message: &dyn Any) -> bool {
    if let Some((_, commands)) = message.downcast_ref::<CanvasMsg>() {
        return commands
            .iter()
            .any(|command| matches!(command, CanvasCommand::Destroy));
    }
    matches!(
        message.downcast_ref::<CoreResourceMsg>(),
        Some(
            CoreResourceMsg::RevokeTokenForFile(..) |
                CoreResourceMsg::RemoveCookieListener(..) |
                CoreResourceMsg::RemoveHistoryStates(..)
        )
    ) || matches!(
        message.downcast_ref::<WebGLMsg>(),
        Some(WebGLMsg::RemoveContext(..))
    ) || matches!(
        message.downcast_ref::<mem::ProfilerMsg>(),
        Some(mem::ProfilerMsg::UnregisterReporter(..))
    ) || matches!(
        message.downcast_ref::<MediaProcessRequest>(),
        Some(MediaProcessRequest::Lost { .. })
    ) || matches!(
        message.downcast_ref::<RegistryMsg>(),
        Some(RegistryMsg::RemoveDeviceChangeCallbacks(..))
    )
}

/// Make a channel for the content process that `record` stands for. What a content process sends
/// into the returned sender goes through `rule`, on a thread of its own, and then into `target`.
///
/// `rule` takes the message and returns it if it may go on. A rule that does not pass a message on
/// says so itself, with [`ProcessRecord::refuse`], and answers the sender if one is waiting.
///
/// The thread ends when every copy of the returned sender is gone: the content process's, which
/// goes with the process, and the first process's, which is dropped once the process has been
/// started. It ends too when the channel itself fails (`ReceiveError::Io`), and says so in the log;
/// a message that does not read is refused, and the thread reads on.
///
/// **Since #511 every gate reads its channel itself** ([`gate_direct`]): the senders that a
/// message carries can be replaced only by the thread that reads the message, and the IPC router
/// that this function used is one thread for every process. A gate that reads directly also has
/// no queue that a process can fill with descriptors of the first process.
pub fn gate<T, R>(
    record: &Arc<ProcessRecord>,
    channel: &'static str,
    target: GenericSender<T>,
    rule: R,
) -> GenericSender<T>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
    R: Fn(&Arc<ProcessRecord>, T) -> Option<T> + Send + 'static,
{
    gate_direct(record, channel, target, rule)
}

/// A channel of a content process's own, like [`gate`], that **reads its channel itself**, one
/// message at a time, and not through the IPC router.
///
/// The router reads every message that arrives at once, into a queue of its own that has no
/// end, and each message that carries a sender (a reply) is then a descriptor of the first
/// process. A gate that waits for something (an answer that a process never reads, a service that
/// has fallen behind) then has a queue that a process fills with descriptors, until the first
/// process has none left (found by the second review of #400, rounds 2 to 5, for the namespace
/// gate, and for the font gate in slice 2: 12 to 4,736 descriptors in 0.36 seconds). Read
/// directly, a message that the gate has not taken yet is bytes in the kernel's buffer of the
/// channel, which cost the first process nothing and which is as large as the socket makes it, so
/// the descriptors that the first process holds are those of the message in hand.
///
/// The thread that reads is also the one that replaces the senders of the message with the first
/// process's own (F31, [`crate::answers`]): it reads inside the process's scope.
///
/// **On Windows** a message that the gate has not taken yet is bytes in the pipe too, but its
/// handles are in the first process already, from the moment the process sent them (the table of
/// `ipc_channel::platform::broker`). There the direct read bounds the messages, and
/// `MOST_IN_TRANSIT_FOR_A_CHILD` of that module bounds the handles (#510).
pub fn gate_direct<T, R>(
    record: &Arc<ProcessRecord>,
    channel: &'static str,
    target: GenericSender<T>,
    rule: R,
) -> GenericSender<T>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
    R: Fn(&Arc<ProcessRecord>, T) -> Option<T> + Send + 'static,
{
    gate_direct_then(record, channel, target, rule, |_, _| {})
}

/// [`gate_direct`], and `finish` runs when the gate's thread ends: when every copy of the sender
/// is gone (the process has ended), or when `target` is. It is given the record and `target`, so
/// that what the process still held in the first process (a canvas, a context) can be let go of
/// there.
pub fn gate_direct_then<T, R, F>(
    record: &Arc<ProcessRecord>,
    channel: &'static str,
    target: GenericSender<T>,
    rule: R,
    finish: F,
) -> GenericSender<T>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
    R: Fn(&Arc<ProcessRecord>, T) -> Option<T> + Send + 'static,
    F: FnOnce(&Arc<ProcessRecord>, &GenericSender<T>) + Send + 'static,
{
    gate_direct_notify(record, channel, target, rule, finish, || {})
}

/// What a gate does with a message that a sender in it turned away (the process already has as
/// many senders that the first process answers into as it may, F31): the answer that the process
/// is owed for it, or `None` if nobody waits (the channel of the process closes when the message
/// is dropped). See [`Owed`].
pub type TurnedAway<T> = fn(T, &str) -> Option<Owed>;

/// **What waits for a message that was turned away** (#1628, #1731), for every gate that answers
/// one: the one sender that the answer is written into, and the answer. The rest of the message
/// is dropped before this is made. The queue of answers counts it as the size of what is written,
/// and the gate takes the sender's descriptor from the budget ([`gate_direct_inner`]). The
/// answer is written by the thread that serves the process's answers, never by the gate's own.
pub struct Owed {
    job: AnswerJob,
    bytes: usize,
}

impl Owed {
    /// `answers`, to be written into `sender`, one after the other.
    pub(crate) fn new<S, T, const N: usize>(sender: S, answers: [T; N]) -> Owed
    where
        S: SendAnswer<T> + Send + 'static,
        T: Serialize + Send + 'static,
    {
        let bytes = answers.iter().map(generic_channel::answer_size).sum();
        let job = Box::new(move || {
            for answer in answers {
                sender.send_answer(answer);
            }
        });
        Owed { job, bytes }
    }

    /// Write it here and now: for a message that a rule refuses, whose sender is one that was
    /// admitted, so that the send does not wait for the process.
    pub(crate) fn write(self) {
        (self.job)()
    }
}

/// The kinds of sender that a message answered by a gate carries. A send that fails has nobody
/// left to tell.
pub(crate) trait SendAnswer<T> {
    fn send_answer(&self, answer: T);
}

impl<T: Serialize + Send + 'static> SendAnswer<T> for GenericSender<T> {
    fn send_answer(&self, answer: T) {
        let _ = self.send(answer);
    }
}

impl<T> SendAnswer<T> for GenericCallback<T>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
{
    fn send_answer(&self, answer: T) {
        let _ = self.send(answer);
    }
}

impl<T> SendAnswer<T> for ProfileCallback<T>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
{
    fn send_answer(&self, answer: T) {
        let _ = self.send(answer);
    }
}

/// [`gate`], and a message that a sender in it turns away is answered with `turned_away` (a fetch
/// gets a network error). See [`TurnedAway`].
pub fn gate_answering<T, R>(
    record: &Arc<ProcessRecord>,
    channel: &'static str,
    target: GenericSender<T>,
    rule: R,
    turned_away: TurnedAway<T>,
) -> GenericSender<T>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
    R: Fn(&Arc<ProcessRecord>, T) -> Option<T> + Send + 'static,
{
    gate_direct_inner(
        record,
        channel,
        target,
        rule,
        |_, _| {},
        || {},
        Some(turned_away),
        None,
        None,
    )
    .unwrap_or_else(|why| failed(record, why))
}

/// Whether a message that was read after the record was closed, and was turned away because a
/// sender in it can no longer be answered into, is one that the process had the right to send: it
/// is then an honest message that comes late, dropped and not counted. It is the pure check of the
/// channel's rule; the message is dropped whatever it says (`&mut` for a check that needs the
/// message rewritten first).
pub(crate) type Late<T> = Box<dyn Fn(&ProcessRecord, &mut T) -> bool + Send>;

/// [`gate`], with `late` for the messages that are read after the record is closed ([`Late`]).
pub(crate) fn gate_late<T, R>(
    record: &Arc<ProcessRecord>,
    channel: &'static str,
    target: GenericSender<T>,
    rule: R,
    late: impl Fn(&ProcessRecord, &mut T) -> bool + Send + 'static,
) -> GenericSender<T>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
    R: Fn(&Arc<ProcessRecord>, T) -> Option<T> + Send + 'static,
{
    gate_direct_inner(
        record,
        channel,
        target,
        rule,
        |_, _| {},
        || {},
        None,
        Some(Box::new(late)),
        None,
    )
    .unwrap_or_else(|why| failed(record, why))
}

/// The claim on a `blob` URL that a message carries, if it carries one.
pub(crate) type ClaimOf<T> = fn(&T) -> Option<BlobUrlTransferGuard>;

/// [`gate_late`], for a channel whose messages can carry a claim on a `blob` URL.
pub(crate) fn gate_late_with_claims<T, R>(
    record: &Arc<ProcessRecord>,
    channel: &'static str,
    target: GenericSender<T>,
    rule: R,
    late: impl Fn(&ProcessRecord, &mut T) -> bool + Send + 'static,
    claim_of: ClaimOf<T>,
) -> GenericSender<T>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
    R: Fn(&Arc<ProcessRecord>, T) -> Option<T> + Send + 'static,
{
    gate_direct_inner(
        record,
        channel,
        target,
        rule,
        |_, _| {},
        || {},
        None,
        Some(Box::new(late)),
        Some(claim_of),
    )
    .unwrap_or_else(|why| failed(record, why))
}

/// [`gate_answering`] and [`gate_late`] together, `finish` runs as in [`gate_direct_then`], and
/// `passed` runs as in [`gate_direct_notify`].
#[expect(clippy::too_many_arguments)]
pub(crate) fn gate_answering_notify<T, R, F, N>(
    record: &Arc<ProcessRecord>,
    channel: &'static str,
    target: GenericSender<T>,
    rule: R,
    turned_away: TurnedAway<T>,
    late: impl Fn(&ProcessRecord, &mut T) -> bool + Send + 'static,
    finish: F,
    passed: N,
) -> GenericSender<T>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
    R: Fn(&Arc<ProcessRecord>, T) -> Option<T> + Send + 'static,
    F: FnOnce(&Arc<ProcessRecord>, &GenericSender<T>) + Send + 'static,
    N: Fn() + Send + 'static,
{
    gate_direct_inner(
        record,
        channel,
        target,
        rule,
        finish,
        passed,
        Some(turned_away),
        Some(Box::new(late)),
        None,
    )
    .unwrap_or_else(|why| failed(record, why))
}

/// [`gate_direct_then`], and `passed` runs on the gate's thread after each message that was sent
/// on to `target`. For a target that sleeps until it is woken (the WebXR registry of the main
/// thread, check 38): the wake must come after the message is in the target's channel, so that
/// the target finds it; a wake that the process made before the gate had passed the message on
/// would come too early.
pub fn gate_direct_notify<T, R, F, N>(
    record: &Arc<ProcessRecord>,
    channel: &'static str,
    target: GenericSender<T>,
    rule: R,
    finish: F,
    passed: N,
) -> GenericSender<T>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
    R: Fn(&Arc<ProcessRecord>, T) -> Option<T> + Send + 'static,
    F: FnOnce(&Arc<ProcessRecord>, &GenericSender<T>) + Send + 'static,
    N: Fn() + Send + 'static,
{
    // For the gates that a process is admitted with, before it has sent anything.
    gate_direct_inner(
        record, channel, target, rule, finish, passed, None, None, None,
    )
    .unwrap_or_else(|why| failed(record, why))
}

/// [`gate_direct_then`] for a gate that is made **because of a message of the process** (its
/// gates for file tokens and canvases): the process chooses when, so a first process that has no
/// descriptor or thread left says so and does not panic (#532).
pub(crate) fn try_gate_direct_then<T, R, F>(
    record: &Arc<ProcessRecord>,
    channel: &'static str,
    target: GenericSender<T>,
    rule: R,
    finish: F,
    late: Option<Late<T>>,
) -> Result<GenericSender<T>, String>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
    R: Fn(&Arc<ProcessRecord>, T) -> Option<T> + Send + 'static,
    F: FnOnce(&Arc<ProcessRecord>, &GenericSender<T>) + Send + 'static,
{
    gate_direct_inner(
        record,
        channel,
        target,
        rule,
        finish,
        || {},
        None,
        late,
        None,
    )
}

/// A gate that could not be made: the process is not to be started
/// ([`ProcessRecord::start_failure`]), and what is returned in its place leads nowhere.
pub(crate) fn failed<T: Serialize>(record: &ProcessRecord, why: String) -> GenericSender<T> {
    record.fail_start(why);
    GenericSender::dead()
}

/// How many answers to messages that were turned away may wait to be written, for each gate
/// (#1628). The gate reads no further until the process takes them.
const MOST_OWED_ANSWERS: usize = 256;

/// What such an answer holds open in the first process: the one sender that it is written into.
const DESCRIPTORS_OF_AN_OWED_ANSWER: usize = 1;

/// The place of an owed answer and its descriptor in the budget, given back when the answer's
/// job has run, or is dropped without running.
struct Place(Receiver<()>, #[expect(dead_code)] Option<HeldDescriptors>);

impl Drop for Place {
    fn drop(&mut self) {
        let _ = self.0.try_recv();
    }
}

// Each is a part of the gate that only some gates have.
#[allow(clippy::too_many_arguments)]
pub(crate) fn gate_direct_inner<T, R, F, N>(
    record: &Arc<ProcessRecord>,
    channel: &'static str,
    target: GenericSender<T>,
    rule: R,
    finish: F,
    passed: N,
    turned_away: Option<TurnedAway<T>>,
    late: Option<Late<T>>,
    claim_of: Option<ClaimOf<T>>,
) -> Result<GenericSender<T>, String>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
    R: Fn(&Arc<ProcessRecord>, T) -> Option<T> + Send + 'static,
    F: FnOnce(&Arc<ProcessRecord>, &GenericSender<T>) + Send + 'static,
    N: Fn() + Send + 'static,
{
    let (sender, receiver) = generic_channel::channel().ok_or_else(|| {
        format!("the first process could not make a channel for the {channel} gate")
    })?;
    let record = Arc::clone(record);
    let answers = record.answers().channel(channel);
    // A place for each answer that is owed for a message turned away and not written yet.
    let (owe, written) = bounded::<()>(MOST_OWED_ANSWERS);
    thread::Builder::new()
        .name(format!("Gate:{channel}"))
        .spawn(move || {
            loop {
                let received = {
                    // The senders in the message are read inside the gate's scope (F31). A sender
                    // that the scope will not admit leaves the message complete and marked.
                    let scope = answers.reading();
                    let received = match receiver.recv() {
                        Ok(message) => Ok(message),
                        // Every copy of the sender is gone: the process has ended.
                        Err(generic_channel::ReceiveError::Disconnected) => break,
                        // The channel itself has failed, not one message of it. It may never
                        // work again, and then every read fails at once: a gate that read on
                        // would keep a core busy for ever. So this is the end of it too.
                        Err(generic_channel::ReceiveError::Io(error)) => {
                            record.note_channel_failed(channel, &error);
                            break;
                        },
                        Err(error) => Err(error),
                    };
                    // The process is to be ended (check 50): what it sends is read, so that
                    // what it holds is let go of, and dropped (#1334).
                    if record.broke_the_rules() {
                        continue;
                    }
                    match (received, scope.turned_away()) {
                        (Ok(mut message), Some(why)) => {
                            // Only what was turned away because the process has ended: a
                            // message over a bound that the close overtakes is counted.
                            if why == PROCESS_HAS_ENDED &&
                                late.as_ref()
                                    .is_some_and(|late| late(&record, &mut message))
                            {
                                continue;
                            }
                            // Read whole, so every descriptor of it is held by `message`. Refused
                            // whole: nothing of it is passed on, and what is owed for it is
                            // written by the process's writer.
                            let mut wait_for = None;
                            let owed = turned_away.and_then(|answer| answer(message, &why)).map(
                                |Owed { job, bytes }| {
                                    // The job holds a sender that the process wrote, and so a
                                    // descriptor of the first process.
                                    let held = record
                                        .answers()
                                        .hold_descriptors(DESCRIPTORS_OF_AN_OWED_ANSWER)
                                        .ok();
                                    let (answered, gone) = bounded::<()>(0);
                                    // No descriptor left in the process's share: this one is
                                    // the descriptor of the message in hand, which the
                                    // budget's reserve allows for. So the gate reads no
                                    // further until it is written.
                                    if held.is_none() {
                                        wait_for = Some(gone);
                                    }
                                    // Waits while the process has not taken the ones before:
                                    // only this process's gate.
                                    let _ = owe.send(());
                                    let place = Place(written.clone(), held);
                                    let job: AnswerJob = Box::new(move || {
                                        let (_place, _answered) = (place, answered);
                                        job();
                                    });
                                    (job, bytes)
                                },
                            );
                            answers.refuse_whole(&record, "(turned away)", &why, owed);
                            // Nothing is sent on it: it closes when the job has run, or has
                            // been dropped.
                            if let Some(gone) = wait_for {
                                let _ = gone.recv();
                            }
                            continue;
                        },
                        (received, _) => received,
                    }
                };
                let message = match received {
                    Ok(message) => message,
                    Err(error) => {
                        // A message that does not read as what the channel carries is not
                        // passed on; the process that sent it is the one at fault.
                        record.refuse(channel, "(unreadable)", error.to_string());
                        continue;
                    },
                };
                let Some(message) = rule(&record, message) else {
                    continue;
                };
                // The rule may have waited, or have counted the last refusal itself.
                if record.broke_the_rules() && !gives_back(&message) {
                    continue;
                }
                // The message is written again to be passed on. A claim on a blob URL in it is
                // then the next one's: dropped here, this copy would revoke its token.
                let claim = claim_of.and_then(|claim_of| claim_of(&message));
                if target.send(message).is_err() {
                    // What the message was for has gone: the first process is shutting down.
                    break;
                }
                if let Some(claim) = claim {
                    claim.commit();
                }
                record.note_passed(channel);
                passed();
            }
            finish(&record, &target);
        })
        .map_err(|error| {
            format!("the first process could not start a thread for the {channel} gate: {error}")
        })?;
    Ok(sender)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use ipc_channel::ipc::IpcReceiver;
    use net_traits::blob_url_store::{
        BlobResolver, TransferableUrlWithBlobClaim, UrlWithBlobClaim,
    };
    use net_traits::filemanager_thread::{FileManagerThreadMsg, GetTokenForFileReply};
    use net_traits::{CoreResourceMsg, ResourceThreads};
    use serde::{Deserialize, Serialize};
    use servo_base::generic_channel::{GenericSender, channel};
    use servo_config::opts::{self, Opts};
    use servo_url::ServoUrl;
    use uuid::Uuid;

    use super::{gate_late, gate_late_with_claims};
    use crate::record::ProcessRecord;

    /// Gates work with several processes. The options are set once for the whole test program,
    /// whichever test comes first.
    fn several_processes() {
        static SET: std::sync::Once = std::sync::Once::new();
        SET.call_once(|| {
            opts::initialize_options(Opts {
                multiprocess: true,
                ..Default::default()
            });
        });
    }

    /// A message with a claim on a blob URL is written again to be passed on: the claim is the
    /// receiver's, and the gate's copy of it revokes nothing (#788).
    #[test]
    fn a_claim_on_a_blob_url_that_is_passed_on_is_not_revoked_by_the_gate() {
        several_processes();
        let record = ProcessRecord::quiet("claim");
        let blob = Uuid::new_v4();
        let address =
            ServoUrl::parse(&format!("blob:https://own.example/{blob}")).expect("an address");
        let (revoke_sender, revoked) = channel::<CoreResourceMsg>().expect("a channel");
        let (refresh_sender, refreshed) = channel::<CoreResourceMsg>().expect("a channel");
        let (to_the_file_manager, requests) = channel::<CoreResourceMsg>().expect("a channel");
        let network = std::thread::spawn(move || {
            let Ok(CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(_, reply))) =
                requests.recv()
            else {
                panic!("a request for a token");
            };
            reply
                .send(GetTokenForFileReply {
                    token: Some(Uuid::new_v4()),
                    revoke_sender,
                    refresh_sender,
                })
                .expect("the answer");
            let Ok(CoreResourceMsg::RefreshTokenForFile(request)) = refreshed.recv() else {
                panic!("a refresh");
            };
            let sent = Uuid::new_v4();
            request.new_token_sender.send(sent).expect("the answer");
            sent
        });
        let guard = BlobResolver {
            origin: address.origin(),
            resource_threads: &ResourceThreads::new(to_the_file_manager),
        }
        .acquire_blob_token_for(&address)
        .expect("a token");
        let claim = UrlWithBlobClaim::new(address, Some(guard)).into_transfer();
        let sent = network.join().expect("the network");

        let (target, port) = channel::<TransferableUrlWithBlobClaim>().expect("a channel");
        let gate = gate_late_with_claims(
            &record,
            "test",
            target,
            |_, message| Some(message),
            |_, _| true,
            |message| Some(message.transfer_guard()),
        );
        let guard = claim.transfer_guard();
        gate.send(claim).expect("the gate takes it");
        guard.commit();

        let passed_on = port
            .try_recv_timeout(Duration::from_secs(10))
            .ok()
            .expect("passed on");
        let revoked_token = |wait| match revoked.try_recv_timeout(wait).ok() {
            Some(CoreResourceMsg::RevokeTokenForFile(request)) => Some(request.token),
            _ => None,
        };
        // The first token, which the claim was made from, is revoked by its owner.
        assert_ne!(revoked_token(Duration::from_secs(10)), Some(sent));
        assert_eq!(revoked_token(Duration::from_millis(400)), None);
        drop(passed_on.into_url());
        assert_eq!(revoked_token(Duration::from_secs(10)), Some(sent));
    }

    #[derive(Deserialize, Serialize)]
    enum Ask {
        Plain(GenericSender<u32>),
        /// Never answered into, whether the process is there or not.
        Receiver(GenericSender<IpcReceiver<u32>>),
    }

    /// After the record is closed, a message is excused only if it was turned away because the
    /// process has ended, not for another reason (#780).
    #[test]
    fn a_message_turned_away_for_another_reason_is_counted_after_the_close() {
        several_processes();
        let record = ProcessRecord::quiet("turned away");
        let (target, port) = channel::<Ask>().expect("a channel");
        let gate = gate_late(
            &record,
            "test",
            target,
            |_, message| Some(message),
            |_, _| true,
        );
        record.close();
        gate.send(Ask::Plain(channel().expect("a channel").0))
            .expect("the gate takes it");
        gate.send(Ask::Receiver(channel().expect("a channel").0))
            .expect("the gate takes it");
        let began = Instant::now();
        while record.refused() == 0 {
            assert!(began.elapsed() < Duration::from_secs(10), "counted");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(record.refused(), 1, "{:?}", record.refusals());
        assert!(
            record.refusals()[0].reason.contains("IpcReceiver"),
            "{:?}",
            record.refusals()
        );
        assert!(
            port.try_recv_timeout(Duration::from_millis(300)).is_err(),
            "nothing is passed on"
        );
    }
}
