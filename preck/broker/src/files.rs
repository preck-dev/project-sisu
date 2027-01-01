// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The rules that the first process applies to what a content process asks the file manager for:
//! the blobs and files of an origin, the tokens that give access to a file, and the file picker
//! (F2 of `docs/design/process-broker.md`; checks 23 to 25).
//!
//! `check` has no wildcard arm: a new message of the file manager does not compile until someone
//! has said which of the three it is.

use std::sync::Arc;
use std::thread;

use embedder_traits::{EmbedderControlId, EmbedderControlResponse, FilePickerRequest};
use net_traits::blob_url_store::{
    BlobURLStoreError, BlobUrlTransferGuard, TransferableUrlWithBlobClaim,
};
use net_traits::filemanager_thread::{
    FileManagerThreadError, FileManagerThreadMsg, GetTokenForFileReply,
};
use net_traits::third_party::BlobPartition;
use net_traits::{BlobTokenRefreshRequest, BlobTokenRevocationRequest, CoreResourceMsg};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{self, GenericSender};
use servo_url::ImmutableOrigin;
use uuid::Uuid;

use crate::Refused;
use crate::budget::DESCRIPTORS_OF_A_CHANNEL;
use crate::gate::{Owed, try_gate_direct_then};
use crate::record::{ProcessRecord, Shown, TokenGates};

/// The channel's name in the log, for the two that carry the revoking and the refreshing of file
/// tokens (check 24). The messages that come in on the process's main channel to the network are
/// logged as `resource`.
pub const TOKEN_CHANNEL: &str = "file-token";

/// **Check 23, blobs and files.** The file manager keeps each blob and file with the origin that
/// made it, and answers only to that origin. The origin is the sender's to say, so a process may
/// name only an origin whose site it holds: the blobs of another site's origin are not its to
/// read, count, revoke or make. (A process that names a held origin still reaches only the
/// entries that were made for that origin, and only by their numbers, which are random.) An
/// opaque origin names no site.
fn blob_of_a_held_origin(
    record: &ProcessRecord,
    message: &'static str,
    origin: &ImmutableOrigin,
) -> Result<(), Refused> {
    if record.holds_site_of_origin(origin) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it named a blob or a file of {}, an origin whose site it does not hold (it holds {:?})",
            origin.ascii_serialization(),
            record.sites()
        ),
    ))
}

/// A blob URL is made for the site in the address field or for none (`net_traits::third_party`),
/// and the process says which: only one that a page of it has.
fn blob_url_of_a_page_it_has(
    record: &ProcessRecord,
    message: &'static str,
    origin: &ImmutableOrigin,
    partition: &BlobPartition,
) -> Result<(), Refused> {
    blob_of_a_held_origin(record, message, origin)?;
    if record.has_blob_partition(origin, partition) {
        return Ok(());
    }
    Err(Refused::asked_by_a_page(
        message,
        "it named a site in the address field that no page of it of that origin has".to_owned(),
    ))
}

/// **Check 24, file tokens.** A token gives access to one file for one fetch of its blob URL. A
/// process may revoke a token only if the first process gave it that one (in the answer to its
/// request for a token, or to its request to refresh one), and may refresh only the tokens of a
/// blob that it holds a token for: refreshing makes a new token for the blob, whatever its URL.
fn token_held(
    record: &ProcessRecord,
    message: &'static str,
    blob: Uuid,
    token: Uuid,
) -> Result<(), Refused> {
    if record.holds_token(blob, token) {
        return Ok(());
    }
    Err(token_not_given(record, message, blob, token))
}

fn token_not_given(
    record: &ProcessRecord,
    message: &'static str,
    blob: Uuid,
    token: Uuid,
) -> Refused {
    Refused::new(
        message,
        format!("it revoked token {token} of file {blob}, which the first process did not give it"),
    )
    .asked_by_a_page_if(record.has_forgotten_tokens())
}

fn blob_with_a_token(
    record: &ProcessRecord,
    message: &'static str,
    blob: Uuid,
) -> Result<(), Refused> {
    if record.holds_a_token_of(blob) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it refreshed the tokens of file {blob}, which the first process gave it none of"),
    )
    .asked_by_a_page_if(record.has_forgotten_tokens()))
}

