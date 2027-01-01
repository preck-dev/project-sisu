/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::hash_map::Entry;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{self, AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};

use bytes::{Bytes, BytesMut};
use embedder_traits::{
    EmbedderControlId, EmbedderControlResponse, FilePickerRequest, GenericEmbedderProxy,
    SelectedFile,
};
use headers::{ContentLength, ContentRange, HeaderMap, HeaderMapExt};
use http::{HeaderValue, header};
use log::warn;
use mime::Mime;
use net_traits::blob_url_store::{BlobBuf, BlobTokenCommunicator, BlobURLStoreError};
use net_traits::filemanager_thread::{
    FileManagerResult, FileManagerThreadError, FileManagerThreadMsg, FileTokenCheck,
    GetTokenForFileReply, ReadFileProgress, RelativePos,
};
use net_traits::policy_container::BlobUrlPolicy;
use net_traits::response::{Response, ResponseBody};
use net_traits::third_party::BlobPartition;
use parking_lot::{Mutex, RwLock};
use profile_traits::generic_callback::GenericCallback;
use rustc_hash::{FxHashMap, FxHashSet};
use servo_arc::Arc as ServoArc;
use servo_base::generic_channel::SendResult;
use servo_url::ImmutableOrigin;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt};
use tokio::sync::mpsc::UnboundedSender as TokioSender;
use tokio::task::yield_now;
use uuid::Uuid;
use walkdir::WalkDir;

use crate::async_runtime::spawn_task;
use crate::byte_range::ByteRange;
use crate::embedder::NetToEmbedderMsg;
use crate::fetch::methods::{CancellationListener, Data};

pub const FILE_CHUNK_SIZE: usize = 32768; // 32 KB

/// Every store that was made, so that a test can ask whether a file is still in one.
static STORES: Mutex<Vec<Weak<FileManagerStore>>> = Mutex::new(Vec::new());

/// Whether a file manager of this process has an entry for the file `id`. For tests.
pub fn has_entry_for_testing(id: &str) -> bool {
    let Ok(id) = Uuid::parse_str(id) else {
        panic!("{id} is not the number of a file");
    };
    STORES
        .lock()
        .iter()
        .filter_map(Weak::upgrade)
        .any(|store| store.entries.read().contains_key(&id))
}

/// What one content process holds of one entry: what it has made and not let go of.
struct Holding {
    origin: ImmutableOrigin,
    /// The references to the entry that the process has and has not given up.
    refs: usize,
    /// Whether the process made the entry's blob URL valid and has not revoked it.
    url: bool,
}

/// FileManagerStore's entry
struct FileStoreEntry {
    /// Origin of the entry's "creator"
    origin: ImmutableOrigin,
    /// Backend implementation
    file_impl: FileImpl,
    /// Number of FileID holders that the ID is used to
    /// index this entry in `FileManagerStore`.
    /// Reference holders include a FileStoreEntry or
    /// a script-side File-based Blob
    refs: AtomicUsize,
    /// UUIDs only become valid blob URIs when explicitly requested
    /// by the user with createObjectURL. Validity can be revoked as well.
    /// (The UUID is the one that maps to this entry in `FileManagerStore`)
    is_valid_url: AtomicBool,
    /// UUIDs of fetch instances that acquired an interest in this file,
    /// when the url was still valid.
    outstanding_tokens: FxHashSet<Uuid>,
    /// Whose fetches of the blob URL are answered: one for each that made the URL
    /// (`net_traits::third_party`).
    partitions: Vec<BlobPartition>,
    /// What the page that is loaded from the URL takes over from the one that made it.
    policy: Option<Box<BlobUrlPolicy>>,
}

#[derive(Clone)]
struct FileMetaData {
    path: PathBuf,
    size: u64,
}

/// File backend implementation
#[derive(Clone)]
enum FileImpl {
    /// Metadata of on-disk file
    MetaDataOnly(FileMetaData),
    /// In-memory Blob buffer object
    Memory(BlobBuf),
    /// A reference to parent entry in `FileManagerStore`,
    /// representing a sliced version of the parent entry data, with a type of its own
    Sliced(Uuid, RelativePos, String),
}

/// The bytes that a FileID stands for, with every slice on the way followed.
struct ResolvedBlob {
    /// Where the bytes are: never [`FileImpl::Sliced`].
    source: FileImpl,
    /// The bytes of `source` that belong to the blob.
    range: Range<u64>,
    /// The type that the outermost slice was given, if the blob is a slice.
    slice_type: Option<String>,
}

#[derive(Clone)]
pub struct FileManager {
    embedder_proxy: GenericEmbedderProxy<NetToEmbedderMsg>,
    store: Arc<FileManagerStore>,
    blob_token_communicator: Arc<Mutex<BlobTokenCommunicator>>,
}

impl FileManager {
    pub fn new(
        embedder_proxy: GenericEmbedderProxy<NetToEmbedderMsg>,
        blob_token_communicator: Arc<Mutex<BlobTokenCommunicator>>,
    ) -> FileManager {
        let store = Arc::new(FileManagerStore::new());
        let mut stores = STORES.lock();
        stores.retain(|store| store.strong_count() > 0);
        stores.push(Arc::downgrade(&store));
        drop(stores);
        FileManager {
            embedder_proxy,
            store,
            blob_token_communicator,
        }
    }

