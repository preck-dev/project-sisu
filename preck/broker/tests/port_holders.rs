// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Check 65 (issue #1600): the ports that a process sends on, takes or passes on.

use std::sync::Arc;

use embedder_traits::{EventLoopWaker, ScriptToEmbedderChan};
use net_traits::ResourceThreads;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::policy_container::PolicyContainer;
use net_traits::request::{CredentialsMode, InsecureRequestsPolicy, Referrer};
use preck_broker::{
    MOST_PASSED_ON_PORTS, MOST_PORT_NUMBERS_OF_A_PROCESS, ProcessRecord, constellation,
};
use servo_base::generic_channel::{GenericCallback, GenericSender, channel};
use servo_base::id::{
    BrowsingContextId, Index, MessagePortId, MessagePortRouterId, PipelineId, PipelineNamespace,
    PipelineNamespaceId, WebViewId, WorkerId,
};
use servo_constellation_traits::{
    DOMMessage, MessagePortImpl, PortMessageTask, PortTransferInfo,
    ScriptToConstellationMessage as M, SharedWorkerConnect, SharedWorkerCreationData,
    SharedWorkerOptions, SharedWorkerType, StructuredSerializedData, TransformStreamData,
    WorkerGlobalScopeInit,
};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use storage_traits::StorageThreads;
use uuid::Uuid;

/// The namespace that the process was started with.
const OWN: u32 = 1;
/// One that another process was given.
const ANOTHERS: u32 = 8;

fn address() -> ServoUrl {
    ServoUrl::parse("http://www.own.example/page.html").expect("an address")
}

/// A router and a port that a thread with the namespace `namespace` makes first.
fn numbers_of(namespace: u32) -> (MessagePortRouterId, MessagePortId) {
    std::thread::spawn(move || {
        PipelineNamespace::install(PipelineNamespaceId(namespace));
        (MessagePortRouterId::new(), MessagePortId::new())
    })
    .join()
    .expect("the numbers")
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

/// Data that carries `port`, inside a message that waits in a port of the sender's own.
fn carrying(port: MessagePortId) -> StructuredSerializedData {
    let (_, own) = numbers_of(OWN);
    let inner = StructuredSerializedData {
        ports: Some([(port, MessagePortImpl::new(port))].into_iter().collect()),
        ..Default::default()
    };
    let mut outer = MessagePortImpl::new(own);
    // A new port is not enabled: it keeps what comes.
    let not_dispatched = outer.handle_incoming(PortMessageTask {
        origin: address().origin(),
        data: inner,
    });
    assert!(not_dispatched.is_none());
    StructuredSerializedData {
        ports: Some([(own, outer)].into_iter().collect()),
        ..Default::default()
    }
}

/// Data with a transform stream of the sender's own, one side of which goes through `port`.
fn streaming(port: MessagePortId, readable: bool) -> StructuredSerializedData {
    let (_, stream) = numbers_of(OWN);
    let (_, other) = numbers_of(OWN);
    let side = |id| (id, MessagePortImpl::new(id));
    let (first, second) = if readable {
        (port, other)
    } else {
        (other, port)
    };
    let data = TransformStreamData {
        readable: side(first),
        writable: side(second),
    };
    StructuredSerializedData {
        transform_streams: Some([(stream, data)].into_iter().collect()),
        ..Default::default()
    }
}

fn post(data: StructuredSerializedData) -> M {
    M::PostMessage {
        target: BrowsingContextId {
            namespace_id: PipelineNamespaceId(OWN),
            index: Index::new(1).expect("an index"),
        },
        source: page().1,
        source_origin: address().origin(),
        target_origin: None,
        data,
    }
}

#[derive(Clone)]
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {}
}

/// A channel that nobody reads: the gate only looks at the message.
fn unread<T>() -> GenericSender<T>
where
    T: for<'de> serde::Deserialize<'de> + serde::Serialize,
{
    channel().expect("a channel").0
}