/// A message on the channel that carries the revoking and refreshing of file tokens, which the
/// network reads on one channel of its own and which a content process reaches **only** through
/// the gates that it was given (`GetTokenForFile` hands them over). The same two messages on the
/// process's main channel to the network are for the same rule: the network ignores them there.
pub fn check_token_message(
    record: &ProcessRecord,
    message: &CoreResourceMsg,
) -> Result<(), Refused> {
    match message {
        CoreResourceMsg::RevokeTokenForFile(BlobTokenRevocationRequest { blob_id, token }) => {
            token_held(record, "RevokeTokenForFile", *blob_id, *token)
        },
        CoreResourceMsg::RefreshTokenForFile(BlobTokenRefreshRequest { blob_id, .. }) => {
            blob_with_a_token(record, "RefreshTokenForFile", *blob_id)
        },
        _ => Err(Refused::new(
            "(other)",
            "this channel carries only the revoking and refreshing of file tokens".to_owned(),
        )),
    }
}

/// **Check 25, the file picker.** A page's file input asks the file manager to show the picker
/// for a control of the page, and the file manager makes an entry for each file that the person
/// chose, for the origin that the request names. A process may ask only for a control of a page
/// that the constellation put into it, and for an origin whose site it holds.
///
/// **The paths.** The request has a flag, `accept_current_paths_for_testing`, that makes the
/// embedder answer at once with the files at the paths that the request names, without a picker:
/// WebDriver's "send keys" to a file input, and the test bindings, use it. A process that sets it
/// is given only the paths that a WebDriver session named for that page, by the first process's
/// own record (`ProcessRecord::name_files`, written by the constellation as it passes the command
/// to the page), and only once. A request without the flag names no paths: an honest engine sends
/// none, and the embedder's picker would offer them as already selected.
fn picker_of_a_page_of_the_process(
    record: &ProcessRecord,
    control: &EmbedderControlId,
    request: &FilePickerRequest,
) -> Result<(), Refused> {
    if !record.holds_pipeline_of(control.pipeline_id, control.webview_id) {
        return Err(Refused::new(
            "SelectFiles",
            format!(
                "it asked for a file picker for {:?} of {:?}, a page that the first process did \
                 not put in it",
                control.pipeline_id, control.webview_id
            ),
        )
        .asked_by_a_page_if(record.has_gone_from(control.pipeline_id, control.webview_id)));
    }
    // Check 44: the picker comes up in the window, which may show another site by now.
    if record.shown_page(control.pipeline_id, control.webview_id) == Shown::No {
        return Err(Refused::new(
            "SelectFiles",
            format!(
                "it asked for a file picker for {:?}, a page that {:?} does not show now (it was \
                 left, and is in the session history)",
                control.pipeline_id, control.webview_id
            ),
        ));
    }
    blob_of_a_held_origin(record, "SelectFiles", &request.origin)?;
    if !request.accept_current_paths_for_testing && !request.current_paths.is_empty() {
        return Err(Refused::new(
            "SelectFiles",
            format!(
                "it asked for a file picker with the files at {:?} already selected",
                request.current_paths
            ),
        ));
    }
    if !request.current_paths.is_empty() &&
        !record.names_files(control.pipeline_id, &request.current_paths)
    {
        return Err(Refused::new(
            "SelectFiles",
            format!(
                "it asked for the files at {:?} to be selected without a picker, and no WebDriver \
                 session named them for {:?}",
                request.current_paths, control.pipeline_id
            ),
        )
        .asked_by_a_page_if(record.may_select_files_for_testing()));
    }
    Ok(())
}

/// `message`, which [`check`] let by, is passed on: the paths that it names are used up.
pub(crate) fn use_up(record: &ProcessRecord, message: &FileManagerThreadMsg) {
    if let FileManagerThreadMsg::SelectFiles(control, request, _) = message &&
        !request.current_paths.is_empty()
    {
        record.use_up_named_files(control.pipeline_id);
    }
}

