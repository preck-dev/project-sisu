// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the first process checks of what a content process asks for (issue #95, gap G7 of
//! `docs/design/process-split.md`; the design is `docs/design/process-broker.md`).
//!
//! A content process used to hold copies of the same sending ends as every other: to the network,
//! to storage, to the embedder. What arrived could not be traced to a process, and the first
//! process believed it: a process could ask for the cookies of any address, the storage of any
//! origin, any `file:` resource, and the clipboard, whatever page it ran. Now:
//!
//! * each content process gets channels of its own ([`gate`], [`admit`]);
//! * the constellation records what each process holds ([`ProcessRecord`]): the sites of its
//!   pages, whether one is a `file:` page, when its user last did something to it;
//! * the rules ([`resource`], [`storage`], [`embedder`]) read the record and refuse the rest.
//!   A refusal is a line on standard error that begins `preck-broker: content process`, and is
//!   counted ([`ProcessRecord::refused`]).
//!
//! This is a check of what a process claims, not a confinement of the process: a process that
//! can open and make what it likes can still be a process that asks for what it holds. It is
//! meant to be read with `docs/design/process-lockdown-linux.md` and the Windows lockdown, which
//! confine. Nothing here is called a security boundary: the audit of the roadmap has not been
//! done, and the table of the design lists the message types that are not checked yet.

mod admit;
mod animation_providers;
mod budget;
mod flight;
mod gate;
mod gpu;
mod handed_ports;
mod ids;
mod images;
mod lifeline;
mod page;
mod ports;
mod record;
mod redirects;

pub mod answers;
pub mod canvas;
pub mod compiler;
pub mod constellation;
pub mod display_list;
pub mod embedder;
pub mod files;
pub mod fonts;
pub mod media;
pub mod orb;
pub mod paint;
pub mod profilers;
pub mod resource;
pub mod service_workers;
pub mod storage;
pub mod trail;
pub mod webgl;
pub mod webxr;

/// What a record holds image keys of.
pub use webrender_api::ImageKey;

pub use crate::admit::{
    Admitted, AdmittedWorker, NamespaceAsked, admit, admit_callback, admit_font_service,
    admit_hang_monitor, admit_memory_profiler, admit_namespace_requests, admit_paint,
    admit_paint_relay, admit_resource_threads, admit_script_to_constellation,
    admit_service_worker_manager, admit_storage_threads, admit_time_profiler, admit_with,
    admit_worker, admit_worker_script_to_constellation, may_start_worker, worker_origin,
};
pub use crate::animation_providers::{
    MOST_ANIMATION_PROVIDERS_OF_A_PAGE, MOST_ANIMATION_PROVIDERS_OF_A_PROCESS,
};
pub use crate::answers::{
    AnswerBounds, Answers, ChannelAnswers, MOST_ANSWER_CHANNELS, MOST_LARGE_UNSENT_BYTES,
    MOST_UNSENT_BYTES, MOST_UNSENT_PORT_BYTES, ProcessSender,
};
pub use crate::budget::{
    DESCRIPTORS_OF_A_CHANNEL, DESCRIPTORS_OF_A_PROCESS, DESCRIPTORS_OF_A_SENDER, DescriptorBudget,
    GUARANTEED_DESCRIPTORS, HeldDescriptors, LEAST_DESCRIPTORS, MOST_DATAGRAM_SOCKETS,
    MOST_PREFETCHES, MOST_WEBSOCKETS, QUEUED_REGIONS_OF_A_PROCESS,
};
pub use crate::compiler::admit as admit_wasm_compiler;
pub use crate::flight::{MOST_BYTES_IN_FLIGHT_OF_A_PROCESS, MOST_IN_FLIGHT_OF_A_PROCESS};
pub use crate::gate::{
    Owed, TurnedAway, gate, gate_answering, gate_direct, gate_direct_notify, gate_direct_then,
};
pub use crate::gpu::{
    MOST_CANVAS_AREA, MOST_CANVAS_PIXELS, MOST_CANVAS_SIDE, MOST_CANVASES, MOST_IMAGE_KEYS,
    MOST_PENDING_REPLIES, MOST_WEBGL_AREA, MOST_WEBGL_CONTEXTS, MOST_WEBGL_PIXELS,
};
pub use crate::handed_ports::{MOST_PASSED_ON_PORTS, MOST_PORT_NUMBERS_OF_A_PROCESS};
pub use crate::lifeline::{
    CHANNEL as LIFELINE_CHANNEL, LifelineRead, LifelineTimes, read_lifeline,
    wait_within_thread_limit, watch as watch_lifeline, watch_reading as watch_lifeline_reading,
    what_was_read,
};
pub use crate::media::admit as admit_media_process;
pub use crate::page::PageAddress;
pub use crate::paint::PaintingTotal;
pub use crate::ports::{HeldPortMessage, MOST_WAITING_PORT_BYTES, MOST_WAITING_PORT_MESSAGES};
pub use crate::record::{
    ADDRESSES_VARIABLE, ANNOUNCE_PASSES_VARIABLE, Allowed, HANG_ALERT_WINDOW,
    KEEPALIVE_AFTER_CLOSE, MOST_BLANK_PAGES, MOST_BOTTLES, MOST_FILE_TOKENS, MOST_FONT_INSTANCES,
    MOST_FONT_KEYS, MOST_FONT_VARIATIONS, MOST_HANG_ALERTS, MOST_KEPT_ANSWERS, MOST_OPEN_QUESTIONS,
    MOST_PENDING_BOTTLE_REQUESTS, MOST_REFUSALS_IN_WINDOW, MOST_REFUSALS_LOGGED, MOST_REPORTERS,
    MOST_REQUESTS, MOST_STORAGE_CONNECTIONS, NAMESPACE_RATE, NamespaceRate, PASTE_WINDOW,
    PictureChoice, ProcessRecord, READ_WINDOW, REFUSAL_WINDOW, RELEASED_GRACE, Refusal, Shown,
    UserInput, WRITE_WINDOW, worker_manager_label,
};
pub use crate::redirects::{MOST_WAITING_REDIRECT_BYTES, MOST_WAITING_REDIRECTS, RedirectPlace};
pub use crate::webgl::admit as admit_webgl;
pub use crate::webxr::{
    admit as admit_webxr_registry, admit_with_test_api as admit_webxr_registry_with,
};

/// A message that a rule did not allow: its name and why, in a sentence that names what was asked
/// for and what the process holds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Refused {
    /// The variant of the message.
    pub message: &'static str,
    pub reason: String,
    /// Whether it is one of the refusals that end a process (check 50). Not one that the engine
    /// itself runs into for what a page's script asks: a page must not be able to end the
    /// process that it shares with other pages.
    pub counts: bool,
}

impl Refused {
    pub fn new(message: &'static str, reason: String) -> Refused {
        Refused {
            message,
            reason,
            counts: true,
        }
    }

    /// As [`new`](Refused::new), for what an honest engine sends for a page that asks too much:
    /// a limit of the first process, or an address that the page may not have.
    pub(crate) fn asked_by_a_page(message: &'static str, reason: String) -> Refused {
        Refused {
            counts: false,
            ..Refused::new(message, reason)
        }
    }

    /// As [`asked_by_a_page`](Refused::asked_by_a_page) if `asked`.
    pub(crate) fn asked_by_a_page_if(mut self, asked: bool) -> Refused {
        self.counts &= !asked;
        self
    }
}