/// The wish to connect to a shared worker, which hands `port` to the worker's manager.
fn connect(port: MessagePortImpl) -> M {
    let (_, connection_id) = numbers_of(OWN);
    let (webview_id, pipeline_id) = page();
    let init = WorkerGlobalScopeInit {
        resource_threads: ResourceThreads::new(unread()),
        storage_threads: StorageThreads::new(unread(), unread(), unread(), unread()),
        mem_profiler_chan: profile_traits::mem::ProfilerChan(unread()),
        time_profiler_chan: profile_traits::time::ProfilerChan(None),
        to_devtools_sender: None,
        from_devtools_sender: None,
        script_to_constellation_chan: unread(),
        script_to_embedder_chan: ScriptToEmbedderChan::new(
            crossbeam_channel::unbounded().0,
            Box::new(NoWaker),
        ),
        worker_id: WorkerId(Uuid::new_v4()),
        animation_frame_provider_supported: false,
        pipeline_id,
        owned_by_a_page: true,
        top_level_url: Some(address()),
        origin: address().origin(),
        inherited_secure_context: None,
        inherited_upgrade_insecure_navigations_set: Default::default(),
        unminify_js: false,
        webgl_chan: None,
        online: true,
    };
    M::ConnectSharedWorker(Box::new(SharedWorkerConnect {
        connection_id,
        port,
        reply: GenericCallback::new(|_| {}).expect("a callback"),
        creation: SharedWorkerCreationData {
            init,
            webview_id,
            browsing_context_id: BrowsingContextId {
                namespace_id: PipelineNamespaceId(OWN),
                index: Index::new(1).expect("an index"),
            },
            top_level_site: None,
            options: SharedWorkerOptions {
                name: String::new(),
                worker_type: SharedWorkerType::Classic,
                credentials: CredentialsMode::CredentialsSameOrigin,
                extended_lifetime: false,
            },
            url: UrlWithBlobClaim::new(address(), None).into_transfer(),
            referrer: Referrer::NoReferrer,
            policy_container: Arc::new(PolicyContainer::default()),
            insecure_requests_policy: InsecureRequestsPolicy::DoNotUpgrade,
            has_trustworthy_ancestor_origin: false,
            is_nested_browsing_context: false,
        },
    }))
}

/// A port of the sender's own in which a message waits that carries `port`.
fn holding(port: MessagePortId) -> MessagePortImpl {
    let (_, outer) = carrying(port)
        .ports
        .and_then(|ports| ports.into_iter().next())
        .expect("the outer port");
    outer
}

/// Each message that names `port` to send it on, take it or pass it on.
fn messages(port: MessagePortId) -> Vec<M> {
    let (router, own) = numbers_of(OWN);
    let task = || PortMessageTask {
        origin: address().origin(),
        data: carrying(port),
    };
    let given_back = PortTransferInfo {
        port_message_queue: [task()].into_iter().collect(),
        disentangled: false,
    };
    vec![
        M::MessagePortShipped(port),
        M::CompleteMessagePortTransfer(router, vec![own, port]),
        M::MessagePortTransferResult(
            router,
            Vec::new(),
            [(own, given_back)].into_iter().collect(),
        ),
        M::RerouteMessagePort(own, task()),
        post(carrying(port)),
        post(streaming(port, true)),
        post(streaming(port, false)),
        connect(MessagePortImpl::new(port)),
        connect(holding(port)),
        M::ForwardDOMMessage(
            DOMMessage {
                origin: address().origin(),
                pipeline_id: page().1,
                data: carrying(port),
            },
            address(),
        ),
    ]
}

/// Whether the gate passes `message`, and counts it if not.
#[track_caller]
fn sends(record: &Arc<ProcessRecord>, message: M, pass: bool) {
    let (webview, pipeline) = page();
    let before = record.refused();
    let name = format!("{message:?}");
    let passed = constellation::rule(record, (webview, pipeline, message)).is_some();
    assert_eq!(passed, pass, "{name}");
    assert_eq!(record.refused() - before, usize::from(!pass), "{name}");
}

/// Each message of [`messages`], from a process of its own that `handed` has set up: what
/// passes a port on gives it up.
#[track_caller]
fn all(handed: impl Fn(&ProcessRecord), port: MessagePortId, pass: bool) {
    for message in messages(port) {
        let record = process();
        handed(&record);
        sends(&record, message, pass);
        // Refused and counted, and not towards the end of the process.
        assert_eq!(record.why_to_end(std::time::Duration::ZERO), None);
    }
}