/// Whether the process that `record` stands for may send `message` to the file manager.
pub fn check(record: &ProcessRecord, message: &FileManagerThreadMsg) -> Result<(), Refused> {
    match message {
        FileManagerThreadMsg::SelectFiles(control, request, _) => {
            picker_of_a_page_of_the_process(record, control, request)
        },
        FileManagerThreadMsg::ReadFile(_, _, _, origin) => {
            blob_of_a_held_origin(record, "ReadFile", origin)
        },
        FileManagerThreadMsg::PromoteMemory(_, _, _, origin, partition) => {
            blob_url_of_a_page_it_has(record, "PromoteMemory", origin, partition)
        },
        FileManagerThreadMsg::AddSlicedURLEntry(_, _, _, _, origin, partition) => {
            blob_url_of_a_page_it_has(record, "AddSlicedURLEntry", origin, partition)
        },
        FileManagerThreadMsg::DecRef(_, origin, _) => {
            blob_of_a_held_origin(record, "DecRef", origin)
        },
        FileManagerThreadMsg::SetBlobURLPolicy(_, _, origin) => {
            blob_of_a_held_origin(record, "SetBlobURLPolicy", origin)
        },
        FileManagerThreadMsg::ActivateBlobURL(_, _, origin, partition) => {
            blob_url_of_a_page_it_has(record, "ActivateBlobURL", origin, partition)
        },
        FileManagerThreadMsg::RevokeBlobURL(_, origin, _, partition) => {
            blob_url_of_a_page_it_has(record, "RevokeBlobURL", origin, partition)
        },
        // A token for a blob URL: the file manager gives it to whoever names the file, and the
        // answer is what makes it the process's (see `interpose`). What the token may be used for
        // is the origin that the request names (check 7 and 23) and the file manager's own check.
        FileManagerThreadMsg::GetTokenForFile(..) => Ok(()),
        // Nothing sends this one: a token is revoked through the network's channel for tokens, and
        // the gate of that channel forgets the token (`pass_token_message`). Passed on here, the
        // file manager would revoke a token that the record still holds, and a refresh of it
        // would make the network panic. So it is refused, which keeps the record true.
        FileManagerThreadMsg::RevokeTokenForFile(..) => Err(Refused::new(
            "RevokeTokenForFile",
            "it revoked a file token through the file manager; a token is revoked through the \
             gate that the first process gave for it"
                .to_owned(),
        )),
        // The first process's own question: which sites have pages that made or hold the URL.
        FileManagerThreadMsg::PartitionsOfBlob(..) => Err(Refused::new(
            "PartitionsOfBlob",
            "it asked which pages a blob URL is open to, which only the first process asks"
                .to_owned(),
        )),
    }
}

/// Whether `message`, which [`check`] let by, comes too late to be passed on: it asks for a picker
/// for a page that has just been left, or for a frame that was made in one (check 44). It is
/// answered as if the person had chosen nothing, and not counted.
pub(crate) fn too_late(record: &ProcessRecord, message: &FileManagerThreadMsg) -> bool {
    match message {
        FileManagerThreadMsg::SelectFiles(control, ..) => {
            record.shown_page(control.pipeline_id, control.webview_id) != Shown::Now
        },
        FileManagerThreadMsg::ReadFile(..) |
        FileManagerThreadMsg::PromoteMemory(..) |
        FileManagerThreadMsg::AddSlicedURLEntry(..) |
        FileManagerThreadMsg::DecRef(..) |
        FileManagerThreadMsg::SetBlobURLPolicy(..) |
        FileManagerThreadMsg::ActivateBlobURL(..) |
        FileManagerThreadMsg::RevokeBlobURL(..) |
        FileManagerThreadMsg::GetTokenForFile(..) |
        FileManagerThreadMsg::RevokeTokenForFile(..) |
        FileManagerThreadMsg::PartitionsOfBlob(..) => false,
    }
}

/// What a message of the file manager that is not passed on is answered, so that what waits for
/// the answer does not wait for ever (or panic: some of the senders `expect` a reply).
pub(crate) fn refusal(message: FileManagerThreadMsg) -> Option<Owed> {
    let refused = || BlobURLStoreError::InvalidOrigin;
    match message {
        FileManagerThreadMsg::SelectFiles(_, _, callback) => Some(Owed::new(
            callback,
            [EmbedderControlResponse::FilePicker(None)],
        )),
        FileManagerThreadMsg::ReadFile(callback, ..) => Some(Owed::new(
            callback,
            [Err(FileManagerThreadError::BlobURLStoreError(refused()))],
        )),
        FileManagerThreadMsg::AddSlicedURLEntry(_, _, _, reply, _, _) => {
            Some(Owed::new(reply, [Err(refused())]))
        },
        FileManagerThreadMsg::DecRef(_, _, reply) |
        FileManagerThreadMsg::ActivateBlobURL(_, reply, ..) |
        FileManagerThreadMsg::RevokeBlobURL(_, _, reply, _) => {
            Some(Owed::new(reply, [Err(refused())]))
        },
        // Dropped: the reply channel closes, and the one that waits for the token sees that.
        FileManagerThreadMsg::GetTokenForFile(..) |
        FileManagerThreadMsg::PromoteMemory(..) |
        FileManagerThreadMsg::SetBlobURLPolicy(..) |
        FileManagerThreadMsg::RevokeTokenForFile(..) |
        FileManagerThreadMsg::PartitionsOfBlob(..) => None,
    }
}

