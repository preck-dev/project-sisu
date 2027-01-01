// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a `blob:` URL answers for a whole blob and for a slice of one, whether the bytes are
//! held in memory or in a file (issue #1161). The requests carry a token, as a page's do.

use bytes::Bytes;
use crossbeam_channel::unbounded;
use embedder_traits::{
    EmbedderControlId, EmbedderControlResponse, FilePickerRequest, FilterPattern,
};
use http::StatusCode;
use http::header::{self, HeaderMap, HeaderValue};
use net::async_runtime::spawn_blocking_task;
use net::embedder::NetToEmbedderMsg;
use net::fetch::methods::{self, FetchContext};
use net::test_util::create_generic_embedder_proxy;
use net_traits::ReferrerPolicy;
use net_traits::blob_url_store::{BlobBuf, BlobURLStoreError, UrlWithBlobClaim};
use net_traits::filemanager_thread::{
    FileManagerThreadError, FileManagerThreadMsg, FileTokenCheck, ReadFileProgress, RelativePos,
};
use net_traits::policy_container::{BlobUrlPolicy, PolicyContainer};
use net_traits::request::{InsecureRequestsPolicy, Referrer, RequestBuilder};
use net_traits::response::Response;
use profile_traits::generic_callback::GenericCallback;
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_base::{Epoch, generic_channel};
use servo_url::{ImmutableOrigin, ServoUrl};
use tempfile::TempDir;
use uuid::Uuid;

use crate::fetch::BodyCollector;
use crate::{create_generic_embedder_proxy_and_receiver, new_fetch_context};

#[derive(Clone, Copy, Debug)]
enum Backing {
    Memory,
    File,
}

const BACKINGS: [Backing; 2] = [Backing::Memory, Backing::File];

struct Blobs {
    context: FetchContext,
    origin: ImmutableOrigin,
    directory: TempDir,
}

impl Blobs {
    fn new() -> Blobs {
        // Starts the async runtime that the file manager needs.
        let _ = create_generic_embedder_proxy::<NetToEmbedderMsg>();
        let (proxy, embedder) = create_generic_embedder_proxy_and_receiver();
        // Every fetch asks the embedder whether it takes the request over, and waits until the
        // question is answered or dropped.
        std::thread::spawn(move || {
            for message in embedder {
                if let NetToEmbedderMsg::SelectFiles(_, request, response) = message {
                    response.send(Some(request.current_paths)).unwrap();
                }
            }
        });
        Blobs {
            context: new_fetch_context(None, Some(proxy), None),
            origin: ServoUrl::parse("http://www.example.org/").unwrap().origin(),
            directory: tempfile::tempdir().unwrap(),
        }
    }

    fn send(&self, message: FileManagerThreadMsg) {
        self.context.filemanager.handle(message);
    }

    /// A blob of `bytes` with a URL. A file's type follows from `file_name`, a blob in memory
    /// has `type_string`.
    fn add(&self, backing: Backing, bytes: &[u8], file_name: &str, type_string: &str) -> Uuid {
        match backing {
            Backing::Memory => {
                let id = Uuid::new_v4();
                let buf = BlobBuf {
                    filename: None,
                    type_string: type_string.to_owned(),
                    size: bytes.len() as u64,
                    bytes: Bytes::copy_from_slice(bytes),
                };
                self.send(FileManagerThreadMsg::PromoteMemory(
                    id,
                    buf,
                    true,
                    self.origin.clone(),
                    None,
                ));
                id
            },
            Backing::File => {
                let path = self.directory.path().join(file_name);
                std::fs::write(&path, bytes).unwrap();
                let id = self.select(path);
                let (sender, receiver) = generic_channel::channel().unwrap();
                self.send(FileManagerThreadMsg::ActivateBlobURL(
                    id,
                    sender,
                    self.origin.clone(),
                    None,
                ));
                receiver.recv().unwrap().unwrap();
                id
            },
        }
    }

    /// Choose the file at `path` in the file picker.
    fn select(&self, path: std::path::PathBuf) -> Uuid {
        let (sender, receiver) = unbounded();
        let callback = GenericCallback::new(move |message| {
            sender.send(message.unwrap()).unwrap();
        })
        .unwrap();
        self.send(FileManagerThreadMsg::SelectFiles(
            EmbedderControlId {
                webview_id: TEST_WEBVIEW_ID,
                pipeline_id: TEST_PIPELINE_ID,
                index: Epoch(0),
            },
            FilePickerRequest {
                origin: self.origin.clone(),
                current_paths: vec![path],
                filter_patterns: vec![FilterPattern(String::new())],
                allow_select_multiple: false,
                accept_current_paths_for_testing: true,
                select_directory: false,
            },
            callback,
        ));
        match receiver.recv().unwrap() {
            EmbedderControlResponse::FilePicker(Some(files)) => files[0].id,
            _ => panic!("the file was not chosen"),
        }
    }

