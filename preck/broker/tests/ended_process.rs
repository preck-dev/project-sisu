// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What an ended content process kept in the file manager is given back (issue #1716;
//! `docs/design/process-broker/1716-an-ended-process.md`): what the gate to the network writes
//! for the file manager, and the file tokens that the record gives back when it is closed.

use std::sync::{Arc, Once};
use std::time::Duration;

use net_traits::blob_url_store::BlobBuf;
use net_traits::filemanager_thread::{FileManagerThreadMsg, GetTokenForFileReply};
use net_traits::{BlobTokenRevocationRequest, CoreResourceMsg, ResourceThreads};
use preck_broker::{ProcessRecord, admit_resource_threads};
use servo_base::generic_channel::{GenericReceiver, GenericSender, channel};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use uuid::Uuid;

/// How long a test waits for a message that must arrive.
const PATIENCE: Duration = Duration::from_secs(60);

/// How long it waits to see that one does not.
const NOT_LONG: Duration = Duration::from_millis(400);

fn own() -> ServoUrl {
    ServoUrl::parse("http://www.own.example/page.html").expect("an address")
}

fn holding_one_site() -> Arc<ProcessRecord> {
    // Gates work with several processes, and their channels are then the ones that the engine
    // has. Set once for the whole test program.
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Default::default()
        });
    });
    let record = ProcessRecord::quiet("test");
    record.hold_url(&own());
    record
}

/// The process's channel to the network, and what reaches the network.
fn gated(
    record: &Arc<ProcessRecord>,
) -> (
    GenericSender<CoreResourceMsg>,
    GenericReceiver<CoreResourceMsg>,
) {
    let (to_network, port) = channel::<CoreResourceMsg>().expect("a channel");
    let threads = admit_resource_threads(record, &ResourceThreads::new(to_network));
    (threads.core_thread, port)
}

fn next(port: &GenericReceiver<CoreResourceMsg>) -> CoreResourceMsg {
    port.try_recv_timeout(PATIENCE)
        .ok()
        .expect("a message for the network")
}

fn a_blob() -> CoreResourceMsg {
    let buffer = BlobBuf {
        filename: None,
        type_string: String::new(),
        size: 1,
        bytes: vec![b'a'].into(),
    };
    CoreResourceMsg::ToFileManager(FileManagerThreadMsg::PromoteMemory(
        Uuid::new_v4(),
        buffer,
        true,
        own().origin(),
        None,
    ))
}

/// The number in a `FileManagerForProcess`.
fn number_of(message: CoreResourceMsg) -> u64 {
    match message {
        CoreResourceMsg::FileManagerForProcess(number, FileManagerThreadMsg::PromoteMemory(..)) => {
            number
        },
        other => panic!("the blob was not passed on as a process's: {other:?}"),
    }
}

/// What a process makes reaches the file manager as its own, and the end of the process follows
/// all that it sent, with the same number. Another process has another number.
#[test]
fn what_a_process_makes_is_passed_on_as_its_own_and_its_end_follows() {
    let (record, other) = (holding_one_site(), holding_one_site());
    let (gate, port) = gated(&record);
    let (other_gate, other_port) = gated(&other);
    gate.send(a_blob()).expect("the gate takes it");
    other_gate.send(a_blob()).expect("the gate takes it");
    let number = number_of(next(&port));
    assert_ne!(number_of(next(&other_port)), number);

    // Closing the record is not the end of what the process sends: that may still be on its way.
    record.close();
    assert!(!matches!(
        port.try_recv_timeout(NOT_LONG),
        Ok(CoreResourceMsg::ProcessFilesEnded(_))
    ));
    drop(gate);
    loop {
        match next(&port) {
            CoreResourceMsg::ProcessFilesEnded(ended) => {
                assert_eq!(ended, number);
                break;
            },
            CoreResourceMsg::FileManagerForProcess(..) => panic!("after the end"),
            // What closing the record says to the network.
            _ => {},
        }
    }
}