    fn read_file(
        &self,
        sender: GenericCallback<FileManagerResult<ReadFileProgress>>,
        id: Uuid,
        rel_pos: RelativePos,
        origin: ImmutableOrigin,
    ) {
        let store = self.store.clone();
        spawn_task(async move {
            if let Err(e) = store.try_read_file(&sender, id, rel_pos, origin).await {
                let _ = sender.send(Err(FileManagerThreadError::BlobURLStoreError(e)));
            }
        });
    }

    pub(crate) fn get_token_for_file(&self, file_id: &Uuid, allow_revoked: bool) -> FileTokenCheck {
        self.store.get_token_for_file(file_id, allow_revoked)
    }

    pub(crate) fn invalidate_token(&self, token: &FileTokenCheck, file_id: &Uuid) {
        self.store.invalidate_token(token, file_id);
    }

    /// Read a file for the Fetch implementation.
    /// It gets the required headers synchronously and reads the actual content
    /// in a separate thread.
    #[expect(clippy::too_many_arguments)]
    pub(crate) fn fetch_file(
        &self,
        done_sender: &mut TokioSender<Data>,
        cancellation_listener: Arc<CancellationListener>,
        id: Uuid,
        file_token: &FileTokenCheck,
        origin: ImmutableOrigin,
        partition: &BlobPartition,
        response: &mut Response,
        range: Option<ByteRange>,
    ) -> Result<(), BlobURLStoreError> {
        if !self.store.is_open_to(&id, partition) {
            return Err(BlobURLStoreError::InvalidFileID);
        }
        self.fetch_blob_buf(
            done_sender,
            cancellation_listener,
            &id,
            file_token,
            &origin,
            range,
            response,
        )
    }

    pub fn promote_memory(
        &self,
        id: Uuid,
        blob_buf: BlobBuf,
        set_valid: bool,
        origin: ImmutableOrigin,
        partition: BlobPartition,
    ) -> bool {
        self.store
            .promote_memory(id, blob_buf, set_valid, origin, partition)
    }

    /// Message handler
    pub fn handle(&self, msg: FileManagerThreadMsg) {
        self.handle_as(None, msg);
    }

    /// [`handle`](Self::handle) for a message of the content process that the first process
    /// calls `process`: what the process makes is counted as its own, until
    /// [`process_ended`](Self::process_ended). A process gives up only what it holds.
    pub fn handle_for_process(&self, process: u64, msg: FileManagerThreadMsg) {
        self.store.holdings.lock().entry(process).or_default();
        self.handle_as(Some(process), msg);
    }

    /// The number of files and blobs that the store keeps. For tests.
    pub fn entry_count_for_testing(&self) -> usize {
        self.store.entries.read().len()
    }

    /// The content process `process` has ended: its blob URLs are revoked and its references
    /// given up. What another process holds, or has a token for, stays.
    pub fn process_ended(&self, process: u64) {
        self.store.release_process(process);
    }

    fn handle_as(&self, process: Option<u64>, msg: FileManagerThreadMsg) {
        match msg {
            FileManagerThreadMsg::SelectFiles(control_id, file_picker_request, response_sender) => {
                let store = self.store.clone();
                let embedder = self.embedder_proxy.clone();
                spawn_task(async move {
                    let origin = file_picker_request.origin.clone();
                    let mut embedder_control_msg = store
                        .select_files(control_id, file_picker_request, embedder)
                        .await;
                    // The process may have ended while the person chose.
                    if let Some(process) = process &&
                        let EmbedderControlResponse::FilePicker(Some(files)) =
                            &embedder_control_msg &&
                        !store.note_selected(process, files, &origin)
                    {
                        embedder_control_msg = EmbedderControlResponse::FilePicker(None);
                    }
                    // The callback is one that the process wrote into the message: it may have
                    // no receiver, and that does not end a task of the first process (check 36).
                    if let Err(error) = response_sender.send(embedder_control_msg) {
                        warn!("The answer to SelectFiles was not received ({error})");
                    }
                });
            },
            FileManagerThreadMsg::ReadFile(sender, id, rel_pos, origin) => {
                self.read_file(sender, id, rel_pos, origin);
            },
            FileManagerThreadMsg::PromoteMemory(id, blob_buf, set_valid, origin, partition) => {
                // Only what the message made is the process's own.
                if self.promote_memory(id, blob_buf, set_valid, origin.clone(), partition) &&
                    let Some(process) = process
                {
                    self.store.note_made(process, id, &origin, set_valid);
                }
            },
            FileManagerThreadMsg::AddSlicedURLEntry(
                id,
                rel_pos,
                type_string,
                sender,
                origin,
                partition,
            ) => {
                let result = self.store.add_sliced_url_entry(
                    id,
                    rel_pos,
                    type_string,
                    origin.clone(),
                    partition,
                );
                if let Some(process) = process &&
                    let Ok(new_id) = result
                {
                    self.store.note_made(process, new_id, &origin, true);
                }
                // We assume that the returned id will be held by BlobImpl::File
                let _ = sender.send(result);
            },
            FileManagerThreadMsg::DecRef(id, origin, sender) => {
                let result = match process {
                    Some(process) => self.store.dec_ref_of_process(process, &id, &origin),
                    None => self.store.dec_ref(&id, &origin),
                };
                let _ = sender.send(result);
            },
            FileManagerThreadMsg::RevokeBlobURL(id, origin, sender, partition) => {
                // A URL that the asker cannot read is not one that it can revoke.
                let result = if self.store.is_open_to(&id, &partition) {
                    self.store.set_blob_url_validity(false, &id, &origin)
                } else {
                    Err(BlobURLStoreError::InvalidFileID)
                };
                if let Some(process) = process &&
                    result.is_ok()
                {
                    self.store.note_revoked(process, &id);
                }
                let _ = sender.send(result);
            },
            FileManagerThreadMsg::SetBlobURLPolicy(id, policy, origin) => {
                self.store.set_blob_url_policy(&id, policy, &origin);
            },
            FileManagerThreadMsg::ActivateBlobURL(id, sender, origin, partition) => {
                self.store.open_to(&id, partition, &origin);
                let result = self.store.set_blob_url_validity(true, &id, &origin);
                if let Some(process) = process &&
                    result.is_ok()
                {
                    self.store.note_activated(process, id, &origin);
                }
                let _ = sender.send(result);
            },
            FileManagerThreadMsg::PartitionsOfBlob(id, origin, sender) => {
                let _ = sender.send(self.store.partitions_of(&id, &origin));
            },
            FileManagerThreadMsg::GetTokenForFile(id, sender) => {
                let token = match self.get_token_for_file(&id, false) {
                    FileTokenCheck::Required(token) => Some(token),
                    _ => None,
                };

                let communicator = self.blob_token_communicator.lock();
                let _ = sender.send(GetTokenForFileReply {
                    token,
                    revoke_sender: communicator.revoke_sender.clone(),
                    refresh_sender: communicator.refresh_token_sender.clone(),
                });
            },
            FileManagerThreadMsg::RevokeTokenForFile(token, id) => {
                self.invalidate_token(&FileTokenCheck::Required(token), &id);
            },
        }
    }