/// The messages that name a port without carrying it.
fn names(port: MessagePortId) -> [M; 2] {
    let (router, _) = numbers_of(OWN);
    [
        M::MessagePortShipped(port),
        M::CompleteMessagePortTransfer(router, vec![port]),
    ]
}

/// The messages of [`messages`] that carry the port.
fn carriers(port: MessagePortId) -> impl Iterator<Item = M> {
    messages(port).into_iter().skip(names(port).len())
}

/// A port that the process made and no message of [`messages`] names beside the one in question.
/// Its number is not that of [`numbers_of`]'s port: routers and ports are counted together.
fn made() -> MessagePortId {
    std::thread::spawn(|| {
        PipelineNamespace::install(PipelineNamespaceId(OWN));
        let _ = MessagePortId::new();
        let _ = MessagePortId::new();
        MessagePortId::new()
    })
    .join()
    .expect("the port")
}

#[test]
fn check_65_a_process_names_only_the_ports_that_it_made_or_was_handed() {
    let (_, own) = numbers_of(OWN);
    let (_, another) = numbers_of(ANOTHERS);
    all(|_| {}, own, true);
    all(|_| {}, another, false);
    all(|record| record.hand_port(another), another, true);
}

#[test]
fn check_65_a_port_that_was_passed_on_is_no_longer_the_senders() {
    let (_, another) = numbers_of(ANOTHERS);
    // One that the process made, and one that it was handed.
    for (port, was_handed) in [(made(), false), (another, true)] {
        for (first, carrier) in carriers(port).enumerate() {
            let record = process();
            if was_handed {
                record.hand_port(port);
            }
            // A page says that it sends the port on, and then sends what carries it.
            sends(&record, M::MessagePortShipped(port), true);
            sends(&record, carrier, true);
            for message in names(port) {
                sends(&record, message, false);
            }
            // Nor in another message.
            let again = carriers(port).nth(first).expect("the same message");
            sends(&record, again, false);
            // It comes back in a message to the process: the process's again.
            record.hand_port(port);
            for message in names(port) {
                sends(&record, message, true);
            }
        }
    }
}

#[test]
fn check_65_a_port_that_was_passed_on_cannot_be_made_again() {
    let port = made();
    let (router, _) = numbers_of(OWN);
    let record = process();
    sends(&record, M::NewMessagePort(router, port), true);
    sends(&record, post(carrying(port)), true);
    sends(&record, M::NewMessagePort(router, port), false);
}

/// What `MessagePortTransferResult` gives back for two ports: a message for each.
fn given_back_in_two(first: StructuredSerializedData, second: StructuredSerializedData) -> M {
    let (router, one) = numbers_of(OWN);
    let other = made();
    let queue = |data| PortTransferInfo {
        port_message_queue: [PortMessageTask {
            origin: address().origin(),
            data,
        }]
        .into_iter()
        .collect(),
        disentangled: false,
    };
    M::MessagePortTransferResult(
        router,
        Vec::new(),
        [(one, queue(first)), (other, queue(second))]
            .into_iter()
            .collect(),
    )
}

#[test]
fn check_65_a_port_is_not_given_back_in_two_messages() {
    let (_, another) = numbers_of(ANOTHERS);
    let record = process();
    record.hand_port(another);
    // Within one message the port is named twice, as its key and as its own number.
    sends(
        &record,
        given_back_in_two(carrying(another), Default::default()),
        true,
    );
    // Two messages with a port each, which share nothing.
    let (_, second) = numbers_of(ANOTHERS + 1);
    let plain = |port: MessagePortId| StructuredSerializedData {
        ports: Some([(port, MessagePortImpl::new(port))].into_iter().collect()),
        ..Default::default()
    };
    let record = process();
    record.hand_port(another);
    record.hand_port(second);
    sends(
        &record,
        given_back_in_two(plain(another), plain(second)),
        true,
    );
    // The same port in both, and nothing else that could be why it is refused.
    let record = process();
    record.hand_port(another);
    let twice = given_back_in_two(plain(another), plain(another));
    sends(&record, twice, false);
    assert_eq!(record.why_to_end(std::time::Duration::ZERO), None);
    // Refused, it gave nothing up.
    sends(&record, M::MessagePortShipped(another), true);
}

