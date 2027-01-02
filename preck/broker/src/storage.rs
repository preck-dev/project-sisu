// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The rules that the first process applies to what a content process asks storage for: the
//! origin of every question, and the bottles of the client-storage thread.
//!
//! Each `check` has no wildcard arm, as in `resource.rs`.

use std::sync::Arc;
use std::thread;

use crossbeam_channel::{Sender, bounded};
use servo_base::generic_channel::{self, GenericCallback, GenericSender, SendError};
use servo_base::id::WebViewId;
use servo_url::ImmutableOrigin;
use storage_traits::cache_storage::{CacheStorageThreadMessage, CacheStorageThreadResponse};
use storage_traits::client_storage::connection::{
    Request, StorageManagerRequest, ToBackend, ToClient,
};
use storage_traits::client_storage::{
    ClientStorageThreadHandle, ClientStorageThreadMessage, StorageProxyMap,
};
use storage_traits::indexeddb::{
    AsyncOperation, AsyncReadOnlyOperation, AsyncReadWriteOperation, AsyncSchemaOperation,
    BackendError, ConnectionMsg, IndexedDBThreadMsg, SyncOperation, TxnCompleteMsg,
};
use storage_traits::webstorage_thread::WebStorageThreadMsg;

use crate::Refused;
use crate::budget::{DESCRIPTORS_OF_A_CHANNEL, HeldDescriptors, Slot};
use crate::gate::Owed;
use crate::record::{MOST_STORAGE_CONNECTIONS, ProcessRecord};

pub const WEB_STORAGE: &str = "web-storage";
pub const INDEXED_DB: &str = "indexed-db";
pub const CLIENT_STORAGE: &str = "client-storage";
pub const CACHE_STORAGE: &str = "cache-storage";

/// **Check 2, storage.** A process may ask for the storage of an origin only if it holds the
/// origin's site. An opaque origin names no site.
fn storage_of(
    record: &ProcessRecord,
    message: &'static str,
    origin: &ImmutableOrigin,
) -> Result<(), Refused> {
    if record.holds_site_of_origin(origin) {
        // An honest embedded document asks only if an exception was removed since its load
        // (`GlobalScope::is_embedded`).
        if record.shows_only_embedded(origin) {
            return Err(Refused::asked_by_a_page(
                message,
                format!(
                    "it asked for the storage of {}, which only embedded pages of it show",
                    origin.ascii_serialization()
                ),
            ));
        }
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it asked for the storage of {}, whose site it does not hold (it holds {:?})",
            origin.ascii_serialization(),
            record.sites()
        ),
    ))
}

/// **Check 3, bottles.** The client-storage thread names what it stores by a number, a bottle. A
/// process may name a bottle only if the first process gave it that one, when it asked for the
/// bottle of an origin that it holds.
fn bottle_of(record: &ProcessRecord, message: &'static str, bottle_id: i64) -> Result<(), Refused> {
    if record.holds_bottle(bottle_id) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it named storage bottle {bottle_id}, which the first process did not give it"),
    ))
}

/// **Check 22, the copy of session storage.** The session storage of a web view belongs to its tab,
/// and a copy **replaces** the whole storage of the destination, for every origin in it. Holding a
/// page of both web views is not enough (a frame of another site sits in the victim's tab). The
/// constellation allows one copy for a window that a page opened: from the web view of the opener
/// into the web view that it has just made, in the process of the opener
/// ([`ProcessRecord::allow_session_storage_copy`]). Any other copy is refused, and a copy is
/// made once.
fn copy_that_the_constellation_allowed(
    record: &ProcessRecord,
    message: &'static str,
    src: WebViewId,
    dest: WebViewId,
) -> Result<(), Refused> {
    if record.may_copy_session_storage(src, dest) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it asked for the session storage of {src:?} to be copied into {dest:?}, which is not \
             a window that a page of this process has just opened from it (or it has copied it \
             already)"
        ),
    ))
}

/// **Check 6, what is not a content process's to send.**
fn first_process_only(message: &'static str) -> Result<(), Refused> {
    Err(Refused::new(
        message,
        "only the first process sends this message".to_owned(),
    ))
}