    pub fn fetch_file_in_chunks(
        &self,
        done_sender: &mut TokioSender<Data>,
        mut reader: impl BufRead + Send + 'static,
        res_body: ServoArc<Mutex<ResponseBody>>,
        cancellation_listener: Arc<CancellationListener>,
    ) {
        let done_sender = done_sender.clone();
        spawn_task(async move {
            loop {
                if cancellation_listener.cancelled() {
                    *res_body.lock() = ResponseBody::Done(vec![]);
                    let _ = done_sender.send(Data::Cancelled);
                    return;
                }
                let length = {
                    let buffer = reader.fill_buf().unwrap();
                    if let ResponseBody::Receiving(ref mut body) = *res_body.lock() {
                        body.extend_from_slice(buffer);
                        let _ =
                            done_sender.send(Data::Payload(Bytes::copy_from_slice(buffer), None));
                    }
                    buffer.len()
                };
                if length == 0 {
                    let mut body = res_body.lock();
                    let completed_body = match *body {
                        ResponseBody::Receiving(ref mut body) => std::mem::take(body),
                        _ => vec![],
                    };
                    *body = ResponseBody::Done(completed_body);
                    let _ = done_sender.send(Data::Done);
                    break;
                }
                reader.consume(length);
                yield_now().await
            }
        });
    }

    #[expect(clippy::too_many_arguments)]
    fn fetch_blob_buf(
        &self,
        done_sender: &mut TokioSender<Data>,
        cancellation_listener: Arc<CancellationListener>,
        id: &Uuid,
        file_token: &FileTokenCheck,
        origin_in: &ImmutableOrigin,
        requested: Option<ByteRange>,
        response: &mut Response,
    ) -> Result<(), BlobURLStoreError> {
        let blob = self.store.resolve(id, file_token, origin_in)?;
        response.blob_url_policy = self.store.blob_url_policy(id);
        // A range is counted within the blob, which may be a slice of what is stored.
        let size = blob.range.end - blob.range.start;
        let part = requested_part(requested, size)?;
        let content_range = requested.and_then(|_| ContentRange::bytes(part.clone(), size).ok());
        let start = blob.range.start + part.start;
        let len = part.end - part.start;

        match blob.source {
            FileImpl::Memory(buf) => {
                set_blob_response_headers(
                    &mut response.headers,
                    len,
                    blob.slice_type.as_ref().unwrap_or(&buf.type_string),
                    content_range,
                );

                let _ = done_sender.send(Data::Payload(
                    buf.bytes.slice(start as usize..(start + len) as usize),
                    None,
                ));
                let _ = done_sender.send(Data::Done);

                Ok(())
            },
            FileImpl::MetaDataOnly(metadata) => {
                /* XXX: Snapshot state check (optional) https://w3c.github.io/FileAPI/#snapshot-state.
                        Concretely, here we create another file, and this file might not
                        has the same underlying file state (meta-info plus content) as the time
                        create_entry is called.
                */

                let file = File::open(&metadata.path)
                    .map_err(|e| BlobURLStoreError::External(e.to_string()))?;

                let mut reader = BufReader::with_capacity(FILE_CHUNK_SIZE, file);
                if reader.seek(SeekFrom::Start(start)).is_err() {
                    return Err(BlobURLStoreError::External(
                        "Unexpected method for blob".into(),
                    ));
                }

                let type_string = blob
                    .slice_type
                    .unwrap_or_else(|| type_of_file(&metadata.path));
                set_blob_response_headers(&mut response.headers, len, &type_string, content_range);

                self.fetch_file_in_chunks(
                    &mut done_sender.clone(),
                    reader.take(len),
                    response.body.clone(),
                    cancellation_listener,
                );

                Ok(())
            },
            FileImpl::Sliced(..) => Err(BlobURLStoreError::InvalidEntry),
        }
    }
}