#[test]
fn check_65_a_message_that_is_refused_gives_no_port_up() {
    let port = made();
    let (_, another) = numbers_of(ANOTHERS);
    let record = process();
    let mut data = carrying(port);
    data.ports
        .as_mut()
        .expect("the ports")
        .insert(another, MessagePortImpl::new(another));
    sends(&record, post(data), false);
    for message in names(port) {
        sends(&record, message, true);
    }
}

/// A message that posts to `port`, and carries nothing.
fn posting_to(port: MessagePortId) -> M {
    M::RerouteMessagePort(
        port,
        PortMessageTask {
            origin: address().origin(),
            data: Default::default(),
        },
    )
}

#[test]
fn check_65_a_process_posts_only_to_ports_that_are_its_business() {
    let (_, another) = numbers_of(ANOTHERS);
    let (_, its_other_end) = numbers_of(ANOTHERS + 1);
    let record = process();
    sends(&record, posting_to(made()), true);
    sends(&record, posting_to(another), false);
    sends(&record, posting_to(its_other_end), false);
    assert_eq!(record.why_to_end(std::time::Duration::ZERO), None);

    // Handed one end: it posts to both, also after it has passed its own on. The other end is
    // not thereby its to take.
    record.hand_port(another);
    record.hand_other_end(another, its_other_end);
    sends(&record, posting_to(its_other_end), true);
    sends(&record, M::MessagePortShipped(its_other_end), false);
    sends(&record, post(carrying(another)), true);
    sends(&record, posting_to(another), true);
    sends(&record, posting_to(its_other_end), true);
    sends(&record, M::MessagePortShipped(another), false);
}

#[test]
fn check_65_a_process_entangles_and_disentangles_only_its_own_ports() {
    let port = made();
    let (_, own) = numbers_of(OWN);
    let (_, another) = numbers_of(ANOTHERS);
    let record = process();
    sends(&record, M::EntanglePorts(own, port), true);
    sends(&record, M::EntanglePorts(own, another), false);
    sends(&record, M::EntanglePorts(another, own), false);
    sends(&record, M::DisentanglePorts(another, None), false);
    sends(&record, M::DisentanglePorts(another, Some(own)), false);
    // Whether the second port is the other end is the constellation's to say.
    sends(&record, M::DisentanglePorts(own, Some(another)), true);
    sends(&record, M::DisentanglePorts(own, None), true);
    assert_eq!(record.why_to_end(std::time::Duration::ZERO), None);
}

/// `count` ports of the namespace `namespace`, all different.
fn many_of(namespace: u32, count: usize) -> Vec<MessagePortId> {
    std::thread::spawn(move || {
        PipelineNamespace::install(PipelineNamespaceId(namespace));
        (0..count).map(|_| MessagePortId::new()).collect()
    })
    .join()
    .expect("the ports")
}

/// Data that carries `port` and nothing else.
fn carrying_only(port: MessagePortId) -> StructuredSerializedData {
    StructuredSerializedData {
        ports: Some([(port, MessagePortImpl::new(port))].into_iter().collect()),
        ..Default::default()
    }
}

/// A message that carries the one port `port`.
fn posting_port(port: MessagePortId) -> M {
    post(carrying_only(port))
}

/// A process has room for so many port numbers of its own that it made or passed on and has not
/// disentangled. Without room, a message that would take more is refused, and the process goes on.
#[test]
fn check_65_the_port_numbers_of_a_process_are_bounded() {
    let record = process();
    let (router, _) = numbers_of(OWN);
    let (webview, pipeline) = page();
    let own = many_of(OWN, MOST_PORT_NUMBERS_OF_A_PROCESS + 3);
    let makes = |port| M::NewMessagePort(router, port);
    let most = MOST_PORT_NUMBERS_OF_A_PROCESS;
    for port in &own[..most - 2] {
        assert!(constellation::rule(&record, (webview, pipeline, makes(*port))).is_some());
    }
    // A made port that is sent stays one number; one that was never made takes one too.
    sends(&record, posting_port(own[0]), true);
    sends(&record, posting_port(own[most - 2]), true);
    sends(&record, makes(own[most - 1]), true);

    sends(&record, makes(own[most]), false);
    sends(&record, posting_port(own[most]), false);
    // What is counted still goes, also what a transfer that has ended gives back.
    sends(&record, posting_port(own[1]), true);
    record.hand_port(own[0]);
    let (_, another) = numbers_of(ANOTHERS);
    record.hand_port(another);
    sends(
        &record,
        given_back_in_two(carrying_only(own[0]), carrying_only(another)),
        true,
    );
    // What carries no port still goes.
    sends(&record, post(Default::default()), true);

    // Disentangling frees the first port's number, and that one only.
    sends(&record, M::DisentanglePorts(own[2], Some(own[3])), true);
    sends(&record, makes(own[most]), true);
    sends(&record, makes(own[most + 1]), false);
    assert_eq!(record.why_to_end(std::time::Duration::ZERO), None);
}

