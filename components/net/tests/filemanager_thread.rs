/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::fs::File;
use std::io::Read;
use std::path::PathBuf;

use bytes::BytesMut;
use embedder_traits::{
    EmbedderControlId, EmbedderControlResponse, FilePickerRequest, FilterPattern,
};
use net::async_runtime::init_async_runtime;
use net::embedder::NetToEmbedderMsg;
use net::filemanager_thread::{FileManager, has_entry_for_testing};
use net_traits::blob_url_store::{BlobBuf, BlobTokenCommunicator, BlobURLStoreError};
use net_traits::filemanager_thread::{
    FileManagerThreadError, FileManagerThreadMsg, ReadFileProgress, RelativePos,
};
use profile_traits::generic_callback::GenericCallback;
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_base::{Epoch, generic_channel};
use servo_config::prefs::Preferences;
use servo_url::{ImmutableOrigin, ServoUrl};
use uuid::Uuid;

use crate::create_generic_embedder_proxy_and_receiver;

/// A memory blob of a content process, with a valid blob URL or not.
fn promote(filemanager: &FileManager, process: u64, origin: &ImmutableOrigin, url: bool) -> Uuid {
    let id = Uuid::new_v4();
    promote_as(filemanager, process, origin, id, b"shared", url);
    id
}

/// [`promote`] under a number that the process chose.
fn promote_as(
    filemanager: &FileManager,
    process: u64,
    origin: &ImmutableOrigin,
    id: Uuid,
    bytes: &[u8],
    url: bool,
) {
    let buffer = BlobBuf {
        filename: None,
        type_string: String::new(),
        size: bytes.len() as u64,
        bytes: bytes.to_vec().into(),
    };
    filemanager.handle_for_process(
        process,
        FileManagerThreadMsg::PromoteMemory(id, buffer, url, origin.clone(), None),
    );
}

/// A slice of `parent` with a blob URL, made by a content process.
fn slice(filemanager: &FileManager, process: u64, origin: &ImmutableOrigin, parent: Uuid) -> Uuid {
    let (sender, receiver) = generic_channel::channel().unwrap();
    filemanager.handle_for_process(
        process,
        FileManagerThreadMsg::AddSlicedURLEntry(
            parent,
            RelativePos::full_range(),
            String::new(),
            sender,
            origin.clone(),
            None,
        ),
    );
    receiver.recv().expect("an answer").expect("a slice")
}

fn drop_ref(
    filemanager: &FileManager,
    process: u64,
    origin: &ImmutableOrigin,
    id: Uuid,
) -> Result<(), BlobURLStoreError> {
    let (sender, receiver) = generic_channel::channel().unwrap();
    filemanager.handle_for_process(
        process,
        FileManagerThreadMsg::DecRef(id, origin.clone(), sender),
    );
    receiver.recv().expect("an answer")
}

fn activate(filemanager: &FileManager, process: u64, origin: &ImmutableOrigin, id: Uuid) {
    let (sender, receiver) = generic_channel::channel().unwrap();
    filemanager.handle_for_process(
        process,
        FileManagerThreadMsg::ActivateBlobURL(id, sender, origin.clone(), None),
    );
    receiver.recv().expect("an answer").expect("a valid URL");
}

fn revoke(filemanager: &FileManager, process: u64, origin: &ImmutableOrigin, id: Uuid) {
    let (sender, receiver) = generic_channel::channel().unwrap();
    filemanager.handle_for_process(
        process,
        FileManagerThreadMsg::RevokeBlobURL(id, origin.clone(), sender, None),
    );
    receiver.recv().expect("an answer").expect("a revoked URL");
}

/// A token for the blob URL of `id`, `None` if the URL is not valid.
fn token(filemanager: &FileManager, id: Uuid) -> Option<Uuid> {
    let (sender, receiver) = generic_channel::channel().unwrap();
    filemanager.handle(FileManagerThreadMsg::GetTokenForFile(id, sender));
    receiver.recv().expect("an answer").token
}

fn read(filemanager: &FileManager, origin: &ImmutableOrigin, id: Uuid) -> Option<Vec<u8>> {
    let (sender, receiver) =
        GenericCallback::new_blocking(profile_traits::time::ProfilerChan(None)).unwrap();
    filemanager.handle(FileManagerThreadMsg::ReadFile(
        sender,
        id,
        RelativePos::full_range(),
        origin.clone(),
    ));
    match receiver.recv().expect("an answer") {
        Ok(ReadFileProgress::Meta(buffer)) => Some(buffer.bytes.to_vec()),
        _ => None,
    }
}