/// The part of a blob of `size` bytes that `range` names, all of it without a range.
fn requested_part(range: Option<ByteRange>, size: u64) -> Result<Range<u64>, BlobURLStoreError> {
    let Some(range) = range else {
        return Ok(0..size);
    };
    let (first, last) = range.within(size).ok_or(BlobURLStoreError::InvalidRange)?;
    Ok(first..last + 1)
}

/// The type of a file on disk, empty if its name does not tell.
fn type_of_file(path: &Path) -> String {
    mime_guess::from_path(path)
        .first_raw()
        .unwrap_or_default()
        .to_owned()
}

/// File manager's data store. It maintains a thread-safe mapping
/// from FileID to FileStoreEntry which might have different backend implementation.
/// Access to the content is encapsulated as methods of this struct.
struct FileManagerStore {
    entries: RwLock<FxHashMap<Uuid, FileStoreEntry>>,
    /// What each content process holds, by the number that the first process gave it.
    holdings: Mutex<FxHashMap<u64, FxHashMap<Uuid, Holding>>>,
}

impl FileManagerStore {
    fn new() -> Self {
        FileManagerStore {
            entries: RwLock::new(FxHashMap::default()),
            holdings: Mutex::new(FxHashMap::default()),
        }
    }

    /// Note that `process` holds one more reference to `id`, which it made. `false` if the
    /// process has ended.
    fn note_made(&self, process: u64, id: Uuid, origin: &ImmutableOrigin, url: bool) -> bool {
        let mut holdings = self.holdings.lock();
        let Some(held) = holdings.get_mut(&process) else {
            return false;
        };
        let holding = held.entry(id).or_insert_with(|| Holding {
            origin: origin.clone(),
            refs: 0,
            url: false,
        });
        holding.refs += 1;
        holding.url |= url;
        true
    }

    /// The files that the person chose for `process`. If it has ended, they are removed, and
    /// the answer is `false`.
    fn note_selected(
        &self,
        process: u64,
        files: &[SelectedFile],
        origin: &ImmutableOrigin,
    ) -> bool {
        let mut held = true;
        for file in files {
            held &= self.note_made(process, file.id, origin, false);
        }
        if !held {
            for file in files {
                self.remove(&file.id);
            }
        }
        held
    }

    fn note_activated(&self, process: u64, id: Uuid, origin: &ImmutableOrigin) {
        if let Some(held) = self.holdings.lock().get_mut(&process) {
            held.entry(id)
                .or_insert_with(|| Holding {
                    origin: origin.clone(),
                    refs: 0,
                    url: false,
                })
                .url = true;
        }
    }

    fn note_revoked(&self, process: u64, id: &Uuid) {
        if let Some(held) = self.holdings.lock().get_mut(&process) &&
            let Some(holding) = held.get_mut(id)
        {
            holding.url = false;
            if holding.refs == 0 {
                held.remove(id);
            }
        }
    }

    /// [`dec_ref`](Self::dec_ref), for a reference that `process` holds, and no other: the
    /// one of another process is given up when that one ends.
    fn dec_ref_of_process(
        &self,
        process: u64,
        id: &Uuid,
        origin_in: &ImmutableOrigin,
    ) -> Result<(), BlobURLStoreError> {
        {
            let mut holdings = self.holdings.lock();
            let held = holdings
                .get_mut(&process)
                .ok_or(BlobURLStoreError::InvalidFileID)?;
            let holding = held
                .get_mut(id)
                .filter(|holding| holding.refs > 0)
                .ok_or(BlobURLStoreError::InvalidFileID)?;
            if holding.origin != *origin_in {
                return Err(BlobURLStoreError::InvalidOrigin);
            }
            holding.refs -= 1;
            if holding.refs == 0 && !holding.url {
                held.remove(id);
            }
        }
        self.dec_ref(id, origin_in)
    }

    fn release_process(&self, process: u64) {
        let (held, urls_of_others) = {
            let mut holdings = self.holdings.lock();
            let Some(held) = holdings.remove(&process) else {
                return;
            };
            let urls_of_others: FxHashSet<Uuid> = held
                .keys()
                .filter(|id| {
                    holdings
                        .values()
                        .any(|other| other.get(*id).is_some_and(|holding| holding.url))
                })
                .copied()
                .collect();
            (held, urls_of_others)
        };
        for (id, holding) in held {
            // An entry that has gone already is an error here, and nothing is left to do.
            if holding.url && !urls_of_others.contains(&id) {
                let _ = self.set_blob_url_validity(false, &id, &holding.origin);
            }
            for _ in 0..holding.refs {
                let _ = self.dec_ref(&id, &holding.origin);
            }
        }
    }

