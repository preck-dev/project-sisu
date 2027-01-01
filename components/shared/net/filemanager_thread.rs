/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cmp::{max, min};
use std::ops::Range;

use embedder_traits::{EmbedderControlId, EmbedderControlResponse, FilePickerRequest};
use malloc_size_of_derive::MallocSizeOf;
use num_traits::ToPrimitive;
use profile_traits::generic_callback::GenericCallback;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::GenericSender;
use servo_url::ImmutableOrigin;
use uuid::Uuid;

use crate::CoreResourceMsg;
use crate::blob_url_store::{BlobBuf, BlobURLStoreError};
use crate::policy_container::BlobUrlPolicy;
use crate::third_party::BlobPartition;

/// A token modulating access to a file for a blob URL.
#[derive(Clone, Debug)]
pub enum FileTokenCheck {
    /// Checking against a token not required,
    /// used for accessing a file
    /// that isn't linked to from a blob URL.
    NotRequired,
    /// Checking against token required.
    Required(Uuid),
    /// Request should always fail,
    /// used for cases when a check is required,
    /// but no token could be acquired.
    ShouldFail,
}

/// Relative slice positions of a sequence,
/// whose semantic should be consistent with (start, end) parameters in
/// <https://w3c.github.io/FileAPI/#dfn-slice>
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct RelativePos {
    /// Relative to first byte if non-negative,
    /// relative to one past last byte if negative,
    pub start: i64,
    /// Relative offset from first byte if Some(non-negative),
    /// relative to one past last byte if Some(negative),
    /// None if one past last byte
    pub end: Option<i64>,
}

impl RelativePos {
    /// Full range from start to end
    pub fn full_range() -> RelativePos {
        RelativePos {
            start: 0,
            end: None,
        }
    }

    /// Instantiate optional slice position parameters
    pub fn from_opts(start: Option<i64>, end: Option<i64>) -> RelativePos {
        RelativePos {
            start: start.unwrap_or(0),
            end,
        }
    }

    /// Compute absolute range by giving the total size
    /// <https://w3c.github.io/FileAPI/#slice-method-algo>
    pub fn to_abs_range(&self, size: usize) -> Range<usize> {
        let size = size as i64;

        let start = {
            if self.start < 0 {
                max(size + self.start, 0)
            } else {
                min(self.start, size)
            }
        };

        let end = match self.end {
            Some(rel_end) => {
                if rel_end < 0 {
                    max(size + rel_end, 0)
                } else {
                    min(rel_end, size)
                }
            },
            None => size,
        };

        let span: i64 = max(end - start, 0);

        Range {
            start: start.to_usize().unwrap(),
            end: (start + span).to_usize().unwrap(),
        }
    }

    /// The slice `inner` of the slice `self` of `size` bytes, as positions within those bytes.
    pub fn slice(&self, inner: RelativePos, size: usize) -> RelativePos {
        let outer = self.to_abs_range(size);
        let part = inner.to_abs_range(outer.len());
        RelativePos {
            start: (outer.start + part.start) as i64,
            end: Some((outer.start + part.end) as i64),
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub enum FileManagerThreadMsg {
    /// Select a file or files.
    SelectFiles(
        EmbedderControlId,
        FilePickerRequest,
        GenericCallback<EmbedderControlResponse>,
    ),

    /// Read a part of a FileID-indexed file in chunks
    ReadFile(
        GenericCallback<FileManagerResult<ReadFileProgress>>,
        Uuid,
        RelativePos,
        ImmutableOrigin,
    ),

    /// Add an entry as promoted memory-based blob
    PromoteMemory(Uuid, BlobBuf, bool, ImmutableOrigin, BlobPartition),

    /// Add a sliced entry pointing to the parent FileID, and send back the associated FileID
    /// as part of a valid Blob URL
    AddSlicedURLEntry(
        Uuid,
        RelativePos,
        // The slice's own type, empty if it has none.
        String,
        GenericSender<Result<Uuid, BlobURLStoreError>>,
        ImmutableOrigin,
        BlobPartition,
    ),

    /// Decrease reference count and send back the acknowledgement
    DecRef(
        Uuid,
        ImmutableOrigin,
        GenericSender<Result<(), BlobURLStoreError>>,
    ),

    /// Keep what the maker of a blob URL had of policies with the entry. Sent when the address is
    /// made; the entry has that of the latest address that was made for it.
    SetBlobURLPolicy(Uuid, Box<BlobUrlPolicy>, ImmutableOrigin),

    /// Activate an internal FileID so it becomes valid as part of a Blob URL
    ActivateBlobURL(
        Uuid,
        GenericSender<Result<(), BlobURLStoreError>>,
        ImmutableOrigin,
        BlobPartition,
    ),

    /// Revoke Blob URL and send back the acknowledgement
    RevokeBlobURL(
        Uuid,
        ImmutableOrigin,
        GenericSender<Result<(), BlobURLStoreError>>,
        BlobPartition,
    ),

    GetTokenForFile(Uuid, GenericSender<GetTokenForFileReply>),
    RevokeTokenForFile(Uuid, Uuid),

    /// Which pages the `blob:` URL of an entry of this origin is open to, none for no entry. The
    /// first process asks, for a tab that is sent to the URL; a content process is refused.
    PartitionsOfBlob(Uuid, ImmutableOrigin, GenericSender<Vec<BlobPartition>>),
}

#[derive(Debug, Deserialize, Serialize)]
pub struct GetTokenForFileReply {
    pub token: Option<Uuid>,
    pub revoke_sender: GenericSender<CoreResourceMsg>,
    pub refresh_sender: GenericSender<CoreResourceMsg>,
}

#[derive(Debug, Deserialize, Serialize)]
pub enum ReadFileProgress {
    Meta(BlobBuf),
    Partial(Vec<u8>),
    EOF,
}

pub type FileManagerResult<T> = Result<T, FileManagerThreadError>;

#[derive(Debug, Deserialize, Serialize)]
pub enum FileManagerThreadError {
    /// The selection action is invalid due to exceptional reason
    InvalidSelection,
    /// The selection action is cancelled by user
    UserCancelled,
    /// Errors returned from file system request
    FileSystemError(String),
    /// Blob URL Store error
    BlobURLStoreError(BlobURLStoreError),
}