fn a_filemanager() -> (FileManager, ImmutableOrigin) {
    let (embedder_proxy, _) = create_generic_embedder_proxy_and_receiver();
    (
        FileManager::new(embedder_proxy, BlobTokenCommunicator::stub_for_testing()),
        ServoUrl::parse("http://test.com").unwrap().origin(),
    )
}

/// Issue #1716: what an ended process held goes, and what another process uses stays.
#[test]
fn test_an_ended_process_gives_up_what_it_held_and_no_more() {
    let _runtime = init_async_runtime();
    let (filemanager, origin) = a_filemanager();
    let blob = promote(&filemanager, 1, &origin, true);
    let own_slice = slice(&filemanager, 1, &origin, blob);
    let others_slice = slice(&filemanager, 2, &origin, blob);

    filemanager.process_ended(1);
    assert!(!has_entry_for_testing(&own_slice.to_string()));
    // The other process's slice is cut from it.
    assert!(has_entry_for_testing(&blob.to_string()));
    assert_eq!(token(&filemanager, blob), None, "its URL is revoked");
    assert_eq!(
        read(&filemanager, &origin, others_slice),
        Some(b"shared".to_vec())
    );

    filemanager.process_ended(2);
    assert!(!has_entry_for_testing(&others_slice.to_string()));
    assert!(!has_entry_for_testing(&blob.to_string()));
}

/// Issue #1716: a token keeps the entry until it is given back.
#[test]
fn test_a_token_keeps_the_blob_of_an_ended_process() {
    let _runtime = init_async_runtime();
    let (filemanager, origin) = a_filemanager();
    let blob = promote(&filemanager, 1, &origin, true);
    let token = token(&filemanager, blob).expect("a token");

    filemanager.process_ended(1);
    assert!(has_entry_for_testing(&blob.to_string()));
    filemanager.handle(FileManagerThreadMsg::RevokeTokenForFile(token, blob));
    assert!(!has_entry_for_testing(&blob.to_string()));
}

/// Issue #1716: a process gives up only the references that it holds, so that the count of each
/// stays true.
#[test]
fn test_a_process_gives_up_only_its_own_references() {
    let _runtime = init_async_runtime();
    let (filemanager, origin) = a_filemanager();
    let blob = promote(&filemanager, 1, &origin, false);

    assert!(matches!(
        drop_ref(&filemanager, 2, &origin, blob),
        Err(BlobURLStoreError::InvalidFileID)
    ));
    assert!(has_entry_for_testing(&blob.to_string()));
    assert!(drop_ref(&filemanager, 1, &origin, blob).is_ok());
    assert!(!has_entry_for_testing(&blob.to_string()));
}

/// Issue #1716: a blob URL that two processes made valid stays until both have ended.
#[test]
fn test_a_blob_url_that_another_process_made_stays() {
    let _runtime = init_async_runtime();
    let (filemanager, origin) = a_filemanager();
    let blob = promote(&filemanager, 1, &origin, true);
    activate(&filemanager, 2, &origin, blob);

    filemanager.process_ended(1);
    let given = token(&filemanager, blob).expect("the URL is still valid");
    filemanager.handle(FileManagerThreadMsg::RevokeTokenForFile(given, blob));
    filemanager.process_ended(2);
    assert!(!has_entry_for_testing(&blob.to_string()));
}