    /// Copy out the file backend implementation content
    fn get_impl(
        &self,
        id: &Uuid,
        file_token: &FileTokenCheck,
        origin_in: &ImmutableOrigin,
    ) -> Result<FileImpl, BlobURLStoreError> {
        match self.entries.read().get(id) {
            Some(entry) => {
                if *origin_in != entry.origin {
                    Err(BlobURLStoreError::InvalidOrigin)
                } else {
                    match file_token {
                        FileTokenCheck::NotRequired => Ok(entry.file_impl.clone()),
                        FileTokenCheck::Required(token) => {
                            if entry.outstanding_tokens.contains(token) {
                                return Ok(entry.file_impl.clone());
                            }
                            Err(BlobURLStoreError::InvalidFileID)
                        },
                        FileTokenCheck::ShouldFail => Err(BlobURLStoreError::InvalidFileID),
                    }
                }
            },
            None => Err(BlobURLStoreError::InvalidFileID),
        }
    }

    /// Follow the slices from `id` to the bytes. The caller's token opens `id` alone: what a
    /// slice is cut from is held by the slice, whether or not it still has a URL of its own.
    fn resolve(
        &self,
        id: &Uuid,
        file_token: &FileTokenCheck,
        origin_in: &ImmutableOrigin,
    ) -> Result<ResolvedBlob, BlobURLStoreError> {
        let mut source = self.get_impl(id, file_token, origin_in)?;
        let mut slices = Vec::new();
        let mut slice_type = None;
        while let FileImpl::Sliced(parent_id, rel_pos, type_string) = source {
            slices.push(rel_pos);
            slice_type.get_or_insert(type_string);
            source = self.get_impl(&parent_id, &FileTokenCheck::NotRequired, origin_in)?;
        }
        let mut range = 0..match &source {
            FileImpl::Memory(buf) => buf.size,
            FileImpl::MetaDataOnly(metadata) => metadata.size,
            FileImpl::Sliced(..) => return Err(BlobURLStoreError::InvalidEntry),
        };
        // The slice nearest to the bytes first: each one counts within the one before.
        for rel_pos in slices.iter().rev() {
            let part = rel_pos.to_abs_range((range.end - range.start) as usize);
            range = range.start + part.start as u64..range.start + part.end as u64;
        }
        Ok(ResolvedBlob {
            source,
            range,
            slice_type,
        })
    }

    fn invalidate_token(&self, token: &FileTokenCheck, file_id: &Uuid) {
        if let FileTokenCheck::Required(token) = token {
            let mut entries = self.entries.write();
            if let Some(entry) = entries.get_mut(file_id) {
                entry.outstanding_tokens.remove(token);

                // Check if there are references left.
                let zero_refs = entry.refs.load(Ordering::Acquire) == 0;

                // Check if no other fetch has acquired a token for this file.
                let no_outstanding_tokens = entry.outstanding_tokens.is_empty();

                // Check if there is still a blob URL outstanding.
                let valid = entry.is_valid_url.load(Ordering::Acquire);

                // Can we remove this file?
                let do_remove = zero_refs && no_outstanding_tokens && !valid;

                if do_remove {
                    let removed = entries.remove(file_id);
                    drop(entries);
                    // A slice that goes lets go of what it was cut from.
                    if let Some(FileStoreEntry {
                        file_impl: FileImpl::Sliced(parent_id, ..),
                        origin,
                        ..
                    }) = removed
                    {
                        let _ = self.dec_ref(&parent_id, &origin);
                    }
                }
            }
        }
    }

    pub(crate) fn get_token_for_file(&self, file_id: &Uuid, allow_revoked: bool) -> FileTokenCheck {
        let mut entries = self.entries.write();
        if let Some(entry) = entries.get_mut(file_id) {
            if !allow_revoked && !entry.is_valid_url.load(Ordering::Acquire) {
                log::warn!("Refusing to grant token for revoked blob url: {file_id:?}");
                return FileTokenCheck::ShouldFail;
            }
            let token = Uuid::new_v4();
            entry.outstanding_tokens.insert(token);
            return FileTokenCheck::Required(token);
        }
        FileTokenCheck::ShouldFail
    }

    fn insert(&self, id: Uuid, entry: FileStoreEntry) {
        self.entries.write().insert(id, entry);
    }

    fn remove(&self, id: &Uuid) {
        self.entries.write().remove(id);
    }

    fn inc_ref(&self, id: &Uuid, origin_in: &ImmutableOrigin) -> Result<(), BlobURLStoreError> {
        match self.entries.read().get(id) {
            Some(entry) => {
                if entry.origin == *origin_in {
                    entry.refs.fetch_add(1, Ordering::Relaxed);
                    Ok(())
                } else {
                    Err(BlobURLStoreError::InvalidOrigin)
                }
            },
            None => Err(BlobURLStoreError::InvalidFileID),
        }
    }

    fn add_sliced_url_entry(
        &self,
        parent_id: Uuid,
        rel_pos: RelativePos,
        type_string: String,
        origin_in: ImmutableOrigin,
        partition: BlobPartition,
    ) -> Result<Uuid, BlobURLStoreError> {
        match self.inc_ref(&parent_id, &origin_in) {
            Ok(_) => {
                let new_id = Uuid::new_v4();
                self.insert(
                    new_id,
                    FileStoreEntry {
                        origin: origin_in,
                        file_impl: FileImpl::Sliced(parent_id, rel_pos, type_string),
                        refs: AtomicUsize::new(1),
                        // Valid here since AddSlicedURLEntry implies URL creation
                        // from a BlobImpl::Sliced
                        is_valid_url: AtomicBool::new(true),
                        outstanding_tokens: Default::default(),
                        partitions: vec![partition],
                        policy: None,
                    },
                );

                Ok(new_id)
            },
            Err(e) => Err(e),
        }
    }

