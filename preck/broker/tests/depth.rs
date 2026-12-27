// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A message is read only if its values are nested no deeper than a limit of our `ipc-channel`
//! fork (#1482, `docs/design/process-broker/1482-how-deep-a-message-is-nested.md`). The fork's
//! own tests hold the count; these hold it for types of the browser that can hold themselves,
//! and show that the deepest message that is read is read on an ordinary thread.

use std::thread;

use devtools_traits::{DebuggerValue, ObjectPreview, PropertyDescriptor};
use embedder_traits::JSValue;
use ipc_channel::MOST_NESTED_LEVELS;
use ipc_channel::ipc::IpcMessage;
use net_traits::response::Response;
use net_traits::{ResourceFetchTiming, ResourceTimingType};
use serde::Serialize;
use serde::de::DeserializeOwned;
use servo_base::id::{MessagePortId, PipelineNamespace, PipelineNamespaceId};
use servo_constellation_traits::{MessagePortImpl, PortMessageTask, StructuredSerializedData};
use servo_url::{ImmutableOrigin, ServoUrl};
use storage_traits::indexeddb::IndexedDBKeyType;

/// Whether `bytes` are read as a `T`, on a thread with the stack that Rust gives a new thread,
/// which is what the threads that read a process's channels have.
fn reads<T: Serialize + DeserializeOwned + 'static>(bytes: Vec<u8>) -> bool {
    thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || IpcMessage::from_data(bytes).to::<T>().is_ok())
        .expect("a thread")
        .join()
        .expect("the reader does not panic")
}

/// The bytes of `links` links of `next` around `end`. Written on a thread with room for them.
fn nested<T: Serialize + 'static>(links: usize, end: fn() -> T, next: fn(T) -> T) -> Vec<u8> {
    thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let value = (0..links).fold(end(), |inside, _| next(inside));
            postcard::to_stdvec(&value).expect("it is written")
        })
        .expect("a thread")
        .join()
        .expect("written")
}

/// The most links that are read. There is such a number, and it is at most the limit.
fn most_links<T: Serialize + DeserializeOwned + 'static>(
    end: fn() -> T,
    next: fn(T) -> T,
) -> usize {
    let refused = (0..=MOST_NESTED_LEVELS)
        .find(|links| !reads::<T>(nested(*links, end, next)))
        .expect("a message above the limit is refused");
    assert!(
        !reads::<T>(nested(4 * MOST_NESTED_LEVELS, end, next)),
        "far above the limit"
    );
    refused.checked_sub(1).expect("the end alone is read")
}

#[test]
fn check_60_the_result_of_a_script() {
    // An array is two levels (the enum and its list), and the value at the end one.
    assert_eq!(
        most_links(|| JSValue::Null, |inside| JSValue::Array(vec![inside])),
        (MOST_NESTED_LEVELS - 1) / 2
    );
}

#[test]
fn check_60_a_key_of_indexed_db() {
    assert_eq!(
        most_links(
            || IndexedDBKeyType::Number(1.0),
            |inside| IndexedDBKeyType::Array(vec![inside])
        ),
        (MOST_NESTED_LEVELS - 1) / 2
    );
}

#[test]
fn check_60_a_value_of_the_console() {
    let most = most_links(
        || DebuggerValue::VoidValue,
        |inside| DebuggerValue::ObjectValue {
            actor: None,
            class: String::new(),
            own_property_length: None,
            preview: Some(Box::new(ObjectPreview {
                kind: String::new(),
                size: None,
                entries: None,
                own_properties: Some(vec![PropertyDescriptor {
                    name: String::new(),
                    value: inside,
                    configurable: true,
                    enumerable: true,
                    writable: true,
                    is_accessor: false,
                }]),
                own_properties_length: None,
                function: None,
                array_length: None,
                items: None,
            })),
            // Without one, nothing is written for it, and `postcard` cannot read that.
            prototype: Some(Box::new(DebuggerValue::VoidValue)),
        },
    );
    // The script previews at most 16 (`MOST_OBJECTS_IN_A_PREVIEW`).
    assert!(most >= 24, "{most} objects inside one another");
}

/// A response with nothing inside it.
fn response() -> Response {
    Response::new(
        ServoUrl::parse("https://example.org/").expect("a URL"),
        ResourceFetchTiming::new(ResourceTimingType::None),
    )
}

#[test]
fn check_60_a_response_of_fetch() {
    let most = most_links(response, |inside| {
        let mut outside = response();
        outside.internal_response = Some(Box::new(inside));
        outside
    });
    // A filtered response holds one inside it, and the type's own decoder refuses a second.
    assert_eq!(most, 1);
}

/// `inside` as the message that waits in a port that is sent.
fn port_with_a_message(inside: StructuredSerializedData) -> StructuredSerializedData {
    thread_local! {
        static NAMESPACE: () = PipelineNamespace::install(PipelineNamespaceId(1482));
    }
    NAMESPACE.with(|_| ());
    let id = MessagePortId::new();
    let mut port = MessagePortImpl::new(id);
    // A port that is not started keeps what arrives.
    port.handle_incoming(PortMessageTask {
        origin: ImmutableOrigin::new_opaque(),
        data: inside,
    });
    StructuredSerializedData {
        ports: Some([(id, port)].into_iter().collect()),
        ..Default::default()
    }
}

// The type with the largest values that is left to the reader's limit: the thread of 2 MiB has
// to take the most that is read of it, and to refuse what is above the limit.
#[test]
fn check_60_a_port_with_a_waiting_message() {
    let most = most_links(StructuredSerializedData::default, port_with_a_message);
    assert!(most >= 24, "{most} ports inside one another");
}

// A value of IndexedDB is kept as bytes that a content process wrote, and is read later by the
// script. The longer chain is one that `postcard` alone cannot read on 2 MiB.
#[test]
fn check_60_a_stored_value_of_indexed_db() {
    fn read(bytes: Vec<u8>) -> bool {
        thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || StructuredSerializedData::from_stored_bytes(&bytes).is_some())
            .expect("a thread")
            .join()
            .expect("the reader does not panic")
    }
    let chain = |links| {
        nested(
            links,
            StructuredSerializedData::default,
            port_with_a_message,
        )
    };
    let most = most_links(StructuredSerializedData::default, port_with_a_message);
    assert!(!read(chain(4096)), "far above the limit");
    assert!(read(chain(most)), "the most that a message may hold");
    assert!(!read(chain(most + 1)), "one more");
}