/// Issue #1716: files that the person chooses for a process that has ended since it asked are not
/// kept.
#[test]
fn test_files_chosen_for_an_ended_process_are_not_kept() {
    let _runtime = init_async_runtime();
    let mut preferences = Preferences::default();
    preferences.dom_testing_html_input_element_select_files_enabled = true;
    servo_config::prefs::set(preferences);
    let (embedder_proxy, embedder_receiver) = create_generic_embedder_proxy_and_receiver();
    let filemanager = FileManager::new(embedder_proxy, BlobTokenCommunicator::stub_for_testing());
    let origin = ServoUrl::parse("http://test.com").unwrap().origin();

    for ended in [false, true] {
        let (result_sender, result_receiver) = crossbeam_channel::unbounded();
        let callback = GenericCallback::new(move |message| {
            let _ = result_sender.send(message.unwrap());
        })
        .unwrap();
        let control_id = EmbedderControlId {
            webview_id: TEST_WEBVIEW_ID,
            pipeline_id: TEST_PIPELINE_ID,
            index: Epoch(0),
        };
        let request = FilePickerRequest {
            origin: origin.clone(),
            current_paths: vec!["tests/test.jpeg".into()],
            filter_patterns: vec![],
            allow_select_multiple: false,
            accept_current_paths_for_testing: true,
            select_directory: false,
        };
        filemanager.handle_for_process(
            1,
            FileManagerThreadMsg::SelectFiles(control_id, request, callback),
        );
        let (paths, chosen) = loop {
            if let NetToEmbedderMsg::SelectFiles(_, request, chosen) =
                embedder_receiver.recv().expect("a question")
            {
                break (request.current_paths, chosen);
            }
        };
        if ended {
            filemanager.process_ended(1);
        }
        let _ = chosen.send(Some(paths));
        let EmbedderControlResponse::FilePicker(files) = result_receiver.recv().expect("an answer")
        else {
            unreachable!()
        };
        if ended {
            assert!(files.is_none());
            assert_eq!(filemanager.entry_count_for_testing(), 0);
        } else {
            let id = files.expect("the files")[0].id;
            assert!(has_entry_for_testing(&id.to_string()));
            filemanager.process_ended(1);
            assert!(!has_entry_for_testing(&id.to_string()));
        }
    }
}

/// Issue #1716: a blob made under the number of a slice does not take its place, so the slice
/// still lets go of what it was cut from.
#[test]
fn test_a_number_in_use_is_not_taken_from_a_slice() {
    let _runtime = init_async_runtime();
    let (filemanager, origin) = a_filemanager();
    let blob = promote(&filemanager, 1, &origin, true);
    let cut = slice(&filemanager, 1, &origin, blob);

    promote_as(&filemanager, 1, &origin, cut, b"other", true);
    assert_eq!(read(&filemanager, &origin, cut), Some(b"shared".to_vec()));

    filemanager.process_ended(1);
    assert_eq!(filemanager.entry_count_for_testing(), 0);
}

/// Issue #1716: the same number twice is one reference, so the count stays true while another
/// process uses the blob.
#[test]
fn test_a_number_made_twice_is_counted_once() {
    let _runtime = init_async_runtime();
    let (filemanager, origin) = a_filemanager();
    let blob = promote(&filemanager, 1, &origin, true);
    promote_as(&filemanager, 1, &origin, blob, b"shared", true);
    activate(&filemanager, 2, &origin, blob);

    filemanager.process_ended(1);
    assert_eq!(read(&filemanager, &origin, blob), Some(b"shared".to_vec()));
    filemanager.process_ended(2);
    assert_eq!(filemanager.entry_count_for_testing(), 0);
}

/// Issue #1716: the end of a process lets go of a long chain of slices, of which it holds the
/// last alone, without a call for each of them on the stack.
#[test]
fn test_an_ended_process_lets_go_of_a_long_chain_of_slices() {
    let _runtime = init_async_runtime();
    let (filemanager, origin) = a_filemanager();
    let mut tip = promote(&filemanager, 1, &origin, true);
    for _ in 0..100_000 {
        let next = slice(&filemanager, 1, &origin, tip);
        drop_ref(&filemanager, 1, &origin, tip).expect("a reference of its own");
        revoke(&filemanager, 1, &origin, tip);
        tip = next;
    }
    assert_eq!(filemanager.entry_count_for_testing(), 100_001);

    filemanager.process_ended(1);
    assert_eq!(filemanager.entry_count_for_testing(), 0);
}