    async fn select_files(
        &self,
        control_id: EmbedderControlId,
        file_picker_request: FilePickerRequest,
        embedder_proxy: GenericEmbedderProxy<NetToEmbedderMsg>,
    ) -> EmbedderControlResponse {
        let (sender, receiver) = tokio::sync::oneshot::channel();

        let origin = file_picker_request.origin.clone();
        embedder_proxy.send(NetToEmbedderMsg::SelectFiles(
            control_id,
            file_picker_request,
            sender,
        ));

        let paths = match receiver.await {
            Ok(Some(result)) => result,
            Ok(None) => {
                return EmbedderControlResponse::FilePicker(None);
            },
            Err(error) => {
                warn!("Failed to receive files from embedder ({:?}).", error);
                return EmbedderControlResponse::FilePicker(None);
            },
        };

        let mut files = Vec::with_capacity(paths.len());
        let mut failed = false;
        for path in paths {
            if let Err(error) = self.create_entries(&path, origin.clone(), &mut files) {
                failed = true;
                warn!("Failed to create entries for selected path: {error:?}");
            }
        }

        // From <https://w3c.github.io/webdriver/#dfn-element-send-keys>:
        //
        // > Step 8.5: Verify that each file given by the user exists. If any do not,
        // > return error with error code invalid argument.
        //
        // WebDriver expects that if any of the files isn't found we don't select any files.
        if failed {
            for file in files.iter() {
                self.remove(&file.id);
            }
            return EmbedderControlResponse::FilePicker(Some(Vec::new()));
        }

        EmbedderControlResponse::FilePicker(Some(files))
    }

    /// Appends the entries for `path`, expanding a directory into its files.
    ///
    /// <https://wicg.github.io/entries-api/#html-forms>
    fn create_entries(
        &self,
        path: &Path,
        origin: ImmutableOrigin,
        files: &mut Vec<SelectedFile>,
    ) -> Result<(), FileManagerThreadError> {
        if !path.is_dir() {
            files.push(self.create_entry(path, origin, None)?);
            return Ok(());
        }
        let root_name = path
            .file_name()
            .ok_or(FileManagerThreadError::FileSystemError(
                "Invalid filepath".to_string(),
            ))?;
        let entries = walk_directory(path);
        files.reserve(entries.len());
        for (path, relative_path) in entries {
            // A relative path starts from, and includes, the selected directory.
            let relative_path = Path::new(root_name).join(relative_path);
            // Paths in the entries API always use "/" as separator.
            let relative_path = relative_path.to_string_lossy().replace('\\', "/");
            files.push(self.create_entry(&path, origin.clone(), Some(relative_path))?);
        }
        Ok(())
    }

    fn create_entry(
        &self,
        file_path: &Path,
        origin: ImmutableOrigin,
        relative_path: Option<String>,
    ) -> Result<SelectedFile, FileManagerThreadError> {
        use net_traits::filemanager_thread::FileManagerThreadError::FileSystemError;

        let metadata = file_path
            .metadata()
            .map_err(|e| FileSystemError(e.to_string()))?;
        let modified = metadata
            .modified()
            .map_err(|e| FileSystemError(e.to_string()))?;
        let file_size = metadata.len();
        let file_name = file_path
            .file_name()
            .ok_or(FileSystemError("Invalid filepath".to_string()))?;

        let file_impl = FileImpl::MetaDataOnly(FileMetaData {
            path: file_path.to_path_buf(),
            size: file_size,
        });

        let id = Uuid::new_v4();

        self.insert(
            id,
            FileStoreEntry {
                origin,
                file_impl,
                refs: AtomicUsize::new(1),
                // Invalid here since create_entry is called by file selection
                is_valid_url: AtomicBool::new(false),
                outstanding_tokens: Default::default(),
                partitions: Vec::new(),
                policy: None,
            },
        );

        let filename_path = Path::new(file_name);
        let type_string = match mime_guess::from_path(filename_path).first() {
            Some(x) => format!("{}", x),
            None => String::new(),
        };

        Ok(SelectedFile {
            id,
            filename: filename_path.to_path_buf(),
            modified,
            size: file_size,
            type_string,
            relative_path,
        })
    }