    fn slice(&self, parent: Uuid, start: i64, end: Option<i64>, type_string: &str) -> Uuid {
        let (sender, receiver) = generic_channel::channel().unwrap();
        self.send(FileManagerThreadMsg::AddSlicedURLEntry(
            parent,
            RelativePos::from_opts(Some(start), end),
            type_string.to_owned(),
            sender,
            self.origin.clone(),
            None,
        ));
        receiver.recv().unwrap().unwrap()
    }

    /// The token that a request for the URL of `id` is given.
    fn token(&self, id: Uuid) -> Uuid {
        let (sender, receiver) = generic_channel::channel().unwrap();
        self.send(FileManagerThreadMsg::GetTokenForFile(id, sender));
        receiver.recv().unwrap().token.expect("no token was given")
    }

    fn fetch_with_token(&self, id: Uuid, token: Uuid, range: Option<&str>) -> (Response, Vec<u8>) {
        let url =
            ServoUrl::parse(&format!("blob:{}/{id}", self.origin.ascii_serialization())).unwrap();
        let mut headers = HeaderMap::new();
        if let Some(range) = range {
            headers.insert(header::RANGE, HeaderValue::from_str(range).unwrap());
        }
        let request = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::from_url_without_having_claimed_blob(url),
            Referrer::NoReferrer,
        )
        .origin(self.origin.clone())
        .headers(headers)
        .policy_container(Default::default())
        .build();
        let (sender, receiver) = unbounded();
        let mut target = BodyCollector {
            done: Some(sender),
            ..Default::default()
        };
        let mut context = self.context.clone();
        context.file_token = FileTokenCheck::Required(token);
        spawn_blocking_task(async move {
            methods::fetch(request, &mut target, &context).await;
        });
        receiver.recv().unwrap()
    }

    fn fetch(&self, id: Uuid, range: Option<&str>) -> (Response, Vec<u8>) {
        self.fetch_with_token(id, self.token(id), range)
    }

    /// What a script reads of the blob: its type, the size that is announced, and the bytes.
    fn read(&self, id: Uuid) -> Result<(String, u64, Vec<u8>), BlobURLStoreError> {
        self.read_part(id, RelativePos::full_range())
    }

    fn read_part(
        &self,
        id: Uuid,
        range: RelativePos,
    ) -> Result<(String, u64, Vec<u8>), BlobURLStoreError> {
        let (sender, receiver) =
            GenericCallback::new_blocking(profile_traits::time::ProfilerChan(None)).unwrap();
        self.send(FileManagerThreadMsg::ReadFile(
            sender,
            id,
            range,
            self.origin.clone(),
        ));
        let mut meta = None;
        let mut bytes = Vec::new();
        loop {
            match receiver.recv().unwrap() {
                Ok(ReadFileProgress::Meta(buf)) => {
                    bytes.extend_from_slice(&buf.bytes);
                    meta = Some((buf.type_string, buf.size));
                },
                Ok(ReadFileProgress::Partial(part)) => bytes.extend_from_slice(&part),
                Ok(ReadFileProgress::EOF) => {
                    let (type_string, size) = meta.unwrap();
                    return Ok((type_string, size, bytes));
                },
                Err(FileManagerThreadError::BlobURLStoreError(error)) => return Err(error),
                Err(error) => panic!("{error:?}"),
            }
        }
    }
}

/// The whole answer for `id`, which has to be exactly `bytes`.
fn assert_whole(blobs: &Blobs, id: Uuid, bytes: &[u8], what: &str) {
    let (response, body) = blobs.fetch(id, None);
    assert!(!response.is_network_error(), "{what}");
    assert_eq!(response.status, StatusCode::OK, "{what}");
    assert_eq!(
        response.headers[header::CONTENT_LENGTH],
        bytes.len().to_string(),
        "{what}"
    );
    assert!(
        !response.headers.contains_key(header::CONTENT_RANGE),
        "{what}"
    );
    assert_eq!(body, bytes, "{what}");
    let (_, size, read) = blobs.read(id).unwrap();
    assert_eq!(
        (size, read.as_slice()),
        (bytes.len() as u64, bytes),
        "{what}"
    );
}