/// Who posts ports to a process cannot use up its room: they are not of its numbers.
#[test]
fn check_65_ports_that_a_process_is_handed_take_none_of_its_room() {
    let record = process();
    let theirs = many_of(ANOTHERS, MOST_PORT_NUMBERS_OF_A_PROCESS);
    for port in &theirs {
        record.hand_port(*port);
    }
    let (router, own) = numbers_of(OWN);
    sends(&record, M::NewMessagePort(router, own), true);
    sends(&record, posting_port(own), true);
    // Nor do they when it passes them on.
    sends(&record, posting_port(theirs[0]), true);
}

/// A port that another process closes is dropped by the constellation, which tells the record of
/// its maker: the number is free there, and the port is no longer noted as passed on.
#[test]
fn check_65_a_port_that_another_process_closed_takes_no_room_of_its_maker() {
    let maker = process();
    let closer = ProcessRecord::quiet("closer");
    let (webview, pipeline) = page();
    closer.set_own_namespace(PipelineNamespaceId(ANOTHERS));
    closer.hold_url(&address());
    closer.hold_pipeline(pipeline, webview, &address());
    let (router, _) = numbers_of(OWN);
    let own = many_of(OWN, MOST_PORT_NUMBERS_OF_A_PROCESS + 1);
    let makes = |port| M::NewMessagePort(router, port);
    let most = MOST_PORT_NUMBERS_OF_A_PROCESS;
    for port in &own[..most] {
        assert!(constellation::rule(&maker, (webview, pipeline, makes(*port))).is_some());
    }
    sends(&maker, posting_port(own[0]), true);
    sends(&maker, makes(own[most]), false);

    closer.hand_port(own[0]);
    sends(&closer, M::DisentanglePorts(own[0], None), true);
    // Nothing is free before the constellation has dropped the port.
    sends(&maker, makes(own[most]), false);
    sends(&maker, M::MessagePortShipped(own[0]), false);

    maker.port_dropped(own[0]);
    sends(&maker, M::MessagePortShipped(own[0]), true);
    sends(&maker, makes(own[most]), true);
}

/// A process keeps a port that it disentangled, which a page may still send on, but only so
/// many of them: a dropped port counts against nobody.
#[test]
fn check_65_what_stays_of_ports_that_were_disentangled_is_bounded() {
    let ports = many_of(ANOTHERS, MOST_PASSED_ON_PORTS + 2);
    let record = process();
    let disentangle = |port| {
        record.hand_port(port);
        sends(&record, M::DisentanglePorts(port, None), true);
    };
    // One that it passes on afterwards leaves this list, as does one that it is handed again.
    disentangle(ports[0]);
    sends(&record, posting_port(ports[0]), true);
    disentangle(ports[1]);
    record.hand_port(ports[1]);
    for port in &ports[2..] {
        disentangle(*port);
    }
    sends(&record, posting_to(ports[0]), true);
    sends(&record, M::MessagePortShipped(ports[1]), true);
    sends(&record, M::MessagePortShipped(ports[2]), true);

    // The oldest of them goes for one more.
    disentangle(ports[0]);
    sends(&record, M::MessagePortShipped(ports[2]), false);
    sends(&record, M::MessagePortShipped(ports[3]), true);
}