    async fn try_read_file(
        &self,
        sender: &GenericCallback<FileManagerResult<ReadFileProgress>>,
        id: Uuid,
        rel_pos: RelativePos,
        origin_in: ImmutableOrigin,
    ) -> Result<(), BlobURLStoreError> {
        let blob = self.resolve(&id, &FileTokenCheck::NotRequired, &origin_in)?;
        // The part that is asked for, counted within the blob.
        let part = rel_pos.to_abs_range((blob.range.end - blob.range.start) as usize);
        let start = blob.range.start + part.start as u64;
        let len = part.len();
        match blob.source {
            FileImpl::Memory(buf) => {
                let buf = BlobBuf {
                    filename: None,
                    type_string: blob.slice_type.unwrap_or(buf.type_string),
                    size: len as u64,
                    bytes: buf.bytes.slice(start as usize..start as usize + len),
                };

                let _ = sender.send(Ok(ReadFileProgress::Meta(buf)));
                let _ = sender.send(Ok(ReadFileProgress::EOF));

                Ok(())
            },
            FileImpl::MetaDataOnly(metadata) => {
                /* XXX: Snapshot state check (optional) https://w3c.github.io/FileAPI/#snapshot-state.
                        Concretely, here we create another file, and this file might not
                        has the same underlying file state (meta-info plus content) as the time
                        create_entry is called.
                */

                let opt_filename = metadata
                    .path
                    .file_name()
                    .and_then(|osstr| osstr.to_str())
                    .map(|s| s.to_string());

                let type_string = blob
                    .slice_type
                    .unwrap_or_else(|| type_of_file(&metadata.path));

                let mut file = tokio::fs::File::open(&metadata.path)
                    .await
                    .map_err(|e| BlobURLStoreError::External(e.to_string()))?;
                let seeked_start = file
                    .seek(SeekFrom::Start(start))
                    .await
                    .map_err(|e| BlobURLStoreError::External(e.to_string()))?;

                if seeked_start == start {
                    let file = file.take(len as u64);
                    let send = |answer| sender.send(answer);
                    read_file_in_chunks(send, file, len, opt_filename, type_string).await;
                    Ok(())
                } else {
                    Err(BlobURLStoreError::InvalidEntry)
                }
            },
            FileImpl::Sliced(..) => Err(BlobURLStoreError::InvalidEntry),
        }
    }

    /// Give up a reference to `id`. A slice that goes lets go of what it was cut from, and so
    /// on towards the bytes: in a loop, because a chain of slices has no limit.
    fn dec_ref(&self, id: &Uuid, origin_in: &ImmutableOrigin) -> Result<(), BlobURLStoreError> {
        let mut id = *id;
        loop {
            let (do_remove, opt_parent_id) = match self.entries.read().get(&id) {
                Some(entry) => {
                    if entry.origin == *origin_in {
                        let old_refs = entry.refs.fetch_sub(1, Ordering::Release);

                        if old_refs > 1 {
                            // not the last reference, no need to touch parent
                            (false, None)
                        } else {
                            // last reference, and if it has a reference to parent id
                            // dec_ref on parent later if necessary
                            let is_valid = entry.is_valid_url.load(Ordering::Acquire);

                            // Check if no fetch has acquired a token for this file.
                            let no_outstanding_tokens = entry.outstanding_tokens.is_empty();

                            // Can we remove this file?
                            let do_remove = !is_valid && no_outstanding_tokens;

                            if let FileImpl::Sliced(ref parent_id, ..) = entry.file_impl {
                                (do_remove, Some(*parent_id))
                            } else {
                                (do_remove, None)
                            }
                        }
                    } else {
                        return Err(BlobURLStoreError::InvalidOrigin);
                    }
                },
                None => return Err(BlobURLStoreError::InvalidFileID),
            };

            // Trigger removing if its last reference is gone and it is
            // not a part of a valid Blob URL
            if !do_remove {
                return Ok(());
            }
            atomic::fence(Ordering::Acquire);
            self.remove(&id);

            let Some(parent_id) = opt_parent_id else {
                return Ok(());
            };
            id = parent_id;
        }
    }

    /// `false` if the number is taken. A content process chooses it, so what is there stays
    /// as it is, with its count and with what it was cut from.
    fn promote_memory(
        &self,
        id: Uuid,
        blob_buf: BlobBuf,
        set_valid: bool,
        origin: ImmutableOrigin,
        partition: BlobPartition,
    ) -> bool {
        let mut entries = self.entries.write();
        let Entry::Vacant(vacant) = entries.entry(id) else {
            return false;
        };
        vacant.insert(FileStoreEntry {
            origin,
            file_impl: FileImpl::Memory(blob_buf),
            refs: AtomicUsize::new(1),
            is_valid_url: AtomicBool::new(set_valid),
            outstanding_tokens: Default::default(),
            partitions: vec![partition],
            policy: None,
        });
        true
    }

    /// Answer the fetches of `partition` too, if `origin_in` is the entry's.
    fn open_to(&self, id: &Uuid, partition: BlobPartition, origin_in: &ImmutableOrigin) {
        if let Some(entry) = self.entries.write().get_mut(id) &&
            entry.origin == *origin_in &&
            !entry.partitions.contains(&partition)
        {
            entry.partitions.push(partition);
        }
    }

    fn partitions_of(&self, id: &Uuid, origin_in: &ImmutableOrigin) -> Vec<BlobPartition> {
        self.entries
            .read()
            .get(id)
            .filter(|entry| entry.origin == *origin_in)
            .map(|entry| entry.partitions.clone())
            .unwrap_or_default()
    }

    fn is_open_to(&self, id: &Uuid, partition: &BlobPartition) -> bool {
        self.entries
            .read()
            .get(id)
            .is_some_and(|entry| entry.partitions.contains(partition))
    }

    /// Only the origin that the entry belongs to says what its pages take over.
    fn set_blob_url_policy(
        &self,
        id: &Uuid,
        policy: Box<BlobUrlPolicy>,
        origin_in: &ImmutableOrigin,
    ) {
        if let Some(entry) = self.entries.write().get_mut(id) &&
            entry.origin == *origin_in
        {
            entry.policy = Some(policy);
        }
    }

    fn blob_url_policy(&self, id: &Uuid) -> Option<Box<BlobUrlPolicy>> {
        self.entries.read().get(id)?.policy.clone()
    }