// ---------------------------------------------------------------------------------------------
// Web storage: `localStorage` and `sessionStorage`.

pub fn check_web_storage(
    record: &ProcessRecord,
    message: &WebStorageThreadMsg,
) -> Result<(), Refused> {
    match message {
        WebStorageThreadMsg::Length(_, _, _, origin) => storage_of(record, "Length", origin),
        WebStorageThreadMsg::Key(_, _, _, origin, _) => storage_of(record, "Key", origin),
        WebStorageThreadMsg::Keys(_, _, _, origin) => storage_of(record, "Keys", origin),
        WebStorageThreadMsg::GetItem(_, _, _, origin, _) => storage_of(record, "GetItem", origin),
        WebStorageThreadMsg::SetItem(_, _, _, origin, _, _) => {
            storage_of(record, "SetItem", origin)
        },
        WebStorageThreadMsg::RemoveItem(_, _, _, origin, _) => {
            storage_of(record, "RemoveItem", origin)
        },
        WebStorageThreadMsg::Clear(_, _, _, origin) => storage_of(record, "Clear", origin),

        WebStorageThreadMsg::ListOrigins(..) => first_process_only("ListOrigins"),
        WebStorageThreadMsg::ClearDataForSites(..) => first_process_only("ClearDataForSites"),
        WebStorageThreadMsg::Exit(_) => first_process_only("Exit"),
        WebStorageThreadMsg::EndPrivateSession => first_process_only("EndPrivateSession"),
        WebStorageThreadMsg::CollectMemoryReport(_) => first_process_only("CollectMemoryReport"),

        // Copies the session storage of one top-level page into another: only for a window that a
        // page of the process has just opened (check 22).
        WebStorageThreadMsg::Clone { src, dest, .. } => {
            copy_that_the_constellation_allowed(record, "Clone", *src, *dest)
        },
    }
}

/// Answer a web-storage message that was not passed on, as a storage that is empty and cannot be
/// written would.
pub fn answer_web_storage_refusal(message: WebStorageThreadMsg) {
    match message {
        WebStorageThreadMsg::Length(reply, ..) => {
            let _ = reply.send(0);
        },
        WebStorageThreadMsg::Key(reply, ..) => {
            let _ = reply.send(None);
        },
        WebStorageThreadMsg::Keys(reply, ..) => {
            let _ = reply.send(Vec::new());
        },
        WebStorageThreadMsg::GetItem(reply, ..) => {
            let _ = reply.send(None);
        },
        WebStorageThreadMsg::SetItem(reply, ..) => {
            let _ = reply.send(Err(()));
        },
        WebStorageThreadMsg::RemoveItem(reply, ..) => {
            let _ = reply.send(None);
        },
        WebStorageThreadMsg::Clear(reply, ..) => {
            let _ = reply.send(false);
        },
        // The page that opened the window waits for the copy.
        WebStorageThreadMsg::Clone { sender, .. } => {
            let _ = sender.send(());
        },
        _ => {},
    }
}

pub fn web_storage_rule(
    record: &Arc<ProcessRecord>,
    message: WebStorageThreadMsg,
) -> Option<WebStorageThreadMsg> {
    let checked = check_web_storage(record, &message).and_then(|()| match &message {
        // The copy that the constellation allowed is made once: the permission is used up here,
        // where the message is passed on (`check_web_storage` only looks).
        WebStorageThreadMsg::Clone { src, dest, .. }
            if !record.use_up_session_storage_copy(*src, *dest) =>
        {
            copy_that_the_constellation_allowed(record, "Clone", *src, *dest)
        },
        _ => Ok(()),
    });
    match checked {
        Ok(()) => Some(message),
        Err(refused) => {
            record.turn_away(WEB_STORAGE, &refused);
            answer_web_storage_refusal(message);
            None
        },
    }
}

// ---------------------------------------------------------------------------------------------
// IndexedDB.