#[test]
fn test_filemanager() {
    let _runtime = init_async_runtime();
    let mut preferences = Preferences::default();
    preferences.dom_testing_html_input_element_select_files_enabled = true;
    servo_config::prefs::set(preferences);

    let (embedder_proxy, embedder_receiver) = create_generic_embedder_proxy_and_receiver();
    let filemanager = FileManager::new(embedder_proxy, BlobTokenCommunicator::stub_for_testing());

    // Try to open a dummy file "components/net/tests/test.jpeg" in tree
    let mut handler = File::open("tests/test.jpeg").expect("test.jpeg is stolen");
    let mut test_file_content = vec![];

    handler
        .read_to_end(&mut test_file_content)
        .expect("Read components/net/tests/test.jpeg error");

    let origin = ServoUrl::parse("http://test.com").unwrap().origin();

    {
        // Try to select a dummy file "components/net/tests/test.jpeg"
        let (result_sender, result_receiver) = crossbeam_channel::unbounded();
        let callback = profile_traits::generic_callback::GenericCallback::new(move |msg| {
            result_sender.send(msg.unwrap()).unwrap();
        })
        .unwrap();
        let control_id = EmbedderControlId {
            webview_id: TEST_WEBVIEW_ID,
            pipeline_id: TEST_PIPELINE_ID,
            index: Epoch(0),
        };
        let file_picker_request = FilePickerRequest {
            origin: origin.clone(),
            current_paths: vec!["tests/test.jpeg".into()],
            filter_patterns: vec![FilterPattern(".txt".to_string())],
            allow_select_multiple: false,
            accept_current_paths_for_testing: true,
            select_directory: false,
        };
        filemanager.handle(FileManagerThreadMsg::SelectFiles(
            control_id,
            file_picker_request,
            callback,
        ));

        loop {
            let message = embedder_receiver
                .recv()
                .expect("Should always read message properly");
            match message {
                NetToEmbedderMsg::SelectFiles(_, file_picker_request, response_sender) => {
                    let _ = response_sender.send(Some(file_picker_request.current_paths));
                    break;
                },
                _ => {},
            }
        }

        let selected_files = match result_receiver.recv().expect("Broken channel") {
            EmbedderControlResponse::FilePicker(selected_files) => selected_files,
            _ => unreachable!("Received unexpected EmbedderControlResponse"),
        }
        .expect("Expected to get a list of files from embedder.");

        let selected = selected_files
            .first()
            .expect("Should receive at least one file");

        // Expecting attributes conforming the spec
        assert_eq!(selected.filename, PathBuf::from("test.jpeg"));
        assert_eq!(selected.type_string, "image/jpeg".to_string());

        // Test by reading, expecting same content
        {
            let (tx2, rx2) =
                GenericCallback::new_blocking(profile_traits::time::ProfilerChan(None)).unwrap();
            filemanager.handle(FileManagerThreadMsg::ReadFile(
                tx2,
                selected.id.clone(),
                RelativePos::full_range(),
                origin.clone(),
            ));

            let msg = rx2.recv().expect("Broken channel");

            if let ReadFileProgress::Meta(blob_buf) =
                msg.expect("File manager reading failure is unexpected")
            {
                let in_bytes = blob_buf.bytes;
                let mut bytes = BytesMut::new();
                bytes.extend_from_slice(&in_bytes);

                loop {
                    match rx2
                        .recv()
                        .expect("Broken channel")
                        .expect("File manager reading failure is unexpected")
                    {
                        ReadFileProgress::Meta(_) => {
                            panic!("Invalid FileManager reply");
                        },
                        ReadFileProgress::Partial(bytes_in) => {
                            bytes.extend_from_slice(&bytes_in);
                        },
                        ReadFileProgress::EOF => {
                            break;
                        },
                    }
                }

                assert_eq!(test_file_content, bytes, "Read content differs");
            } else {
                panic!("Invalid FileManager reply");
            }
        }

        // Delete the id
        {
            let (tx2, rx2) = generic_channel::channel().unwrap();
            filemanager.handle(FileManagerThreadMsg::DecRef(
                selected.id.clone(),
                origin.clone(),
                tx2,
            ));

            assert!(rx2.recv().is_ok(), "DecRef is not okay");
        }

        // Test by reading again, expecting read error because we invalidated the id
        {
            let (tx2, rx2) =
                GenericCallback::new_blocking(profile_traits::time::ProfilerChan(None)).unwrap();
            filemanager.handle(FileManagerThreadMsg::ReadFile(
                tx2,
                selected.id.clone(),
                RelativePos::full_range(),
                origin.clone(),
            ));

            let msg = rx2.recv().expect("Broken channel");

            match msg {
                Err(FileManagerThreadError::BlobURLStoreError(
                    BlobURLStoreError::InvalidFileID,
                )) => {},
                other => {
                    assert!(
                        false,
                        "Get unexpected response after deleting the id: {:?}",
                        other
                    );
                },
            }
        }
    }
}