#[test]
fn a_slice_is_read_exactly() {
    for backing in BACKINGS {
        let blobs = Blobs::new();
        let whole = blobs.add(backing, b"0123456789", "digits", "");
        for (start, end, bytes) in [
            (0, None, &b"0123456789"[..]),
            (2, Some(5), b"234"),
            (0, Some(1), b"0"),
            (-4, None, b"6789"),
            (2, Some(-2), b"234567"),
            (8, Some(100), b"89"),
            (5, Some(5), b""),
            (7, Some(3), b""),
        ] {
            let slice = blobs.slice(whole, start, end, "");
            assert_whole(
                &blobs,
                slice,
                bytes,
                &format!("{backing:?} {start} {end:?}"),
            );
        }
        // Each slice counts within the one that it was cut from.
        let outer = blobs.slice(whole, 2, Some(8), "");
        let inner = blobs.slice(outer, 1, Some(-1), "");
        assert_whole(&blobs, inner, b"3456", &format!("{backing:?} nested"));
        let innermost = blobs.slice(inner, -2, None, "");
        assert_whole(
            &blobs,
            innermost,
            b"56",
            &format!("{backing:?} twice nested"),
        );
    }
}

#[test]
fn a_long_slice_of_a_file_is_read_exactly() {
    let blobs = Blobs::new();
    let bytes: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
    let whole = blobs.add(Backing::File, &bytes, "long", "");
    let slice = blobs.slice(whole, 10, Some(100_000), "");
    assert_whole(&blobs, slice, &bytes[10..100_000], "a long slice");
}

#[test]
fn a_range_is_counted_within_a_slice() {
    for backing in BACKINGS {
        let blobs = Blobs::new();
        let whole = blobs.add(backing, b"0123456789", "digits", "");
        let slice = blobs.slice(whole, 2, Some(8), "");
        for (id, size, range, first, bytes) in [
            (whole, 10, "bytes=1-3", 1, &b"123"[..]),
            (whole, 10, "bytes=9-", 9, b"9"),
            (slice, 6, "bytes=1-3", 1, b"345"),
            (slice, 6, "bytes=0-0", 0, b"2"),
            (slice, 6, "bytes=4-100", 4, b"67"),
            (slice, 6, "bytes=-2", 4, b"67"),
        ] {
            let what = format!("{backing:?} {size} {range}");
            let (response, body) = blobs.fetch(id, Some(range));
            assert!(!response.is_network_error(), "{what}");
            assert_eq!(response.status, StatusCode::PARTIAL_CONTENT, "{what}");
            let last = first + bytes.len() - 1;
            assert_eq!(
                response.headers[header::CONTENT_RANGE],
                format!("bytes {first}-{last}/{size}"),
                "{what}"
            );
            assert_eq!(
                response.headers[header::CONTENT_LENGTH],
                bytes.len().to_string(),
                "{what}"
            );
            assert_eq!(body, bytes, "{what}");
        }
        assert!(
            blobs.fetch(slice, Some("bytes=6-")).0.is_network_error(),
            "{backing:?}: beyond the end of the slice"
        );
    }
}

#[test]
fn a_blob_answers_with_its_own_type_or_none() {
    for backing in BACKINGS {
        let blobs = Blobs::new();
        let typed = blobs.add(backing, b"content", "content.txt", "text/plain");
        let untyped = blobs.add(backing, b"content", "content", "");
        for (id, type_string, what) in [
            (typed, "text/plain", "typed"),
            (untyped, "", "untyped"),
            (blobs.slice(typed, 0, Some(2), ""), "", "untyped slice"),
            (
                blobs.slice(untyped, 0, Some(2), "text/html"),
                "text/html",
                "typed slice",
            ),
            (
                blobs.slice(typed, 0, Some(2), "invalid"),
                "",
                "slice with what is no type",
            ),
        ] {
            let what = format!("{backing:?} {what}");
            for range in [None, Some("bytes=0-1")] {
                let (response, _) = blobs.fetch(id, range);
                assert_eq!(
                    response.headers[header::CONTENT_TYPE],
                    type_string,
                    "{what}"
                );
            }
        }
        // A script is told the slice's type too.
        let slice = blobs.slice(typed, 0, Some(2), "text/html");
        assert_eq!(blobs.read(slice).unwrap().0, "text/html", "{backing:?}");
    }
}