fn check_sync_operation(record: &ProcessRecord, operation: &SyncOperation) -> Result<(), Refused> {
    match operation {
        SyncOperation::GetDatabases(_, storage_key) => {
            storage_of(record, "GetDatabases", storage_key.origin())
        },
        SyncOperation::UpgradeVersion(_, origin, ..) => {
            storage_of(record, "UpgradeVersion", origin)
        },
        SyncOperation::GetObjectStore(_, origin, ..) => {
            storage_of(record, "GetObjectStore", origin)
        },
        SyncOperation::Commit(_, origin, ..) => storage_of(record, "Commit", origin),
        SyncOperation::Abort(_, origin, ..) => storage_of(record, "Abort", origin),
        SyncOperation::UpgradeTransactionFinished { origin, .. } => {
            storage_of(record, "UpgradeTransactionFinished", origin)
        },
        SyncOperation::RequestHandled { origin, .. } => {
            storage_of(record, "RequestHandled", origin)
        },
        SyncOperation::CreateTransaction { origin, .. } => {
            storage_of(record, "CreateTransaction", origin)
        },
        SyncOperation::TxnMaybeCommit { origin, .. } => {
            storage_of(record, "TxnMaybeCommit", origin)
        },
        SyncOperation::TransactionFinished { origin, .. } => {
            storage_of(record, "TransactionFinished", origin)
        },
        SyncOperation::CloseDatabase(origin, ..) => storage_of(record, "CloseDatabase", origin),
        SyncOperation::OpenDatabase(_, storage_key, _, _, _, proxy) => {
            storage_of(record, "OpenDatabase", storage_key.origin())?;
            bottle_of(record, "OpenDatabase", proxy.bottle_id)
        },
        SyncOperation::DeleteDatabase(_, storage_key, _, _, proxy) => {
            storage_of(record, "DeleteDatabase", storage_key.origin())?;
            bottle_of(record, "DeleteDatabase", proxy.bottle_id)
        },
        SyncOperation::Version(_, origin, _) => storage_of(record, "Version", origin),
        // It names no bottle: the thread takes the one that each request to open came with, which
        // was checked then.
        SyncOperation::AbortPendingUpgrades { origin, .. } => {
            storage_of(record, "AbortPendingUpgrades", origin)
        },
        SyncOperation::NotifyEndOfVersionChange { origin, .. } => {
            storage_of(record, "NotifyEndOfVersionChange", origin)
        },
        SyncOperation::Exit(_) => first_process_only("Exit"),
    }
}

pub fn check_indexed_db(
    record: &ProcessRecord,
    message: &IndexedDBThreadMsg,
) -> Result<(), Refused> {
    match message {
        IndexedDBThreadMsg::EndPrivateSession => first_process_only("EndPrivateSession"),
        // Has chosen sites deleted; only a thread of the first process chooses.
        IndexedDBThreadMsg::MakeRoom(_) => first_process_only("MakeRoom"),
        IndexedDBThreadMsg::ClearDataForSites { .. } => first_process_only("ClearDataForSites"),
        IndexedDBThreadMsg::Sync(operation) => check_sync_operation(record, operation),
        IndexedDBThreadMsg::Async(origin, ..) => storage_of(record, "Async", origin),
        IndexedDBThreadMsg::AsyncSchemaOperation { origin, .. } => {
            storage_of(record, "AsyncSchemaOperation", origin)
        },
        IndexedDBThreadMsg::EngineTxnBatchComplete { origin, .. } => {
            storage_of(record, "EngineTxnBatchComplete", origin)
        },
        IndexedDBThreadMsg::CollectMemoryReport(_) => first_process_only("CollectMemoryReport"),
    }
}

pub fn indexed_db_rule(
    record: &Arc<ProcessRecord>,
    message: IndexedDBThreadMsg,
) -> Option<IndexedDBThreadMsg> {
    match check_indexed_db(record, &message) {
        // A request beyond what the gate may hold open is answered at once (#1628). The sender
        // is the first process's own here, so this thread does not wait for the process.
        Ok(())
            if matches!(message, IndexedDBThreadMsg::Async(..)) &&
                record.answers().channel(INDEXED_DB).nearly_full() =>
        {
            if let IndexedDBThreadMsg::Async(.., operation) = message {
                operation.notify_error(BackendError::QuotaExceeded);
            }
            record.refuse_asked(
                INDEXED_DB,
                "Async",
                "it has too many IndexedDB requests under way at once".to_owned(),
            );
            None
        },
        Ok(()) => Some(message),
        // Dropped: the reply channel in the message closes, and what waits for it sees that.
        Err(refused) => {
            record.turn_away(INDEXED_DB, &refused);
            None
        },
    }
}

