// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Admitting a content process: the channels that the first process gives it, in place of the
//! ones that every process shared.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use background_hang_monitor_api::HangAlert;
use crossbeam_channel::Sender;
use embedder_traits::{EmbedderMsg, EventLoopWaker, ScriptToEmbedderChan};
use fonts_traits::{SystemFontServiceMessage, SystemFontServiceProxySender};
use ipc_channel::router::ROUTER;
use net_traits::ResourceThreads;
use paint_api::{CrossProcessPaintApi, PaintMessage};
use profile_traits::{mem, time};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{self, GenericCallback, GenericSend, GenericSender, SendError};
use servo_base::id::PipelineNamespaceRequest;
use servo_constellation_traits::{
    ScriptToConstellationMessage, ScriptToConstellationSender, ServiceWorkerManagerMsg,
};
use servo_url::ImmutableOrigin;
use storage_traits::StorageThreads;

use crate::embedder::CHANNEL as EMBEDDER_CHANNEL;
use crate::gate::{gate, gate_answering_notify, gate_late, gate_late_with_claims};
use crate::record::ProcessRecord;
use crate::{
    Refused, constellation, embedder, fonts, paint, profilers, resource, service_workers, storage,
    trail,
};

/// What a content process is given, and what the first process keeps to know it by.
pub struct Admitted {
    /// What the first process knows of the process. The constellation fills it in.
    pub record: Arc<ProcessRecord>,
    /// The process's own channel to the network.
    pub resource_threads: ResourceThreads,
    /// The process's own channels to storage.
    pub storage_threads: StorageThreads,
    /// The process's own way to the embedder.
    pub script_to_embedder_sender: ScriptToEmbedderChan,
}

/// Make the channels of one content process. `resource_threads` and `storage_threads` are the
/// ones that every process shared and that the first process keeps; each channel of the content
/// process ends in a gate that passes what the rules allow on to them.
///
/// The gates are threads of the first process, which end with the process. `private` says whether
/// the process is that of private pages: it has no default, so that no caller leaves it out.
pub fn admit(
    label: String,
    private: bool,
    resource_threads: &ResourceThreads,
    storage_threads: &StorageThreads,
    embedder_chan: Sender<EmbedderMsg>,
    waker: Box<dyn EventLoopWaker>,
) -> Admitted {
    let record = ProcessRecord::new(label);
    if private {
        record.set_private_session();
    }
    trail::note_admitted(record.label(), record.is_private_session());
    // With this preference, which WebDriver turns on, a page's script may ask for files by their
    // paths. It is given none that WebDriver did not name, and the asking is not held against the
    // process (check 25).
    record.allow_file_selection_for_testing(servo_config::pref!(
        dom_testing_html_input_element_select_files_enabled
    ));
    admit_with(
        record,
        resource_threads,
        storage_threads,
        embedder_chan,
        waker,
    )
}

/// As [`admit`], for a record that the caller has made.
pub fn admit_with(
    record: Arc<ProcessRecord>,
    resource_threads: &ResourceThreads,
    storage_threads: &StorageThreads,
    embedder_chan: Sender<EmbedderMsg>,
    waker: Box<dyn EventLoopWaker>,
) -> Admitted {
    let resource_threads = admit_resource_threads(&record, resource_threads);
    let storage_threads = admit_storage_threads(&record, storage_threads);

    let checked = Arc::clone(&record);
    let kept_waiting = Arc::clone(&record);
    let script_to_embedder_sender = ScriptToEmbedderChan::new_checked(
        embedder_chan,
        waker,
        record.answers().scope_of(EMBEDDER_CHANNEL),
        move |message| {
            // As in `gate.rs` (#1334).
            if checked.broke_the_rules() {
                return None;
            }
            embedder::rule(&checked, message)
        },
        move |waited| kept_waiting.note_window_wait(waited),
    )
    .unwrap_or_else(|error| {
        record.fail_start(format!("no way to the embedder could be made: {error}"));
        ScriptToEmbedderChan::dead()
    });

    Admitted {
        record,
        resource_threads,
        storage_threads,
        script_to_embedder_sender,
    }
}