/// The gates for revoking and refreshing the tokens of this process's files. They are made when the
/// first token is given, for the two channels that the file manager's reply names, and live as
/// long as the process's record keeps them. An error if the first process cannot make them.
fn token_gates(
    record: &Arc<ProcessRecord>,
    revoke: GenericSender<CoreResourceMsg>,
    refresh: GenericSender<CoreResourceMsg>,
) -> Result<TokenGates, String> {
    let make = |target| {
        try_gate_direct_then(
            record,
            TOKEN_CHANNEL,
            target,
            token_rule,
            |_, _| {},
            Some(Box::new(late_token)),
        )
    };
    record.token_gates_or_make(|| {
        Ok(TokenGates {
            revoke: make(revoke.clone())?,
            refresh: make(refresh.clone())?,
            network_revoke: revoke,
            network_refresh: refresh,
        })
    })
}

/// **Check 24, a claim that goes to a shared worker's manager.** A shared worker may be made from
/// a blob URL, and may run on when the page that made it has gone: the URL was resolved when the
/// page parsed it (File API, "blob URL entry"). The page sends its claim with the request to
/// connect, and the first process makes it the manager's: the token is taken from the page's
/// process and given to the manager's, which revokes and refreshes it through gates of its own,
/// whatever becomes of the page. Only a token that the page's process holds is handed over, and
/// no other.
///
/// `false` if the address holds a claim that the page's process was not given; the connection is
/// then not to be made.
pub fn hand_over_claim(
    page: &ProcessRecord,
    manager: &Arc<ProcessRecord>,
    url: &TransferableUrlWithBlobClaim,
) -> bool {
    url.with_claim(|claim| {
        // Taken in one step: a revocation that the page's gate passes on at the same time takes
        // the same token, and only one of the two gets it.
        let Some(gates) = page
            .token_gates()
            .filter(|_| page.take_token(claim.file_id, claim.token))
        else {
            page.refuse_as(
                TOKEN_CHANNEL,
                "ConnectSharedWorker",
                format!(
                    "it sent token {} of file {} to a shared worker, which the first process did \
                     not give it",
                    claim.token, claim.file_id
                ),
                !page.has_forgotten_tokens(),
            );
            return false;
        };
        // Without gates of its own the manager gets no claim (#532), and the page keeps it.
        let gates = match token_gates(manager, gates.network_revoke, gates.network_refresh) {
            Ok(gates) => gates,
            Err(reason) => {
                page.grant_token(claim.file_id, claim.token);
                manager.refuse_asked(TOKEN_CHANNEL, "ConnectSharedWorker", reason);
                return false;
            },
        };
        manager.grant_token(claim.file_id, claim.token);
        claim.set_channels(gates.revoke, gates.refresh);
        true
    })
    .unwrap_or(true)
}

/// **Check 24, a claim whose manager did not start** (issue #1143). What [`hand_over_claim`] made
/// the manager's is taken from it again, and the claim revokes and refreshes on the network's own
/// channels from here on: when the request with its address is dropped, the token is revoked.
/// The manager's gates would not pass that on, because its record is closed next. Call this
/// before the record is closed, which lets the gates go.
pub fn take_back_claim(manager: &ProcessRecord, claim: &BlobUrlTransferGuard) {
    claim.with_claim(|claim| {
        if let Some(gates) = manager
            .token_gates()
            .filter(|_| manager.take_token(claim.file_id, claim.token))
        {
            claim.set_channels(gates.network_revoke, gates.network_refresh);
        }
    });
}

fn late_token(record: &ProcessRecord, message: &mut CoreResourceMsg) -> bool {
    check_token_message(record, message).is_ok()
}

