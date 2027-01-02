/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#![deny(unsafe_code)]
#![deny(clippy::unwrap_used)]
#![deny(clippy::panic)]

#[macro_use]
mod tracing;

// The tests use what only the feature brings. The unit tests of the whole workspace have it on.
#[cfg(all(test, not(feature = "multiprocess")))]
compile_error!(
    "The tests of servo-constellation need the feature `multiprocess`: \
     cargo test -p servo-constellation --features multiprocess"
);

mod ancestors;
mod animation_providers;
mod broadcastchannel;
mod browsingcontext;
mod constellation;
mod constellation_webview;
#[cfg(feature = "multiprocess")]
mod content_sound;
mod crash;
mod embedder;
mod event_loop;
mod frame_load;
mod frame_request;
mod kept_entry_scrolls;
mod kept_history_states;
mod keyboard_focus;
mod left_page;
mod load_checks;
mod logging;
mod manager_sender;
#[cfg(feature = "multiprocess")]
mod media_processes;
#[cfg(feature = "multiprocess")]
mod orphaned_ports;
mod pending_pdfs;
mod pipeline;
mod port_backlog;
mod port_transfer;
mod private_session;
#[cfg(feature = "multiprocess")]
mod process_manager;
#[cfg(feature = "multiprocess")]
mod redirect;
mod resubmission;
mod room_for_scripts;
mod sandbox_limits;
#[cfg(feature = "multiprocess")]
mod sandboxing;
mod screenshot_readiness_request;
mod serviceworker;
mod serviceworker_updates;
mod session_history;
mod sharedworker;
mod tab_pages;
mod ties;
mod webdriver_cookies;

pub use crate::constellation::{Constellation, InitialConstellationState};
#[cfg(feature = "multiprocess")]
pub use crate::content_sound::{ContentSound, ContentSoundPipes};
pub use crate::embedder::ConstellationToEmbedderMsg;
pub use crate::event_loop::EventLoop;
#[cfg(feature = "multiprocess")]
pub use crate::event_loop::NewScriptEventLoopProcessInfo;
pub use crate::logging::{FromEmbedderLogger, FromScriptLogger};
#[cfg(feature = "multiprocess")]
pub use crate::media_processes::{MediaProcessContent, MediaProcessInfo, MediaProcessSetup};
pub use crate::private_session::{NewPrivateSessionThreads, PrivateSession, PrivateSessionThreads};
#[cfg(feature = "multiprocess")]
pub use crate::sandboxing::UnprivilegedContent;