/// What the process is owed for an IndexedDB message that was turned away (#1628): an error for
/// whatever waits, as nothing else tells a page that no answer is coming. The senders are the
/// ones that the process wrote, so the job is for the thread that writes its answers.
///
/// The job keeps the one sender that it writes into and what it writes there, and nothing else
/// of the message: a value to store, names and the storage handle are dropped here.
pub fn answer_indexed_db_turned_away(message: IndexedDBThreadMsg, _: &str) -> Option<Owed> {
    let error = BackendError::QuotaExceeded;
    match message {
        IndexedDBThreadMsg::Sync(operation) => answer_sync_turned_away(operation, error),
        IndexedDBThreadMsg::Async(.., operation) => match operation {
            AsyncOperation::ReadOnly(operation) |
            AsyncOperation::ReadOnlyIndex { operation, .. } => Some(match operation {
                AsyncReadOnlyOperation::GetKey { callback, .. } => {
                    Owed::new(callback, [Err(error)])
                },
                AsyncReadOnlyOperation::GetItem { callback, .. } => {
                    Owed::new(callback, [Err(error)])
                },
                AsyncReadOnlyOperation::GetAllKeys { callback, .. } => {
                    Owed::new(callback, [Err(error)])
                },
                AsyncReadOnlyOperation::GetAllItems { callback, .. } => {
                    Owed::new(callback, [Err(error)])
                },
                AsyncReadOnlyOperation::Count { callback, .. } => Owed::new(callback, [Err(error)]),
                AsyncReadOnlyOperation::Iterate { callback, .. } => {
                    Owed::new(callback, [Err(error)])
                },
            }),
            AsyncOperation::ReadWrite(operation) => Some(match operation {
                AsyncReadWriteOperation::PutItem { callback, .. } => {
                    Owed::new(callback, [Err(error)])
                },
                AsyncReadWriteOperation::RemoveItem { callback, .. } => {
                    Owed::new(callback, [Err(error)])
                },
                AsyncReadWriteOperation::FillIndex { callback, .. } => {
                    Owed::new(callback, [Err(error)])
                },
                AsyncReadWriteOperation::Clear(callback) => Owed::new(callback, [Err(error)]),
            }),
            AsyncOperation::Schema(operation) => Some(owed_for_schema(operation, error)),
        },
        IndexedDBThreadMsg::AsyncSchemaOperation { operation, .. } => {
            Some(owed_for_schema(operation, error))
        },
        IndexedDBThreadMsg::EndPrivateSession |
        IndexedDBThreadMsg::ClearDataForSites { .. } |
        IndexedDBThreadMsg::MakeRoom(_) |
        IndexedDBThreadMsg::EngineTxnBatchComplete { .. } |
        IndexedDBThreadMsg::CollectMemoryReport(_) => None,
    }
}

fn answer_sync_turned_away(operation: SyncOperation, error: BackendError) -> Option<Owed> {
    Some(match operation {
        SyncOperation::GetDatabases(sender, _) => Owed::new(sender, [Err(error)]),
        SyncOperation::UpgradeVersion(sender, ..) | SyncOperation::Version(sender, ..) => {
            Owed::new(sender, [Err(error)])
        },
        SyncOperation::GetObjectStore(sender, ..) => Owed::new(sender, [Err(error)]),
        SyncOperation::Commit(sender, origin, db_name, txn) |
        SyncOperation::Abort(sender, origin, db_name, txn) => Owed::new(
            sender,
            [TxnCompleteMsg {
                origin,
                db_name,
                txn,
                result: Err(error),
            }],
        ),
        SyncOperation::CreateTransaction { sender, .. } => Owed::new(sender, [Err(error)]),
        SyncOperation::OpenDatabase(sender, _, name, _, id, _) => {
            Owed::new(sender, [ConnectionMsg::DatabaseError { name, id, error }])
        },
        SyncOperation::DeleteDatabase(sender, ..) => Owed::new(sender, [Err(error)]),
        // Nothing waits for these.
        SyncOperation::UpgradeTransactionFinished { .. } |
        SyncOperation::RequestHandled { .. } |
        SyncOperation::TxnMaybeCommit { .. } |
        SyncOperation::TransactionFinished { .. } |
        SyncOperation::CloseDatabase(..) |
        SyncOperation::AbortPendingUpgrades { .. } |
        SyncOperation::NotifyEndOfVersionChange { .. } |
        SyncOperation::Exit(_) => return None,
    })
}