/// Make the answer to a request for a token go through the first process once more. The answer
/// holds the senders of the file manager's own channels for revoking and refreshing tokens, which
/// the process would use without any gate, and the token, which is the one that the process may
/// name from now on.
pub(crate) fn interpose(
    record: &Arc<ProcessRecord>,
    blob: Uuid,
    reply: GenericSender<GetTokenForFileReply>,
) -> Result<GenericSender<GetTokenForFileReply>, Refused> {
    let thread_record = Arc::clone(record);
    interpose_answer(
        record,
        "GetTokenForFile",
        move |mut answer: GetTokenForFileReply| {
            let record = thread_record;
            // Without its gates the process gets nothing: never the file manager's own senders.
            let file_manager = answer.revoke_sender.clone();
            let gates = match token_gates(&record, answer.revoke_sender, answer.refresh_sender) {
                Ok(gates) => gates,
                Err(reason) => {
                    // Nobody else would revoke the token, and the blob would stay in memory.
                    if let Some(token) = answer.token {
                        let request = BlobTokenRevocationRequest {
                            token,
                            blob_id: blob,
                        };
                        let _ = file_manager.send(CoreResourceMsg::RevokeTokenForFile(request));
                    }
                    record.refuse_asked(TOKEN_CHANNEL, "GetTokenForFile", reason);
                    return;
                },
            };
            if let Some(token) = answer.token {
                record.grant_token(blob, token);
            }
            answer.revoke_sender = gates.revoke;
            answer.refresh_sender = gates.refresh;
            let _ = reply.send(answer);
        },
    )
}

/// A channel of the first process whose one answer is given to `answered`, on a thread of its
/// own. Its descriptors are in the budget until the thread ends (#532). A first process that has
/// no descriptor or thread left refuses: the process chooses when this is called.
fn interpose_answer<T, F>(
    record: &Arc<ProcessRecord>,
    message: &'static str,
    answered: F,
) -> Result<GenericSender<T>, Refused>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
    F: FnOnce(T) + Send + 'static,
{
    let descriptors = record
        .answers()
        .hold_descriptors(DESCRIPTORS_OF_A_CHANNEL)
        .map_err(|reason| Refused::asked_by_a_page(message, reason))?;
    let Some((sender, receiver)) = generic_channel::channel::<T>() else {
        return Err(Refused::asked_by_a_page(
            message,
            "the first process could not make a channel for the answer".to_owned(),
        ));
    };
    thread::Builder::new()
        .name("Gate:file-token".to_owned())
        .spawn(move || {
            let _descriptors = descriptors;
            if let Ok(answer) = receiver.recv() {
                answered(answer);
            }
        })
        .map_err(|error| {
            Refused::asked_by_a_page(
                message,
                format!("the first process could not start a thread for it: {error}"),
            )
        })?;
    Ok(sender)
}

/// Make the answer to a request to refresh a token go through the first process once more, so
/// that the new token is one that the process holds.
fn interpose_refresh(
    record: &Arc<ProcessRecord>,
    blob: Uuid,
    reply: GenericSender<Uuid>,
) -> Result<GenericSender<Uuid>, Refused> {
    let thread_record = Arc::clone(record);
    interpose_answer(record, "RefreshTokenForFile", move |token: Uuid| {
        thread_record.grant_token(blob, token);
        let _ = reply.send(token);
    })
}

/// The rule of the gates of file tokens, and what the process's main channel does with the same
/// two messages: pass a revocation of a token that the process holds (and forget the token), and a
/// refresh of the tokens of a blob that it holds one of (and hold the new token).
pub(crate) fn token_rule(
    record: &Arc<ProcessRecord>,
    message: CoreResourceMsg,
) -> Option<CoreResourceMsg> {
    match check_token_message(record, &message).and_then(|()| pass_token_message(record, message)) {
        Ok(message) => Some(message),
        Err(refused) => {
            record.turn_away(TOKEN_CHANNEL, &refused);
            None
        },
    }
}

/// What is done when a message about a token is passed on: a revoked token is taken from the
/// process, and the token that a refresh makes is the process's. A revocation of a token that has
/// gone since it was checked (it was handed to a shared worker) is refused.
pub(crate) fn pass_token_message(
    record: &Arc<ProcessRecord>,
    message: CoreResourceMsg,
) -> Result<CoreResourceMsg, Refused> {
    Ok(match message {
        CoreResourceMsg::RevokeTokenForFile(request) => {
            if !record.take_token(request.blob_id, request.token) {
                return Err(token_not_given(
                    record,
                    "RevokeTokenForFile",
                    request.blob_id,
                    request.token,
                ));
            }
            CoreResourceMsg::RevokeTokenForFile(request)
        },
        CoreResourceMsg::RefreshTokenForFile(BlobTokenRefreshRequest {
            blob_id,
            new_token_sender,
        }) => CoreResourceMsg::RefreshTokenForFile(BlobTokenRefreshRequest {
            blob_id,
            new_token_sender: interpose_refresh(record, blob_id, new_token_sender)?,
        }),
        other => other,
    })
}