/// The two messages that the gate writes are not the process's to send.
#[test]
fn a_process_does_not_say_whose_a_file_is_or_that_one_has_ended() {
    let record = holding_one_site();
    let (gate, port) = gated(&record);
    gate.send(CoreResourceMsg::ProcessFilesEnded(1))
        .expect("the gate takes it");
    let CoreResourceMsg::ToFileManager(message) = a_blob() else {
        unreachable!()
    };
    gate.send(CoreResourceMsg::FileManagerForProcess(1, message))
        .expect("the gate takes it");
    gate.send(a_blob()).expect("the gate takes it");
    // The first that arrives is the third that was sent.
    let number = number_of(next(&port));
    assert_eq!(record.refused(), 2, "{:?}", record.refusals());
    drop(gate);
    match next(&port) {
        CoreResourceMsg::ProcessFilesEnded(ended) => assert_eq!(ended, number),
        other => panic!("{other:?}"),
    }
}

/// Asks for a token of `blob` as the process does, and answers as the file manager does.
fn give_a_token(
    record: &Arc<ProcessRecord>,
    gate: &GenericSender<CoreResourceMsg>,
    port: &GenericReceiver<CoreResourceMsg>,
    blob: Uuid,
    token: Uuid,
    network_revoke: &GenericSender<CoreResourceMsg>,
) -> GetTokenForFileReply {
    let (reply, answer) = channel::<GetTokenForFileReply>().expect("a channel");
    gate.send(CoreResourceMsg::ToFileManager(
        FileManagerThreadMsg::GetTokenForFile(blob, reply),
    ))
    .expect("the gate takes it");
    let CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(_, to_the_process)) =
        next(port)
    else {
        panic!("a request for a token");
    };
    let (network_refresh, _) = channel::<CoreResourceMsg>().expect("a channel");
    to_the_process
        .send(GetTokenForFileReply {
            token: Some(token),
            revoke_sender: network_revoke.clone(),
            refresh_sender: network_refresh,
        })
        .expect("the first process takes the answer");
    let given = answer
        .try_recv_timeout(PATIENCE)
        .ok()
        .expect("the answer arrives");
    assert!(record.holds_token(blob, token));
    given
}

fn revoked(port: &GenericReceiver<CoreResourceMsg>) -> (Uuid, Uuid) {
    match next(port) {
        CoreResourceMsg::RevokeTokenForFile(request) => (request.blob_id, request.token),
        other => panic!("not a revocation: {other:?}"),
    }
}

/// The tokens that a process holds are given back when its record is closed, once. A revocation
/// that was on its way is still passed on and is not counted, and a token that arrives after the
/// close is given back at once.
#[test]
fn a_closed_record_gives_back_its_file_tokens() {
    let record = holding_one_site();
    let (gate, port) = gated(&record);
    let (network_revoke, revocations) = channel::<CoreResourceMsg>().expect("a channel");
    let (blob, kept, given_up) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let gates = give_a_token(&record, &gate, &port, blob, kept, &network_revoke);
    give_a_token(&record, &gate, &port, blob, given_up, &network_revoke);
    let revoke = |token| {
        CoreResourceMsg::RevokeTokenForFile(BlobTokenRevocationRequest {
            blob_id: blob,
            token,
        })
    };
    gates
        .revoke_sender
        .send(revoke(given_up))
        .expect("the gate takes it");
    assert_eq!(revoked(&revocations), (blob, given_up));

    record.close();
    record.close();
    assert_eq!(revoked(&revocations), (blob, kept));
    assert!(revocations.try_recv_timeout(NOT_LONG).is_err(), "once");

    gates
        .revoke_sender
        .send(revoke(kept))
        .expect("the gate takes it");
    assert_eq!(revoked(&revocations), (blob, kept));
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());

    let late = Uuid::new_v4();
    record.grant_token(blob, late);
    assert_eq!(revoked(&revocations), (blob, late));
}