/// The channel to the network of the process that `record` stands for: what the process sends
/// into it passes the rules of [`resource`], and then goes to `resource_threads`.
pub fn admit_resource_threads(
    record: &Arc<ProcessRecord>,
    resource_threads: &ResourceThreads,
) -> ResourceThreads {
    // A request that the process may not have answered into (it has as many senders in flight as
    // it may) is answered with a network error, so that the page does not wait for ever.
    record.cancel_at_close(resource_threads.core_thread.clone());
    ResourceThreads::new(resource::gate(
        record,
        resource_threads.core_thread.clone(),
        resource::rule,
    ))
}

/// The four channels to storage of the process that `record` stands for.
pub fn admit_storage_threads(
    record: &Arc<ProcessRecord>,
    storage_threads: &StorageThreads,
) -> StorageThreads {
    let client_storage = gate_late(
        record,
        storage::CLIENT_STORAGE,
        storage_threads.sender(),
        storage::client_storage_rule,
        |record, message| storage::check_client_storage(record, message).is_ok(),
    );
    record.set_client_storage_gate(client_storage.clone());
    StorageThreads::new(
        client_storage,
        gate_answering_notify(
            record,
            storage::INDEXED_DB,
            storage_threads.sender(),
            storage::indexed_db_rule,
            storage::answer_indexed_db_turned_away,
            |record, message| storage::check_indexed_db(record, message).is_ok(),
            |_, _| {},
            || {},
        ),
        gate_late(
            record,
            storage::WEB_STORAGE,
            storage_threads.sender(),
            storage::web_storage_rule,
            |record, message| storage::check_web_storage(record, message).is_ok(),
        ),
        gate_late(
            record,
            storage::CACHE_STORAGE,
            storage_threads.sender(),
            storage::cache_storage_rule,
            |record, message| storage::check_cache_storage(record, message).is_ok(),
        ),
    )
}

/// The channel to the constellation of the process that `record` stands for: what the process
/// sends into it passes the rules of [`constellation`] (issue #396), and then goes to `target`,
/// the constellation's own.
pub fn admit_script_to_constellation(
    record: &Arc<ProcessRecord>,
    target: ScriptToConstellationSender,
) -> ScriptToConstellationSender {
    gate_late_with_claims(
        record,
        constellation::CHANNEL,
        target,
        constellation::rule,
        constellation::late,
        |(_, _, message)| match message {
            ScriptToConstellationMessage::ConnectSharedWorker(request) => {
                Some(request.creation.url.transfer_guard())
            },
            _ => None,
        },
    )
}

/// The channel to the constellation of a worker's manager process (check 37): what it sends passes
/// the rules of [`constellation::worker_rule`], and then goes to `target`, the constellation's own.
pub fn admit_worker_script_to_constellation(
    record: &Arc<ProcessRecord>,
    target: ScriptToConstellationSender,
) -> ScriptToConstellationSender {
    gate_late(
        record,
        constellation::CHANNEL,
        target,
        constellation::worker_rule,
        |record, message| {
            constellation::worker_may_send(&message.2) && constellation::late(record, message)
        },
    )
}

/// The channel to the constellation of a service worker's manager process: what it sends passes
/// [`service_workers::rule`] for `origin`, the one that it was started for, and then goes to
/// `target`, the constellation's own.
pub fn admit_service_worker_manager(
    record: &Arc<ProcessRecord>,
    origin: &ImmutableOrigin,
    target: GenericSender<ServiceWorkerManagerMsg>,
) -> GenericSender<ServiceWorkerManagerMsg> {
    let origin = origin.clone();
    gate(
        record,
        service_workers::CHANNEL,
        target,
        move |record, message| service_workers::rule(record, &origin, message),
    )
}

/// The process's own way to `Paint` (issue #396): what it sends passes the rules of [`paint`],
/// and then goes to `sender` (the one that `PaintProxy` holds), and wakes the first process. A
/// thread of the process's own reads it, and reads the data of its display lists, so that the
/// thread that paints waits for no content process (issue #645).
pub fn admit_paint(
    record: &Arc<ProcessRecord>,
    sender: Sender<Result<PaintMessage, SendError>>,
    waker: Box<dyn EventLoopWaker>,
) -> CrossProcessPaintApi {
    paint::gate(record, sender, waker)
}

/// The process's own channel to the memory profiler (check 31): what it sends passes the rules of
/// [`profilers::check_memory`], and then goes to `target`.
pub fn admit_memory_profiler(
    record: &Arc<ProcessRecord>,
    target: &mem::ProfilerChan,
) -> mem::ProfilerChan {
    mem::ProfilerChan(gate_late(
        record,
        profilers::MEMORY_PROFILER,
        target.0.clone(),
        profilers::memory_rule,
        profilers::late_memory,
    ))
}