/// A script's stream of a slice that has no URL asks for a part of what it was cut from.
#[test]
fn a_part_of_a_blob_is_read() {
    for backing in BACKINGS {
        let blobs = Blobs::new();
        let whole = blobs.add(backing, b"0123456789", "digits", "");
        let slice = blobs.slice(whole, 2, Some(8), "");
        for (id, start, end, bytes) in [
            (whole, 2, Some(5), &b"234"[..]),
            (whole, -3, None, b"789"),
            (slice, 1, Some(-1), b"3456"),
            (slice, 0, Some(100), b"234567"),
            (slice, 6, None, b""),
        ] {
            let range = RelativePos::from_opts(Some(start), end);
            let (_, size, read) = blobs.read_part(id, range).unwrap();
            assert_eq!(
                (size, read.as_slice()),
                (bytes.len() as u64, bytes),
                "{backing:?} {start} {end:?}"
            );
        }
    }
}

/// A slice keeps what it was cut from for as long as it can be read, and lets go of it when the
/// last request for it ends.
#[test]
fn a_slice_holds_its_parent_as_long_as_it_is_needed() {
    let blobs = Blobs::new();
    let whole = blobs.add(Backing::Memory, b"0123456789", "", "");
    let slice = blobs.slice(whole, 2, Some(5), "");
    let token = blobs.token(slice);

    let drop_url_and_blob = |id| {
        let (sender, receiver) = generic_channel::channel().unwrap();
        blobs.send(FileManagerThreadMsg::DecRef(
            id,
            blobs.origin.clone(),
            sender,
        ));
        receiver.recv().unwrap().unwrap();
        let (sender, receiver) = generic_channel::channel().unwrap();
        blobs.send(FileManagerThreadMsg::RevokeBlobURL(
            id,
            blobs.origin.clone(),
            sender,
            None,
        ));
        receiver.recv().unwrap().unwrap();
    };
    drop_url_and_blob(whole);
    drop_url_and_blob(slice);

    // The request that claimed the slice before it was revoked still reads it.
    assert_eq!(blobs.fetch_with_token(slice, token, None).1, b"234");
    assert!(blobs.read(whole).is_ok());

    blobs.send(FileManagerThreadMsg::RevokeTokenForFile(token, slice));
    assert!(matches!(
        blobs.read(slice),
        Err(BlobURLStoreError::InvalidFileID)
    ));
    assert!(matches!(
        blobs.read(whole),
        Err(BlobURLStoreError::InvalidFileID)
    ));
}

/// The answer for a blob URL has the policies that the maker of the address gave the entry, and
/// no other origin can give it any.
#[test]
fn a_blob_answers_with_the_policies_of_its_maker() {
    for backing in BACKINGS {
        let blobs = Blobs::new();
        let id = blobs.add(backing, b"content", "content", "");
        let slice = blobs.slice(id, 0, Some(2), "");
        let give = |id, referrer_policy, origin: &ImmutableOrigin| {
            blobs.send(FileManagerThreadMsg::SetBlobURLPolicy(
                id,
                Box::new(BlobUrlPolicy {
                    policy_container: PolicyContainer {
                        referrer_policy,
                        ..Default::default()
                    },
                    insecure_requests_policy: InsecureRequestsPolicy::Upgrade,
                    upgrade_insecure_navigations_set: Default::default(),
                }),
                origin.clone(),
            ));
        };
        let given = |id| {
            let (response, _) = blobs.fetch(id, None);
            response
                .blob_url_policy
                .map(|policy| policy.policy_container.referrer_policy)
        };
        let other = ServoUrl::parse("http://other.example/").unwrap().origin();
        assert_eq!(given(id), None, "{backing:?}");
        give(id, ReferrerPolicy::NoReferrer, &blobs.origin);
        give(id, ReferrerPolicy::UnsafeUrl, &other);
        assert_eq!(given(id), Some(ReferrerPolicy::NoReferrer), "{backing:?}");
        // What a slice's address gives is its own.
        assert_eq!(given(slice), None, "{backing:?}");
        give(slice, ReferrerPolicy::Origin, &blobs.origin);
        assert_eq!(given(slice), Some(ReferrerPolicy::Origin), "{backing:?}");
        // The latest address counts.
        give(id, ReferrerPolicy::SameOrigin, &blobs.origin);
        assert_eq!(given(id), Some(ReferrerPolicy::SameOrigin), "{backing:?}");
    }
}
