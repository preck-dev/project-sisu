// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Check 56: what waits for a port is bounded for each content process (#728).

use std::sync::Arc;

use preck_broker::{
    AnswerBounds, DESCRIPTORS_OF_A_PROCESS, DescriptorBudget, MOST_WAITING_PORT_BYTES,
    MOST_WAITING_PORT_MESSAGES, ProcessRecord,
};

fn process(budget: &Arc<DescriptorBudget>) -> Arc<ProcessRecord> {
    ProcessRecord::quiet_with_budget("process", AnswerBounds::default(), Arc::clone(budget))
}

#[test]
fn the_number_of_waiting_messages_is_bounded_for_each_process() {
    let budget = DescriptorBudget::unlimited();
    let (one, other) = (process(&budget), process(&budget));
    let mut held: Vec<_> = (0..MOST_WAITING_PORT_MESSAGES)
        .map(|_| one.hold_port_message(100, 0).expect("within the bound"))
        .collect();
    assert!(one.hold_port_message(100, 0).is_none());
    assert_eq!(one.refusals().len(), 1);
    // The other process has its own.
    assert!(other.hold_port_message(100, 0).is_some());
    // What has arrived makes room.
    held.pop();
    assert!(one.hold_port_message(100, 0).is_some());
}

#[test]
fn the_bytes_of_waiting_messages_are_bounded() {
    let record = process(&DescriptorBudget::unlimited());
    let held = record
        .hold_port_message(MOST_WAITING_PORT_BYTES - 1, 0)
        .expect("within the bound");
    assert!(record.hold_port_message(2, 0).is_none());
    assert!(record.hold_port_message(usize::MAX, 0).is_none());
    assert!(record.hold_port_message(1, 0).is_some());
    drop(held);
    assert!(
        record
            .hold_port_message(MOST_WAITING_PORT_BYTES, 0)
            .is_some()
    );
}

/// Each picture is a descriptor of the first process, out of the budget of #532.
#[test]
fn the_shared_memory_of_waiting_messages_is_in_the_budget() {
    let budget = DescriptorBudget::for_limit(8192);
    let record = process(&budget);
    let before = budget.used();
    assert_eq!(before, DESCRIPTORS_OF_A_PROCESS);
    let held: Vec<_> = std::iter::from_fn(|| record.hold_port_message(10, 1))
        .take(MOST_WAITING_PORT_MESSAGES)
        .collect();
    // One process alone has the shared half, and a part of what is above it.
    assert!(held.len() >= 3000, "{}", held.len());
    assert!(held.len() < budget.most(), "{}", held.len());
    assert_eq!(budget.used(), before + held.len());
    // A message without a picture still waits, and another process has its share.
    assert!(record.hold_port_message(10, 0).is_some());
    assert!(process(&budget).hold_port_message(10, 100).is_some());
    drop(held);
    assert_eq!(budget.used(), DESCRIPTORS_OF_A_PROCESS);
}

/// The queue to the process that receives what was kept for a port.
#[cfg(target_os = "linux")]
mod queue {
    use std::sync::{Arc, Once};
    use std::thread;
    use std::time::{Duration, Instant};

    use euclid::default::Size2D;
    use ipc_channel::ipc::{self, IpcReceiver, IpcSender};
    use pixels::SharedSnapshot;
    use preck_broker::{
        AnswerBounds, DESCRIPTORS_OF_A_PROCESS, DESCRIPTORS_OF_A_SENDER, DescriptorBudget,
        MOST_UNSENT_PORT_BYTES, ProcessRecord, ProcessSender, QUEUED_REGIONS_OF_A_PROCESS,
    };
    use script_traits::ScriptThreadMessage;
    use serde::{Deserialize, Serialize, Serializer};
    use servo_base::generic_channel::{
        GenericReceiver, GenericSharedMemory, SendError, channel, measure_answer,
        note_port_message, proxy_ipc_sender, use_ipc,
    };
    use servo_base::id::{
        BrowsingContextId, ImageBitmapId, Index, PipelineId, PipelineNamespace,
        PipelineNamespaceId, TEST_WEBVIEW_ID,
    };
    use servo_config::opts::{self, Opts};
    use servo_config::prefs::PrefValue;
    use servo_constellation_traits::{
        BroadcastChannelMsg, FormPost, LoadData, LoadOrigin, NavigationHistoryBehavior,
        PortMessageTask, SerializableImageBitmap, StructuredSerializedData,
    };
    use servo_url::ServoUrl;