    fn set_blob_url_validity(
        &self,
        validity: bool,
        id: &Uuid,
        origin_in: &ImmutableOrigin,
    ) -> Result<(), BlobURLStoreError> {
        let (do_remove, opt_parent_id, res) = match self.entries.read().get(id) {
            Some(entry) => {
                if entry.origin == *origin_in {
                    entry.is_valid_url.store(validity, Ordering::Release);

                    if !validity {
                        // Check if it is the last possible reference
                        // since refs only accounts for blob id holders
                        // and store entry id holders
                        let zero_refs = entry.refs.load(Ordering::Acquire) == 0;

                        // Check if no fetch has acquired a token for this file.
                        let no_outstanding_tokens = entry.outstanding_tokens.is_empty();

                        // Can we remove this file?
                        let do_remove = zero_refs && no_outstanding_tokens;

                        if let FileImpl::Sliced(ref parent_id, ..) = entry.file_impl {
                            (do_remove, Some(*parent_id), Ok(()))
                        } else {
                            (do_remove, None, Ok(()))
                        }
                    } else {
                        (false, None, Ok(()))
                    }
                } else {
                    (false, None, Err(BlobURLStoreError::InvalidOrigin))
                }
            },
            None => (false, None, Err(BlobURLStoreError::InvalidFileID)),
        };

        if do_remove {
            atomic::fence(Ordering::Acquire);
            self.remove(id);

            if let Some(parent_id) = opt_parent_id {
                return self.dec_ref(&parent_id, origin_in);
            }
        }
        res
    }
}

/// Sends the file in chunks, and stops reading it once an answer cannot be sent: nobody is left to
/// take the rest, and the file is not to be held open for a process that has ended.
async fn read_file_in_chunks(
    send: impl Fn(FileManagerResult<ReadFileProgress>) -> SendResult,
    mut file: impl AsyncRead + Unpin,
    size: usize,
    opt_filename: Option<String>,
    type_string: String,
) {
    // First chunk
    let mut buf = BytesMut::zeroed(FILE_CHUNK_SIZE);
    match file.read(&mut buf).await {
        Ok(n) => {
            buf.truncate(n);
            let blob_buf = BlobBuf {
                filename: opt_filename,
                type_string,
                size: size as u64,
                bytes: buf.freeze(),
            };
            if send(Ok(ReadFileProgress::Meta(blob_buf))).is_err() {
                return;
            }
        },
        Err(e) => {
            let _ = send(Err(FileManagerThreadError::FileSystemError(e.to_string())));
            return;
        },
    }

    // Send the remaining chunks
    loop {
        let mut buf = vec![0; FILE_CHUNK_SIZE];
        match file.read(&mut buf).await {
            Ok(0) => {
                let _ = send(Ok(ReadFileProgress::EOF));
                return;
            },
            Ok(n) => {
                buf.truncate(n);
                if send(Ok(ReadFileProgress::Partial(buf))).is_err() {
                    return;
                }
            },
            Err(e) => {
                let _ = send(Err(FileManagerThreadError::FileSystemError(e.to_string())));
                return;
            },
        }
    }
}

fn set_blob_response_headers(
    headers: &mut HeaderMap,
    content_length: u64,
    type_string: &str,
    content_range: Option<ContentRange>,
) {
    headers.typed_insert(ContentLength(content_length));
    if let Some(content_range) = content_range {
        headers.typed_insert(content_range);
    }
    // <https://fetch.spec.whatwg.org/#concept-scheme-fetch>: the blob's type, and the empty
    // string for a blob that has none. What is not a type counts as none.
    let content_type = type_string
        .parse::<Mime>()
        .ok()
        .and_then(|mime| HeaderValue::from_str(mime.as_ref()).ok())
        .unwrap_or_else(|| HeaderValue::from_static(""));
    headers.insert(header::CONTENT_TYPE, content_type);
}

/// Returns `(absolute path, path relative to root)` for each regular file under `root`.
fn walk_directory(root: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut files = Vec::new();
    for entry in WalkDir::new(root) {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                warn!("Skipping an unreadable entry while walking a directory: {error}");
                continue;
            },
        };
        if entry.file_type().is_file() {
            let relative_path = entry
                .path()
                .strip_prefix(root)
                .expect("walked entries are under root");
            files.push((entry.path().to_path_buf(), relative_path.to_path_buf()));
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use servo_base::generic_channel::SendError;

    use super::*;

    /// Reads a file of ten chunks for a receiver that is gone from the answer with number
    /// `first_lost` on, and returns how many answers were tried.
    async fn answers_tried(first_lost: usize) -> usize {
        let tried = Cell::new(0);
        let file = tokio::io::repeat(0).take(10 * FILE_CHUNK_SIZE as u64);
        let send = |_: FileManagerResult<ReadFileProgress>| {
            tried.set(tried.get() + 1);
            if tried.get() < first_lost {
                Ok(())
            } else {
                Err(SendError::Disconnected)
            }
        };
        read_file_in_chunks(send, file, 10 * FILE_CHUNK_SIZE, None, String::new()).await;
        tried.get()
    }

    #[tokio::test]
    async fn a_read_ends_when_its_answer_cannot_be_sent() {
        assert_eq!(answers_tried(1).await, 1);
        assert_eq!(answers_tried(3).await, 3);
    }
}