#[test]
fn check_65_what_stays_of_ports_that_were_passed_on_is_bounded() {
    let ports = many_of(ANOTHERS, MOST_PASSED_ON_PORTS + 1);
    let other_ends = many_of(ANOTHERS + 1, MOST_PASSED_ON_PORTS + 1);
    let held = many_of(ANOTHERS + 2, 1)[0];
    let its_other_end = many_of(ANOTHERS + 3, 1)[0];
    let record = process();
    record.hand_port(held);
    record.hand_other_end(held, its_other_end);
    // The first of them comes back and is passed on again, which makes the second the oldest.
    let pass_on = |port: MessagePortId, other: MessagePortId| {
        record.hand_port(port);
        record.hand_other_end(port, other);
        let carried = StructuredSerializedData {
            ports: Some([(port, MessagePortImpl::new(port))].into_iter().collect()),
            ..Default::default()
        };
        sends(&record, post(carried), true);
        assert!(record.passed_on_ports_kept() <= MOST_PASSED_ON_PORTS);
    };
    for index in 0..MOST_PASSED_ON_PORTS {
        pass_on(ports[index], other_ends[index]);
    }
    pass_on(ports[0], other_ends[0]);
    pass_on(
        ports[MOST_PASSED_ON_PORTS],
        other_ends[MOST_PASSED_ON_PORTS],
    );
    assert_eq!(record.passed_on_ports_kept(), MOST_PASSED_ON_PORTS);

    sends(&record, posting_to(ports[1]), false);
    sends(&record, posting_to(other_ends[1]), false);
    for index in [0, 2, MOST_PASSED_ON_PORTS] {
        sends(&record, posting_to(ports[index]), true);
        sends(&record, posting_to(other_ends[index]), true);
    }
    // The one that it still holds keeps every right.
    sends(&record, posting_to(its_other_end), true);
    sends(&record, posting_to(held), true);
    sends(&record, M::MessagePortShipped(held), true);
}

/// The constellation may drop a port that its maker disentangled only after the gate has passed
/// what the maker sent since. The drop takes none of that back.
#[test]
fn check_65_a_late_drop_gives_no_passed_on_port_back() {
    let record = process();
    let (router, _) = numbers_of(OWN);
    let port = many_of(OWN, 1)[0];
    sends(&record, M::NewMessagePort(router, port), true);
    sends(&record, M::DisentanglePorts(port, None), true);
    // Nor is it made a second time.
    sends(&record, M::NewMessagePort(router, port), false);
    sends(&record, posting_port(port), true);
    sends(&record, M::MessagePortShipped(port), false);
    record.port_dropped(port);
    sends(&record, M::MessagePortShipped(port), false);
}

/// A port that is sent on after its maker disentangled it stays counted when the drop comes.
#[test]
fn check_65_a_late_drop_uncounts_no_port_sent_after_it_was_disentangled() {
    let record = process();
    let (router, _) = numbers_of(OWN);
    let (webview, pipeline) = page();
    let most = MOST_PORT_NUMBERS_OF_A_PROCESS;
    let own = many_of(OWN, most + 1);
    let makes = |port| M::NewMessagePort(router, port);
    sends(&record, makes(own[0]), true);
    sends(&record, M::DisentanglePorts(own[0], None), true);
    sends(&record, posting_port(own[0]), true);
    for port in &own[1..most] {
        assert!(constellation::rule(&record, (webview, pipeline, makes(*port))).is_some());
    }
    sends(&record, makes(own[most]), false);
    record.port_dropped(own[0]);
    sends(&record, makes(own[most]), false);
    sends(&record, M::MessagePortShipped(own[0]), false);
}

/// The ports that a process disentangled and the constellation has not dropped yet are bounded.
#[test]
fn check_65_the_ports_that_await_their_drop_are_bounded() {
    let record = process();
    let (router, _) = numbers_of(OWN);
    let (webview, pipeline) = page();
    let most = MOST_PORT_NUMBERS_OF_A_PROCESS;
    let own = many_of(OWN, most + 1);
    let makes = |port| M::NewMessagePort(router, port);
    for port in &own[..most] {
        for message in [makes(*port), M::DisentanglePorts(*port, None)] {
            assert!(constellation::rule(&record, (webview, pipeline, message)).is_some());
        }
    }
    sends(&record, makes(own[most]), false);
    record.port_dropped(own[0]);
    sends(&record, makes(own[most]), true);
}