fn owed_for_schema(operation: AsyncSchemaOperation, error: BackendError) -> Owed {
    match operation {
        AsyncSchemaOperation::CreateIndex { callback, .. } |
        AsyncSchemaOperation::RenameIndex { callback, .. } |
        AsyncSchemaOperation::DeleteIndex { callback, .. } |
        AsyncSchemaOperation::CreateObjectStore { callback, .. } |
        AsyncSchemaOperation::RenameObjectStore { callback, .. } |
        AsyncSchemaOperation::DeleteObjectStore { callback } => Owed::new(callback, [error]),
    }
}

// ---------------------------------------------------------------------------------------------
// Client storage: the thread that hands out bottles.

pub fn check_client_storage(
    record: &ProcessRecord,
    message: &ClientStorageThreadMessage,
) -> Result<(), Refused> {
    match message {
        ClientStorageThreadMessage::ObtainBottleMap { storage_key, .. } => {
            storage_of(record, "ObtainBottleMap", storage_key.origin())
        },
        ClientStorageThreadMessage::CreateDatabase { bottle_id, .. } => {
            bottle_of(record, "CreateDatabase", *bottle_id)
        },
        ClientStorageThreadMessage::DeleteDatabase { bottle_id, .. } => {
            bottle_of(record, "DeleteDatabase", *bottle_id)
        },
        // Sent after an authority such as the constellation approves a key for a new connection;
        // a content process does not approve its own.
        ClientStorageThreadMessage::NewConnection { .. } => first_process_only("NewConnection"),
        // What the person clears and sees: every site's.
        ClientStorageThreadMessage::DatabaseOrigins { .. } => first_process_only("DatabaseOrigins"),
        ClientStorageThreadMessage::DeleteDatabasesOfSites { .. } => {
            first_process_only("DeleteDatabasesOfSites")
        },
        // Which sites are in a tab: a process must not keep others, or let go of one.
        ClientStorageThreadMessage::SitesInTabs(_) => first_process_only("SitesInTabs"),
        ClientStorageThreadMessage::Exit(_) => first_process_only("Exit"),
        ClientStorageThreadMessage::EndPrivateSession => first_process_only("EndPrivateSession"),
    }
}

/// One request for a bottle that has a thread of the first process (check 30). The record counts
/// it from the moment the thread is made until the thread ends, whichever way it ends.
struct PendingBottleRequest {
    record: Arc<ProcessRecord>,
    /// Those of the channel that the answer comes back on, in the budget until then (#532).
    _descriptors: HeldDescriptors,
}

impl PendingBottleRequest {
    fn begin(record: &Arc<ProcessRecord>) -> Result<PendingBottleRequest, String> {
        let descriptors = record
            .answers()
            .hold_descriptors(DESCRIPTORS_OF_A_CHANNEL)?;
        record.begin_bottle_request()?;
        Ok(PendingBottleRequest {
            record: Arc::clone(record),
            _descriptors: descriptors,
        })
    }
}

impl Drop for PendingBottleRequest {
    fn drop(&mut self) {
        self.record.end_bottle_request();
    }
}

