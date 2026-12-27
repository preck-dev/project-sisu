// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Check 64 (issue #1600): the routers and new ports that a process names as its own.

use std::sync::Arc;

use preck_broker::{ProcessRecord, constellation};
use servo_base::generic_channel::GenericCallback;
use servo_base::id::{
    BroadcastChannelRouterId, BrowsingContextId, Index, MessagePortId, MessagePortRouterId,
    PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId,
};
use servo_constellation_traits::{BroadcastChannelMsg, ScriptToConstellationMessage as M};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;

#[path = "support/register.rs"]
mod register;
use register::register_a_service_worker;

/// The namespace that the process was started with.
const OWN: u32 = 1;
/// One that a thread of the process asked for since.
const ASKED: u32 = 7;
/// One that another process was given.
const ANOTHERS: u32 = 8;

fn address() -> ServoUrl {
    ServoUrl::parse("http://www.own.example/page.html").expect("an address")
}

/// The numbers that a thread with the namespace `namespace` makes first.
fn numbers_of(namespace: u32) -> (MessagePortRouterId, MessagePortId, BroadcastChannelRouterId) {
    std::thread::spawn(move || {
        PipelineNamespace::install(PipelineNamespaceId(namespace));
        (
            MessagePortRouterId::new(),
            MessagePortId::new(),
            BroadcastChannelRouterId::new(),
        )
    })
    .join()
    .expect("the numbers")
}

/// Each message that gives a router or a new port as the sender's own.
fn messages(
    router: MessagePortRouterId,
    port: MessagePortId,
    broadcasts: BroadcastChannelRouterId,
) -> Vec<M> {
    let origin = address().origin();
    vec![
        M::NewMessagePortRouter(router, GenericCallback::new(|_| {}).expect("a callback")),
        M::RemoveMessagePortRouter(router),
        M::NewMessagePort(router, port),
        M::CompleteMessagePortTransfer(router, Vec::new()),
        M::MessagePortTransferResult(router, Vec::new(), Default::default()),
        M::NewBroadcastChannelRouter(
            broadcasts,
            GenericCallback::new(|_| {}).expect("a callback"),
            origin.clone(),
        ),
        M::NewBroadcastChannelNameInRouter(broadcasts, "x".into(), origin.clone()),
        M::RemoveBroadcastChannelNameInRouter(broadcasts, "x".into(), origin.clone()),
        M::ScheduleBroadcast(
            broadcasts,
            BroadcastChannelMsg {
                origin: origin.clone(),
                channel_name: "x".into(),
                data: Default::default(),
            },
        ),
        M::RemoveBroadcastChannelRouter(broadcasts, origin),
    ]
}

fn page() -> (WebViewId, PipelineId) {
    // Written out: this thread has no namespace to make ids from, and each call gives the same.
    let webview = WebViewId::mock_for_testing(BrowsingContextId {
        namespace_id: PipelineNamespaceId(OWN),
        index: Index::new(1).expect("an index"),
    });
    let pipeline = PipelineId {
        namespace_id: PipelineNamespaceId(OWN),
        index: Index::new(1).expect("an index"),
    };
    (webview, pipeline)
}

fn process() -> Arc<ProcessRecord> {
    let record = ProcessRecord::quiet("test");
    let (webview, pipeline) = page();
    record.set_own_namespace(PipelineNamespaceId(OWN));
    record.hold_url(&address());
    record.hold_pipeline(pipeline, webview, &address());
    record
}

fn passes(record: &Arc<ProcessRecord>, message: M) -> bool {
    let (webview, pipeline) = page();
    constellation::rule(record, (webview, pipeline, message)).is_some()
}

/// Every message with these numbers passes and nothing is counted, or none passes and each is.
#[track_caller]
fn all(
    record: &Arc<ProcessRecord>,
    (router, port, broadcasts): (MessagePortRouterId, MessagePortId, BroadcastChannelRouterId),
    pass: bool,
) {
    for message in messages(router, port, broadcasts) {
        let before = record.refused();
        let name = format!("{message:?}");
        assert_eq!(passes(record, message), pass, "{name}");
        assert_eq!(record.refused() - before, usize::from(!pass), "{name}");
    }
}

#[test]
fn check_64_a_router_or_a_new_port_is_of_a_namespace_that_the_sender_was_given() {
    let record = process();
    all(&record, numbers_of(OWN), true);
    all(&record, numbers_of(ANOTHERS), false);
    all(&record, numbers_of(ASKED), false);
    record.note_namespace(PipelineNamespaceId(ASKED));
    all(&record, numbers_of(ASKED), true);
    // A router of its own with a port of another's numbers.
    let (router, ..) = numbers_of(OWN);
    let (_, port, _) = numbers_of(ANOTHERS);
    assert!(!passes(&record, M::NewMessagePort(router, port)));
}

#[test]
fn check_64_a_service_workers_numbers_pass_for_the_process_that_registered_it() {
    let mut preferences = servo_config::prefs::get().clone();
    preferences.dom_serviceworker_enabled = true;
    servo_config::prefs::set(preferences);

    // The manager's process is given the namespaces of its service workers' threads.
    let (of_this_site, of_another) = (41, 42);
    let other = ServoUrl::parse("http://www.other.example/").expect("an address");
    for (namespace, origin) in [
        (of_this_site, address().origin()),
        (of_another, other.origin()),
    ] {
        let manager = ProcessRecord::for_origin("ServiceWorkerManager(test)", &origin);
        manager.serves_service_workers_of(&origin);
        manager.note_namespace(PipelineNamespaceId(namespace));
    }

    // The service worker speaks through the channel of the page's process.
    let record = process();
    all(&record, numbers_of(of_this_site), false);
    let (webview, pipeline) = page();
    register_a_service_worker(&record, webview, pipeline);
    all(&record, numbers_of(of_this_site), true);
    all(&record, numbers_of(of_another), false);
}