/// The process's own channel to the time profiler (check 31). There is none to gate when the
/// browser was not started to profile.
pub fn admit_time_profiler(
    record: &Arc<ProcessRecord>,
    target: &time::ProfilerChan,
) -> time::ProfilerChan {
    time::ProfilerChan(target.0.as_ref().map(|target| {
        gate_late(
            record,
            profilers::TIME_PROFILER,
            target.clone(),
            profilers::time_rule,
            |record, message| profilers::check_time(record, message).is_ok(),
        )
    }))
}

/// The process's own channel for the alerts of its hang monitor to the constellation (check 31).
pub fn admit_hang_monitor(
    record: &Arc<ProcessRecord>,
    target: GenericSender<HangAlert>,
) -> GenericSender<HangAlert> {
    gate(
        record,
        profilers::HANG_MONITOR,
        target,
        profilers::hang_rule,
    )
}

/// The process's own channel to the font service (check 32): what it sends passes the rules of
/// [`fonts`], and then goes to `target`. The gate reads its channel itself ([`gate_direct`]): a
/// font service that has fallen behind, or an answer that the process never reads, must not turn
/// every request into a descriptor of the first process.
pub fn admit_font_service(
    record: &Arc<ProcessRecord>,
    target: &SystemFontServiceProxySender,
) -> SystemFontServiceProxySender {
    // A number of its own for each gate, never used again. 0 is the first process.
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let gate = FontGate {
        process: NEXT.fetch_add(1, Ordering::Relaxed),
        service: target.0.clone(),
        _keys: paint::KeyHolder::new(record),
    };
    SystemFontServiceProxySender(gate_late(
        record,
        fonts::CHANNEL,
        target.0.clone(),
        move |record, message| {
            fonts::note_given_key(
                gate.process,
                record,
                &gate.service,
                fonts::rule(record, message)?,
            )
        },
        |record, message| fonts::check(record, message).is_ok(),
    ))
}

/// What a font gate holds. It goes when the gate's thread ends, which is when the process's
/// channel has closed, and tells the service so.
struct FontGate {
    process: u64,
    service: GenericSender<SystemFontServiceMessage>,
    _keys: paint::KeyHolder,
}

impl Drop for FontGate {
    fn drop(&mut self) {
        // A service that is gone holds nothing.
        let _ = self
            .service
            .send(SystemFontServiceMessage::ProcessEnded(self.process));
    }
}

/// A request for a pipeline namespace that has passed a process's gate, with whose it is.
pub type NamespaceAsked = (
    Arc<ProcessRecord>,
    Result<PipelineNamespaceRequest, SendError>,
);

/// The process's own channel for its requests for a pipeline namespace (check 31). What passes
/// arrives in `asked` with the process's record, on which the answerer notes the namespace
/// (check 64).
pub fn admit_namespace_requests(
    record: &Arc<ProcessRecord>,
    asked: Sender<NamespaceAsked>,
) -> GenericSender<PipelineNamespaceRequest> {
    profilers::namespace_gate(
        record,
        profilers::NamedAsker {
            record: Arc::clone(record),
            asked,
        },
    )
}

/// What a worker's manager process is given. Shared workers and service workers run in a process
/// of their own, whose script can ask for what a page's can; the process holds the site of the
/// origin that it was started for and no other (`docs/design/process-broker.md`, section 5.9).
pub struct AdmittedWorker {
    /// What the first process knows of the process.
    pub record: Arc<ProcessRecord>,
    /// The process's own channel to the network.
    pub resource_threads: ResourceThreads,
}

/// Make the channel to the network of a worker manager's process for `origin`. This is all that a
/// service worker's manager is given; a shared worker's manager also has storage
/// ([`admit_storage_threads`] with the same record). `private`: as for [`admit`].
pub fn admit_worker(
    label: String,
    origin: &ImmutableOrigin,
    resource_threads: &ResourceThreads,
    private: bool,
) -> AdmittedWorker {
    let record = ProcessRecord::for_origin(label, origin);
    if private {
        record.set_private_session();
    }
    trail::note_admitted(record.label(), record.is_private_session());
    // The first message that passes on each channel of the manager is logged, so that the smoke
    // test sees that the manager's channels are its own (check 37).
    record.announce_passes();
    let resource_threads = admit_resource_threads(&record, resource_threads);
    AdmittedWorker {
        record,
        resource_threads,
    }
}