/// Make the reply to a request for a bottle go through the first process once more, so that what
/// the client-storage thread answers is made safe to hand over. The answer holds a sender to the
/// client-storage thread itself, which the process would then use without any gate (and so ask for
/// the bottle of any origin); it is swapped for the sender of this process's gate. And the bottle
/// is the one that the process may name from now on.
///
/// **Check 30: each of these is a thread of the first process**, which waits for the answer. A
/// process may have [`MOST_PENDING_BOTTLE_REQUESTS`] of them at a time and be given
/// [`MOST_BOTTLES`] bottles; a request past that is refused, and the sender in it is dropped, so
/// that what waits for the answer sees the channel close.
fn interpose(
    record: &Arc<ProcessRecord>,
    reply: GenericSender<Result<StorageProxyMap, String>>,
) -> Result<GenericSender<Result<StorageProxyMap, String>>, Refused> {
    let pending = PendingBottleRequest::begin(record).map_err(|reason| {
        Refused::asked_by_a_page(
            "ObtainBottleMap",
            format!("it asked for another bottle, and {reason}"),
        )
    })?;
    let Some((sender, receiver)) = generic_channel::channel::<Result<StorageProxyMap, String>>()
    else {
        return Err(Refused::asked_by_a_page(
            "ObtainBottleMap",
            "the first process could not make a channel for the answer".to_owned(),
        ));
    };
    let record = Arc::clone(record);
    let spawned = thread::Builder::new()
        .name("Gate:bottle".to_owned())
        .spawn(move || {
            // Counted until this thread ends.
            let _pending = pending;
            match receiver.recv() {
                Ok(Ok(mut map)) => {
                    // The process is gone: nothing is handed over.
                    let Some(gate) = record.client_storage_gate() else {
                        return;
                    };
                    record.grant_bottle(map.bottle_id);
                    map.handle = ClientStorageThreadHandle::new(gate);
                    let _ = reply.send(Ok(map));
                },
                Ok(Err(error)) => {
                    let _ = reply.send(Err(error));
                },
                Err(_) => {},
            }
        });
    match spawned {
        Ok(_) => Ok(sender),
        // The system would not give the first process another thread. The request is refused
        // and the first process goes on (`pending` went with the closure).
        Err(error) => Err(Refused::asked_by_a_page(
            "ObtainBottleMap",
            format!("the first process could not start a thread for it: {error}"),
        )),
    }
}

pub fn client_storage_rule(
    record: &Arc<ProcessRecord>,
    message: ClientStorageThreadMessage,
) -> Option<ClientStorageThreadMessage> {
    let refused = match check_client_storage(record, &message) {
        Ok(()) => match message {
            ClientStorageThreadMessage::ObtainBottleMap {
                storage_type,
                webview,
                storage_key,
                storage_identifier,
                sender,
            } => match interpose(record, sender) {
                Ok(sender) => {
                    return Some(ClientStorageThreadMessage::ObtainBottleMap {
                        storage_type,
                        webview,
                        storage_key,
                        storage_identifier,
                        sender,
                    });
                },
                Err(refused) => refused,
            },
            message => return Some(message),
        },
        Err(refused) => refused,
    };
    record.turn_away(CLIENT_STORAGE, &refused);
    None
}

// ---------------------------------------------------------------------------------------------
// A connection to client storage: `navigator.storage`.

/// The largest message that is taken on a connection to client storage, in bytes. The largest
/// that the engine sends is under 20.
pub const MOST_CONNECTION_MESSAGE_BYTES: usize = 64;

/// How many requests of one connection the storage thread may have that it has not answered. The
/// gate reads no further until it has answered one, so that a process cannot fill the thread's
/// queue, which has no end.
pub const MOST_UNANSWERED_STORAGE_REQUESTS: usize = 32;

/// **Check 69, what is sent on a connection to client storage.** The connection is for `origin`:
/// the process must hold its site, and the message must be a small one of the kinds below.
pub fn check_connection_message(
    record: &ProcessRecord,
    origin: &ImmutableOrigin,
    message: &ToBackend,
    size: usize,
) -> Result<(), Refused> {
    if size > MOST_CONNECTION_MESSAGE_BYTES {
        return Err(Refused::new(
            "(too large)",
            format!("it sent a message of {size} bytes on a connection to client storage"),
        ));
    }
    match message {
        ToBackend::Request {
            request: Request::StorageManager(request),
            ..
        } => match request {
            StorageManagerRequest::Persisted => storage_of(record, "Persisted", origin),
            StorageManagerRequest::Persist { .. } => storage_of(record, "Persist", origin),
            StorageManagerRequest::Estimate => storage_of(record, "Estimate", origin),
        },
        ToBackend::Close => Ok(()),
    }
}