    /// What the first process sends into a port router, as the queue sees it.
    #[derive(Debug, Deserialize, Serialize)]
    enum Sent {
        Answer(Vec<u8>),
        /// An answer with pictures that is not a port's.
        Pictures(Vec<GenericSharedMemory>),
        /// A message of a port with any number of pictures.
        Ports(
            #[serde(serialize_with = "of_a_port")] usize,
            Vec<GenericSharedMemory>,
        ),
        /// A message of a port, with its place in the order and a picture.
        Port(
            #[serde(serialize_with = "of_a_port")] usize,
            GenericSharedMemory,
        ),
    }

    /// As `PortMessageTask` says what it is.
    fn of_a_port<S: Serializer>(place: &usize, serializer: S) -> Result<S::Ok, S::Error> {
        note_port_message();
        place.serialize(serializer)
    }

    const MIB: usize = 1024 * 1024;

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "waited for {what} for 20 seconds"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn ipc_channels() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            opts::initialize_options(Opts {
                multiprocess: true,
                ..Opts::default()
            });
        });
        assert!(use_ipc(), "the channels are between processes");
    }

    /// A sender that the first process answers into, for a process that has not started to read:
    /// the writer stands in a first answer that is larger than the socket's buffer.
    fn not_reading(record: &Arc<ProcessRecord>) -> (IpcSender<Sent>, IpcReceiver<Sent>) {
        ipc_channels();
        let (theirs, unread) = ipc::channel::<Sent>().expect("a channel");
        let ours = proxy_ipc_sender(&record.answers().scope_of("test"), theirs).expect("admitted");
        ours.send(Sent::Answer(vec![0; 4 * MIB])).expect("sent");
        wait_until("the first answer to be queued", || {
            record.answers().unsent() == 1
        });
        (ours, unread)
    }

    /// A hand-over is one message of up to 512 MiB and others behind it: the 32 MiB of the other
    /// answers must not drop them.
    #[test]
    fn port_messages_wait_beside_the_other_answers() {
        let record = ProcessRecord::quiet("process");
        let answers = record.answers();
        let (ours, unread) = not_reading(&record);
        let picture = GenericSharedMemory::from_byte(1, 12 * MIB);
        for place in 0..4 {
            ours.send(Sent::Port(place, picture.clone())).expect("sent");
        }
        ours.send(Sent::Answer(vec![1; MIB])).expect("sent");
        wait_until("all to be queued or dropped", || {
            answers.unsent() + answers.dropped() == 6
        });
        assert_eq!(answers.dropped(), 0);
        assert!(answers.unsent_port_bytes() >= 48 * MIB);
        assert!(answers.unsent_bytes() < 6 * MIB);
        // The four pictures are in the process's own allowance, not in the shared budget.
        assert_eq!(answers.descriptors(), DESCRIPTORS_OF_A_SENDER);

        assert!(matches!(unread.recv(), Ok(Sent::Answer(answer)) if answer.len() == 4 * MIB));
        for place in 0..4 {
            assert!(matches!(unread.recv(), Ok(Sent::Port(at, _)) if at == place));
        }
        assert!(matches!(unread.recv(), Ok(Sent::Answer(answer)) if answer.len() == MIB));
        wait_until("the queue to be empty, and what it held given back", || {
            answers.unsent() == 0 &&
                answers.unsent_port_bytes() == 0 &&
                answers.descriptors() == DESCRIPTORS_OF_A_SENDER
        });
    }

    /// The shared memory of any queued answer is a descriptor of the first process too.
    #[test]
    fn the_shared_memory_of_queued_answers_is_in_the_budget() {
        let budget = DescriptorBudget::for_limit(400);
        let record = ProcessRecord::quiet_with_budget(
            "process",
            AnswerBounds::default(),
            Arc::clone(&budget),
        );
        let answers = record.answers();
        let (ours, unread) = not_reading(&record);
        let picture = GenericSharedMemory::from_byte(1, 4);
        for _ in 0..10 {
            ours.send(Sent::Pictures(vec![picture.clone(); 30]))
                .expect("sent");
        }
        wait_until("one to be dropped", || answers.dropped() == 1);
        // Four fit in the share of this process, behind the answer that is being written.
        assert_eq!(answers.unsent(), 5);
        assert_eq!(answers.descriptors(), DESCRIPTORS_OF_A_SENDER + 4 * 30);

        assert!(matches!(unread.recv(), Ok(Sent::Answer(_))));
        for _ in 0..4 {
            assert!(matches!(unread.recv(), Ok(Sent::Pictures(pictures)) if pictures.len() == 30));
        }
        assert!(
            unread.recv().is_err(),
            "the sender of the dropped answer is closed"
        );
        drop(ours);
        wait_until("what it held to be given back", || {
            answers.descriptors() == 0
        });
        assert_eq!(budget.used(), DESCRIPTORS_OF_A_PROCESS);
    }

    /// The navigation of a frame that sends a form again: its body is a region of shared memory.
    fn navigation_with_a_form() -> ScriptThreadMessage {
        let address = ServoUrl::parse("http://www.own.example/form").expect("an address");
        let mut load = LoadData::new(
            LoadOrigin::Constellation,
            address.clone(),
            None,
            None,
            net_traits::request::Referrer::NoReferrer,
            Default::default(),
            None,
            None,
            Default::default(),
            false,
            Default::default(),
        );
        load.form_post = Some(FormPost {
            url: address,
            body: GenericSharedMemory::from_byte(b'a', 4),
        });
        let namespace_id = PipelineNamespaceId(1);
        let index = Index::new(1).expect("an index");
        ScriptThreadMessage::NavigateIframe(
            PipelineId {
                namespace_id,
                index,
            },
            BrowsingContextId {
                namespace_id,
                index: Index::new(1).expect("an index"),
            },
            load,
            NavigationHistoryBehavior::Push,
            None,
        )
    }

    /// A script port of a process of its own, under `budget`, and what the process reads.
    fn script_port(
        budget: &Arc<DescriptorBudget>,
    ) -> (
        Arc<ProcessRecord>,
        ProcessSender<ScriptThreadMessage>,
        GenericReceiver<ScriptThreadMessage>,
    ) {
        ipc_channels();
        let record = ProcessRecord::quiet_with_budget(
            "process",
            AnswerBounds::default(),
            Arc::clone(budget),
        );
        let (port, unread) = channel::<ScriptThreadMessage>().expect("a channel");
        let sender = ProcessSender::new(&record, "script-port", port);
        (record, sender, unread)
    }

    /// Queue a message that is larger than the socket's buffer: the writer stands in it until
    /// the process reads.
    fn stop_the_writer(sender: &ProcessSender<ScriptThreadMessage>) {
        let large = vec![("x".repeat(4 * MIB), PrefValue::Bool(true))];
        sender
            .send(ScriptThreadMessage::PreferencesUpdated(large))
            .expect("queued");
    }

    fn read_the_large_message_and_forms(
        unread: &GenericReceiver<ScriptThreadMessage>,
        forms: usize,
    ) {
        assert!(matches!(
            unread.recv(),
            Ok(ScriptThreadMessage::PreferencesUpdated(_))
        ));
        for _ in 0..forms {
            assert!(matches!(
                unread.recv(),
                Ok(ScriptThreadMessage::NavigateIframe(..))
            ));
        }
    }

    /// Check 59: a process that reads gets the message with shared memory, however full the
    /// budget is.
    #[test]
    fn check_59_a_script_port_that_is_read_needs_no_room_in_a_full_budget() {
        let full = DescriptorBudget::for_limit(0);
        let (record, sender, unread) = script_port(&full);
        assert!(full.used() > full.most());
        for _ in 0..2 * QUEUED_REGIONS_OF_A_PROCESS {
            sender.send(navigation_with_a_form()).expect("queued");
            assert!(matches!(
                unread.recv(),
                Ok(ScriptThreadMessage::NavigateIframe(..))
            ));
            wait_until("it to be written", || sender.unsent() == 0);
        }
        assert_eq!(sender.dropped(), 0);
        assert_eq!(record.answers().descriptors(), 0);
        assert_eq!(full.used(), DESCRIPTORS_OF_A_PROCESS);
    }

    /// Check 59: past the allowance and with a full budget, the sender of a process that does not
    /// read stops.
    #[test]
    fn check_59_a_script_port_stops_past_the_allowance_and_a_full_budget() {
        let full = DescriptorBudget::for_limit(0);
        let (record, sender, unread) = script_port(&full);
        stop_the_writer(&sender);
        for _ in 0..QUEUED_REGIONS_OF_A_PROCESS {
            sender.send(navigation_with_a_form()).expect("queued");
        }
        assert!(matches!(
            sender.send(navigation_with_a_form()),
            Err(SendError::Disconnected)
        ));
        assert_eq!(sender.dropped(), 1);
        read_the_large_message_and_forms(&unread, QUEUED_REGIONS_OF_A_PROCESS);
        wait_until("all of them to be written", || sender.unsent() == 0);
        assert_eq!(record.answers().descriptors(), 0);
    }

    /// The data of a message with `pictures` pictures, which share one region.
    fn with_pictures(pictures: usize) -> StructuredSerializedData {
        // For the pictures' ids, once on each thread.
        thread_local! {
            static NAMESPACE: () = PipelineNamespace::install(PipelineNamespaceId(77));
        }
        NAMESPACE.with(|_| ());
        let picture = SharedSnapshot::cleared(Size2D::new(1, 1));
        let bitmaps = (0..pictures)
            .map(|_| {
                let bitmap = SerializableImageBitmap {
                    bitmap_data: picture.clone(),
                };
                (ImageBitmapId::new(), bitmap)
            })
            .collect();
        StructuredSerializedData {
            image_bitmaps: Some(bitmaps),
            ..Default::default()
        }
    }

    /// A `postMessage` with `pictures` pictures.
    fn posted_message(pictures: usize) -> ScriptThreadMessage {
        ScriptThreadMessage::PostMessage {
            target: PipelineId {
                namespace_id: PipelineNamespaceId(1),
                index: Index::new(1).expect("an index"),
            },
            source_webview: TEST_WEBVIEW_ID,
            source_with_ancestry: Vec::new(),
            target_origin: None,
            source_origin: ServoUrl::parse("http://www.other.example/")
                .expect("an address")
                .origin(),
            data: Box::new(with_pictures(pictures)),
        }
    }

    /// Check 39: the pictures of a broadcast and of a port's message travel as bytes, so that one
    /// page's message, sent on to many processes, puts no region and no channel in flight.
    #[test]
    fn check_39_page_messages_carry_no_descriptor() {
        ipc_channels();
        let broadcast = measure_answer(&broadcast(1));
        assert_eq!((broadcast.descriptors, broadcast.region_bytes), (0, 0));
        let port = measure_answer(&PortMessageTask {
            origin: ServoUrl::parse("http://www.example/")
                .expect("an address")
                .origin(),
            data: with_pictures(1),
        });
        assert_eq!((port.descriptors, port.region_bytes), (0, 0));
    }

    /// Check 59: a posted message whose pictures find no room is dropped alone, and what is sent
    /// after it arrives.
    #[test]
    fn check_59_a_posted_message_without_room_is_dropped_alone() {
        let full = DescriptorBudget::for_limit(0);
        let (record, sender, unread) = script_port(&full);
        sender
            .send(posted_message(OF_PAGE_MESSAGES + 1))
            .expect("taken");
        assert_eq!(sender.dropped(), 1);
        sender
            .send(posted_message(OF_PAGE_MESSAGES))
            .expect("queued");
        assert!(matches!(
            unread.recv(),
            Ok(ScriptThreadMessage::PostMessage { data, .. })
                if data.image_bitmaps.as_ref().map(|bitmaps| bitmaps.len()) ==
                    Some(OF_PAGE_MESSAGES)
        ));
        wait_until("it to be written", || sender.unsent() == 0);
        assert_eq!(sender.dropped(), 1);
        assert_eq!(record.answers().descriptors(), 0);
    }

    /// The same while the writer stands in a large message: what was queued before and what
    /// comes after arrive, in order.
    #[test]
    fn check_59_a_posted_message_is_dropped_alone_behind_a_large_message() {
        let full = DescriptorBudget::for_limit(0);
        let (record, sender, unread) = script_port(&full);
        stop_the_writer(&sender);
        sender.send(navigation_with_a_form()).expect("queued");
        // One more than posted messages may have of the allowance.
        sender
            .send(posted_message(OF_PAGE_MESSAGES + 1))
            .expect("taken");
        assert_eq!(sender.dropped(), 1);
        sender
            .send(ScriptThreadMessage::TriggerGarbageCollection)
            .expect("queued");
        read_the_large_message_and_forms(&unread, 1);
        assert!(matches!(
            unread.recv(),
            Ok(ScriptThreadMessage::TriggerGarbageCollection)
        ));
        wait_until("all of them to be written", || sender.unsent() == 0);
        assert_eq!(record.answers().descriptors(), 0);
    }

    /// What posted messages and messages of ports have of the allowance together.
    const OF_PAGE_MESSAGES: usize = QUEUED_REGIONS_OF_A_PROCESS / 2;

    /// Post messages with one picture each until one is dropped; returns how many were queued.
    fn post_until_one_is_dropped(sender: &ProcessSender<ScriptThreadMessage>) -> usize {
        let before = sender.dropped();
        for queued in 0..=QUEUED_REGIONS_OF_A_PROCESS {
            sender.send(posted_message(1)).expect("taken");
            if sender.dropped() > before {
                return queued;
            }
        }
        panic!("no posted message was dropped");
    }

    fn read_posted_messages(unread: &GenericReceiver<ScriptThreadMessage>, messages: usize) {
        for _ in 0..messages {
            assert!(matches!(
                unread.recv(),
                Ok(ScriptThreadMessage::PostMessage { .. })
            ));
        }
    }

    /// Issue #2327: a message of more than 32 MiB for a script port waits its turn behind what
    /// is in the queue: a form's body and a `postMessage` of 40 MiB arrive whole.
    #[test]
    fn check_1617_large_messages_for_a_busy_script_port_arrive_whole() {
        let budget = DescriptorBudget::unlimited();
        let (_record, sender, unread) = script_port(&budget);
        stop_the_writer(&sender);
        let mut form = navigation_with_a_form();
        let ScriptThreadMessage::NavigateIframe(_, _, load, ..) = &mut form else {
            panic!("a navigation");
        };
        load.form_post.as_mut().expect("a form").body =
            GenericSharedMemory::from_byte(b'f', 40 * MIB);
        sender.send(form).expect("queued");
        let mut posted = posted_message(0);
        let ScriptThreadMessage::PostMessage { data, .. } = &mut posted else {
            panic!("a posted message");
        };
        data.serialized = vec![b'p'; 40 * MIB];
        sender.send(posted).expect("queued");
        assert_eq!((sender.unsent(), sender.dropped()), (3, 0));

        assert!(matches!(
            unread.recv(),
            Ok(ScriptThreadMessage::PreferencesUpdated(_))
        ));
        let Ok(ScriptThreadMessage::NavigateIframe(_, _, load, ..)) = unread.recv() else {
            panic!("the form's navigation");
        };
        let body = load.form_post.expect("a form").body;
        assert_eq!(body.len(), 40 * MIB);
        assert!(body.iter().all(|&byte| byte == b'f'));
        let Ok(ScriptThreadMessage::PostMessage { data, .. }) = unread.recv() else {
            panic!("the posted message");
        };
        assert_eq!(data.serialized.len(), 40 * MIB);
        assert!(data.serialized.iter().all(|&byte| byte == b'p'));
    }

    /// Check 59: posted messages leave room in the allowance for the bodies of forms.
    #[test]
    fn check_59_posted_messages_leave_room_for_a_form() {
        let full = DescriptorBudget::for_limit(0);
        let (record, sender, unread) = script_port(&full);
        stop_the_writer(&sender);
        assert_eq!(post_until_one_is_dropped(&sender), OF_PAGE_MESSAGES);
        let forms = QUEUED_REGIONS_OF_A_PROCESS - OF_PAGE_MESSAGES;
        for _ in 0..forms {
            sender.send(navigation_with_a_form()).expect("queued");
        }
        assert_eq!(sender.dropped(), 1);
        assert!(matches!(
            unread.recv(),
            Ok(ScriptThreadMessage::PreferencesUpdated(_))
        ));
        read_posted_messages(&unread, OF_PAGE_MESSAGES);
        for _ in 0..forms {
            assert!(matches!(
                unread.recv(),
                Ok(ScriptThreadMessage::NavigateIframe(..))
            ));
        }
        wait_until("all of them to be written", || sender.unsent() == 0);
        // What is written is given back: posted messages have their half again.
        sender
            .send(posted_message(OF_PAGE_MESSAGES))
            .expect("queued");
        assert_eq!(sender.dropped(), 1);
        read_posted_messages(&unread, 1);
        wait_until("it to be written", || sender.unsent() == 0);
        assert_eq!(record.answers().descriptors(), 0);
    }

    /// Check 59: and for the shared memory of a queued answer.
    #[test]
    fn check_59_posted_messages_leave_room_for_an_answer() {
        // Room for the sender of the answer, and none above the allowance once it is filled.
        let budget = DescriptorBudget::for_limit(400);
        let (record, sender, unread) = script_port(&budget);
        let answers = record.answers();
        let (ours, unread_answers) = not_reading(&record);
        stop_the_writer(&sender);
        // The share of this process is used up too: only the allowance is left.
        let own: Vec<_> = std::iter::from_fn(|| record.hold_port_message(10, 1)).collect();
        assert_eq!(post_until_one_is_dropped(&sender), OF_PAGE_MESSAGES);
        let picture = GenericSharedMemory::from_byte(1, 4);
        let pictures = QUEUED_REGIONS_OF_A_PROCESS - OF_PAGE_MESSAGES;
        ours.send(Sent::Pictures(vec![picture; pictures]))
            .expect("sent");
        wait_until("the answer to be queued or dropped", || {
            answers.unsent() + answers.dropped() == 2
        });
        assert_eq!(answers.dropped(), 0);
        assert!(matches!(unread_answers.recv(), Ok(Sent::Answer(_))));
        assert!(matches!(unread_answers.recv(), Ok(Sent::Pictures(got)) if got.len() == pictures));
        assert!(matches!(
            unread.recv(),
            Ok(ScriptThreadMessage::PreferencesUpdated(_))
        ));
        read_posted_messages(&unread, OF_PAGE_MESSAGES);
        drop(own);
    }

    /// Check 59: what waits for a script port past the allowance is in the budget, and the
    /// allowance of a process is in it until the process and its queues are gone.
    #[test]
    fn check_59_the_shared_memory_of_a_message_for_a_script_port_is_in_the_budget() {
        let budget = DescriptorBudget::for_limit(400);
        let (record, sender, unread) = script_port(&budget);
        let answers = record.answers();
        stop_the_writer(&sender);
        for _ in 0..QUEUED_REGIONS_OF_A_PROCESS {
            sender.send(navigation_with_a_form()).expect("queued");
        }
        assert_eq!(answers.descriptors(), 0);
        sender.send(navigation_with_a_form()).expect("queued");
        assert_eq!(answers.descriptors(), 1);
        assert_eq!(budget.used(), DESCRIPTORS_OF_A_PROCESS + 1);

        read_the_large_message_and_forms(&unread, QUEUED_REGIONS_OF_A_PROCESS + 1);
        wait_until("what it held to be given back", || {
            answers.descriptors() == 0
        });
        assert_eq!(budget.used(), DESCRIPTORS_OF_A_PROCESS);
        drop(record);
        assert_eq!(budget.used(), QUEUED_REGIONS_OF_A_PROCESS);
        drop(sender);
        wait_until("the allowance to be given back", || budget.used() == 0);
    }

    /// Send one message of a port with a picture, and wait until it is queued or dropped.
    fn send_port_message(record: &ProcessRecord, ours: &IpcSender<Sent>, place: usize) {
        let answers = record.answers();
        let dropped = answers.dropped();
        let unsent = answers.unsent();
        let picture = GenericSharedMemory::from_byte(1, 4);
        ours.send(Sent::Port(place, picture)).expect("sent");
        wait_until("the message to be queued or dropped", || {
            answers.unsent() > unsent || answers.dropped() > dropped
        });
    }

    fn read_port_messages(unread: &IpcReceiver<Sent>, messages: usize) {
        for place in 0..messages {
            assert!(matches!(unread.recv(), Ok(Sent::Port(got, _)) if got == place));
        }
    }

    /// Check 59: messages of ports leave room in the allowance for the bodies of forms and for
    /// answers.
    #[test]
    fn check_59_messages_of_ports_leave_room_for_a_form_and_an_answer() {
        // Room for the senders of the answers, and none above the allowance once it is filled.
        let budget = DescriptorBudget::for_limit(400);
        let (record, sender, unread) = script_port(&budget);
        let answers = record.answers();
        let (ours, unread_ports) = not_reading(&record);
        let (theirs, unread_other) = ipc::channel::<Sent>().expect("a channel");
        let other = proxy_ipc_sender(&answers.scope_of("other"), theirs).expect("admitted");
        stop_the_writer(&sender);
        // The share of this process is used up too: only the allowance is left.
        let own: Vec<_> = std::iter::from_fn(|| record.hold_port_message(10, 1)).collect();
        let mut queued = 0;
        while answers.dropped() == 0 {
            assert!(queued <= QUEUED_REGIONS_OF_A_PROCESS, "none was dropped");
            send_port_message(&record, &ours, queued);
            queued += usize::from(answers.dropped() == 0);
        }
        sender.send(navigation_with_a_form()).expect("queued");
        sender
            .send(ScriptThreadMessage::TriggerGarbageCollection)
            .expect("the port goes on");
        assert_eq!(queued, OF_PAGE_MESSAGES);
        let unsent = answers.unsent();
        let picture = GenericSharedMemory::from_byte(1, 4);
        other.send(Sent::Pictures(vec![picture])).expect("sent");
        wait_until("the answer to be queued or dropped", || {
            answers.unsent() > unsent || answers.dropped() > 1
        });
        assert_eq!(answers.dropped(), 1);
        assert!(matches!(unread_ports.recv(), Ok(Sent::Answer(_))));
        read_port_messages(&unread_ports, OF_PAGE_MESSAGES);
        assert!(matches!(unread_other.recv(), Ok(Sent::Pictures(_))));
        read_the_large_message_and_forms(&unread, 1);
        assert!(matches!(
            unread.recv(),
            Ok(ScriptThreadMessage::TriggerGarbageCollection)
        ));
        assert_eq!(sender.dropped(), 0);
        drop(own);
    }

    /// Check 59: posted messages and messages of ports have their half of the allowance
    /// together.
    #[test]
    fn check_59_posted_messages_and_messages_of_ports_share_their_half() {
        let budget = DescriptorBudget::for_limit(400);
        let (record, sender, unread) = script_port(&budget);
        let answers = record.answers();
        let (ours, unread_ports) = not_reading(&record);
        stop_the_writer(&sender);
        let own: Vec<_> = std::iter::from_fn(|| record.hold_port_message(10, 1)).collect();
        let of_each = OF_PAGE_MESSAGES / 2;
        for place in 0..of_each {
            sender.send(posted_message(1)).expect("queued");
            send_port_message(&record, &ours, place);
        }
        assert_eq!((sender.dropped(), answers.dropped()), (0, 0));
        sender.send(posted_message(1)).expect("taken");
        assert_eq!(sender.dropped(), 1);
        send_port_message(&record, &ours, of_each);
        assert_eq!(answers.dropped(), 1);
        assert!(matches!(unread_ports.recv(), Ok(Sent::Answer(_))));
        read_port_messages(&unread_ports, of_each);
        assert!(matches!(
            unread.recv(),
            Ok(ScriptThreadMessage::PreferencesUpdated(_))
        ));
        read_posted_messages(&unread, of_each);
        drop(own);
    }

    /// Check 59: a message of a port whose pictures find no room is dropped alone, and what is
    /// sent after it arrives.
    #[test]
    fn check_59_a_message_of_a_port_without_room_is_dropped_alone() {
        // Room for the sender of the answers, and none above the allowance once it is filled.
        let budget = DescriptorBudget::for_limit(400);
        let record = ProcessRecord::quiet_with_budget(
            "process",
            AnswerBounds::default(),
            Arc::clone(&budget),
        );
        let answers = record.answers();
        let (ours, unread) = not_reading(&record);
        // The share of this process is used up too: only the allowance is left.
        let own: Vec<_> = std::iter::from_fn(|| record.hold_port_message(10, 1)).collect();
        let picture = GenericSharedMemory::from_byte(1, 4);
        ours.send(Sent::Ports(0, vec![picture; OF_PAGE_MESSAGES + 1]))
            .expect("sent");
        wait_until("it to be dropped", || answers.dropped() == 1);
        send_port_message(&record, &ours, 1);
        ours.send(Sent::Answer(vec![1])).expect("sent");
        wait_until("what comes after it to be queued", || answers.unsent() == 3);
        assert!(matches!(unread.recv(), Ok(Sent::Answer(answer)) if answer.len() == 4 * MIB));
        assert!(matches!(unread.recv(), Ok(Sent::Port(1, _))));
        assert!(matches!(unread.recv(), Ok(Sent::Answer(answer)) if answer == [1]));
        assert_eq!(answers.dropped(), 1);
        drop(own);
    }

    /// A message of a broadcast channel with `pictures` pictures.
    fn broadcast(pictures: usize) -> BroadcastChannelMsg {
        BroadcastChannelMsg {
            origin: ServoUrl::parse("http://www.example/")
                .expect("an address")
                .origin(),
            channel_name: "channel".to_owned(),
            data: with_pictures(pictures),
        }
    }

    /// Check 59: broadcasts are dropped alone past their half of the allowance, their sender goes
    /// on, and a form still has room.
    #[test]
    fn check_59_a_broadcast_without_room_is_dropped_alone() {
        let budget = DescriptorBudget::for_limit(400);
        let (record, sender, unread) = script_port(&budget);
        let answers = record.answers();
        // The answers' writer stands in a first answer.
        let (_ours, unread_answers) = not_reading(&record);
        let (theirs, received) = ipc::channel::<BroadcastChannelMsg>().expect("a channel");
        let broadcasts =
            proxy_ipc_sender(&answers.scope_of("broadcast"), theirs).expect("admitted");
        stop_the_writer(&sender);
        // The share of this process is used up too: only the allowance is left.
        let own: Vec<_> = std::iter::from_fn(|| record.hold_port_message(10, 1)).collect();
        broadcasts
            .send(broadcast(OF_PAGE_MESSAGES + 1))
            .expect("sent");
        wait_until("it to be dropped", || answers.dropped() == 1);
        for _ in 0..OF_PAGE_MESSAGES {
            broadcasts.send(broadcast(1)).expect("sent");
        }
        broadcasts.send(broadcast(1)).expect("sent");
        wait_until("the one past the half to be dropped", || {
            answers.dropped() == 2
        });
        assert_eq!(answers.unsent(), 1 + OF_PAGE_MESSAGES);
        sender.send(navigation_with_a_form()).expect("queued");
        assert!(matches!(unread_answers.recv(), Ok(Sent::Answer(_))));
        for _ in 0..OF_PAGE_MESSAGES {
            let message = received.recv().expect("the sender goes on");
            assert_eq!(
                message.data.image_bitmaps.map(|bitmaps| bitmaps.len()),
                Some(1)
            );
        }
        read_the_large_message_and_forms(&unread, 1);
        drop(own);
    }

    #[test]
    fn the_port_messages_that_wait_to_be_read_are_bounded() {
        let record = ProcessRecord::quiet("process");
        let answers = record.answers();
        let (ours, _unread) = not_reading(&record);
        let picture = GenericSharedMemory::from_byte(1, 100 * MIB);
        for place in 0..6 {
            ours.send(Sent::Port(place, picture.clone())).expect("sent");
        }
        wait_until("all to be queued or dropped", || {
            answers.unsent() + answers.dropped() == 7
        });
        assert_eq!(answers.dropped(), 1);
        assert!(answers.unsent_port_bytes() <= MOST_UNSENT_PORT_BYTES);
    }
}