/// **Check 10, the origin of a worker.** A shared worker's manager is started for an origin that
/// the requesting process names, and the manager's record holds that origin's site. A process may
/// ask for a manager only for an origin whose site it holds itself, or it would get a process
/// that holds any site it names (and that runs a script that it chooses). This is the rule;
/// [`may_start_worker`] is what the constellation calls.
pub fn worker_origin(requester: &ProcessRecord, origin: &ImmutableOrigin) -> Result<(), Refused> {
    if requester.holds_site_of_origin(origin) {
        return Ok(());
    }
    Err(Refused::new(
        "ConnectSharedWorker",
        format!(
            "it asked for a shared worker of {}, an origin whose site it does not hold (it holds {:?})",
            origin.ascii_serialization(),
            requester.sites()
        ),
    ))
}

/// Whether the process that `requester` stands for may ask for a shared worker of `origin`. A
/// refusal is kept, counted and logged on the requester's record, and nothing is admitted.
pub fn may_start_worker(requester: &ProcessRecord, origin: &ImmutableOrigin) -> bool {
    match worker_origin(requester, origin) {
        Ok(()) => true,
        Err(refused) => {
            requester.refuse("constellation", refused.message, refused.reason);
            false
        },
    }
}

/// A callback of the first process that the content process of `record` alone sends its messages
/// to, run by the router in that process's group (#1450): what the router keeps of an unfinished
/// message of the process counts against it, and against nobody else. For a channel that needs no
/// gate of its own. A channel that all processes shared would be in a group that they all share.
/// As at a gate, nothing of a process that has broken the rules is passed on (#1334).
pub fn admit_callback<T, F>(
    record: &Arc<ProcessRecord>,
    mut callback: F,
) -> Result<GenericCallback<T>, SendError>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
    F: FnMut(Result<T, SendError>) + Send + 'static,
{
    let writer = record.unreadable_report();
    let checked = Arc::clone(record);
    GenericCallback::new_in_group(writer.group(), move |message| {
        let _end = writer.end_at_panic();
        if !checked.broke_the_rules() {
            callback(message);
        }
    })
}

/// The process's own sender in place of `target`, a sender of the first process that has no rules
/// of its own here: what the process writes is passed on as it is, by a route in the process's
/// group (see [`admit_callback`]). Only when the engine runs in several processes.
///
/// Only for a `target` whose reader never waits: the send runs on the router's thread, which all
/// processes share (#719).
pub fn admit_relay<T>(record: &Arc<ProcessRecord>, target: GenericSender<T>) -> GenericSender<T>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
{
    let Some((sender, receiver)) = generic_channel::channel::<T>() else {
        log::error!("No channel for the content process could be made");
        return GenericSender::dead();
    };
    let receiver = receiver.into_ipc().expect("several processes");
    let writer = record.unreadable_report();
    let checked = Arc::clone(record);
    ROUTER.add_typed_route_in_group(
        receiver,
        writer.group(),
        Box::new(move |message| {
            let _end = writer.end_at_panic();
            match message {
                // An error of the send means that the first process is shutting down.
                Ok(message) => {
                    // As in `gate.rs` (#1334).
                    if !checked.broke_the_rules() {
                        let _ = target.send(message);
                    }
                },
                Err(error) => log::warn!("A message of a content process cannot be read: {error}"),
            }
        }),
    );
    sender
}

/// As [`admit_relay`], for the channel to painting of a process that gets no rules there (F21):
/// a service worker manager.
pub fn admit_paint_relay(
    record: &Arc<ProcessRecord>,
    sender: Sender<Result<PaintMessage, SendError>>,
    waker: Box<dyn EventLoopWaker>,
) -> Result<CrossProcessPaintApi, SendError> {
    let writer = record.unreadable_report();
    let group = writer.group();
    let watch = move || writer.end_at_panic();
    let checked = Arc::clone(record);
    CrossProcessPaintApi::new_checked(sender, waker, group, watch, move |message| match message {
        Ok(message) => (!checked.broke_the_rules()).then_some(message),
        Err(error) => {
            log::warn!("A message of a content process cannot be read: {error}");
            None
        },
    })
}