/// Writes into a `persist()` on a connection what the first process knows of the permission
/// (check 29), in place of what the process says.
fn hold_to_the_answer(record: &ProcessRecord, origin: &ImmutableOrigin, message: &mut ToBackend) {
    if let ToBackend::Request {
        request: Request::StorageManager(StorageManagerRequest::Persist { permission_granted }),
        ..
    } = message
    {
        *permission_granted = record.was_allowed_to_persist(origin);
    }
}

/// What a connection holds of the first process until its gate ends.
struct ConnectionPlace {
    _slot: Slot,
    /// Those of three channels: the one that the storage thread answers into, the gate's, and the
    /// one that the storage thread makes for the requests, whose sender the gate keeps.
    _descriptors: HeldDescriptors,
}

/// The gate of one connection: a thread of the first process that reads what the process sends,
/// and passes on to `backend`, the storage thread's end, what [`check_connection_message`] lets
/// by. It ends when the process has dropped its sender, and `backend` is dropped with it, so the
/// storage thread lets go of the connection.
fn connection_gate(
    record: Arc<ProcessRecord>,
    origin: ImmutableOrigin,
    backend: GenericCallback<ToBackend>,
    place: ConnectionPlace,
    unanswered: Sender<()>,
) -> Result<GenericCallback<ToBackend>, SendError> {
    let scope = record.answers().scope_of(CLIENT_STORAGE);
    let mut backend = Some(backend);
    GenericCallback::new_read_on_thread_sized(
        "Gate:storage-connection".to_owned(),
        scope,
        move |received| {
            let _place = &place;
            // Nothing of a process that is to be ended is passed on (#1334), and nothing of one
            // that the constellation has let go of.
            if record.broke_the_rules() || record.is_closed() {
                backend = None;
                return;
            }
            let (mut message, size) = match received {
                Ok(received) => received,
                Err(error) => {
                    record.refuse(CLIENT_STORAGE, "(unreadable)", error.to_string());
                    return;
                },
            };
            if let Err(refused) = check_connection_message(&record, &origin, &message, size) {
                record.turn_away(CLIENT_STORAGE, &refused);
                return;
            }
            hold_to_the_answer(&record, &origin, &mut message);
            // Nothing is passed on after a `Close`, or once the thread has let go.
            if backend.is_none() {
                return;
            }
            // Waits while the storage thread has as many of this connection's requests as it
            // may. An error: the thread has let go of the connection.
            if matches!(message, ToBackend::Request { .. }) && unanswered.send(()).is_err() {
                backend = None;
            }
            let close = matches!(message, ToBackend::Close);
            if let Some(backend) = &backend {
                let _ = backend.send(message);
            }
            // One `Close` for each connection: the storage thread's callback runs on the router
            // thread that all processes share.
            if close {
                backend = None;
            }
        },
    )
}

/// **Check 69, a connection to client storage.** The constellation hands `client`, the process's
/// end, to the storage thread, which answers it with a sender for the requests, and what is sent
/// on that sender would come past no gate. So the thread is given a callback of the first process
/// in its place, which passes the answers on and hands the process the sender of a gate
/// ([`connection_gate`]) instead of the thread's.
pub(crate) fn gate_connection(
    record: &Arc<ProcessRecord>,
    origin: &ImmutableOrigin,
    client: GenericCallback<ToClient>,
) -> Result<GenericCallback<ToClient>, Refused> {
    let refused = |reason: String| {
        Refused::asked_by_a_page(
            "NewClientStorageConnection",
            format!("it asked for another connection to client storage, and {reason}"),
        )
    };
    let slot = record
        .storage_connection_slot()
        .ok_or_else(|| refused(format!("it has {MOST_STORAGE_CONNECTIONS} already")))?;
    let descriptors = record
        .answers()
        .hold_descriptors(3 * DESCRIPTORS_OF_A_CHANNEL)
        .map_err(refused)?;
    let (unanswered, answered) = bounded::<()>(MOST_UNANSWERED_STORAGE_REQUESTS);
    // Taken by the gate, once the storage thread has accepted the connection.
    let mut waiting = Some((
        ConnectionPlace {
            _slot: slot,
            _descriptors: descriptors,
        },
        unanswered,
    ));
    let record = Arc::clone(record);
    let origin = origin.clone();
    GenericCallback::new(move |message| match message {
        Ok(ToClient::Connected { to_backend }) => {
            let Some((place, unanswered)) = waiting.take() else {
                return;
            };
            match connection_gate(
                Arc::clone(&record),
                origin.clone(),
                to_backend,
                place,
                unanswered,
            ) {
                Ok(to_backend) => {
                    let _ = client.send(ToClient::Connected { to_backend });
                },
                // The thread's sender is dropped, so it lets go of the connection, and the
                // process sees it close.
                Err(error) => log::warn!("No gate for a connection to client storage: {error}"),
            }
        },
        Ok(response @ ToClient::Response { .. }) => {
            let _ = answered.try_recv();
            let _ = client.send(response);
        },
        Err(error) => log::warn!("The storage thread's answer does not read: {error}"),
    })
    .map_err(|error| {
        refused(format!(
            "the first process could not make a channel: {error}"
        ))
    })
}

// ---------------------------------------------------------------------------------------------
// The Cache API.

/// **Check 2, the handle of a cache (F43).** The answer to `OpenCache` is a handle to that cache,
/// and the answer to `CachesForMatch` is one to each cache of the origin, all through one sender:
/// the number in the handle says which cache is meant, and a process can write any number there.
/// What a process sends through it (`CacheOperation`) does not come past a gate: it is read on
/// the router thread that all processes share. So no process is given one, **whatever
/// `dom_serviceworker_enabled` says**, until the handle has a gate of its own (section 6.0a of
/// `docs/design/process-broker.md`). With the preference on, an honest page asks, so the refusal
/// is not one of those that end a process.
fn no_handle_to_a_cache(message: &'static str) -> Result<(), Refused> {
    Err(Refused::new(
        message,
        "it asked for a handle to a cache, which no gate looks at yet".to_owned(),
    )
    .asked_by_a_page_if(servo_config::pref!(dom_serviceworker_enabled)))
}

pub fn check_cache_storage(
    record: &ProcessRecord,
    message: &CacheStorageThreadMessage,
) -> Result<(), Refused> {
    match message {
        CacheStorageThreadMessage::CachesForMatch { .. } => no_handle_to_a_cache("CachesForMatch"),
        CacheStorageThreadMessage::HasCache {
            storage_key, proxy, ..
        } => {
            storage_of(record, "HasCache", storage_key.origin())?;
            bottle_of(record, "HasCache", proxy.bottle_id)
        },
        CacheStorageThreadMessage::OpenCache { .. } => no_handle_to_a_cache("OpenCache"),
        CacheStorageThreadMessage::DeleteCache {
            storage_key, proxy, ..
        } => {
            storage_of(record, "DeleteCache", storage_key.origin())?;
            bottle_of(record, "DeleteCache", proxy.bottle_id)
        },
        CacheStorageThreadMessage::CacheNames { storage_key, .. } => {
            storage_of(record, "CacheNames", storage_key.origin())
        },
        CacheStorageThreadMessage::Exit(_) => first_process_only("Exit"),
        CacheStorageThreadMessage::EndPrivateSession => first_process_only("EndPrivateSession"),
    }
}

pub fn cache_storage_rule(
    record: &Arc<ProcessRecord>,
    message: CacheStorageThreadMessage,
) -> Option<CacheStorageThreadMessage> {
    match check_cache_storage(record, &message) {
        Ok(()) => Some(message),
        Err(refused) => {
            record.turn_away(CACHE_STORAGE, &refused);
            // The page's promise is rejected; without an answer it would wait for ever.
            match message {
                CacheStorageThreadMessage::OpenCache { callback, .. } => {
                    let _ = callback.send(CacheStorageThreadResponse::OpenCacheResult(Err(
                        refused.reason,
                    )));
                },
                CacheStorageThreadMessage::CachesForMatch { callback, .. } => {
                    let _ = callback.send(Err(refused.reason));
                },
                _ => {},
            }
            None
        },
    }
}
