// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the first process knows about one content process: which sites it holds, whether it holds
//! a `file:` page, what its user last did to each of its pages, and which storage bottles it was
//! given.
//!
//! The constellation fills the record in (`hold_url` when it puts a page into the process, and
//! `note_input` when it forwards an input event to a page of it). The rules read it, on the thread
//! of the channel that a message came in on, and so there is a lock: the record is shared between
//! the constellation's thread and the gates of the process.

use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasher, Hash};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use content_security_policy::sandboxing_directive::SandboxingFlagSet;
use http::{HeaderMap, Method};
use net_traits::pub_domains::{Site, reg_suffix, registered_domain_name};
use net_traits::request::{
    PreloadId, PreloadedResources, RequestBody, RequestId, UnreadableListener, UnreadableReport,
};
use net_traits::response::PendingRedirect;
use net_traits::third_party::{self, Above};
use net_traits::{BlobTokenRevocationRequest, CoreResourceMsg};
use preck_media::Page;
use servo_base::Epoch;
use servo_base::generic_channel::{GenericSender, RouterGroup};
use servo_base::id::{
    BrowsingContextId, CookieStoreId, HistoryStateId, Index, MessagePortId, PainterId, PipelineId,
    PipelineNamespaceId, ScriptEventLoopId, WebViewId, WorkerId,
};
use servo_constellation_traits::{LoadData, LoadOrigin};
use servo_url::origin::Scheme;
use servo_url::{Host, ImmutableOrigin, ServoUrl};
use storage_traits::client_storage::ClientStorageThreadMessage;
use uuid::Uuid;
use webrender_api::{FontInstanceKey, FontKey};

use crate::animation_providers::Providers;
use crate::answers::{AnswerBounds, Answers};
use crate::budget::{DescriptorBudget, Slot};
use crate::compiler::MOST_COMPILES;
use crate::handed_ports::{HandedPorts, MOST_PORT_NUMBERS_OF_A_PROCESS};
use crate::ids::{
    ANIMATION_PROVIDERS, COOKIE_LISTENERS, HISTORY_STATES, Owner, SERVICE_WORKER_NAMESPACES,
};
use crate::media::{MEDIA_START_WINDOW, MOST_MEDIA_PROCESSES, MOST_MEDIA_STARTS};
use crate::orb::SniffedMedia;
use crate::page::PageAddress;
use crate::paint::{PaintingTotal, Waiting};
use crate::redirects::{RedirectPlace, Told as ToldRedirect, WaitingRedirects, size_of_redirect};
use crate::trail::{Step, Told};
use crate::{Refused, resource};

/// How long after an input event of the user a page may still write to the clipboard. This is the
/// HTML standard's "transient activation duration" as the engine sets it
/// (`dom_transient_activation_duration_ms`, 5 seconds), which is also what the page's own script
/// holds a write to (`Window::has_transient_activation`): a write is not consumed by use, as the
/// standard's is not.
pub const WRITE_WINDOW: Duration = Duration::from_secs(5);

/// How long after an input event of the user a page's read of the clipboard
/// (`navigator.clipboard.readText()`) may still use it, **and the read consumes it**. The
/// standard leaves the length of a transient activation to the browser, and a read that a click
/// causes is made in the click's own handler or a short chain after it, so this is much shorter
/// than a write's: a page that reads in a timer 4 seconds after a click is refused (F12). The
/// window of the shell has the same length (`CLIPBOARD_GESTURE_MS` in `preck/shell`).
pub const READ_WINDOW: Duration = Duration::from_secs(2);

/// How long after a paste command of the user (Ctrl+V or Cmd+V, or the window's paste) the
/// process may read the clipboard for the person, **once**. The script reads it as the command's
/// event is handled; the length is for a script thread that is busy for a while first.
pub const PASTE_WINDOW: Duration = Duration::from_secs(5);

/// The most permission questions of one process that may be open (not answered yet) at once.
pub const MOST_OPEN_QUESTIONS: usize = 16;

/// How many answers "allow" a record keeps, for the web views of its pages. A page asks once, and
/// the constellation makes the web views; a process cannot make this many.
const MOST_ALLOWED_FEATURES: usize = 1024;

/// The most refusals that a process has written to standard error. The count goes on; a process
/// that asks for what it may not, in a loop, must not fill the log of the first process.
pub const MOST_REFUSALS_LOGGED: usize = 100;

/// A process with this many refusals within [`REFUSAL_WINDOW`] is ended (check 50). Only the
/// refusals that an honest engine does not send count: see [`Refused::counts`](crate::Refused),
/// and a worker's manager that speaks for a page that has gone, which an honest one does for as
/// long as its worker lives. A process that asks in a loop for what counts reaches this in
/// seconds.
pub const MOST_REFUSALS_IN_WINDOW: usize = 1000;

/// The time that [`MOST_REFUSALS_IN_WINDOW`] is counted in.
pub const REFUSAL_WINDOW: Duration = Duration::from_secs(60);

/// The most refusals that a record keeps, for the tests and for a report.
const MOST_REFUSALS_KEPT: usize = 200;

/// How many names a record keeps: the pages that the constellation has put into the process and
/// that have not been fetched yet. A page is named when the constellation puts it into the
/// process, and fetched at once, and the name is then used up; the oldest is forgotten first.
const MOST_NAMED_PAGES: usize = 1024;

/// How many origins a record keeps of each kind of referrer that is not of the process's own
/// sites (check 67); the oldest is forgotten first, and a request then goes without a referrer.
const MOST_REFERRER_ORIGINS: usize = 256;

/// How many bodies a record keeps that it was sent for iframes and has not sent back. Each holds a
/// stream, and so a descriptor of the first process. An honest page sends a body back at once.
const MOST_CARRIED_BODIES: usize = 64;

/// How many answers of the network a record keeps that have not been followed yet. A redirect is
/// followed at once, and the answer is then used up; the oldest is forgotten first. A process
/// cannot make the network answer more than it was given names for, so this is not a way to
/// fill the record.
const MOST_UNFOLLOWED_ANSWERS: usize = 256;

/// How many closed pipelines a record still remembers. A message of a process can name a
/// pipeline that the constellation has just closed (the process has not heard yet): that is not
/// speaking for another's page, and must not be refused. The oldest is forgotten first. This
/// bounds the memory; [`RELEASED_GRACE`] bounds the time.
const MOST_RELEASED_PIPELINES: usize = 1024;

/// How many closed pipelines a record remembers for longer than [`RELEASED_GRACE`], to tell a
/// refusal about a page that has gone from one about a page that it never held (check 50). The
/// oldest is forgotten first. A shared worker speaks for the page that made it for as long as it
/// runs, so this is how many pages may connect and go after that one before what the worker says
/// counts.
const MOST_GONE_PIPELINES: usize = 16_384;

/// The most pages that the record remembers to have registered a service worker (check 50).
const MOST_SERVICE_WORKER_REGISTRATIONS: usize = 1024;

/// A number for [`ProcessRecord::page_of_unknown_numbers`], another for each record. It is in a
/// namespace that the constellation, which counts them up from 0, gives to nothing.
fn new_page_of_unknown_numbers() -> PipelineId {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(u32::MAX),
        index: Index::new(NEXT.fetch_add(1, Ordering::Relaxed)).expect("fewer than 2^32 processes"),
    };
    // No page of a tab: it gets no cookies, and no request of it waits for a note.
    let no_site = ImmutableOrigin::new_opaque();
    third_party::note_page(page, Above::Nothing.with(&no_site), false);
    page
}

/// The `keepalive` requests of one process that are passed on after its record was closed.
const MOST_PASSED_AFTER_CLOSE: u32 = 64;

/// How many web views a record remembers that a page of the process has left (check 42). The
/// oldest is forgotten first, and a request that names it is then refused. The constellation puts
/// the pages into the process, so this is not a way to fill the record.
const MOST_LEFT_WEBVIEWS: usize = 1024;

/// How long after the constellation has closed a page the process may still name it (and speak
/// for its window through it). The process hears of the closing through a message that it is in
/// the middle of reading, so a message that was sent a moment before is not refused; but a page
/// that was closed long ago is not a page that the process holds, and the web view that it was in
/// is not one that the process may speak for because it once held a page of it.
pub const RELEASED_GRACE: Duration = Duration::from_secs(10);

/// From how long a wait of the embedder's gate for the window what the process had sent meanwhile
/// may be judged too late (#719). What waits behind a gate is read in one or two rounds of the
/// window, so it is [`RELEASED_GRACE`] late only if a round takes seconds.
const LONG_WINDOW_WAIT: Duration = Duration::from_secs(1);

/// How many allowed copies of session storage a record remembers (check 22). A window that a page
/// opens is allowed one, and the page asks for it at once, unless it opens the window without an
/// opener, which asks for none: those stay until newer ones push them out. The constellation
/// makes them, so this is not a way to fill the record.
const MOST_SESSION_COPIES: usize = 1024;

/// How many addresses of answers a record remembers for one pipeline.
const MOST_ANSWERED_PER_PIPELINE: usize = 64;

/// How many addresses of its own history entries a record remembers for one pipeline.
const MOST_PUSHED_PER_PIPELINE: usize = 64;

/// How many numbers a record remembers one by one that the process made and that the constellation
/// then put into another process. When there are more, `Held::given_away_up_to` covers the oldest.
const MOST_GIVEN_AWAY_PIPELINES: usize = 4096;

/// How many requests for a storage bottle a process may have that are not answered yet. Each has
/// a thread of the first process that waits for the answer (check 30). A page asks for the
/// bottles of its own origin, a few at a time.
pub const MOST_PENDING_BOTTLE_REQUESTS: usize = 32;

/// How many bottles the first process gives one process, over its life (check 30).
pub const MOST_BOTTLES: usize = 1024;

/// How many connections to client storage a process may have at a time (check 69). Each has a
/// thread of the first process that reads it. A window or a worker opens one, the first time that
/// its script asks `navigator.storage` for something.
pub const MOST_STORAGE_CONNECTIONS: usize = 64;

/// How many hang alerts a process may send in [`HANG_ALERT_WINDOW`] (check 31). The hang monitor
/// sends one for each hang that it finds, at most one every few seconds for each thread. The
/// constellation writes each to the log of the first process.
pub const MOST_HANG_ALERTS: usize = 60;

/// The time that [`MOST_HANG_ALERTS`] is counted in.
pub const HANG_ALERT_WINDOW: Duration = Duration::from_secs(60);

/// How many font keys, and how many font instance keys, the font service gives one process over
/// its life (check 32). Each is a number of its painter's namespace, which is 32 bits and is made
/// for every page of the browser; a page with a great many web fonts, over a long life, uses a few
/// thousand.
pub const MOST_FONT_KEYS: usize = 1 << 20;

/// How many different instances of system fonts (a font, a size, its variations, a window) one
/// process may ask the font service for over its life (check 32). The service keeps each, and
/// `Paint` gives each to WebRender. An animation of the size of a font makes one for each size.
pub const MOST_FONT_INSTANCES: usize = 1 << 18;

/// How many variations (`wght`, `wdth`, …) one instance of a font may name (check 32). A font has
/// a few axes, and a page that names a dozen is unusual.
pub const MOST_FONT_VARIATIONS: usize = 128;

/// How fast a process is given pipeline namespaces (check 31): at most `most` in `window`. Each
/// thread of a process that makes numbers of its own asks for one (a worker's thread does), and
/// the constellation has 4,294,967,294 of them to give for all the processes. A request over the
/// rate is **held** until the window allows it, never dropped: a page that starts a worker for
/// each task is slowed, and is not left waiting for an answer that does not come.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NamespaceRate {
    pub most: usize,
    pub window: Duration,
}

/// The rate that the gate of a content process holds to: 1,000 a minute. At that rate one process
/// needs about eight years to use up the counter of 32 bits.
pub const NAMESPACE_RATE: NamespaceRate = NamespaceRate {
    most: 1000,
    window: Duration::from_secs(60),
};

/// How many memory reporters a process may have registered at once (check 31): its script
/// thread, the system's, and one for each live worker. Each reporter that is registered is a
/// sender that the first process's profiler keeps, which is a descriptor of the first process:
/// the limit is what a page needs, not what the first process could bear.
pub const MOST_REPORTERS: usize = 64;

/// The environment variable that makes every record say, once for each channel, that the first
/// message passed (`preck-broker: content process <label>: first message passed on <channel>`),
/// as a worker manager's record does always. The smoke test of the whole engine sets it for the
/// engine that it starts, to see that a page's channel is a gate and not a copy of the first
/// process's sender (a gate that was never put in place refuses nothing, and so says nothing).
pub const ANNOUNCE_PASSES_VARIABLE: &str = "PRECK_BROKER_ANNOUNCE";

/// The environment variable for developers and tests that lets the first process's lines name the
/// pages: the origin of a worker's manager in its label, and why a message was refused, which
/// quotes what the process asked for. Without it no line holds an address, a host or an origin,
/// from any window (issue #2018).
pub const ADDRESSES_VARIABLE: &str = "PRECK_BROKER_ADDRESSES";

/// Whether [`ADDRESSES_VARIABLE`] is set (and not `0`).
fn addresses_are_written() -> bool {
    std::env::var_os(ADDRESSES_VARIABLE).is_some_and(|value| value != "0")
}

/// The label of the record of a worker's manager: `kind` alone, and with
/// [`ADDRESSES_VARIABLE`] the origin that the manager was started for behind it.
pub fn worker_manager_label(kind: &str, origin: &ImmutableOrigin) -> String {
    if addresses_are_written() {
        format!("{kind}({})", origin.ascii_serialization())
    } else {
        kind.to_owned()
    }
}

/// How many requests a record remembers that the process made: the identifiers that `Cancel` and
/// `SetResponseBackpressure` may name. A request is remembered when it is passed on; the oldest is
/// forgotten first, so a request that was made before that many others cannot be cancelled any
/// more, unless the network still has it (`LiveRequest`). Until then no other request may have
/// its number.
pub const MOST_REQUESTS: usize = 65_536;

/// A request that the network has, held by the callback that the first process put into it: the
/// record knows the request until the network drops that, however many it has made since (issue
/// #1519). What bounds how many there are is the descriptors that each holds.
pub(crate) struct LiveRequest {
    live: Arc<Mutex<HashMap<RequestId, bool>>>,
    id: RequestId,
}

impl Drop for LiveRequest {
    fn drop(&mut self) {
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

/// How long the `keepalive` requests of a process that has ended may go on.
pub const KEEPALIVE_AFTER_CLOSE: Duration = Duration::from_secs(30);

/// How many file tokens a record remembers that the process was given. A token that is never
/// revoked (the one that a transfer disowns) is forgotten when this many newer ones were given.
pub const MOST_FILE_TOKENS: usize = 65_536;

/// How many kept answers (preloads) a record remembers that the process asked for. The oldest is
/// forgotten first: a request that names it goes on without the name, and the network fetches the
/// address again.
pub const MOST_KEPT_ANSWERS: usize = 1024;

/// Give the file manager back the tokens of `tokens`, over `network`, the network's own channel
/// for revoking them.
fn revoke_tokens(network: Option<GenericSender<CoreResourceMsg>>, tokens: Vec<(Uuid, Uuid)>) {
    let Some(network) = network else {
        return;
    };
    for (blob_id, token) in tokens {
        // A network that is gone has no token left.
        let _ = network.send(CoreResourceMsg::RevokeTokenForFile(
            BlobTokenRevocationRequest { blob_id, token },
        ));
    }
}

/// The answers that the network keeps for a process: the number that the process made for each, and
/// the one that the first process made in its place, which is the one that the network knows. The
/// oldest is forgotten first.
#[derive(Default)]
struct KeptAnswers {
    order: VecDeque<PreloadId>,
    in_the_network: HashMap<PreloadId, PreloadId>,
}

impl KeptAnswers {
    fn insert(&mut self, of_the_process: PreloadId, in_the_network: PreloadId) {
        if self
            .in_the_network
            .insert(of_the_process.clone(), in_the_network)
            .is_none()
        {
            self.order.push_back(of_the_process);
        }
        if self.order.len() > MOST_KEPT_ANSWERS &&
            let Some(oldest) = self.order.pop_front()
        {
            self.in_the_network.remove(&oldest);
        }
    }
}

/// The file tokens that the first process gave a process, as pairs of the blob and the token.
/// The oldest is forgotten first.
#[derive(Default)]
struct FileTokens {
    order: VecDeque<(Uuid, Uuid)>,
    by_blob: HashMap<Uuid, HashSet<Uuid>>,
    count: usize,
    /// Whether one has been forgotten to make room (check 50).
    forgot: bool,
}

impl FileTokens {
    /// Returns those that were forgotten to make room.
    fn insert(&mut self, blob: Uuid, token: Uuid) -> Vec<(Uuid, Uuid)> {
        let mut forgotten = Vec::new();
        if self.by_blob.entry(blob).or_default().insert(token) {
            self.count += 1;
            self.order.push_back((blob, token));
        }
        // A token that was revoked leaves its place in `order` behind: a long run of tokens that
        // are given and revoked must not make the list grow.
        if self.order.len() > 2 * MOST_FILE_TOKENS {
            let by_blob = &self.by_blob;
            self.order
                .retain(|(blob, token)| by_blob.get(blob).is_some_and(|set| set.contains(token)));
        }
        while self.count > MOST_FILE_TOKENS {
            let Some((blob, token)) = self.order.pop_front() else {
                break;
            };
            if self.remove(blob, token) {
                forgotten.push((blob, token));
            }
            self.forgot = true;
        }
        forgotten
    }

    /// Every token that is remembered.
    fn all(&self) -> Vec<(Uuid, Uuid)> {
        self.by_blob
            .iter()
            .flat_map(|(blob, tokens)| tokens.iter().map(|token| (*blob, *token)))
            .collect()
    }

    /// Whether the token was there.
    fn remove(&mut self, blob: Uuid, token: Uuid) -> bool {
        if let Some(set) = self.by_blob.get_mut(&blob) &&
            set.remove(&token)
        {
            self.count -= 1;
            if set.is_empty() {
                self.by_blob.remove(&blob);
            }
            return true;
        }
        false
    }

    fn contains(&self, blob: Uuid, token: Uuid) -> bool {
        self.by_blob
            .get(&blob)
            .is_some_and(|set| set.contains(&token))
    }

    fn holds_any_of(&self, blob: Uuid) -> bool {
        self.by_blob.contains_key(&blob)
    }
}

/// The two channels that a content process is given for revoking and refreshing the tokens of
/// files (check 24): the first process's own gates, in place of the network's.
#[derive(Clone)]
pub(crate) struct TokenGates {
    pub(crate) revoke: GenericSender<CoreResourceMsg>,
    pub(crate) refresh: GenericSender<CoreResourceMsg>,
    /// The network's own channel for revoking, behind `revoke`.
    pub(crate) network_revoke: GenericSender<CoreResourceMsg>,
    /// The network's own channel for refreshing, behind `refresh`.
    pub(crate) network_refresh: GenericSender<CoreResourceMsg>,
}

/// Where a page stands in its web view, as the constellation tells the first process. A page at
/// the top of a web view is put into a process **waiting** (its navigation has started, and the
/// constellation has not made it the web view's page yet), becomes **active** when the
/// constellation sets it as the web view's top-level page (with the epoch that goes with that
/// change: the one that its accessibility tree's updates carry), and is **left** when another page
/// takes the place (it stays in the session history, held, and may become active again).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Standing {
    /// An iframe: it has no say in the web view's title, icon or load status.
    Frame,
    Waiting,
    Active(Epoch),
    Left,
}

/// The media process of one page of a content process, as far as the first process knows
/// (check 19).
#[derive(Clone, Copy)]
enum Media {
    /// One was asked for and passed on, and has not ended. It is this number of them.
    Running(u64),
    /// It ended, and the process has not said so: one report of it is still to be expected.
    Ended,
}

/// Whether a page is part of what its web view shows, as the constellation tells the first process
/// (check 42): the web view's page, a frame in it, or one that is on its way there. A page that
/// another one took the place of stays in the session history, held, and its web view may show
/// another site by then. (`Standing` is about the top of a web view only, and a frame has none.)
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum InTab {
    Yes,
    /// Another page took its place, or the place of a page that it is a frame of. What the page
    /// asks for while it is unloaded arrives after that, so its web view is the page's for
    /// [`RELEASED_GRACE`] longer, as for a page that was closed.
    LeftAt(Instant),
    /// It was made in a page that was no longer shown.
    Never,
}

/// Whether a web view shows a page of the process: what every message is asked that shows
/// something in a web view, or asks the person something there (check 44:
/// `docs/design/process-broker/802-what-a-tab-shows.md`). In the order of how much it allows.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Shown {
    /// It shows none, and has not for longer than [`RELEASED_GRACE`].
    No,
    /// The page is a frame that was made in a page that was no longer shown. Its process need not
    /// know that, so what it says is no fault, however late it says it.
    MadeOutOfTab,
    /// It did [`RELEASED_GRACE`] ago or less. An honest page may not have heard yet.
    Lately,
    /// It shows one now, or one that is on its way there.
    Now,
}

impl InTab {
    fn shown(self, now: Instant) -> Shown {
        match self {
            InTab::Yes => Shown::Now,
            InTab::LeftAt(_) if self.gives_its_webview(now) => Shown::Lately,
            InTab::LeftAt(_) => Shown::No,
            InTab::Never => Shown::MadeOutOfTab,
        }
    }

    /// Whether the web view of the page is one that a request of its process may be for.
    fn gives_its_webview(self, now: Instant) -> bool {
        match self {
            InTab::Yes => true,
            InTab::LeftAt(at) => now.saturating_duration_since(at) <= RELEASED_GRACE,
            InTab::Never => false,
        }
    }
}

/// A pipeline that the constellation closed.
struct Released {
    pipeline: PipelineId,
    webview_id: WebViewId,
    is_frame: bool,
    in_tab: InTab,
    page: Option<PageAddress>,
    /// The origins that it may have been of ([`ProcessRecord::has_a_page_with_cookies_of`]).
    origins: Vec<ImmutableOrigin>,
    at: Instant,
}

/// What the first process knows of a pipeline that it put into a process.
struct HeldPipeline {
    webview_id: WebViewId,
    /// Whether its web view shows it (check 42).
    in_tab: InTab,
    /// Whether it is an iframe of another page, as the constellation made it (a page of its own at
    /// the top of a web view is not). The process says it too, in a permission request
    /// (`PermissionSource::is_frame`), and what it says must be this.
    is_frame: bool,
    /// Where the page stands in its web view (check 26): `Frame` for an iframe.
    standing: Standing,
    /// The address of the page at the top of the tab that this one is, or is a frame of
    /// (check 45).
    page: Option<PageAddress>,
    /// Whether the constellation has asked the process to close the page (check 50).
    closing: bool,
    /// The sandboxing flags that the constellation made the page with. A frame in it has no
    /// fewer (check 15).
    sandboxing: SandboxingFlagSet,
    /// The address that the constellation put the page at ([`navigation_key`]).
    named_url: String,
    /// The addresses that the network's answers to this pipeline's navigation named: the address
    /// of each response and the one that a redirect leads to.
    answered_urls: Vec<String>,
    /// The addresses that the page's own history messages (`PushHistoryState`,
    /// `ReplaceHistoryState`) were passed on for: each is of an origin that the page was at.
    pushed_urls: Vec<String>,
    /// The paths that the last "send keys" of a WebDriver session to this page named, until the
    /// page's process asks for them (check 25).
    named_files: Vec<PathBuf>,
}

/// A page that began as `about:blank` or `about:srcdoc` in a frame or a window that another page
/// of the process made. That page's `document.open()` gives it that page's address (#1410).
struct BlankPage {
    /// The page whose frame it is, or that opened its window.
    maker: PipelineId,
    /// The origin of the blank document, if it is one that has an address on the web.
    origin: ImmutableOrigin,
    /// The blank address itself.
    address: String,
    /// The history entries that were passed on before the constellation put the page into the
    /// process.
    pushed_urls: Vec<String>,
    /// Which was noted earlier: the lowest makes room first ([`MOST_BLANK_PAGES`]).
    noted: u64,
}

/// How many blank pages a record notes. A process can name pages that the constellation never
/// makes, which nothing releases.
pub const MOST_BLANK_PAGES: usize = 1024;

/// How many blank pages, one in the other, are followed up to the one that has an address.
const MOST_BLANK_PAGES_ABOVE: usize = 32;

/// The pages that the constellation made in frames of the process's pages (check 18), by their
/// numbers. The page in a frame may be another process's.
///
/// A page stays here when the constellation closes it, for as long as the page that it was in a
/// frame of is held: that page may never hear that another took its place, and goes on embedding
/// it. WebRender has no list for a closed page and draws nothing there.
#[derive(Default)]
struct Frames {
    /// For each page in a frame, the page that the frame is in.
    parent_of: HashMap<u64, u64>,
    /// The same the other way round.
    in_frames_of: HashMap<u64, HashSet<u64>>,
}

impl Frames {
    fn hold(&mut self, parent: u64, page: u64) {
        self.forget(page);
        self.parent_of.insert(page, parent);
        self.in_frames_of.entry(parent).or_default().insert(page);
    }

    fn forget(&mut self, page: u64) {
        if let Some(parent) = self.parent_of.remove(&page) &&
            let Some(pages) = self.in_frames_of.get_mut(&parent)
        {
            pages.remove(&page);
            if pages.is_empty() {
                self.in_frames_of.remove(&parent);
            }
        }
    }

    fn forget_those_of(&mut self, parent: u64) {
        for page in self.in_frames_of.remove(&parent).unwrap_or_default() {
            self.parent_of.remove(&page);
        }
    }
}

/// What the record says of the pages that a display list embeds ([`ProcessRecord::may_embed`]).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Embedding {
    /// Each is in a frame of the page that the list is for.
    Allowed,
    /// The page that the list is for is closed, or was never made because the page that it is in
    /// is closed. Nobody sees the list, and the process did nothing wrong.
    Late,
    /// This one, by WebRender's two numbers, is not in a frame of that page.
    Refused(u32, u32),
}

/// When the user last acted on a page, and whether a read has used the act up.
#[derive(Clone, Copy)]
struct Stamp {
    at: Instant,
    used: bool,
}

impl Stamp {
    fn new(at: Instant) -> Stamp {
        Stamp { at, used: false }
    }

    /// Whether this is no older than `window` at `now`.
    fn is_within(&self, window: Duration, now: Instant) -> bool {
        now.saturating_duration_since(self.at) <= window
    }
}

/// What the first process knows of the user's input to one page: the last input event that the
/// standard calls an activation (a mouse button going down, a key other than Escape and a
/// modifier going down, a touch ending), the last paste command, and the last command that the
/// user gave through the window (copy, cut, a choice in a menu).
#[derive(Default)]
struct Inputs {
    activation: Option<Stamp>,
    paste: Option<Stamp>,
    command: Option<Instant>,
    /// The last choice of "Copy picture" in the page's menu, and whether a picture has used it up.
    picture: Option<Stamp>,
    /// When the window was last told that a read of the clipboard by the page was refused.
    refused_read_told: Option<Instant>,
    /// The activations that no middle-clicked link has used, oldest first. Kept apart from
    /// `activation`: a link must not take the page's read of the clipboard, nor the reverse, and
    /// a busy page says two links after both clicks.
    link_acts: VecDeque<Instant>,
}

/// How long after the window was told of a page's refused read of the clipboard it is not told
/// again: a process that reads without end fills the window's queue no faster than this.
pub(crate) const TOLD_AGAIN_AFTER: Duration = Duration::from_secs(1);

/// How many activations of one page are kept for middle-clicked links.
const MOST_LINK_ACTS: usize = 8;

/// What [`ProcessRecord::use_picture_choice`] found.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PictureChoice {
    /// A choice, which is now used up.
    InTime,
    /// A choice that no picture used, made too long ago (the page was busy), which is now used
    /// up.
    TooLate,
    /// No choice that is still open.
    None,
}

/// What the constellation says the user did to a page: the kinds of act that one input event is.
/// One event can be several (Ctrl+V is a key going down and a paste).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct UserInput {
    /// An activation in the sense of the HTML standard ("activation triggering input event").
    pub activation: bool,
    /// A command to paste.
    pub paste: bool,
    /// Another command of the user that writes to the clipboard: copy and cut from the window, a
    /// choice in a context menu.
    pub command: bool,
    /// The choice of "Copy picture" in a context menu, which lets one picture be written.
    pub picture: bool,
}

impl UserInput {
    /// Whether the event was no act of the user that any rule reads.
    pub fn is_nothing(&self) -> bool {
        *self == UserInput::default()
    }
}

/// The permissions whose answer "allow" the first process keeps, because what follows it (a
/// position, a notification) has no question of its own.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Allowed {
    Geolocation,
    Notifications,
}

/// A page that the constellation put into the process, which the process may fetch once.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Name {
    pipeline: PipelineId,
    address: String,
}

/// The origin that the constellation named as the initiator of a page's navigation, when it put
/// the page into the process (the page that made the load: the parent of an iframe, the opener, the
/// page whose link was followed).
#[derive(Clone, Debug, Eq, PartialEq)]
struct Initiator {
    pipeline: PipelineId,
    origin: ImmutableOrigin,
    /// The page was put into the process at `about:blank`, whose origin is its initiator's.
    of_blank_page: bool,
}

/// What the constellation said of the load of a page that it put into the process (checks 52 and
/// 46).
struct Load {
    pipeline: PipelineId,
    /// The headers that the load has: those of a form, or those that the window gave it.
    headers: HeaderMap,
    /// Whether the person's act led to it.
    by_the_person: bool,
}

/// The body of a page's navigation (a form's `POST`), as the constellation had it when it put the
/// page into the process: its stream and who wrote it.
#[derive(Debug)]
struct NavigationBody {
    pipeline: PipelineId,
    /// `None` for a form that is sent again: the load has its bytes and no stream, and the
    /// page's process makes the body itself.
    body: Option<RequestBody>,
}

/// A body that the constellation sent to this process inside a load for one of its iframes, which
/// the process sends back (`ScriptLoadedURLInIFrame`), as it was sent.
#[derive(Debug)]
struct CarriedBody {
    /// The page that embeds the iframe: the body is let go when that page is.
    parent: PipelineId,
    context: BrowsingContextId,
    address: String,
    body: RequestBody,
}

/// A redirect that the network answered a navigation of the process with, which the process may
/// follow once: the address that answered and the address that it redirects to.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Answer {
    pipeline: PipelineId,
    from: String,
    to: String,
}

/// Take the first of `list` that `is` says is the one, and say whether there was one.
fn take_first<T>(list: &mut VecDeque<T>, is: impl Fn(&T) -> bool) -> bool {
    match list.iter().position(is) {
        Some(index) => {
            list.remove(index);
            true
        },
        None => false,
    }
}

/// The questions about one iframe that have not been answered: every number above `answered`, up
/// to `asked`.
struct FrameLoad {
    context: BrowsingContextId,
    answered: u64,
    asked: u64,
}

/// Keep `most` at the most: the oldest is forgotten first.
/// Says whether the oldest was forgotten for it.
fn keep_newest<T>(list: &mut VecDeque<T>, most: usize, new: T) -> bool {
    let full = list.len() >= most;
    if full {
        list.pop_front();
    }
    list.push_back(new);
    full
}

/// Keep the origin of `url` once, forgetting the oldest if there are too many (check 67).
fn keep_origin(list: &mut VecDeque<ImmutableOrigin>, url: &ServoUrl) {
    let origin = url.origin();
    // An opaque origin is equal to no other, and would only push out the others.
    if matches!(origin, ImmutableOrigin::Tuple(..)) && !list.contains(&origin) {
        keep_newest(list, MOST_REFERRER_ORIGINS, origin);
    }
}

/// An address as navigations are compared: without its fragment, which the network does not
/// fetch and which a redirect may carry over from the address that led to it.
pub fn navigation_key(url: &ServoUrl) -> String {
    let text = url.as_str();
    text.split_once('#')
        .map_or(text, |(before, _)| before)
        .to_owned()
}

/// Whether `url` is of the origin of `known` (an address as [`navigation_key`] gives it), as the
/// HTML standard asks of a history entry: a `file:` address is of any `file:` address of the same
/// host, and an address of an opaque origin is of no other.
fn same_origin_for_history(known: &str, url: &ServoUrl) -> bool {
    let Ok(known) = ServoUrl::parse(known) else {
        return false;
    };
    if known.scheme() == "file" {
        return url.scheme() == "file" && known.host_str() == url.host_str();
    }
    let origin = known.origin();
    matches!(origin, ImmutableOrigin::Tuple(..)) && origin == url.origin()
}

/// One message that the first process did not pass on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Refusal {
    /// The content process, as its record names it.
    pub process: String,
    /// The channel that the message came in on: `resource`, `web-storage`, and so on.
    pub channel: &'static str,
    /// The variant of the message.
    pub message: &'static str,
    /// Why, in a sentence that names what was asked for and what the process holds.
    pub reason: String,
}

impl Refusal {
    /// The line with the reason in full, for a test: it is kept in memory and not written
    /// ([`crate::trail`]).
    pub fn line(&self) -> String {
        self.line_with(&self.reason)
    }

    /// The line that is written to the log, which is standard error. A smoke test and a person
    /// look for `preck-broker: ` and `refused`. A reason quotes what the process asked for,
    /// addresses among it, so it is written only with [`ADDRESSES_VARIABLE`].
    fn logged_line(&self) -> String {
        if addresses_are_written() {
            self.line()
        } else {
            self.line_with("(set PRECK_BROKER_ADDRESSES=1 to see why)")
        }
    }

    fn line_with(&self, reason: &str) -> String {
        format!(
            "preck-broker: content process {}: refused {}::{}: {reason}",
            self.process, self.channel, self.message
        )
    }
}

/// Whether the scheme of an origin is written in a way that the first process never writes it:
/// as [`Scheme::Other`] with the text of a scheme that has a variant of its own (`https`), in
/// whatever case. Such an origin is not equal to the real one of the same address, though both
/// read the same as text and have the same site: a map of the first process that is kept by
/// origin would have a second entry for it, and a rule about the scheme would not see it.
/// `Scheme::from` makes the real one for every address.
fn has_a_misspelt_scheme(origin: &ImmutableOrigin) -> bool {
    match origin.scheme() {
        Some(Scheme::Other(text)) => {
            !matches!(Scheme::from(text.to_ascii_lowercase()), Scheme::Other(_))
        },
        _ => false,
    }
}

/// The site of an origin: the registrable domain of its host, or the host if it is not a domain.
/// An opaque origin has none.
fn site_of_origin(origin: &ImmutableOrigin) -> Option<Host> {
    match origin {
        ImmutableOrigin::Opaque(_) => None,
        ImmutableOrigin::Tuple(_, Host::Domain(domain), _) => {
            Some(Host::Domain(reg_suffix(domain).to_owned()))
        },
        ImmutableOrigin::Tuple(_, host, _) => Some(host.clone()),
    }
}

#[derive(Default)]
struct Held {
    /// The registrable domains of the pages that the constellation has put into this process.
    sites: HashSet<Host>,
    /// Whether one of those pages is a `file:` page.
    file_page: bool,
    /// When the constellation last forwarded to each of this process's pages an input event of
    /// the user that the clipboard rules read (check 5, check 28).
    inputs: HashMap<PipelineId, Inputs>,
    /// The answers "allow" that the first process saw go to this process's pages, for the web
    /// views that they were in (check 29).
    allowed: HashSet<(WebViewId, Allowed)>,
    /// The origins for which the window allowed a page of this process persistent storage
    /// (check 29), as `PermissionSource` writes them.
    persist_allowed: HashSet<String>,
    /// How many questions of the process the window has not answered yet (check 11).
    open_questions: usize,
    /// The storage bottles that the first process has handed to this process.
    bottles: HashSet<i64>,
    /// The gate of this process's client-storage channel, kept so that a bottle's handle can be
    /// swapped for it. Taken away by [`ProcessRecord::close`], so that the gate can end.
    client_storage_gate: Option<GenericSender<ClientStorageThreadMessage>>,
    /// The connections to client storage that the process has (check 69).
    storage_connections: Arc<AtomicUsize>,
    /// Whether [`ProcessRecord::close`] was called: the constellation let go of the process, which
    /// may still send what it does while it ends.
    closed: bool,
    /// Whether the process has ended ([`ProcessRecord::process_ended`]).
    process_ended: bool,
    /// Since when the process has had nothing left to do (check 50): every page of it has been
    /// asked to close, or the record was closed.
    told_to_end: Option<Instant>,
    /// When the last refusals were, at most [`MOST_REFUSALS_IN_WINDOW`], the oldest first.
    recent_refusals: VecDeque<Instant>,
    /// When the embedder's gate last ended a long wait for the window (#719).
    kept_waiting_until: Option<Instant>,
    /// Whether there were that many within [`REFUSAL_WINDOW`] (check 50).
    broke_the_rules: bool,
    /// Whether a callback of the router for a route that the process writes has panicked, and
    /// the route is gone (#917).
    callback_panicked: bool,
    /// How many requests were passed on after the record was closed (#1061).
    passed_after_close: u32,
    /// The numbers of the process's WebAssembly compiles that run or wait (check 68).
    compiles: Vec<u64>,
    /// The process's media processes, by page (check 19).
    media: HashMap<Page, Media>,
    /// How many media processes the process has been given, and when the last of them were,
    /// the oldest first (check 19).
    media_number: u64,
    media_starts: VecDeque<Instant>,
    refusals: Vec<Refusal>,
    refused: usize,
    /// The requests that named no page that the first process knows (check 45).
    requests_of_no_known_page: u64,
    /// The channels on which a message of this process has passed the first process's rule at
    /// least once (at most one entry for each channel; [`ProcessRecord::note_passed`]).
    passed: Vec<&'static str>,
    /// The pages that the constellation has put into this process and that the process has not
    /// fetched yet. A navigation of the process is for one of these, once, and for no other
    /// (check 8).
    named: VecDeque<Name>,
    /// Those of these pages whose load the person made with the browser itself.
    user_navigations: VecDeque<PipelineId>,
    /// The origins that the constellation named as the initiators of those pages' navigations
    /// (check 7: the one origin, other than its own, that a request of the navigation may be made
    /// for).
    initiators: VecDeque<Initiator>,
    /// What the constellation said of the loads of the pages that it put into this process. It
    /// is not used up: the redirects of a navigation have the same headers and the same act.
    loads: VecDeque<Load>,
    /// The iframes that the constellation has asked this process to make a new page for, because
    /// the frame asked for a load from elsewhere, and the numbers of the questions that have not
    /// been answered. One entry for each iframe, however often its frame asks.
    frame_loads: VecDeque<FrameLoad>,
    /// The bodies of those navigations (issues #835 and #1450).
    navigation_bodies: VecDeque<NavigationBody>,
    /// The bodies that the process was sent for its iframes and has not sent back yet.
    carried_bodies: VecDeque<CarriedBody>,
    /// The origins of the referrers of the loads that the constellation sent to this process:
    /// they are of the page that made the load, which may run in another one (check 67).
    referrers_of_loads: VecDeque<ImmutableOrigin>,
    /// The origins of the scripts that the network answered this process with: a module that
    /// such a script imports is asked for with the script as its referrer (check 67).
    origins_of_scripts: VecDeque<ImmutableOrigin>,
    /// The redirects that the network has answered a navigation of this process with, which the
    /// process has not followed yet. The network's word, not the process's: they are written
    /// where the answer is read. A redirect is followed once, and for the page that it answers.
    answers: VecDeque<Answer>,
    /// The pipelines that the constellation has put into this process and has not closed.
    pipelines: HashMap<PipelineId, HeldPipeline>,
    /// The ones that it closed lately, the oldest first. One that was closed longer than
    /// [`RELEASED_GRACE`] ago is not one any more.
    released: VecDeque<Released>,
    /// The pages that it closed, however long ago, and the web view of each, at most
    /// [`MOST_GONE_PIPELINES`] (check 50).
    gone: VecDeque<(PipelineId, WebViewId)>,
    /// The web views of the pages that it closed, however long ago, the one that a page left last
    /// at the end (check 42).
    left_webviews: VecDeque<WebViewId>,
    /// The namespace of the pipeline and browsing context numbers that the process makes for
    /// itself, for the iframes of its own pages. No other process has it.
    own_namespace: Option<u32>,
    /// Whether the process is that of private pages.
    private_session: bool,
    /// The namespaces that the constellation has given to threads of the process since, each on a
    /// request of the process (check 64).
    given_namespaces: HashSet<u32>,
    /// The ports of the process's own namespaces that it has passed on in a message, and has not
    /// been handed back (check 65): that it made a port no longer lets it name the port.
    passed_on_ports: HashSet<MessagePortId>,
    /// The ports of the process's own namespaces that it has made or passed on, and has not
    /// disentangled since: what its room for port numbers counts (#1600).
    port_numbers: HashSet<MessagePortId>,
    /// The highest port that the process has made in each namespace (check 65).
    last_ports: HashMap<PipelineNamespaceId, MessagePortId>,
    /// The counted ports that the process has disentangled itself, and that the constellation
    /// has not dropped yet.
    awaiting_drop: HashSet<MessagePortId>,
    /// The ports that the constellation has handed to the process, and their other ends (check
    /// 65). Of those that it has passed on, only so many stay (`MOST_PASSED_ON_PORTS`).
    handed_ports: HandedPorts,
    /// The origin whose service workers the process runs, if it is a service worker's manager.
    service_workers_of: Option<ImmutableOrigin>,
    /// The numbers of the process's own namespace that the constellation put into **another**
    /// process (an iframe of another site that this process made a number for). They stopped
    /// being the process's to speak for at that moment.
    given_away: VecDeque<PipelineId>,
    /// The highest number that was taken out of `given_away` to make room. Every number of the
    /// process's own up to this one counts as given away.
    given_away_up_to: Option<PipelineId>,
    /// The highest numbers of its own that the process has used for the page of a frame, and for a
    /// new frame (check 14).
    last_frame_page: Option<PipelineId>,
    last_frame: Option<BrowsingContextId>,
    /// The pages that the constellation made in the frames of this process's pages (check 18).
    frames: Frames,
    /// The blank pages that may take their maker's address by `document.open()` (check 15).
    blank_pages: HashMap<PipelineId, BlankPage>,
    /// How many times a blank page was noted.
    blank_pages_noted: u64,
    /// How many requests for a bottle have a thread of the first process that waits for the
    /// answer (check 30).
    pending_bottle_requests: usize,
    /// The script event loop that the process runs (check 31).
    event_loop: Option<ScriptEventLoopId>,
    /// When the process last sent a hang alert, the oldest first (check 31).
    hang_alerts: VecDeque<Instant>,
    /// When the process was last given a pipeline namespace, the oldest first; only those within
    /// the rate's window are kept (check 31).
    namespaces_given: VecDeque<Instant>,
    /// The names of the memory reporters that the process registered (check 31).
    reporters: HashSet<String>,
    /// The names that the collection of the process took out of `reporters`, and those of a
    /// `RegisterReporter` that was read after it, whose `UnregisterReporter` the process may
    /// still have on its way (check 31). It holds at most [`MOST_REPORTERS`].
    collected_reporters: HashSet<String>,
    /// How many font keys and font instance keys the font service has given the process
    /// (check 32).
    font_keys: usize,
    font_instance_keys: usize,
    /// The instances of system fonts that the font service has been asked for, each as a hash made
    /// with a key of this record's own (check 32).
    font_instances: HashSet<u64>,
    font_hasher: RandomState,
    /// The number that the system gave the process (its `pid`), which the constellation learns
    /// when it starts the process (check 31).
    process_id: Option<u32>,
    /// The requests that the process made and the first process passed on, the oldest first
    /// (check 19).
    requests: VecDeque<RequestId>,
    request_set: HashSet<RequestId>,
    /// Those that the network still has, whether or not they are forgotten above, and whether
    /// each is `keepalive`. Shared with [`LiveRequest`], which takes its own out.
    live_requests: Arc<Mutex<HashMap<RequestId, bool>>>,
    /// Those of them that are `keepalive`, which may outlive the process for a moment.
    keepalive_requests: HashSet<RequestId>,
    /// The `keepalive` requests that were passed on too late for the list of the close, and
    /// wait for their `Cancel` ([`ProcessRecord::cancel_late`]). Shared with the thread that
    /// sends it, which so does not keep the record alive.
    cancelled_later: Arc<Mutex<Vec<RequestId>>>,
    /// Where the requests went, so that they are cancelled when the process ends.
    network: Option<GenericSender<CoreResourceMsg>>,
    /// Whether what a page can fill has had to forget something, or turn something away
    /// (check 50): see the methods of these names.
    forgot_a_name: bool,
    refused_a_reporter: bool,
    /// The pages of the process that have registered a service worker, each with its window, at
    /// most [`MOST_SERVICE_WORKER_REGISTRATIONS`] (check 50): the worker keeps that page's
    /// channels, and speaks in its name also after the page has closed.
    service_worker_registrations: VecDeque<(PipelineId, WebViewId)>,
    /// The answers that the network keeps for the process (check 12).
    kept_answers: KeptAnswers,
    /// The tokens of files that the first process gave the process (check 24).
    file_tokens: FileTokens,
    /// The gates for the tokens of this process, made when the first one is given.
    token_gates: Option<TokenGates>,
    /// The network's own channel for revoking tokens, kept after the gates have been let go of,
    /// so that the tokens of a process that has ended are given back.
    token_revocation: Option<GenericSender<CoreResourceMsg>>,
    /// Whether the first process runs a test or WebDriver session, in which a page may ask the
    /// file manager to select the files at the paths that it names (check 25).
    file_selection_for_testing: bool,
    /// Whether refusals never end the process, for a test of what a gate holds while it goes on
    /// reading ([`ProcessRecord::never_end_for_testing`]).
    never_ends_for_testing: bool,
    /// The copies of session storage that the constellation has allowed: for each window that a
    /// page of this process opened, the opener's web view, the new web view and the first page of
    /// the new one, once, and only while the process still holds that page (check 22).
    session_copies: VecDeque<(WebViewId, WebViewId, PipelineId)>,
    /// The animation frame providers of workers that the process registered (#1600).
    animation_providers: Providers,
}

impl Held {
    fn note_if_told_to_end(&mut self) {
        if !self.pipelines.is_empty() && self.pipelines.values().all(|page| page.closing) {
            self.told_to_end.get_or_insert_with(Instant::now);
        }
    }

    fn note_refusal_at(&mut self, now: Instant) {
        if self.recent_refusals.len() == MOST_REFUSALS_IN_WINDOW {
            self.recent_refusals.pop_front();
        }
        self.recent_refusals.push_back(now);
        if !self.never_ends_for_testing &&
            self.recent_refusals.len() == MOST_REFUSALS_IN_WINDOW &&
            self.recent_refusals
                .front()
                .is_some_and(|first| now.saturating_duration_since(*first) <= REFUSAL_WINDOW)
        {
            self.broke_the_rules = true;
        }
    }
}

/// The record of one content process. Made when the process is made; dropped with it.
pub struct ProcessRecord {
    label: String,
    /// Why one of the process's channels or gates could not be made.
    start_failure: OnceLock<String>,
    /// What waits for painting of what the process sent (#719).
    pub(crate) painting_waits: Waiting,
    /// Which record this is, for the numbers that are counters (`crate::ids`).
    owner: Owner,
    /// See [`ProcessRecord::page_of_unknown_numbers`].
    page_of_unknown_numbers: PipelineId,
    held: Mutex<Held>,
    /// What the process was given of the things that draw (checks 33 and 34, `crate::gpu`).
    pub(crate) gpu: Mutex<crate::gpu::Gpu>,
    /// The fonts that the process has added to painting (#968, `crate::paint`).
    fonts: Mutex<crate::paint::Fonts>,
    /// The addresses whose answer to this process sniffed as audio or video (check 12).
    pub(crate) media: Arc<SniffedMedia>,
    /// Woken when the process's number is set or the record is closed.
    process_id_known: Condvar,
    /// Woken when the constellation tells the record of a frame or closes a page, and when the
    /// record is closed.
    frames_changed: Condvar,
    /// Whether refusals are written to standard error. Tests that refuse on purpose in a
    /// program that is also run by hand may turn it off.
    log: bool,
    /// Whether the first message that passes on each channel is written to standard error
    /// ([`announce_passes`](ProcessRecord::announce_passes)).
    announce: std::sync::atomic::AtomicBool,
    /// The scope that the gates read the process's messages in, so that the first process
    /// answers into the senders that the process wrote without waiting for the process (F31,
    /// `crate::answers`).
    answers: Arc<Answers>,
    /// Counts the messages of a request's own channel that the network could not read
    /// ([`unreadable_report`](ProcessRecord::unreadable_report)).
    unreadable: OnceLock<UnreadableListener>,
    /// Told of a navigation of the process that the network redirected to another site
    /// ([`on_redirect_to_another_site`](ProcessRecord::on_redirect_to_another_site)).
    redirects: OnceLock<RedirectListener>,
    /// Told of the status of a redirect that the process is given to follow
    /// ([`on_redirect_within_the_site`](ProcessRecord::on_redirect_within_the_site)).
    followed_redirects: OnceLock<FollowedListener>,
    /// What those two have been told and the constellation has not taken yet (#719).
    waiting_redirects: WaitingRedirects,
}

/// Told of the page whose navigation the process is to follow a redirect for, and of its status.
type FollowedListener = Box<dyn Fn(PipelineId, u16, RedirectPlace) + Send + Sync>;

/// Told of the page whose navigation was redirected to another site, and of the redirect.
type RedirectListener = Box<dyn Fn(PipelineId, PendingRedirect, RedirectPlace) + Send + Sync>;

impl ProcessRecord {
    pub(crate) fn fonts(&self) -> MutexGuard<'_, crate::paint::Fonts> {
        self.fonts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The pages that the constellation put into this process, those that it has closed too.
    pub(crate) fn pipelines_it_had(&self) -> Vec<PipelineId> {
        let held = self.held();
        held.pipelines
            .keys()
            .chain(held.gone.iter().map(|(page, _)| page))
            .copied()
            .collect()
    }

    /// Whether the text of the process's display lists may name `instance` (#1238). The lock is
    /// taken for this one question and not for the walk of a list: the thread that serves every
    /// process takes it for the process's font messages, and a list can be very long.
    pub(crate) fn may_draw_with(&self, instance: &FontInstanceKey) -> bool {
        self.fonts().drawable.contains(instance)
    }

    /// A record for the content process that `label` names. It holds nothing yet.
    pub fn new(label: impl Into<String>) -> Arc<ProcessRecord> {
        let label = label.into();
        Arc::new(ProcessRecord {
            answers: Arc::new(Answers::new(
                &label,
                true,
                AnswerBounds::default(),
                DescriptorBudget::of_this_process(),
            )),
            unreadable: OnceLock::new(),
            redirects: OnceLock::new(),
            followed_redirects: OnceLock::new(),
            waiting_redirects: WaitingRedirects::default(),
            start_failure: OnceLock::new(),
            painting_waits: Waiting::of(PaintingTotal::of_this_process()),
            label,
            owner: Owner::next(),
            page_of_unknown_numbers: new_page_of_unknown_numbers(),
            held: Mutex::default(),
            gpu: Mutex::default(),
            fonts: Mutex::default(),
            media: Arc::default(),
            process_id_known: Condvar::new(),
            frames_changed: Condvar::new(),
            log: true,
            // A test of the whole engine (`preck-headless smoke`) sets this, so that the first
            // process says which channel of each content process passed a message.
            announce: std::sync::atomic::AtomicBool::new(
                std::env::var_os(ANNOUNCE_PASSES_VARIABLE).is_some_and(|value| value != "0"),
            ),
        })
    }

    /// A record whose refusals are kept and counted but not written to standard error. It is for
    /// tests, which make many records at once, so it shares no budget of descriptors with the
    /// others.
    pub fn quiet(label: impl Into<String>) -> Arc<ProcessRecord> {
        ProcessRecord::quiet_with_answer_bounds(label, AnswerBounds::default())
    }

    /// [`quiet`](ProcessRecord::quiet), with other bounds on the answers that the first process
    /// may owe the process than the engine's (F31): for a test that fills them.
    pub fn quiet_with_answer_bounds(
        label: impl Into<String>,
        bounds: AnswerBounds,
    ) -> Arc<ProcessRecord> {
        ProcessRecord::quiet_with_budget(label, bounds, DescriptorBudget::unlimited())
    }

    /// [`quiet_with_answer_bounds`](ProcessRecord::quiet_with_answer_bounds), with a budget of
    /// descriptors that the test shares between its processes (#532); the others have none.
    pub fn quiet_with_budget(
        label: impl Into<String>,
        bounds: AnswerBounds,
        budget: Arc<DescriptorBudget>,
    ) -> Arc<ProcessRecord> {
        let total = PaintingTotal::with_the_engines_bounds();
        ProcessRecord::quiet_with(label.into(), bounds, budget, total)
    }

    /// [`quiet`](ProcessRecord::quiet), with a total of what waits for painting that the test
    /// shares between its processes (#719); the others have one each.
    pub fn quiet_with_painting_total(
        label: impl Into<String>,
        total: Arc<PaintingTotal>,
    ) -> Arc<ProcessRecord> {
        let budget = DescriptorBudget::unlimited();
        ProcessRecord::quiet_with(label.into(), AnswerBounds::default(), budget, total)
    }

    fn quiet_with(
        label: String,
        bounds: AnswerBounds,
        budget: Arc<DescriptorBudget>,
        total: Arc<PaintingTotal>,
    ) -> Arc<ProcessRecord> {
        Arc::new(ProcessRecord {
            answers: Arc::new(Answers::new(&label, false, bounds, budget)),
            unreadable: OnceLock::new(),
            redirects: OnceLock::new(),
            followed_redirects: OnceLock::new(),
            waiting_redirects: WaitingRedirects::default(),
            start_failure: OnceLock::new(),
            painting_waits: Waiting::of(total),
            label,
            owner: Owner::next(),
            page_of_unknown_numbers: new_page_of_unknown_numbers(),
            held: Mutex::default(),
            gpu: Mutex::default(),
            fonts: Mutex::default(),
            media: Arc::default(),
            process_id_known: Condvar::new(),
            frames_changed: Condvar::new(),
            log: false,
            announce: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// A record for a worker's manager process, which holds the site of the origin that it was
    /// started for and nothing else. A shared worker's manager and a service worker's manager are
    /// processes of their own (`docs/design/process-broker.md`, section 5.9); neither runs a page
    /// of another site.
    pub fn for_origin(label: impl Into<String>, origin: &ImmutableOrigin) -> Arc<ProcessRecord> {
        let record = ProcessRecord::new(label);
        record.hold_origin(origin);
        record
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    /// A channel or a gate of the process could not be made (no descriptor, no thread): the
    /// process must not be started. The first reason is kept.
    pub(crate) fn fail_start(&self, why: String) {
        let _ = self.start_failure.set(why);
    }

    /// Why the process must not be started, if it must not. Ask after the last gate was made.
    pub fn start_failure(&self) -> Option<&str> {
        self.start_failure.get().map(String::as_str)
    }

    /// The scope that a gate reads this process's messages in (F31, [`crate::answers`]), and
    /// what it counts: the senders that the first process answers into, and the answers that wait
    /// for the process to read.
    pub fn answers(&self) -> &Arc<Answers> {
        &self.answers
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The constellation puts a page at `url` into this process. The process holds the site of
    /// that address from now on, and a `file:` page if the address is one. This does not let the
    /// process navigate anywhere: [`name_page`](ProcessRecord::name_page) does, once.
    pub fn hold_url(&self, url: &ServoUrl) {
        if let Some(site) = registered_domain_name(url) {
            self.answers.set_site(&site);
        }
        Self::hold_site(&mut self.held(), url);
    }

    /// The constellation puts the page of `pipeline` at `url` into this process, and **names**
    /// that address for that pipeline: the process may fetch it as a navigation, **once** (check
    /// 8). It is the only way that a process is given an address to navigate to. The network's
    /// answer to the navigation may name one more, which the process may follow once
    /// ([`hold_answer`](ProcessRecord::hold_answer)).
    ///
    /// A name that could be used again would be a server of the process's own that redirects
    /// anywhere, asked for as often as the process likes: the redirect would be followed by the
    /// network itself, and the process would read the site that it led to, with that site's
    /// cookies. So a name is used up by the one navigation that it was given for, and is for the
    /// pipeline that the constellation made it for.
    pub fn name_page(&self, pipeline: PipelineId, url: &ServoUrl) {
        let name = Name {
            pipeline,
            address: navigation_key(url),
        };
        let mut held = self.held();
        held.forgot_a_name |= keep_newest(&mut held.named, MOST_NAMED_PAGES, name);
    }

    /// Whether the constellation put the page into this process with a load that the person made.
    pub(crate) fn is_user_navigation(&self, pipeline: PipelineId) -> bool {
        self.held().user_navigations.contains(&pipeline)
    }

    /// Whether a name that the constellation gave the process, or an answer to one of its
    /// navigations, has been forgotten to make room. A page that starts very many loads at once
    /// does that, and what is then refused is not one of the refusals that end it (check 50).
    pub(crate) fn has_forgotten_names(&self) -> bool {
        self.held().forgot_a_name
    }

    /// The constellation asks the process for a new page for its iframe `browsing_context`,
    /// whose frame, in another process, asked for a load: an answer with the number `request`
    /// is the answer to that question. The numbers only grow.
    ///
    /// The frame decides how often this happens, also while the parent answers nothing, so the
    /// questions of one iframe take one entry: they cannot push out those of another.
    pub fn expect_frame_load(&self, browsing_context: BrowsingContextId, request: u64) {
        let mut held = self.held();
        let at = held
            .frame_loads
            .iter()
            .position(|load| load.context == browsing_context);
        let mut load = at
            .and_then(|at| held.frame_loads.remove(at))
            .unwrap_or(FrameLoad {
                context: browsing_context,
                answered: request.saturating_sub(1),
                asked: request,
            });
        load.asked = request;
        keep_newest(&mut held.frame_loads, MOST_NAMED_PAGES, load);
    }

    /// Whether an answer with the number `request` for `browsing_context` is one to a question
    /// that has not been answered: above the last number answered and not above the newest
    /// asked. A number in between that was asked about another iframe passes too; the
    /// constellation drops it, as it does every answer but the one to its newest question.
    pub fn expects_frame_load(&self, browsing_context: BrowsingContextId, request: u64) -> bool {
        self.held().frame_loads.iter().any(|load| {
            load.context == browsing_context && load.answered < request && request <= load.asked
        })
    }

    /// The question has been answered, and with it those before it.
    pub fn use_up_frame_load(&self, browsing_context: BrowsingContextId, request: u64) {
        let mut held = self.held();
        let Some(at) = held
            .frame_loads
            .iter()
            .position(|load| load.context == browsing_context)
        else {
            return;
        };
        if request < held.frame_loads[at].asked {
            held.frame_loads[at].answered = request;
        } else {
            held.frame_loads.remove(at);
        }
    }

    /// The constellation names `origin` as the **initiator** of the navigation of `pipeline`'s
    /// page, when it puts the page into this process: the origin of the page whose script made the
    /// load (the parent of an iframe of another site, the page whose link was followed). A
    /// navigation request is made *for* its initiator, as the Fetch Standard says: the server is
    /// told that the request came from there (`Origin` of a `POST`, `Sec-Fetch-Site`), and a
    /// framed page of another site must be told so. The process that runs the new page does not
    /// hold the initiator's site, and check 7 would refuse the request.
    ///
    /// So the origin is named by the constellation and not believed from the process: the process
    /// that sent the load (the initiator's own) must hold its site (check 15), and the one that
    /// receives it may use it for the navigation of that page and for no other request (check 7,
    /// [`is_initiator_of`](ProcessRecord::is_initiator_of)). An opaque origin names no site and
    /// needs no name.
    pub fn name_initiator(&self, pipeline: PipelineId, url: &ServoUrl, origin: &ImmutableOrigin) {
        if matches!(origin, ImmutableOrigin::Opaque(_)) {
            return;
        }
        let mut held = self.held();
        held.initiators
            .retain(|initiator| initiator.pipeline != pipeline);
        let initiator = Initiator {
            pipeline,
            origin: origin.clone(),
            of_blank_page: url.matches_about_blank(),
        };
        held.forgot_a_name |= keep_newest(&mut held.initiators, MOST_NAMED_PAGES, initiator);
    }

    /// The constellation says what the load of `pipeline`'s page has, when it puts the page into
    /// this process: the `headers` that its navigation may have (check 52) and whether the
    /// person's act led to it (check 46).
    pub fn note_load(&self, pipeline: PipelineId, headers: &HeaderMap, by_the_person: bool) {
        let mut held = self.held();
        held.loads.retain(|load| load.pipeline != pipeline);
        keep_newest(
            &mut held.loads,
            MOST_NAMED_PAGES,
            Load {
                pipeline,
                headers: headers.clone(),
                by_the_person,
            },
        );
    }

    /// The constellation puts the page of `pipeline` into this process with `load`: it names the
    /// address ([`name_page`](ProcessRecord::name_page)), the initiator if a page made the load
    /// ([`name_initiator`](ProcessRecord::name_initiator)) and, if the load has a body, it keeps
    /// that body. Of a load that sends a form again, which has no body yet, it notes that the
    /// process makes it.
    pub fn name_navigation(&self, pipeline: PipelineId, load: &LoadData) {
        self.name_page(pipeline, &load.url);
        self.note_initiator_and_body(pipeline, load);
    }

    /// The constellation puts the page of `pipeline` into this process to follow the redirect
    /// from `from` to `to`, another site, that the network answered the navigation of another
    /// process with (#941). The process may follow it, once
    /// ([`use_up_answer`](ProcessRecord::use_up_answer)). It is not given the address as a name,
    /// and it does not come to hold the site of `from`.
    pub fn name_redirect(
        &self,
        pipeline: PipelineId,
        load: &LoadData,
        from: &ServoUrl,
        to: &ServoUrl,
    ) {
        Self::hold_redirect(&mut self.held(), pipeline, from, to);
        self.note_initiator_and_body(pipeline, load);
    }

    /// Set who is told of the status of each redirect that the network answers a navigation of
    /// the process with and that stays in its site. The first call counts. The listener keeps
    /// the [`RedirectPlace`] for as long as what it was told waits to be taken.
    pub fn on_redirect_within_the_site(
        &self,
        listener: impl Fn(PipelineId, u16, RedirectPlace) + Send + Sync + 'static,
    ) {
        let _ = self.followed_redirects.set(Box::new(listener));
    }

    /// `false` if too many redirects of the process wait: the listener is not told, and the
    /// process must not be given this one.
    pub(crate) fn redirected_within_the_site(&self, pipeline: PipelineId, status: u16) -> bool {
        let Some(listener) = self.followed_redirects.get() else {
            return true;
        };
        let Some(place) = self.waiting_redirects.place(0) else {
            return false;
        };
        listener(pipeline, status, place);
        true
    }

    /// Set who is told of the navigations of the process that are redirected to another site.
    /// The first call counts. The [`RedirectPlace`] is as for
    /// [`on_redirect_within_the_site`](ProcessRecord::on_redirect_within_the_site).
    pub fn on_redirect_to_another_site(
        &self,
        listener: impl Fn(PipelineId, PendingRedirect, RedirectPlace) + Send + Sync + 'static,
    ) {
        let _ = self.redirects.set(Box::new(listener));
    }

    /// A navigation of the process was redirected to another site: say so to the listener.
    pub(crate) fn redirected_to_another_site(
        &self,
        pipeline: PipelineId,
        redirect: PendingRedirect,
    ) -> ToldRedirect {
        let Some(listener) = self.redirects.get() else {
            return ToldRedirect::NoOne;
        };
        let Some(place) = self.waiting_redirects.place(size_of_redirect(&redirect)) else {
            return ToldRedirect::TooMany;
        };
        listener(pipeline, redirect, place);
        ToldRedirect::Taken
    }

    fn hold_redirect(held: &mut Held, pipeline: PipelineId, from: &ServoUrl, to: &ServoUrl) {
        if !matches!(to.scheme(), "http" | "https") {
            return;
        }
        let answer = Answer {
            pipeline,
            from: navigation_key(from),
            to: navigation_key(to),
        };
        held.forgot_a_name |= keep_newest(&mut held.answers, MOST_UNFOLLOWED_ANSWERS, answer);
    }

    /// What a page that is put into the process brings with its load: whether the person made it
    /// (check 8), the initiator and who wrote the body.
    fn note_initiator_and_body(&self, pipeline: PipelineId, load: &LoadData) {
        self.note_referrer_of_load(load);
        {
            let mut held = self.held();
            held.user_navigations.retain(|page| *page != pipeline);
            if load.user_navigation {
                held.forgot_a_name |=
                    keep_newest(&mut held.user_navigations, MOST_NAMED_PAGES, pipeline);
            }
        }
        if let LoadOrigin::Script(initiator) = &load.load_origin {
            self.name_initiator(pipeline, &load.url, initiator.immutable());
        }
        let mut held = self.held();
        held.navigation_bodies
            .retain(|named| named.pipeline != pipeline);
        let made_there = load.form_post.is_some() && load.method == Method::POST;
        if load.data.is_some() || made_there {
            keep_newest(
                &mut held.navigation_bodies,
                MOST_NAMED_PAGES,
                NavigationBody {
                    pipeline,
                    body: load.data.as_ref().map(RequestBody::detached_copy),
                },
            );
        }
    }

    /// The body of the navigation of `pipeline`'s page, if the constellation put the page into
    /// this process with one: `Some(None)` if the process makes it itself (a form that is sent
    /// again). A copy is the caller's to close.
    pub fn navigation_body(&self, pipeline: PipelineId) -> Option<Option<RequestBody>> {
        self.held()
            .navigation_bodies
            .iter()
            .find(|named| named.pipeline == pipeline)
            .map(|named| named.body.as_ref().map(RequestBody::detached_copy))
    }

    /// The constellation is about to send `load` to this process, for the iframe `context` of the
    /// page of `parent`: a body in it was written elsewhere, and is kept, for the load that the
    /// process sends back ([`stamp_body`](ProcessRecord::stamp_body)). It is kept until then, or
    /// until `parent` is released or the record is closed.
    ///
    /// Returns `false` if the record keeps as many bodies as it may. The load must then not be
    /// sent: it would come back as the process's own.
    #[must_use]
    pub fn carry_body(
        &self,
        parent: PipelineId,
        context: BrowsingContextId,
        load: &LoadData,
    ) -> bool {
        self.note_referrer_of_load(load);
        let Some(body) = &load.data else {
            return true;
        };
        let mut held = self.held();
        if held.carried_bodies.len() >= MOST_CARRIED_BODIES {
            return false;
        }
        held.carried_bodies.push_back(CarriedBody {
            parent,
            context,
            address: navigation_key(&load.url),
            body: body.detached_copy(),
        });
        true
    }

    /// The headers of the load of `pipeline`'s page, as the constellation said them.
    pub(crate) fn headers_of_load(&self, pipeline: PipelineId) -> HeaderMap {
        self.held()
            .loads
            .iter()
            .find(|load| load.pipeline == pipeline)
            .map(|load| load.headers.clone())
            .unwrap_or_default()
    }

    /// Whether the person's act led to the load of `pipeline`'s page.
    pub fn is_load_by_the_person(&self, pipeline: PipelineId) -> bool {
        self.held()
            .loads
            .iter()
            .any(|load| load.pipeline == pipeline && load.by_the_person)
    }

    /// Whether the person activated any page of the process within `window` before now (check
    /// 46). A read of the clipboard that used the act up does not take it away: the person did
    /// act.
    pub fn person_activated(&self, window: Duration) -> bool {
        let now = Instant::now();
        self.held().inputs.values().any(|inputs| {
            inputs
                .activation
                .is_some_and(|stamp| stamp.is_within(window, now))
        })
    }

    /// Whether a page of the process gets the cookies of `url` (`net_traits::third_party`):
    /// judged by the page's own site, the one of the address that the first process put it at or
    /// that the network answered it with, and by what is above it. One that was closed a moment
    /// ago counts. For a service worker's manager, a page that registered its worker counts.
    pub fn has_a_page_with_cookies_of(&self, url: &ServoUrl) -> bool {
        let private = self.held().private_session;
        !third_party::refuses(private) ||
            self.has_a_page_that(|page, origin| {
                third_party::cookies_allowed(Some(page), Some(origin), url, private)
            })
    }

    /// Whether `may` holds for a page of the process and an origin that it may be of: the pages
    /// that [`Self::has_a_page_with_cookies_of`] counts.
    fn has_a_page_that(&self, may: impl Fn(PipelineId, &ImmutableOrigin) -> bool) -> bool {
        let held = self.held();
        held.pipelines.iter().any(|(page, info)| {
            Self::own_origins(&held, *page, info)
                .iter()
                .any(|origin| may(*page, origin))
        }) || Self::released_within_grace(&held)
            .any(|gone| gone.origins.iter().any(|origin| may(gone.pipeline, origin))) ||
            held.service_workers_of.as_ref().is_some_and(|origin| {
                third_party::pages_that_registered(origin)
                    .into_iter()
                    .any(|page| may(page, origin))
            })
    }

    /// Whether the process shows the site of `origin` in embedded documents only, which have no
    /// storage of it (`net_traits::third_party`). Judged by what it does show, so that a worker
    /// whose pages have closed is not refused what is its own.
    pub fn shows_only_embedded(&self, origin: &ImmutableOrigin) -> bool {
        if !origin.is_tuple() {
            return false;
        }
        if self.has_a_page_that(|page, own| third_party::has_storage_of(page, own, origin)) {
            return false;
        }
        let site = Site::from_origin(origin);
        let held = self.held();
        let of_the_site =
            |origins: &[ImmutableOrigin]| origins.iter().any(|own| Site::from_origin(own) == site);
        held.pipelines
            .iter()
            .any(|(page, info)| of_the_site(&Self::own_origins(&held, *page, info))) ||
            Self::released_within_grace(&held).any(|gone| of_the_site(&gone.origins))
    }

    /// Whether a page of the process may have the `blob:` URLs of `partition` for `origin`: the
    /// site's own, unless the process shows the site only embedded; those of a site in the
    /// address field, if it shows a page below that site.
    pub fn has_blob_partition(&self, origin: &ImmutableOrigin, partition: &Option<Site>) -> bool {
        let Some(top) = partition else {
            return !self.shows_only_embedded(origin);
        };
        let held = self.held();
        let below = |page| third_party::top_of(page).as_ref() == Some(top);
        held.pipelines.keys().any(|page| below(*page)) ||
            Self::released_within_grace(&held).any(|gone| below(gone.pipeline))
    }

    /// The origins that the page may be of, by the first process's own word.
    fn own_origins(held: &Held, page: PipelineId, info: &HeldPipeline) -> Vec<ImmutableOrigin> {
        if info
            .sandboxing
            .contains(SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG)
        {
            return Vec::new();
        }
        let mut origins = Vec::new();
        for address in std::iter::once(&info.named_url).chain(&info.answered_urls) {
            let Ok(url) = ServoUrl::parse(address) else {
                continue;
            };
            if url.scheme() != "about" {
                origins.push(url.origin());
                continue;
            }
            origins.extend(
                held.blank_pages
                    .get(&page)
                    .map(|blank| blank.origin.clone()),
            );
            origins.extend(
                held.initiators
                    .iter()
                    .filter(|initiator| initiator.pipeline == page)
                    .map(|initiator| initiator.origin.clone()),
            );
        }
        origins
    }

    /// Whether a request that names `page` may take its cookies with it. A process with numbers
    /// of its own is held to its pages by check 19. A worker's manager may name any page there,
    /// so for cookies the page must be one that it was given, or one that registered its worker.
    pub(crate) fn may_use_the_cookies_of_page(&self, page: PipelineId) -> bool {
        if self.was_given_pipeline(page) {
            return true;
        }
        let held = self.held();
        held.own_namespace.is_some() ||
            held.service_workers_of
                .as_ref()
                .is_some_and(|origin| third_party::pages_that_registered(origin).contains(&page))
    }

    /// The constellation says which address is that of the tab that `pipeline` is in (check 45).
    /// It must be said before the pipeline is sent to the process.
    pub fn set_page_of(&self, pipeline: PipelineId, page: PageAddress) {
        if let Some(info) = self.held().pipelines.get_mut(&pipeline) {
            info.page = Some(page);
        }
    }

    /// The address of the page by which a request is judged (check 45): that of the tab that
    /// `pipeline` is in, or was in when it was closed a moment ago. `None` for a request with no
    /// page, or with one that the first process does not know (a frame that the process has only
    /// just made a number for): it is never given another page's, such as that of a page that
    /// its tab shows (#2001).
    pub fn page_of_request(&self, pipeline: Option<PipelineId>) -> Option<ServoUrl> {
        let pipeline = pipeline?;
        let held = self.held();
        match held.pipelines.get(&pipeline) {
            Some(info) => info.page.as_ref(),
            None => Self::released_within_grace(&held)
                .find(|gone| gone.pipeline == pipeline)
                .and_then(|gone| gone.page.as_ref()),
        }
        .map(PageAddress::get)
    }

    /// Count a request for which [`page_of_request`](ProcessRecord::page_of_request) knows no
    /// page. The line for the log is returned for the 1st, 2nd, 4th, 8th and so on, so that a
    /// page cannot fill the log and the line still says how many there were.
    pub(crate) fn note_request_of_no_known_page(&self) -> Option<String> {
        let number = {
            let mut held = self.held();
            held.requests_of_no_known_page += 1;
            held.requests_of_no_known_page
        };
        number.is_power_of_two().then(|| {
            format!(
                "preck-broker: content process {}: a request of no known page is judged by \
                 itself, with blocking on (so far: {number})\n",
                self.label
            )
        })
    }

    /// How many requests named no page that the first process knows (check 45).
    pub fn requests_of_no_known_page(&self) -> u64 {
        self.held().requests_of_no_known_page
    }

    /// Write a line to the log, unless this record is quiet.
    pub(crate) fn write_to_log(&self, line: &str) {
        if self.log {
            // One write, so that a line is not cut in two by another process's line.
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
    }

    /// The network answered the navigation of `pipeline` from `url`, with no redirect: a page at
    /// the top of a tab is at that address from now on. It is written here, before the answer
    /// reaches the process, so that the page's first requests are not judged by the address that
    /// led to it.
    pub(crate) fn page_answered(&self, pipeline: PipelineId, url: &ServoUrl) {
        if let Some(info) = self.held().pipelines.get(&pipeline) &&
            !info.is_frame &&
            let Some(page) = &info.page
        {
            page.set(url);
        }
    }

    /// Write into the body of a load that the process sent who wrote it: whoever the
    /// constellation sent it from, if it is the body that the process was sent for the iframe
    /// `context` ([`carry_body`](ProcessRecord::carry_body)), and the process itself otherwise.
    /// What the process put there is written over.
    pub(crate) fn stamp_body(
        self: &Arc<Self>,
        context: Option<BrowsingContextId>,
        load: &mut LoadData,
    ) {
        let Some(body) = &mut load.data else {
            return;
        };
        let carried = context.and_then(|context| {
            let address = navigation_key(&load.url);
            let mut held = self.held();
            let position = held
                .carried_bodies
                .iter()
                .position(|carried| carried.context == context && carried.address == address)?;
            held.carried_bodies.remove(position)
        });
        match carried {
            Some(carried) => *body = carried.body,
            None => body.set_unreadable_report(self.unreadable_report()),
        }
    }

    /// Whether the constellation named `origin` as the initiator of the navigation of `pipeline`'s
    /// page. It is not used up: it only matters for a navigation that check 8 passes on (the
    /// page's named address, once, and the redirects that the network's answers led to, once each).
    pub fn is_initiator_of(&self, pipeline: PipelineId, origin: &ImmutableOrigin) -> bool {
        self.held()
            .initiators
            .iter()
            .any(|initiator| initiator.pipeline == pipeline && initiator.origin == *origin)
    }

    /// Whether the constellation named `origin` as the initiator of `pipeline`'s page, and put
    /// that page into the process at `about:blank`: the one page that has its initiator's origin
    /// although its process does not hold that site (check 15).
    pub fn is_initiator_of_blank_page(
        &self,
        pipeline: PipelineId,
        origin: &ImmutableOrigin,
    ) -> bool {
        self.held().initiators.iter().any(|initiator| {
            initiator.pipeline == pipeline && initiator.of_blank_page && initiator.origin == *origin
        })
    }

    /// The network's answer to a navigation of `pipeline` names `response` (the address that
    /// answered) and, for a redirect that the process follows itself, `redirect_to`. The process
    /// holds the site of each from now on, and may follow the redirect, once
    /// ([`use_up_answer`](ProcessRecord::use_up_answer)). What is answered is the network's word:
    /// a process cannot make it up, because only a navigation that the constellation named, and
    /// that was not made before, is passed on to the network, and only a redirect that an answer
    /// led to is followed.
    ///
    /// Only `http` and `https` addresses count. A redirect is a server's to send, and a server
    /// can send any address, a `file:` one included: that gives the process no `file:` page (the
    /// constellation alone puts one into a process, with [`hold_url`](ProcessRecord::hold_url)),
    /// and no redirect that may be followed.
    pub fn hold_answer(
        &self,
        pipeline: PipelineId,
        response: &ServoUrl,
        redirect_to: Option<&ServoUrl>,
    ) {
        let mut held = self.held();
        for url in std::iter::once(response).chain(redirect_to) {
            if !matches!(url.scheme(), "http" | "https") {
                continue;
            }
            if let Some(site) = registered_domain_name(url) {
                held.sites.insert(site);
            }
        }
        if let Some(to) = redirect_to {
            Self::hold_redirect(&mut held, pipeline, response, to);
        }
    }

    fn hold_site(held: &mut Held, url: &ServoUrl) {
        if url.scheme() == "file" {
            held.file_page = true;
        }
        if let Some(site) = registered_domain_name(url) {
            held.sites.insert(site);
        }
    }

    /// The constellation puts the pipeline `pipeline` into this process, for the page at `url` of
    /// `webview`. From now on the process may speak for it to the constellation and to painting,
    /// and for no pipeline that was not put into it (`docs/design/process-broker.md`, F4). It
    /// must happen before the pipeline is sent. It does not name the address (that is
    /// [`hold_url`](ProcessRecord::hold_url)'s: a page that the process made, an `about:blank`
    /// iframe, is held without naming anything).
    pub fn hold_pipeline(&self, pipeline: PipelineId, webview: WebViewId, url: &ServoUrl) {
        self.hold_pipeline_as(pipeline, webview, url, false, true);
    }

    /// As [`hold_pipeline`](ProcessRecord::hold_pipeline), saying whether the page is an iframe of
    /// another page (the constellation knows: `parent_info`), which a permission request of the
    /// page must say too, and whether it belongs to what its web view shows (check 42). A frame
    /// that is made in a page that was left does not, and has no grace, or such a page could keep
    /// the web view by making frames. The caller must know it now and cannot say it afterwards:
    /// the process may ask for something for the page as soon as it hears of it.
    ///
    /// The page has no sandboxing flags: [`hold_page`](ProcessRecord::hold_page) says which.
    #[expect(clippy::fn_params_excessive_bools)]
    pub fn hold_pipeline_as(
        &self,
        pipeline: PipelineId,
        webview: WebViewId,
        url: &ServoUrl,
        is_frame: bool,
        is_in_its_tab: bool,
    ) {
        let none = SandboxingFlagSet::empty();
        self.hold_page(pipeline, webview, url, is_frame, is_in_its_tab, none);
    }

    /// As [`hold_pipeline_as`](ProcessRecord::hold_pipeline_as), saying the sandboxing flags
    /// that the constellation makes the page with
    /// ([`sandboxing_of`](ProcessRecord::sandboxing_of)).
    #[expect(clippy::fn_params_excessive_bools)]
    pub fn hold_page(
        &self,
        pipeline: PipelineId,
        webview: WebViewId,
        url: &ServoUrl,
        is_frame: bool,
        is_in_its_tab: bool,
        sandboxing: SandboxingFlagSet,
    ) {
        let mut held = self.held();
        held.released.retain(|gone| gone.pipeline != pipeline);
        // The process has a page to run again.
        if !held.closed {
            held.told_to_end = None;
        }
        let pushed_urls = held
            .blank_pages
            .get_mut(&pipeline)
            .map(|blank| std::mem::take(&mut blank.pushed_urls))
            .unwrap_or_default();
        held.pipelines
            .entry(pipeline)
            .or_insert_with(|| HeldPipeline {
                webview_id: webview,
                in_tab: if is_in_its_tab {
                    InTab::Yes
                } else {
                    InTab::Never
                },
                is_frame,
                standing: if is_frame {
                    Standing::Frame
                } else {
                    Standing::Waiting
                },
                page: None,
                closing: false,
                sandboxing,
                named_url: navigation_key(url),
                answered_urls: Vec::new(),
                pushed_urls,
                named_files: Vec::new(),
            });
        drop(held);
        self.note_step(pipeline, Step::Held);
    }

    /// The constellation closed `pipeline`. The process may still name it for a while (it has not
    /// heard yet), and then no longer.
    pub fn release_pipeline(&self, pipeline: PipelineId) {
        self.release_pipeline_at(pipeline, Instant::now());
    }

    /// As [`release_pipeline`](ProcessRecord::release_pipeline), at a time that the caller says.
    pub fn release_pipeline_at(&self, pipeline: PipelineId, when: Instant) {
        let mut held = self.held();
        let origins = held
            .pipelines
            .get(&pipeline)
            .map(|info| Self::own_origins(&held, pipeline, info))
            .unwrap_or_default();
        held.inputs.remove(&pipeline);
        for worker in held.animation_providers.remove_page(pipeline) {
            ANIMATION_PROVIDERS.release(&worker, self.owner);
        }
        held.frames.forget_those_of(pipeline.into());
        self.frames_changed.notify_all();
        // The bodies kept for the page, and for its iframes, hold streams of their writers.
        held.navigation_bodies
            .retain(|named| named.pipeline != pipeline);
        held.carried_bodies
            .retain(|carried| carried.parent != pipeline);
        held.blank_pages
            .retain(|page, blank| *page != pipeline && blank.maker != pipeline);
        // A page that has left the process takes with it the copy of session storage that was
        // allowed for the window that it was the first page of (check 22).
        held.session_copies
            .retain(|(_, _, first)| *first != pipeline);
        if let Some(gone) = held.pipelines.remove(&pipeline) {
            // Said for a worker's manager (`announce_passes`), whose record the page's own
            // process's release does not reach: the line is how a test of the whole engine knows
            // that the constellation let go of a page that connected to the manager.
            if self.log && self.announce.load(std::sync::atomic::Ordering::Relaxed) {
                let line = format!(
                    "preck-broker: content process {}: released page {pipeline}\n",
                    self.label
                );
                let _ = std::io::stderr().lock().write_all(line.as_bytes());
            }
            // What was closed longer ago than the grace is forgotten here, and is not seen by the
            // readers either.
            let now = Instant::now();
            held.released
                .retain(|gone| now.saturating_duration_since(gone.at) <= RELEASED_GRACE);
            if held.released.len() >= MOST_RELEASED_PIPELINES {
                held.released.pop_front();
            }
            held.released.push_back(Released {
                pipeline,
                webview_id: gone.webview_id,
                is_frame: gone.is_frame,
                in_tab: gone.in_tab,
                page: gone.page,
                origins,
                at: when,
            });
            held.left_webviews.retain(|left| *left != gone.webview_id);
            keep_newest(&mut held.left_webviews, MOST_LEFT_WEBVIEWS, gone.webview_id);
            keep_newest(
                &mut held.gone,
                MOST_GONE_PIPELINES,
                (pipeline, gone.webview_id),
            );
            // What is left may all be on its way out.
            held.note_if_told_to_end();
            drop(held);
            self.note_step(pipeline, Step::Released);
        }
    }

    /// The constellation has asked the process to close `pipeline`. When every page of the
    /// process has been asked to close, the process has been told to end (check 50).
    pub fn close_pipeline(&self, pipeline: PipelineId) {
        let mut held = self.held();
        if let Some(info) = held.pipelines.get_mut(&pipeline) {
            info.closing = true;
            held.note_if_told_to_end();
        }
    }

    /// Whether the constellation has asked the process to close `pipeline` and the page is not
    /// released yet.
    pub fn is_closing_pipeline(&self, pipeline: PipelineId) -> bool {
        self.held()
            .pipelines
            .get(&pipeline)
            .is_some_and(|info| info.closing)
    }

    /// Whether the record held `pipeline` once, and the constellation closed it so long ago that
    /// the process may not name it any more. Who made its number is not asked: a frame of the same
    /// site has a number of the process's own, which stays the process's after the frame has gone.
    pub(crate) fn has_gone(&self, pipeline: PipelineId) -> bool {
        let held = self.held();
        !held.pipelines.contains_key(&pipeline) &&
            !Self::recently_released(&held).any(|(id, _)| id == pipeline) &&
            held.gone.iter().any(|(page, _)| *page == pipeline)
    }

    /// Whether a refusal of a message that names `pipeline` and `webview` is left out of the
    /// count (check 50): the page [has gone](ProcessRecord::has_gone), and it was in that web
    /// view, which is known for as long as the page is. An honest process names no other one
    /// with it, so another one counts, also if the process holds a page of it.
    pub(crate) fn has_gone_from(&self, pipeline: PipelineId, webview: WebViewId) -> bool {
        self.has_gone(pipeline) && self.held().gone.contains(&(pipeline, webview))
    }

    /// The constellation's gate passed on the registration of a service worker by `pipeline`,
    /// of `webview`.
    pub(crate) fn note_service_worker_registration(
        &self,
        pipeline: PipelineId,
        webview: WebViewId,
    ) {
        let registration = (pipeline, webview);
        let mut held = self.held();
        if !held.service_worker_registrations.contains(&registration) {
            keep_newest(
                &mut held.service_worker_registrations,
                MOST_SERVICE_WORKER_REGISTRATIONS,
                registration,
            );
        }
    }

    /// Whether what is said for `pipeline` may be from a service worker that has outlived the
    /// page: the page registered one, and has gone. It is refused as for any closed page, and is
    /// not one of the refusals that end a process (check 50).
    pub(crate) fn service_worker_outlived(&self, pipeline: PipelineId) -> bool {
        self.has_gone(pipeline) &&
            self.held()
                .service_worker_registrations
                .iter()
                .any(|(page, _)| *page == pipeline)
    }

    /// As [`service_worker_outlived`](ProcessRecord::service_worker_outlived), for a message
    /// that names the page and its web view: `webview` is the one the page registered from.
    pub(crate) fn service_worker_outlived_in(
        &self,
        pipeline: PipelineId,
        webview: WebViewId,
    ) -> bool {
        self.has_gone(pipeline) &&
            self.held()
                .service_worker_registrations
                .contains(&(pipeline, webview))
    }

    /// The same for a message that names a web view and no page: a page of `webview` registered
    /// a service worker, and every page that the process had in it has gone.
    pub(crate) fn service_worker_outlived_window(&self, webview: WebViewId) -> bool {
        let held = self.held();
        held.service_worker_registrations
            .iter()
            .any(|(_, view)| *view == webview) &&
            !Self::knows_webview(&held, webview) &&
            held.left_webviews.contains(&webview)
    }

    /// The same for a message that names a painter: that of a window in which a page registered
    /// a service worker, and the process holds no page of the painter any more.
    pub(crate) fn service_worker_outlived_painter(&self, painter: PainterId) -> bool {
        if self.holds_painter(painter) {
            return false;
        }
        let held = self.held();
        held.service_worker_registrations
            .iter()
            .any(|(_, view)| PainterId::from(*view) == painter && held.left_webviews.contains(view))
    }

    /// As [`has_gone_from`](ProcessRecord::has_gone_from), for a pipeline that painting names by
    /// WebRender's two numbers, which are compared and not converted, as in
    /// [`holds_numbered_pipeline_of`](ProcessRecord::holds_numbered_pipeline_of).
    pub(crate) fn has_gone_numbered_from(
        &self,
        namespace: u32,
        index: u32,
        webview: WebViewId,
    ) -> bool {
        let number = ((namespace as u64) << 32) + index as u64;
        let gone = self
            .held()
            .gone
            .iter()
            .map(|(page, _)| *page)
            .find(|id| u64::from(*id) == number);
        gone.is_some_and(|pipeline| self.has_gone_from(pipeline, webview))
    }

    /// Since when the process has been told to end, if it has been.
    pub(crate) fn told_to_end(&self) -> Option<Instant> {
        self.held().told_to_end
    }

    /// Why the first process has to end the process now, if it has to (check 50): it has broken
    /// the rules too often, a callback for its messages panicked (#917), or it was told to end `grace` ago or longer. The thread of the
    /// process's lifeline asks.
    pub fn why_to_end(&self, grace: Duration) -> Option<&'static str> {
        let held = self.held();
        if held.broke_the_rules {
            Some("it was refused too often")
        } else if held.callback_panicked {
            Some("a callback for its messages panicked")
        } else if held
            .told_to_end
            .is_some_and(|since| since.elapsed() >= grace)
        {
            Some("it was told to end and still runs")
        } else {
            None
        }
    }

    /// The pipelines of `held` that were closed within [`RELEASED_GRACE`] before now.
    fn recently_released(held: &Held) -> impl Iterator<Item = (PipelineId, WebViewId)> + '_ {
        Self::released_within_grace(held).map(|gone| (gone.pipeline, gone.webview_id))
    }

    fn released_within_grace(held: &Held) -> impl Iterator<Item = &Released> + '_ {
        let now = Instant::now();
        held.released
            .iter()
            .filter(move |gone| now.saturating_duration_since(gone.at) <= RELEASED_GRACE)
    }

    /// The web view of `pipeline` shows it (again): it is the web view's page, or a frame in it
    /// (check 42).
    ///
    /// A page at the top that had left speaks for the web view's title, icon and load status again
    /// from now on (check 26), as one that is loading does: it says them as soon as it is woken,
    /// and the constellation makes it the active one
    /// ([`activate_top_level`](ProcessRecord::activate_top_level)) only after that.
    pub fn enter_tab(&self, pipeline: PipelineId) {
        if let Some(info) = self.held().pipelines.get_mut(&pipeline) &&
            (info.in_tab != InTab::Yes || info.standing == Standing::Left)
        {
            info.in_tab = InTab::Yes;
            if info.standing == Standing::Left {
                info.standing = Standing::Waiting;
            }
        } else {
            // The constellation says it again at every change of the web view.
            return;
        }
        self.note_step(pipeline, Step::EnteredTab);
    }

    /// The web view of `pipeline` no longer shows it: another page took its place, or the place of
    /// a page that it is a frame of, and it stays in the session history; or it was closed, which
    /// its process need not confirm (check 42).
    pub fn leave_tab(&self, pipeline: PipelineId) {
        self.leave_tab_at(pipeline, Instant::now());
    }

    /// As [`leave_tab`](ProcessRecord::leave_tab), at a time that the caller says. A page that has
    /// left already left when it did: the constellation says it again at every change of the tab.
    pub fn leave_tab_at(&self, pipeline: PipelineId, when: Instant) {
        if let Some(info) = self.held().pipelines.get_mut(&pipeline) &&
            info.in_tab == InTab::Yes
        {
            info.in_tab = InTab::LeftAt(when);
            // Nor does it speak for the top of the web view any more (check 26).
            if info.standing != Standing::Frame {
                info.standing = Standing::Left;
            }
        } else {
            return;
        }
        self.note_step(pipeline, Step::LeftTab);
    }

    /// The constellation sends `load` to this process in a `message`: a test that keeps the trail
    /// finds it there, written out ([`crate::trail`]).
    pub fn note_sent_load(&self, message: &'static str, load: &LoadData) {
        if crate::trail::is_kept() {
            crate::trail::note_load(crate::trail::Sent {
                process: self.label.clone(),
                message,
                load: format!("{load:?}"),
            });
        }
    }

    /// Something happened to `pipeline`, a page of this process: a test that keeps the trail finds
    /// it there, with what the record says of the page at this moment ([`crate::trail`]).
    pub fn note_step(&self, pipeline: PipelineId, step: Step) {
        if !crate::trail::is_kept() {
            return;
        }
        let webview = self
            .held()
            .pipelines
            .get(&pipeline)
            .map(|info| info.webview_id);
        crate::trail::note(Told {
            process: self.label.clone(),
            pipeline,
            step,
            shown: webview.map_or(Shown::No, |webview| self.shown_page(pipeline, webview)),
            speaks_for_the_top: webview.is_some_and(|webview| self.speaks_for_the_top_of(webview)),
            is_frame: self.is_frame(pipeline),
        });
    }

    /// The constellation made `pipeline`, a page at the top of its web view, the web view's page
    /// (`active_top_level_pipeline_id`), with the epoch that it set for that change. From now on
    /// the page may set the web view's title, icon and load status, and send the updates of its
    /// accessibility tree with that epoch (check 26). Any other page of the same web view that was
    /// active is left. An iframe, and a page that the process does not hold, are not made active.
    pub fn activate_top_level(&self, pipeline: PipelineId, epoch: Epoch) {
        let mut held = self.held();
        let Some(webview) = held
            .pipelines
            .get(&pipeline)
            .filter(|info| !info.is_frame)
            .map(|info| info.webview_id)
        else {
            return;
        };
        for (id, info) in held.pipelines.iter_mut() {
            if info.webview_id == webview && matches!(info.standing, Standing::Active(_)) {
                info.standing = Standing::Left;
            }
            if *id == pipeline {
                info.standing = Standing::Active(epoch);
            }
        }
        drop(held);
        self.note_step(pipeline, Step::MadeActive);
    }

    /// The constellation made another page the web view's page: `pipeline`, which was, is left. A
    /// page that is only waiting stays waiting: the constellation closes it if it is not wanted.
    pub fn leave_top_level(&self, pipeline: PipelineId) {
        if let Some(info) = self.held().pipelines.get_mut(&pipeline) &&
            matches!(info.standing, Standing::Active(_))
        {
            info.standing = Standing::Left;
        }
    }

    /// Whether the process holds a page at the top of `webview` that is the web view's page now,
    /// or whose navigation the constellation has started and not yet made the web view's page: a
    /// page whose title, icon and load status are the web view's (check 26). An iframe is not one,
    /// nor is a page that another page took the place of (it is in the session history), nor one
    /// that the constellation closed.
    pub fn speaks_for_the_top_of(&self, webview: WebViewId) -> bool {
        Self::speaks_for_the_top(&self.held(), webview)
    }

    fn speaks_for_the_top(held: &Held, webview: WebViewId) -> bool {
        held.pipelines.values().any(|info| {
            info.webview_id == webview &&
                matches!(info.standing, Standing::Waiting | Standing::Active(_))
        })
    }

    /// `Some(true)` if the process [speaks for the top](ProcessRecord::speaks_for_the_top_of) of
    /// `webview`. `Some(false)` if it did: it holds a page there that another page took the place
    /// of, or held one that was closed within [`RELEASED_GRACE`]. Such a page's title, icon or
    /// load status may have been on its way when it lost the tab (check 26). One question, because
    /// the page can be shown again between two.
    pub(crate) fn speaks_or_spoke_for_the_top_of(&self, webview: WebViewId) -> Option<bool> {
        let held = self.held();
        if Self::speaks_for_the_top(&held, webview) {
            return Some(true);
        }
        let spoke = held
            .pipelines
            .values()
            .any(|info| info.webview_id == webview && info.standing == Standing::Left) ||
            Self::released_within_grace(&held)
                .any(|gone| !gone.is_frame && gone.webview_id == webview);
        spoke.then_some(false)
    }

    /// Whether a page at the top of `webview` may give `url` as the address of its icon (check
    /// 15, #1627): an address that it may give a history entry of its own
    /// ([`ProcessRecord::may_change_history_to`]). `Some(true)` if a page that is waiting or
    /// active may. `Some(false)` if the message is late: only a page that was left may, or a
    /// page at the top was closed within [`RELEASED_GRACE`], whose address is no longer known.
    pub(crate) fn may_give_icon_address(&self, webview: WebViewId, url: &ServoUrl) -> Option<bool> {
        // The pages first: `may_change_history_to` takes the lock itself.
        let pages: Vec<(PipelineId, bool)> = self
            .held()
            .pipelines
            .iter()
            .filter(|(_, info)| info.webview_id == webview && info.standing != Standing::Frame)
            .map(|(page, info)| (*page, info.standing != Standing::Left))
            .collect();
        let may = |at_the_top: bool| {
            pages
                .iter()
                .any(|&(page, is)| is == at_the_top && self.may_change_history_to(page, url))
        };
        if may(true) {
            return Some(true);
        }
        if may(false) {
            return Some(false);
        }
        Self::released_within_grace(&self.held())
            .any(|gone| !gone.is_frame && gone.webview_id == webview)
            .then_some(false)
    }

    /// Whether an update of an accessibility tree for `webview`, of the tree `tree_id`, with the
    /// epoch `epoch`, is one that the process's page may send: the process holds the page that is
    /// the web view's top-level page now, the tree is that page's own (a `TreeId` is made from the
    /// page's number), and the epoch is not above the one that the constellation set when it made
    /// the page active. (A lower one was sent before that change, and the window discards it; a
    /// higher one is a number that the constellation never made.)
    pub fn may_update_accessibility_tree(
        &self,
        webview: WebViewId,
        tree_id: accesskit::TreeId,
        epoch: Epoch,
    ) -> bool {
        self.held().pipelines.iter().any(|(id, info)| {
            info.webview_id == webview &&
                matches!(info.standing, Standing::Active(current) if epoch <= current) &&
                accesskit::TreeId::from(*id) == tree_id
        })
    }

    /// The process makes its own pipeline and browsing context numbers in `namespace`: the
    /// constellation gave it the namespace, and no other process has it.
    pub fn set_own_namespace(&self, namespace: PipelineNamespaceId) {
        self.held().own_namespace = Some(namespace.0);
    }

    /// The process is that of private pages (`net_traits::third_party::refuses`).
    pub fn set_private_session(&self) {
        self.held().private_session = true;
    }

    /// Whether [`Self::set_private_session`] was called.
    pub(crate) fn is_private_session(&self) -> bool {
        self.held().private_session
    }

    /// The process is the manager of the service workers of `origin`.
    pub fn serves_service_workers_of(&self, origin: &ImmutableOrigin) {
        self.held().service_workers_of = Some(origin.clone());
    }

    /// The constellation gives `namespace` to a thread of the process, which asked for one on the
    /// process's own channel. Noted before the answer is sent (check 64).
    pub fn note_namespace(&self, namespace: PipelineNamespaceId) {
        let origin = {
            let mut held = self.held();
            held.given_namespaces.insert(namespace.0);
            held.service_workers_of.clone()
        };
        if let Some(origin) = origin {
            SERVICE_WORKER_NAMESPACES.note(namespace.0, origin);
        }
    }

    /// Whether the constellation gave `namespace` to the process or to a thread of it: what runs
    /// in that namespace ends with the process. A service worker whose page the process runs is
    /// not of it, though the process may name its numbers.
    pub fn was_given_namespace(&self, namespace: PipelineNamespaceId) -> bool {
        let held = self.held();
        held.own_namespace == Some(namespace.0) || held.given_namespaces.contains(&namespace.0)
    }

    /// Whether the numbers of `namespace` are the process's to name as its own (check 64): the
    /// constellation gave the namespace to it, or to a thread of a service worker's manager that
    /// speaks through it. A service worker sends through the channel of the process whose page
    /// registered it, and its numbers are of a namespace that its manager's process asked for.
    pub fn may_name_as_its_own(&self, namespace: PipelineNamespaceId) -> bool {
        if self.was_given_namespace(namespace) {
            return true;
        }
        let has_registered = !self.held().service_worker_registrations.is_empty();
        has_registered &&
            SERVICE_WORKER_NAMESPACES
                .origin_of(namespace.0)
                .is_some_and(|origin| self.holds_site_of_origin(&origin))
    }

    /// The constellation hands the process a message that carries the port `port`. Noted before
    /// the message is sent (check 65).
    pub fn hand_port(&self, port: MessagePortId) {
        let mut held = self.held();
        held.passed_on_ports.remove(&port);
        held.handed_ports.hand(port);
    }

    /// The port `port`, which the process is handed, is entangled with `other`: it may post to
    /// `other`, also after it has passed its own end on (check 65).
    pub fn hand_other_end(&self, port: MessagePortId, other: MessagePortId) {
        self.held().handed_ports.hand_other_end(port, other);
    }

    /// How many of the ports that the process was handed and has passed on again it may still
    /// post to (check 65): at most [`MOST_PASSED_ON_PORTS`](crate::MOST_PASSED_ON_PORTS).
    pub fn passed_on_ports_kept(&self) -> usize {
        self.held().handed_ports.passed_on_count()
    }

    /// Whether the process may post to the port `port` (check 65): it is its own, or it is one
    /// that it was handed, or the other end of one, also after it passed that on (of those the
    /// last [`MOST_PASSED_ON_PORTS`](crate::MOST_PASSED_ON_PORTS)). A message that a page posts
    /// goes out in a later task, and the page may have passed the port on by then.
    pub(crate) fn may_post_to(&self, port: MessagePortId) -> bool {
        let made_here = self.may_name_as_its_own(port.namespace_id);
        let held = self.held();
        made_here ||
            !held.service_worker_registrations.is_empty() ||
            held.handed_ports.may_post_to(port)
    }

    /// Whether the process has room for the port numbers that a message of it makes or carries
    /// (#1600, [`MOST_PORT_NUMBERS_OF_A_PROCESS`](crate::MOST_PORT_NUMBERS_OF_A_PROCESS)). Only
    /// its own that are not counted yet take room: a message that gives back or sends on what is
    /// counted passes also when there is none.
    pub(crate) fn has_room_for_ports(&self, ports: &HashSet<MessagePortId>) -> bool {
        let own: Vec<&MessagePortId> = ports
            .iter()
            .filter(|port| self.may_name_as_its_own(port.namespace_id))
            .collect();
        let held = self.held();
        let new = own
            .into_iter()
            .filter(|port| !held.port_numbers.contains(*port))
            .count();
        // Those that await their drop are bounded too: the constellation still has them.
        new == 0 ||
            (held.port_numbers.len() + new <= MOST_PORT_NUMBERS_OF_A_PROCESS &&
                held.awaiting_drop.len() < MOST_PORT_NUMBERS_OF_A_PROCESS)
    }

    /// Whether the process has never made the port `port`, or a later one of its namespace
    /// (check 65). A thread counts its numbers up and tells of each port as soon as it has made
    /// it, so the highest is all that has to be kept.
    pub(crate) fn is_new_port(&self, port: MessagePortId) -> bool {
        self.held()
            .last_ports
            .get(&port.namespace_id)
            .is_none_or(|last| *last < port)
    }

    /// The process has made the port `port`, of its own numbers.
    pub(crate) fn note_port_made(&self, port: MessagePortId) {
        let mut held = self.held();
        held.last_ports.insert(port.namespace_id, port);
        held.port_numbers.insert(port);
    }

    /// The process has disentangled the port `port`: its number takes no room any more, and
    /// if it was handed the port, it keeps it only among the last ones that it disentangled.
    pub(crate) fn note_port_disentangled(&self, port: MessagePortId) {
        let mut held = self.held();
        if held.port_numbers.remove(&port) {
            held.awaiting_drop.insert(port);
        }
        held.handed_ports.disentangle(port);
    }

    /// The constellation has dropped the port `port`, which is of this process's numbers,
    /// whichever process closed it: it takes no room any more (#1600). Nor is it still noted
    /// as passed on, so that list is bounded with the numbers.
    ///
    /// The drop comes later than the gate, which may have noted more about the port since. It
    /// takes back only what was noted before the message that caused it: nothing if the process
    /// disentangled the port itself, as the gate has freed the number then. Else the process had
    /// passed the port on, and cannot make it again.
    pub fn port_dropped(&self, port: MessagePortId) {
        let mut held = self.held();
        if held.awaiting_drop.remove(&port) {
            return;
        }
        held.passed_on_ports.remove(&port);
        if held.port_numbers.remove(&port) && crate::trail::is_kept() {
            crate::trail::note_port_freed(&self.label, held.port_numbers.len());
        }
    }

    /// The process sends a message that carries the port `port`: the port is the receiver's from
    /// now on, and the process's again only if the constellation hands it back (check 65).
    pub(crate) fn pass_port_on(&self, port: MessagePortId) {
        let made_here = self.may_name_as_its_own(port.namespace_id);
        let mut held = self.held();
        held.handed_ports.pass_on(port);
        if made_here {
            held.passed_on_ports.insert(port);
            held.port_numbers.insert(port);
        }
    }

    /// Whether the process may send the port `port` on, ask to take it, or pass it on in a
    /// message (check 65): it made the port, or the constellation handed it the port, and it has
    /// not passed it on since. A process that registered a service worker may name any: what a
    /// service worker transfers to a page does not pass the constellation, and it is not
    /// registered while service workers are off (check 62).
    pub(crate) fn holds_port(&self, port: MessagePortId) -> bool {
        let made_here = self.may_name_as_its_own(port.namespace_id);
        let held = self.held();
        !held.service_worker_registrations.is_empty() ||
            held.handed_ports.holds(port) ||
            (made_here && !held.passed_on_ports.contains(&port))
    }

    /// Whether the process made a number for `pipeline` itself (an iframe of a page that it
    /// holds, which the constellation has perhaps not heard of yet).
    fn made_by_process(held: &Held, pipeline: PipelineId) -> bool {
        Self::made_number(held, pipeline.namespace_id.0, pipeline.into())
    }

    /// As `made_by_process`, for a pipeline that painting names by WebRender's two numbers:
    /// `number` is both of them in one, as `u64::from` makes it of a `PipelineId`.
    ///
    /// A number that is not above `given_away_up_to` is not the process's to speak for. No honest
    /// page needs one: a process counts its numbers up and tells of each as soon as it has made
    /// it, so a new one is above all that were given away before it, and a page that the
    /// constellation put into this process is looked for in `pipelines` first.
    fn made_number(held: &Held, namespace: u32, number: u64) -> bool {
        held.own_namespace == Some(namespace) &&
            held.given_away_up_to
                .is_none_or(|highest| number > u64::from(highest)) &&
            !held.given_away.iter().any(|id| u64::from(*id) == number)
    }

    /// The constellation put `pipeline` into **another** process. If it is a number that this
    /// process made (an iframe of another site, whose page the constellation puts where its site
    /// is), the number is no longer this process's to speak for: the page is another process's.
    /// A number that the constellation gave this process (it is in `pipelines`) is not affected.
    pub fn give_away_pipeline(&self, pipeline: PipelineId) {
        let mut held = self.held();
        if held.pipelines.contains_key(&pipeline) || !Self::made_by_process(&held, pipeline) {
            return;
        }
        held.blank_pages.remove(&pipeline);
        if held.given_away.len() >= MOST_GIVEN_AWAY_PIPELINES {
            let oldest = held.given_away.pop_front();
            held.given_away_up_to = held.given_away_up_to.max(oldest);
        }
        held.given_away.push_back(pipeline);
    }

    /// Whether the constellation has put `pipeline` into this process and not closed it: it is
    /// a page of the process, as the constellation sees it. (A released one and a number that the
    /// process made and that nobody has been given are not.)
    pub fn holds_live_pipeline(&self, pipeline: PipelineId) -> bool {
        self.held().pipelines.contains_key(&pipeline)
    }

    /// Whether the process has made `pipeline` itself and the constellation has not put it into
    /// any process yet, or has put it into this one: it names no other process's page.
    pub fn made_and_not_given_away(&self, pipeline: PipelineId) -> bool {
        Self::made_by_process(&self.held(), pipeline)
    }

    /// Whether the process made the number `pipeline` itself: it is in the process's own
    /// namespace. A page of an iframe that the process makes has one.
    pub fn made_pipeline(&self, pipeline: PipelineId) -> bool {
        Self::made_by_process(&self.held(), pipeline)
    }

    /// Whether the process has never used the number `page`, one of its own, for the page of a
    /// frame, however long ago (check 14). A process counts its numbers up, and tells of each page
    /// as soon as it has made the number. So a new one is higher than all before it, and the
    /// highest is all that has to be kept.
    pub fn is_new_frame_page(&self, page: PipelineId) -> bool {
        self.held().last_frame_page < Some(page)
    }

    /// As [`is_new_frame_page`](ProcessRecord::is_new_frame_page), for the number of a new frame.
    pub fn is_new_frame(&self, frame: BrowsingContextId) -> bool {
        self.held().last_frame < Some(frame)
    }

    /// The process made the page `page` in a frame, and the frame too if `new_frame` names it:
    /// these numbers are used now.
    pub fn note_frame_page(&self, page: PipelineId, new_frame: Option<BrowsingContextId>) {
        let mut held = self.held();
        held.last_frame_page = Some(page);
        if new_frame.is_some() {
            held.last_frame = new_frame;
        }
    }

    /// Whether a number of a counter (a cookie store, a history state) is in a namespace that the
    /// process may make numbers in (check 20 and 21): its own, which no other process has. A
    /// record that has no namespace (a worker's manager, whose threads take namespaces of their
    /// own from the constellation) says yes to every one: the numbers of its threads are not
    /// known to it (follow-up F27 of `docs/design/process-broker.md`).
    pub fn may_make_numbers_in(&self, namespace: PipelineNamespaceId) -> bool {
        match self.held().own_namespace {
            Some(own) => own == namespace.0,
            None => true,
        }
    }

    /// The constellation made `dest` for a window that a page of `src` opened, and put the first
    /// page of it, `first`, into this process: the page may ask for the session storage of `src`
    /// to be copied into `dest`, once, and only while `first` is still a page of the process and
    /// still the page that `dest` shows (check 22). The permission ends when the process loses
    /// `first` ([`release_pipeline`](ProcessRecord::release_pipeline)) and when `dest` shows any
    /// other page
    /// ([`end_session_storage_copy_into`](ProcessRecord::end_session_storage_copy_into)).
    pub fn allow_session_storage_copy(&self, src: WebViewId, dest: WebViewId, first: PipelineId) {
        let mut held = self.held();
        if held
            .session_copies
            .iter()
            .any(|(from, to, _)| (*from, *to) == (src, dest))
        {
            return;
        }
        if held.session_copies.len() >= MOST_SESSION_COPIES {
            held.session_copies.pop_front();
        }
        held.session_copies.push_back((src, dest, first));
    }

    /// Whether the copy of the session storage of `src` into `dest` is one that the constellation
    /// allowed, that has not been made, and whose window still shows its first page in this
    /// process.
    pub fn may_copy_session_storage(&self, src: WebViewId, dest: WebViewId) -> bool {
        let held = self.held();
        held.session_copies.iter().any(|(from, to, first)| {
            (*from, *to) == (src, dest) && held.pipelines.contains_key(first)
        })
    }

    /// The copy is made: the permission is used up. Says whether there was one that could be.
    pub fn use_up_session_storage_copy(&self, src: WebViewId, dest: WebViewId) -> bool {
        let mut held = self.held();
        let position = held.session_copies.iter().position(|(from, to, first)| {
            (*from, *to) == (src, dest) && held.pipelines.contains_key(first)
        });
        match position {
            Some(index) => {
                held.session_copies.remove(index);
                true
            },
            None => false,
        }
    }

    /// The window `dest` shows another page than its first one: no copy of session storage may
    /// be made into it any more, however the first page is kept (a navigation that the process
    /// asks to be a push leaves the first page in the session history, and held).
    pub fn end_session_storage_copy_into(&self, dest: WebViewId) {
        self.held().session_copies.retain(|(_, to, _)| *to != dest);
    }

    /// Whether the process made the number `context` itself: the process makes one for each
    /// iframe of its pages.
    pub fn made_browsing_context(&self, context: BrowsingContextId) -> bool {
        self.held().own_namespace == Some(context.namespace_id.0)
    }

    fn knows_webview(held: &Held, webview: WebViewId) -> bool {
        held.pipelines
            .values()
            .any(|info| info.webview_id == webview) ||
            Self::recently_released(held).any(|(_, view)| view == webview)
    }

    /// Whether `pipeline`, of `webview`, is one that the constellation put into this process (and
    /// has not closed for long), or one that the process made for an iframe of its own: the pair
    /// that a message of the process names as its source.
    pub fn holds_pipeline_of(&self, pipeline: PipelineId, webview: WebViewId) -> bool {
        let held = self.held();
        match held.pipelines.get(&pipeline) {
            Some(info) => info.webview_id == webview,
            None => {
                Self::recently_released(&held).any(|(id, view)| id == pipeline && view == webview) ||
                    (Self::made_by_process(&held, pipeline) &&
                        Self::knows_webview(&held, webview))
            },
        }
    }

    /// As [`holds_pipeline_of`](ProcessRecord::holds_pipeline_of), for a pipeline that painting
    /// names by WebRender's two numbers. A process may write any number, so this compares and
    /// does not convert (the conversion panics for an index of 0).
    pub fn holds_numbered_pipeline_of(
        &self,
        namespace: u32,
        index: u32,
        webview: WebViewId,
    ) -> bool {
        let number = ((namespace as u64) << 32) + index as u64;
        let held = self.held();
        held.pipelines
            .iter()
            .any(|(id, info)| u64::from(*id) == number && info.webview_id == webview) ||
            Self::recently_released(&held)
                .any(|(id, view)| u64::from(id) == number && view == webview) ||
            (Self::made_number(&held, namespace, number) && Self::knows_webview(&held, webview))
    }

    /// The constellation makes the page `page` in a frame of `parent`, a page of this process, in
    /// the same web view: a display list of `parent` may embed it for as long as `parent` is held
    /// (check 18). `page` may be put into another process. This must happen before any record
    /// hears that `page` is put into a process, or a list that embeds it could be refused in
    /// between.
    pub fn hold_frame(&self, parent: PipelineId, page: PipelineId) {
        self.held().frames.hold(parent.into(), page.into());
        self.frames_changed.notify_all();
    }

    /// The constellation makes a page with the number `page`, here or in another process. If an
    /// earlier page with that number was in a frame of a page of this process, that page may not
    /// embed the new one.
    pub fn forget_frame(&self, page: PipelineId) {
        self.held().frames.forget(page.into());
    }

    /// Whether the constellation made `page` in a frame of `parent`, a page of this process.
    pub fn holds_frame(&self, parent: PipelineId, page: PipelineId) -> bool {
        self.held().frames.parent_of.get(&page.into()) == Some(&parent.into())
    }

    /// Whether a display list for `page` may embed the pages `embedded` (check 18): each must be
    /// one that the constellation made in a frame of `page`. Pages are named by WebRender's two
    /// numbers, as in
    /// [`holds_numbered_pipeline_of`](ProcessRecord::holds_numbered_pipeline_of).
    ///
    /// The process makes the number of a new frame's page itself, and tells the constellation of
    /// it on another channel, so a list can be here first. This waits for the constellation to
    /// hear of such a number, for at most `patience`.
    ///
    /// The constellation waits for the record's lock, and a page may have had any number of
    /// frames. So this does not go through the whole list each time it wakes: it goes on at the
    /// number that it waited for, and through the whole list once more at the end.
    pub(crate) fn may_embed(
        &self,
        page: (u32, u32),
        embedded: &[(u32, u32)],
        patience: Duration,
    ) -> Embedding {
        let deadline = Instant::now() + patience;
        let mut held = self.held();
        let mut place = 0;
        loop {
            let began_at = place;
            let in_the_end = match Self::embedding(&held, page, embedded, &mut place) {
                // The numbers before that place were looked at before the lock was let go, and
                // one of them may have been used again since. That is not waited for.
                Ok(Embedding::Allowed) if began_at > 0 => {
                    return Self::embedding(&held, page, embedded, &mut 0)
                        .unwrap_or_else(|in_the_end| in_the_end);
                },
                Ok(known) => return known,
                Err(in_the_end) => in_the_end,
            };
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return in_the_end;
            };
            held = self
                .frames_changed
                .wait_timeout(held, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// [`may_embed`](ProcessRecord::may_embed) as things stand. `Err` if the constellation may
    /// still hear of a page, with the answer if it does not. Looks at `embedded` from `place` on,
    /// and leaves `place` at the first page that is not known to be allowed.
    fn embedding(
        held: &Held,
        page: (u32, u32),
        embedded: &[(u32, u32)],
        place: &mut usize,
    ) -> Result<Embedding, Embedding> {
        let number = |(namespace, index): (u32, u32)| ((namespace as u64) << 32) + index as u64;
        let is_made_and_unknown = |named: (u32, u32)| {
            let is = |id: &PipelineId| u64::from(*id) == number(named);
            Self::made_number(held, named.0, number(named)) &&
                !held.pipelines.keys().any(is) &&
                !held.released.iter().any(|gone| is(&gone.pipeline))
        };
        if held.closed {
            return Ok(Embedding::Late);
        }
        let Some((_, info)) = held
            .pipelines
            .iter()
            .find(|(id, _)| u64::from(**id) == number(page))
        else {
            return if is_made_and_unknown(page) {
                Err(Embedding::Late)
            } else {
                Ok(Embedding::Late)
            };
        };
        while let Some(named) = embedded.get(*place) {
            match held.frames.parent_of.get(&number(*named)) {
                Some(parent) if *parent == number(page) => *place += 1,
                // The rest is not looked at before this one is known. The search for a number
                // that is in no frame is slow, the constellation waits for this lock, and the
                // process says how many numbers there are.
                None if is_made_and_unknown(*named) => {
                    // The constellation makes no frame in a page that it is closing.
                    return Err(if info.in_tab == InTab::Yes {
                        Embedding::Refused(named.0, named.1)
                    } else {
                        Embedding::Late
                    });
                },
                _ => return Ok(Embedding::Refused(named.0, named.1)),
            }
        }
        Ok(Embedding::Allowed)
    }

    /// A page that the constellation put into the process, in `webview`, if there is one: the
    /// page that a message is judged as sent by when the constellation does not know its sender
    /// yet, see `constellation::rule_named`.
    pub fn a_pipeline_of(&self, webview: WebViewId) -> Option<PipelineId> {
        let held = self.held();
        held.pipelines
            .iter()
            .filter(|(_, info)| info.webview_id == webview)
            .map(|(id, _)| *id)
            .min()
    }

    /// One page that the constellation put into the process and has not closed, for each web view
    /// that the process holds a page of: the pages that a message of the process may be judged as
    /// sent by when the number that it speaks for is one that the constellation does not know yet
    /// and the web view that it names is none of the process's.
    pub fn a_pipeline_of_each_webview(&self) -> Vec<PipelineId> {
        let held = self.held();
        let mut each: HashMap<WebViewId, PipelineId> = HashMap::new();
        for (id, info) in &held.pipelines {
            each.entry(info.webview_id)
                .and_modify(|best| *best = (*best).min(*id))
                .or_insert(*id);
        }
        let mut pages: Vec<PipelineId> = each.into_values().collect();
        pages.sort();
        pages
    }

    /// Whether the process may name `pipeline` as the page of a request (check 19): a page that
    /// it was given, however long ago it went, or a number that it made. A record that has no
    /// namespace (a worker's manager) says yes to every one.
    pub(crate) fn may_ask_for(&self, pipeline: PipelineId) -> bool {
        self.was_given_pipeline(pipeline) || {
            let held = self.held();
            held.own_namespace.is_none() || Self::made_by_process(&held, pipeline)
        }
    }

    /// Whether the constellation has put `pipeline` into the process, at any time (of the last
    /// [`MOST_GONE_PIPELINES`] that have gone).
    pub(crate) fn was_given_pipeline(&self, pipeline: PipelineId) -> bool {
        let held = self.held();
        held.pipelines.contains_key(&pipeline) ||
            held.gone.iter().any(|(page, _)| *page == pipeline)
    }

    /// The page that the `keepalive` requests count for which name no page that the process was
    /// given, or one that went longer ago than [`RELEASED_GRACE`].
    pub fn page_of_unknown_numbers(&self) -> PipelineId {
        self.page_of_unknown_numbers
    }

    /// Whether `pipeline` is one that the process holds, or made, whatever its web view.
    pub fn holds_pipeline(&self, pipeline: PipelineId) -> bool {
        let held = self.held();
        held.pipelines.contains_key(&pipeline) ||
            Self::recently_released(&held).any(|(id, _)| id == pipeline) ||
            Self::made_by_process(&held, pipeline)
    }

    /// The embedder's gate has waited `waited` for the window, and reads on (#719).
    pub fn note_window_wait(&self, waited: Duration) {
        if waited >= LONG_WINDOW_WAIT {
            self.held().kept_waiting_until = Some(Instant::now());
        }
    }

    /// Whether a message for `webview` may be late only because its gate waited for the window:
    /// the process held a page of it, and a long wait ended [`RELEASED_GRACE`] ago or less
    /// (#719). Its refusal is then not counted; the message is still not passed on.
    pub(crate) fn late_for_the_window(&self, webview: WebViewId) -> bool {
        let waited_lately = self
            .held()
            .kept_waiting_until
            .is_some_and(|until| until.elapsed() <= RELEASED_GRACE);
        waited_lately && self.has_held_webview(webview)
    }

    /// The refusals that count towards ending the process, of the last ones kept (check 50).
    pub fn counted_refusals(&self) -> usize {
        self.held().recent_refusals.len()
    }

    /// Whether the process holds a page of `webview`.
    pub fn holds_webview(&self, webview: WebViewId) -> bool {
        Self::knows_webview(&self.held(), webview)
    }

    /// Whether the process holds a page of `webview`, or held one at any time (of the last
    /// [`MOST_LEFT_WEBVIEWS`] that its pages left). It is not a right to speak for `webview`: see
    /// [`webview_for_a_request`](ProcessRecord::webview_for_a_request).
    pub fn has_held_webview(&self, webview: WebViewId) -> bool {
        let held = self.held();
        Self::knows_webview(&held, webview) || held.left_webviews.contains(&webview)
    }

    /// The web view that a request of the process is for, when the process says `named` (check
    /// 42): `named` itself while it shows a page of the process, or a frame, and for
    /// [`RELEASED_GRACE`] after that. A page in the session history does not keep its web view,
    /// which may show another site.
    ///
    /// A shared worker names the tab of the page that made it for as long as it runs, also when
    /// that page is gone and another page keeps the worker. Its request is then for a tab whose
    /// own page is one of the process now (the page with the lowest number, so that it is the same
    /// each time), or for none. A tab that shows only a frame of the process is not taken: its page
    /// may be another site's, and did not ask.
    pub fn webview_for_a_request(&self, named: WebViewId) -> Option<WebViewId> {
        let held = self.held();
        if Self::has_a_page_in_the_tab(&held, named) {
            return Some(named);
        }
        held.pipelines
            .iter()
            .filter(|(_, info)| !info.is_frame && info.in_tab == InTab::Yes)
            .min_by_key(|(id, _)| **id)
            .map(|(_, info)| info.webview_id)
    }

    /// Whether `webview` shows a page or a frame of the process, or did [`RELEASED_GRACE`] ago or
    /// less (check 42).
    fn has_a_page_in_the_tab(held: &Held, webview: WebViewId) -> bool {
        let now = Instant::now();
        held.pipelines
            .values()
            .any(|info| info.webview_id == webview && info.in_tab.gives_its_webview(now)) ||
            Self::released_within_grace(held)
                .any(|gone| gone.webview_id == webview && gone.in_tab.gives_its_webview(now))
    }

    /// Of the pages of `held` that `is_asked` picks (by their web view, and whether they are
    /// frames), the one that its web view shows the most. A page that was closed is shown lately at
    /// best.
    fn most_shown(held: &Held, is_asked: impl Fn(WebViewId, bool) -> bool) -> Shown {
        let now = Instant::now();
        let there = held
            .pipelines
            .values()
            .filter(|info| is_asked(info.webview_id, info.is_frame))
            .map(|info| info.in_tab.shown(now));
        let closed = Self::released_within_grace(held)
            .filter(|gone| is_asked(gone.webview_id, gone.is_frame))
            .map(|gone| gone.in_tab.shown(now).min(Shown::Lately));
        there.chain(closed).max().unwrap_or(Shown::No)
    }

    /// Whether `webview` shows a page or a frame of the process.
    pub fn shown_in(&self, webview: WebViewId) -> Shown {
        Self::most_shown(&self.held(), |view, _| view == webview)
    }

    /// Whether the page at the top of `webview` is the process's. A frame does not count.
    pub fn shown_at_the_top_of(&self, webview: WebViewId) -> Shown {
        Self::most_shown(&self.held(), |view, is_frame| view == webview && !is_frame)
    }

    /// Whether a web view of the window of `painter` shows a page or a frame of the process.
    pub fn shown_in_painter(&self, painter: PainterId) -> Shown {
        Self::most_shown(&self.held(), |view, _| PainterId::from(view) == painter)
    }

    /// Whether `webview` shows `pipeline` itself. A number that the process made and the
    /// constellation does not know yet is a frame of some page of the process there, so it is shown
    /// as much as the most shown one.
    pub fn shown_page(&self, pipeline: PipelineId, webview: WebViewId) -> Shown {
        let held = self.held();
        Self::shown_page_that(
            &held,
            |id| id == pipeline,
            Self::made_by_process(&held, pipeline),
            webview,
        )
    }

    /// As [`shown_page`](ProcessRecord::shown_page), for a pipeline that painting names by
    /// WebRender's two numbers (see
    /// [`holds_numbered_pipeline_of`](ProcessRecord::holds_numbered_pipeline_of)).
    pub fn shown_numbered_page(&self, namespace: u32, index: u32, webview: WebViewId) -> Shown {
        let number = ((namespace as u64) << 32) + index as u64;
        let held = self.held();
        let made = Self::made_number(&held, namespace, number);
        Self::shown_page_that(&held, |id| u64::from(id) == number, made, webview)
    }

    fn shown_page_that(
        held: &Held,
        is_it: impl Fn(PipelineId) -> bool,
        made_by_process: bool,
        webview: WebViewId,
    ) -> Shown {
        let now = Instant::now();
        if let Some((_, info)) = held.pipelines.iter().find(|(id, _)| is_it(**id)) {
            return if info.webview_id == webview {
                info.in_tab.shown(now)
            } else {
                Shown::No
            };
        }
        if let Some(gone) = Self::released_within_grace(held)
            .find(|gone| is_it(gone.pipeline) && gone.webview_id == webview)
        {
            return gone.in_tab.shown(now).min(Shown::Lately);
        }
        if made_by_process {
            return Self::most_shown(held, |view, _| view == webview);
        }
        Shown::No
    }

    /// The web view that a navigation of `page` is for, when it names `named`, the web view of
    /// `page` (check 42): that one while it shows `page` itself, or none. Another page of the
    /// process in that web view does not count, and a navigation is never moved to another web
    /// view: the question for a password would come up there. A number that the process made and
    /// the constellation does not know yet is a frame of some page in that web view, so one of the
    /// process's pages must be there.
    ///
    /// There is no [`RELEASED_GRACE`] here, as there is for other requests: the web view may show
    /// another site a moment after the page left. No honest navigation needs it, because it is for
    /// the page that is being loaded, which belongs to its web view from the start.
    pub fn webview_for_a_navigation(
        &self,
        page: PipelineId,
        named: WebViewId,
    ) -> Option<WebViewId> {
        let held = self.held();
        let is_there = if let Some(info) = held.pipelines.get(&page) {
            info.in_tab == InTab::Yes
        } else if Self::released_within_grace(&held).any(|gone| gone.pipeline == page) {
            false
        } else {
            held.pipelines
                .values()
                .any(|info| info.webview_id == named && info.in_tab == InTab::Yes)
        };
        is_there.then_some(named)
    }

    /// Whether `pipeline` is a frame, as the constellation made it, also for a page that was closed
    /// within [`RELEASED_GRACE`]. A number that the process made and the constellation does not
    /// know yet is a frame's. `None` for any other.
    pub fn was_made_as_frame(&self, pipeline: PipelineId) -> Option<bool> {
        let held = self.held();
        if let Some(info) = held.pipelines.get(&pipeline) {
            return Some(info.is_frame);
        }
        let closed = Self::released_within_grace(&held).find(|gone| gone.pipeline == pipeline);
        match closed {
            Some(gone) => Some(gone.is_frame),
            None => Self::made_by_process(&held, pipeline).then_some(true),
        }
    }

    /// Whether the process holds a page of a window whose painter is `painter` (the web views of
    /// a window share one).
    pub fn holds_painter(&self, painter: PainterId) -> bool {
        let held = self.held();
        held.pipelines
            .values()
            .any(|info| PainterId::from(info.webview_id) == painter) ||
            Self::recently_released(&held).any(|(_, view)| PainterId::from(view) == painter)
    }

    /// The network's answer to a navigation of the process for `pipeline` names `url`. It is the
    /// only word that the constellation takes for the address of a page that was redirected
    /// (`SetFinalUrl`, F10): what the process says is not believed.
    ///
    /// The page number in a navigation is the process's to write, so this is called only for a
    /// navigation that check 8 passed on, which is one that the constellation named an address
    /// for **for that page**, once (`ProcessRecord::name_page`), or a redirect that an answer to
    /// that page's navigation led to: the process cannot have an answer noted for a page that
    /// it was not given, or twice. Only `http` and `https` addresses are noted; a page that was
    /// not fetched is its named address.
    pub fn hold_answer_for_pipeline(&self, pipeline: PipelineId, url: &ServoUrl) {
        if !matches!(url.scheme(), "http" | "https") {
            return;
        }
        let key = navigation_key(url);
        let mut held = self.held();
        if let Some(info) = held.pipelines.get_mut(&pipeline) &&
            !info.answered_urls.contains(&key)
        {
            // A chain of redirects is at most 20 long and a page is answered once; a process that
            // makes the network answer a pipeline again and again forgets its own older answers.
            let full = info.answered_urls.len() >= MOST_ANSWERED_PER_PIPELINE;
            if full {
                info.answered_urls.remove(0);
            }
            info.answered_urls.push(key);
            held.forgot_a_name |= full;
        }
    }

    /// Whether `url` may be said to be the final address of `pipeline`'s page: the address that
    /// the constellation put the page at, or one that the network's answer to its navigation
    /// named. (A page that was not fetched, an `about:blank` one or a `data:` one, is its named
    /// address.)
    pub fn may_be_final_url_of(&self, pipeline: PipelineId, url: &ServoUrl) -> bool {
        let key = navigation_key(url);
        self.held()
            .pipelines
            .get(&pipeline)
            .is_some_and(|info| info.named_url == key || info.answered_urls.contains(&key))
    }

    /// The addresses that `pipeline`'s page has been at, as the first process knows them: where
    /// the constellation put it, the ones that the network's answers to its navigation named, and
    /// the ones of its own history entries that were passed on.
    fn addresses_of(info: &HeldPipeline) -> impl Iterator<Item = &String> {
        std::iter::once(&info.named_url)
            .chain(info.answered_urls.iter())
            .chain(info.pushed_urls.iter())
    }

    /// The sandboxing flags that the constellation made `pipeline`'s page with. None for a page
    /// that it has not put into the process, or has closed.
    pub fn sandboxing_of(&self, pipeline: PipelineId) -> SandboxingFlagSet {
        self.held()
            .pipelines
            .get(&pipeline)
            .map_or(SandboxingFlagSet::empty(), |info| info.sandboxing)
    }

    /// `page` is made with `load` and `sandboxing`, in a frame of `maker` or as a window that
    /// `maker` opened. If it begins blank, `maker`'s `document.open()` gives it `maker`'s address,
    /// and no message says so: the record notes who made it (check 15, #1410). Not for a page
    /// whose origin is sandboxed (nobody is same-origin with it, so nobody can open it), and not
    /// for a `maker` that the record knows nothing of (it has no address to lend). At most
    /// [`MOST_BLANK_PAGES`] are noted, the oldest making room.
    pub fn note_blank_page(
        &self,
        page: PipelineId,
        maker: PipelineId,
        load: &LoadData,
        sandboxing: SandboxingFlagSet,
    ) {
        let mut held = self.held();
        held.blank_pages.remove(&page);
        let blank = load.url.scheme() == "about" && matches!(load.url.path(), "blank" | "srcdoc");
        if !blank || sandboxing.contains(SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG)
        {
            return;
        }
        let LoadOrigin::Script(origin) = &load.load_origin else {
            return;
        };
        if !held.pipelines.contains_key(&maker) && !held.blank_pages.contains_key(&maker) {
            return;
        }
        if held.blank_pages.len() >= MOST_BLANK_PAGES &&
            let Some(oldest) = held
                .blank_pages
                .iter()
                .min_by_key(|(_, blank)| blank.noted)
                .map(|(page, _)| *page)
        {
            held.blank_pages.remove(&oldest);
        }
        held.blank_pages_noted += 1;
        let noted = held.blank_pages_noted;
        held.blank_pages.insert(
            page,
            BlankPage {
                maker,
                origin: origin.immutable().clone(),
                address: navigation_key(&load.url),
                pushed_urls: Vec::new(),
                noted,
            },
        );
    }

    /// The addresses of `pipeline`'s page itself. A blank page that the process has just made
    /// has them before the constellation has put it into the process: its script runs on.
    fn own_addresses(held: &Held, pipeline: PipelineId) -> impl Iterator<Item = &String> {
        let info = held.pipelines.get(&pipeline);
        let blank = match info {
            Some(_) => None,
            None => held.blank_pages.get(&pipeline),
        };
        info.into_iter().flat_map(Self::addresses_of).chain(
            blank
                .into_iter()
                .flat_map(|blank| std::iter::once(&blank.address).chain(&blank.pushed_urls)),
        )
    }

    /// The addresses that `document.open()` may have given `pipeline`'s page, if it is a blank
    /// page of the origin of `url`: those of the pages above it, up to the first blank one of
    /// another origin. What is above it, and at which addresses, is the first process's own
    /// record. The caller takes only addresses of that origin.
    fn lent_addresses<'a>(
        held: &'a Held,
        pipeline: PipelineId,
        url: &ServoUrl,
    ) -> impl Iterator<Item = &'a String> {
        let origin = url.origin();
        std::iter::successors(held.blank_pages.get(&pipeline), move |blank| {
            held.blank_pages.get(&blank.maker)
        })
        .take(MOST_BLANK_PAGES_ABOVE)
        .take_while(move |blank| blank.origin == origin)
        .flat_map(move |blank| Self::own_addresses(held, blank.maker))
    }

    /// Whether `pipeline`'s page may change its history entry to `url` (`PushHistoryState`,
    /// `ReplaceHistoryState`): the HTML standard allows only an address that is same-origin with
    /// the document's (for a `file:` page, any `file:` address of the same host), or the
    /// document's own address but for its fragment (`about:blank#x`, a `data:` address: they have
    /// no origin to compare, and the standard lets only the fragment change). The origin is
    /// that of an address that the page was at, not of a site that the process holds: a process
    /// that holds the bank's site, by a redirect, must not have its other page say it is at the
    /// bank's address.
    pub fn may_change_history_to(&self, pipeline: PipelineId, url: &ServoUrl) -> bool {
        let held = self.held();
        let key = navigation_key(url);
        // The page's own addresses first: most messages need no others. The lent ones are not
        // parsed, as there may be thousands: an address begins with its origin as `ServoUrl`
        // writes it (one with a user name does not, and is lent only as it is).
        Self::own_addresses(&held, pipeline)
            .any(|known| *known == key || same_origin_for_history(known, url)) ||
            {
                let origin = format!("{}/", url.origin().ascii_serialization());
                Self::lent_addresses(&held, pipeline, url).any(|known| {
                    *known == key ||
                        known
                            .strip_prefix("blob:")
                            .unwrap_or(known)
                            .starts_with(&origin)
                })
            }
    }

    /// Whether `pipeline`'s page may navigate to the fragment of `url` (`NavigatedToFragment`):
    /// `url` is an address that the page was at, but for its fragment.
    pub fn may_navigate_to_fragment_of(&self, pipeline: PipelineId, url: &ServoUrl) -> bool {
        let key = navigation_key(url);
        let held = self.held();
        Self::own_addresses(&held, pipeline)
            .chain(Self::lent_addresses(&held, pipeline, url))
            .any(|known| *known == key)
    }

    /// A history message of `pipeline`'s page for `url` was passed on: the page is at `url` from
    /// now on, so a navigation to a fragment of it is one of the page's own.
    pub fn note_history_address(&self, pipeline: PipelineId, url: &ServoUrl) {
        let key = navigation_key(url);
        let mut held = self.held();
        let held = &mut *held;
        let pushed = if let Some(info) = held.pipelines.get_mut(&pipeline) {
            if Self::addresses_of(info).any(|known| *known == key) {
                return;
            }
            &mut info.pushed_urls
        } else if let Some(blank) = held.blank_pages.get_mut(&pipeline) {
            if blank.pushed_urls.contains(&key) {
                return;
            }
            &mut blank.pushed_urls
        } else {
            return;
        };
        if pushed.len() >= MOST_PUSHED_PER_PIPELINE {
            pushed.remove(0);
        }
        pushed.push(key);
    }

    /// Whether the constellation named `url` for `pipeline`, and the process has not fetched it
    /// yet.
    pub fn is_named(&self, pipeline: PipelineId, url: &ServoUrl) -> bool {
        let address = navigation_key(url);
        self.held()
            .named
            .iter()
            .any(|name| name.pipeline == pipeline && name.address == address)
    }

    /// The process fetches `url` as the navigation of `pipeline`: the name is used up. Says
    /// whether there was one.
    pub fn use_up_name(&self, pipeline: PipelineId, url: &ServoUrl) -> bool {
        let address = navigation_key(url);
        take_first(&mut self.held().named, |name| {
            name.pipeline == pipeline && name.address == address
        })
    }

    /// Whether the network has answered a navigation of `pipeline` at `response` with a redirect
    /// to `to`, and the process has not followed it yet.
    pub fn is_answered_with(
        &self,
        pipeline: PipelineId,
        response: &ServoUrl,
        to: &ServoUrl,
    ) -> bool {
        let (from, to) = (navigation_key(response), navigation_key(to));
        self.held()
            .answers
            .iter()
            .any(|answer| answer.pipeline == pipeline && answer.from == from && answer.to == to)
    }

    /// The process follows the redirect from `response` to `to` for `pipeline`: the answer is
    /// used up. Says whether there was one.
    pub fn use_up_answer(&self, pipeline: PipelineId, response: &ServoUrl, to: &ServoUrl) -> bool {
        let (from, to) = (navigation_key(response), navigation_key(to));
        take_first(&mut self.held().answers, |answer| {
            answer.pipeline == pipeline && answer.from == from && answer.to == to
        })
    }

    /// The first process starts a worker's manager process for `origin`: the process holds the
    /// site of that origin from now on. An opaque origin has no site, so nothing is held.
    pub fn hold_origin(&self, origin: &ImmutableOrigin) {
        if let Some(site) = site_of_origin(origin) {
            self.answers.set_site(&site);
            self.held().sites.insert(site);
        }
    }

    /// The registrable domains that this process holds, as text, sorted.
    pub fn sites(&self) -> Vec<String> {
        let mut sites: Vec<String> = self
            .held()
            .sites
            .iter()
            .map(|site| site.to_string())
            .collect();
        sites.sort();
        sites
    }

    /// Whether this process holds a page whose address is `file:`.
    pub fn holds_file_page(&self) -> bool {
        self.held().file_page
    }

    /// **Check 67, a referrer that the process may give of its own** (issue #1601): the address
    /// of a page of a site that it holds, or of a `file:` page if it holds one. The network sends
    /// nothing for an `about:` or `data:` address.
    pub(crate) fn may_give_as_referrer(&self, referrer: &ServoUrl) -> bool {
        match referrer.scheme() {
            "http" | "https" | "ws" | "wss" | "blob" => {
                self.holds_site_of_origin(&referrer.origin())
            },
            "file" => self.holds_file_page(),
            "about" | "data" => true,
            _ => false,
        }
    }

    fn note_referrer_of_load(&self, load: &LoadData) {
        if let Some(url) = load.referrer.to_url() {
            keep_origin(&mut self.held().referrers_of_loads, url);
        }
    }

    /// Whether the constellation sent this process a load with a referrer of this origin.
    pub(crate) fn was_sent_referrer(&self, referrer: &ServoUrl) -> bool {
        self.held().referrers_of_loads.contains(&referrer.origin())
    }

    /// The network answered a request of this process for a script at `url`.
    pub(crate) fn script_answered(&self, url: &ServoUrl) {
        keep_origin(&mut self.held().origins_of_scripts, url);
    }

    /// Whether the network answered this process with a script of this origin.
    pub(crate) fn was_answered_script_of(&self, referrer: &ServoUrl) -> bool {
        self.held().origins_of_scripts.contains(&referrer.origin())
    }

    /// Whether a request for something at `url` may name it: an address with a site is the
    /// process's own only if the process holds that site. An address that has no site (a `data:`
    /// or `about:` address, a `file:` address) names no other site's data, so this says yes to it.
    pub fn holds_site_of_url(&self, url: &ServoUrl) -> bool {
        match registered_domain_name(url) {
            Some(site) => self.held().sites.contains(&site),
            None => true,
        }
    }

    /// The same for an origin. An opaque origin names no site, so it is held. An origin whose
    /// scheme is misspelt (`Other("https")`) is no origin of any address, so it is never held,
    /// whatever its site.
    pub fn holds_site_of_origin(&self, origin: &ImmutableOrigin) -> bool {
        if has_a_misspelt_scheme(origin) {
            return false;
        }
        match site_of_origin(origin) {
            Some(site) => self.held().sites.contains(&site),
            None => true,
        }
    }

    /// The same for an origin as a document writes it (`PermissionSource::origin`: scheme, host
    /// and port, or `null`). `null` is an opaque origin, which names no site, so it is held. Text
    /// that is not the serialisation of an origin (an address with a path, a name with
    /// capitals, junk) is not held: the embedder looks a stored answer up by this text, and text
    /// that is not canonical is a way to name an origin that the process does not hold.
    pub fn holds_site_of_serialised_origin(&self, text: &str) -> bool {
        if text == "null" {
            return true;
        }
        match ServoUrl::parse(text) {
            Ok(url) => {
                let origin = url.origin();
                origin.ascii_serialization() == text &&
                    matches!(origin, ImmutableOrigin::Tuple(..)) &&
                    self.holds_site_of_origin(&origin)
            },
            Err(_) => false,
        }
    }

    /// The constellation has forwarded an input event of the user to `pipeline` of this process,
    /// and `input` says what kind of act it was. Only a page that the constellation put in the
    /// process (and has not closed) has any: the constellation never forwards to another.
    pub fn note_input(&self, pipeline: PipelineId, input: UserInput) {
        self.note_input_at(pipeline, input, Instant::now());
    }

    /// As [`note_input`](ProcessRecord::note_input), at a time that the caller says.
    pub fn note_input_at(&self, pipeline: PipelineId, input: UserInput, when: Instant) {
        if input.is_nothing() {
            return;
        }
        let mut held = self.held();
        if !held.pipelines.contains_key(&pipeline) {
            return;
        }
        let inputs = held.inputs.entry(pipeline).or_default();
        // A new act is a new activation: one that a read used up is not used up again.
        if input.activation {
            inputs.activation = Some(Stamp::new(when));
            keep_newest(&mut inputs.link_acts, MOST_LINK_ACTS, when);
        }
        if input.paste {
            inputs.paste = Some(Stamp::new(when));
        }
        if input.command {
            inputs.command = Some(when);
        }
        if input.picture {
            inputs.picture = Some(Stamp::new(when));
        }
    }

    /// Whether the user did something to a page of `webview` that lets a page write to the
    /// clipboard within `window` before now: an activation, or a command of the window. A write
    /// does not use it up (check 28).
    pub fn user_acted_on_webview(&self, webview: WebViewId, window: Duration) -> bool {
        let held = self.held();
        let now = Instant::now();
        held.pipelines
            .iter()
            .filter(|(_, info)| info.webview_id == webview)
            .filter_map(|(id, _)| held.inputs.get(id))
            .any(|inputs| {
                inputs
                    .activation
                    .is_some_and(|stamp| stamp.is_within(window, now)) ||
                    inputs
                        .command
                        .is_some_and(|at| now.saturating_duration_since(at) <= window)
            })
    }

    /// Whether the user activated a page of the window of `painter` that the process holds, and
    /// that its web view shows now, within `window` before now (an activation only: a command of
    /// the window is not an act that asks for a session). It is not used up by being read
    /// (check 38). The act on a page that was left since does not count: the click may have been
    /// the one on the link that led away from it (check 44).
    pub fn activated_in_painter(&self, painter: PainterId, window: Duration) -> bool {
        let held = self.held();
        let now = Instant::now();
        held.pipelines
            .iter()
            .filter(|(_, info)| {
                PainterId::from(info.webview_id) == painter && info.in_tab == InTab::Yes
            })
            .filter_map(|(id, _)| held.inputs.get(id))
            .any(|inputs| {
                inputs
                    .activation
                    .is_some_and(|stamp| stamp.is_within(window, now))
            })
    }

    /// A link clicked with the middle button: whether a page of `webview` that the process holds
    /// was activated within `window` before now by an act that no link has used yet, and then
    /// uses that act up, the oldest one first (issue #1227).
    pub fn use_link_act(&self, webview: WebViewId, window: Duration) -> bool {
        let mut held = self.held();
        let now = Instant::now();
        let Held {
            pipelines, inputs, ..
        } = &mut *held;
        for inputs in inputs.values_mut() {
            inputs
                .link_acts
                .retain(|at| now.saturating_duration_since(*at) <= window);
        }
        let oldest = pipelines
            .iter()
            .filter(|(_, info)| info.webview_id == webview)
            .filter_map(|(id, _)| Some((*id, *inputs.get(id)?.link_acts.front()?)))
            .min_by_key(|(_, at)| *at);
        oldest
            .and_then(|(id, _)| inputs.get_mut(&id)?.link_acts.pop_front())
            .is_some()
    }

    /// A page's read of the clipboard: whether `pipeline`, a page of `webview` that the process
    /// holds, was activated within `window` before now by an act that no read has used yet, and
    /// then uses that act up (check 5). A pipeline that the process made for an iframe of its own
    /// is not one that the constellation forwarded any input to, so it has none.
    pub fn use_activation(
        &self,
        pipeline: PipelineId,
        webview: WebViewId,
        window: Duration,
    ) -> bool {
        let mut held = self.held();
        let in_webview = held
            .pipelines
            .get(&pipeline)
            .is_some_and(|info| info.webview_id == webview);
        if !in_webview {
            return false;
        }
        let now = Instant::now();
        match held
            .inputs
            .get_mut(&pipeline)
            .and_then(|inputs| inputs.activation.as_mut())
        {
            Some(stamp) if !stamp.used && stamp.is_within(window, now) => {
                stamp.used = true;
                true
            },
            _ => false,
        }
    }

    /// Whether the window is to be told now that a read of the clipboard by `pipeline`, a page
    /// that the process holds, was refused: not if it was told less than [`TOLD_AGAIN_AFTER`]
    /// ago.
    pub(crate) fn tell_of_a_refused_read(&self, pipeline: PipelineId) -> bool {
        let mut held = self.held();
        // A page that has left is not given an entry that nothing would remove.
        if !held.pipelines.contains_key(&pipeline) {
            return false;
        }
        let now = Instant::now();
        let told = &mut held.inputs.entry(pipeline).or_default().refused_read_told;
        if told.is_some_and(|at| now.saturating_duration_since(at) < TOLD_AGAIN_AFTER) {
            return false;
        }
        *told = Some(now);
        true
    }

    /// Whether the process has been found to break the rules, and is to be ended (check 50).
    /// From that moment nothing that it sends, or has sent, is looked at (issue #1334): every
    /// gate drops it, and nothing more is counted.
    pub(crate) fn broke_the_rules(&self) -> bool {
        self.held().broke_the_rules
    }

    /// Whether one more request of a record that is closed may be passed on, and if so counts
    /// it (#1061): none for a process that was ended for breaking the rules (check 50).
    pub(crate) fn admit_after_close(&self) -> bool {
        let mut held = self.held();
        if held.broke_the_rules ||
            held.callback_panicked ||
            held.passed_after_close >= MOST_PASSED_AFTER_CLOSE
        {
            return false;
        }
        held.passed_after_close += 1;
        true
    }

    /// A copied picture: whether "Copy picture" was chosen in the menu of a page of `webview`
    /// and no picture has used the choice yet. A choice made within `window` before now is used
    /// up; only if there is none, an older one is (check 28).
    pub fn use_picture_choice(&self, webview: WebViewId, window: Duration) -> PictureChoice {
        let mut held = self.held();
        let now = Instant::now();
        let Held {
            pipelines, inputs, ..
        } = &mut *held;
        let mut late = None;
        for (id, inputs) in inputs.iter_mut() {
            if pipelines
                .get(id)
                .is_none_or(|info| info.webview_id != webview)
            {
                continue;
            }
            if let Some(stamp) = &mut inputs.picture &&
                !stamp.used
            {
                if stamp.is_within(window, now) {
                    stamp.used = true;
                    return PictureChoice::InTime;
                }
                late = Some(stamp);
            }
        }
        // One late picture for each choice: the next one counts against the process.
        match late {
            Some(stamp) => {
                stamp.used = true;
                PictureChoice::TooLate
            },
            None => PictureChoice::None,
        }
    }

    /// The person's read of the clipboard: whether a page of `webview` was given a paste command
    /// within `window` before now that no read has used yet, and then uses it up (check 5).
    pub fn use_paste(&self, webview: WebViewId, window: Duration) -> bool {
        let mut held = self.held();
        let now = Instant::now();
        let Held {
            pipelines, inputs, ..
        } = &mut *held;
        // The newest unused paste of the web view is the one that is used.
        let newest = pipelines
            .iter()
            .filter(|(_, info)| info.webview_id == webview)
            .filter_map(|(id, _)| {
                let stamp = inputs.get(id)?.paste?;
                (!stamp.used && stamp.is_within(window, now)).then_some((*id, stamp.at))
            })
            .max_by_key(|(_, at)| *at);
        match newest {
            Some((id, _)) => {
                if let Some(stamp) = inputs.get_mut(&id).and_then(|inputs| inputs.paste.as_mut()) {
                    stamp.used = true;
                }
                true
            },
            None => false,
        }
    }

    /// Whether `pipeline` is an iframe of another page, if the process holds it (as the
    /// constellation made it), and `None` if it does not hold it, or only made it itself (an
    /// iframe of its own is a frame by being one).
    pub fn is_frame(&self, pipeline: PipelineId) -> Option<bool> {
        let held = self.held();
        match held.pipelines.get(&pipeline) {
            Some(info) => Some(info.is_frame),
            None if Self::made_by_process(&held, pipeline) => Some(true),
            None => None,
        }
    }

    /// The window answered "allow" to a question of this process for a page of `webview`, about
    /// `what`. A position or a notification for that web view may follow, with no question.
    pub fn note_allowed(&self, webview: WebViewId, what: Allowed) {
        let mut held = self.held();
        if held.allowed.len() < MOST_ALLOWED_FEATURES && Self::knows_webview(&held, webview) {
            held.allowed.insert((webview, what));
        }
    }

    /// Whether the window answered "allow" for `what` to a page of `webview`.
    pub fn was_allowed(&self, webview: WebViewId, what: Allowed) -> bool {
        self.held().allowed.contains(&(webview, what))
    }

    /// Whether the window answered "allow" for `what` to a page of any web view.
    pub fn was_allowed_anywhere(&self, what: Allowed) -> bool {
        self.held().allowed.iter().any(|(_, kind)| *kind == what)
    }

    /// The window answered a question of this process about persistent storage for `origin`.
    pub fn note_persist_answer(&self, origin: &str, allowed: bool) {
        let mut held = self.held();
        if !allowed {
            held.persist_allowed.remove(origin);
        } else if held.persist_allowed.len() < MOST_ALLOWED_FEATURES {
            held.persist_allowed.insert(origin.to_owned());
        }
    }

    /// Whether the window allowed a page of this process persistent storage for `origin`.
    pub fn was_allowed_to_persist(&self, origin: &ImmutableOrigin) -> bool {
        self.held()
            .persist_allowed
            .contains(&*origin.ascii_serialization())
    }

    /// The process asks a question of the window. Whether it may: no more than
    /// [`MOST_OPEN_QUESTIONS`] are open at once. If it may, one more is open until
    /// [`close_question`](ProcessRecord::close_question).
    pub fn open_question(&self) -> bool {
        let mut held = self.held();
        if held.open_questions >= MOST_OPEN_QUESTIONS {
            return false;
        }
        held.open_questions += 1;
        true
    }

    /// The window answered a question that [`open_question`](ProcessRecord::open_question) let by.
    pub fn close_question(&self) {
        let mut held = self.held();
        held.open_questions = held.open_questions.saturating_sub(1);
    }

    /// The storage bottle `bottle_id` was handed to this process.
    pub fn grant_bottle(&self, bottle_id: i64) {
        self.held().bottles.insert(bottle_id);
    }

    pub fn holds_bottle(&self, bottle_id: i64) -> bool {
        self.held().bottles.contains(&bottle_id)
    }

    /// How many bottles this process was given.
    pub fn bottles_held(&self) -> usize {
        self.held().bottles.len()
    }

    /// **Check 30.** A request for a bottle starts a thread of the first process that waits for
    /// the answer ([`crate::storage`], `interpose`). Say that one more will start, if the process
    /// has not asked for more than [`MOST_PENDING_BOTTLE_REQUESTS`] that are still unanswered, and
    /// has not been given [`MOST_BOTTLES`] already. The caller must call
    /// [`end_bottle_request`](ProcessRecord::end_bottle_request) when the thread ends.
    pub(crate) fn begin_bottle_request(&self) -> Result<(), String> {
        let mut held = self.held();
        if held.pending_bottle_requests >= MOST_PENDING_BOTTLE_REQUESTS {
            return Err(format!(
                "it has {MOST_PENDING_BOTTLE_REQUESTS} requests for a bottle that are not answered yet"
            ));
        }
        if held.bottles.len() >= MOST_BOTTLES {
            return Err(format!("it was given {MOST_BOTTLES} bottles already"));
        }
        held.pending_bottle_requests += 1;
        Ok(())
    }

    pub(crate) fn end_bottle_request(&self) {
        let mut held = self.held();
        held.pending_bottle_requests = held.pending_bottle_requests.saturating_sub(1);
    }

    /// How many requests for a bottle are waiting for an answer, and so have a thread.
    pub fn pending_bottle_requests(&self) -> usize {
        self.held().pending_bottle_requests
    }

    /// The constellation tells the record which script event loop the process runs. It is the
    /// only one that the process may speak for to the hang monitor (check 31).
    pub fn set_event_loop(&self, event_loop: ScriptEventLoopId) {
        self.held().event_loop = Some(event_loop);
    }

    pub fn event_loop(&self) -> Option<ScriptEventLoopId> {
        self.held().event_loop
    }

    /// The constellation tells the record the number that the system gave the process, as soon
    /// as the process is started. The memory profiler's gate judges the process's reporter
    /// `system-content-<number>` by it (check 31).
    pub fn set_process_id(&self, process_id: u32) {
        self.held().process_id = Some(process_id);
        self.process_id_known.notify_all();
    }

    /// The number that the system gave the process, if the constellation has told the record.
    pub fn process_id(&self) -> Option<u32> {
        self.held().process_id
    }

    /// The number that the system gave the process. The process may send its first message
    /// before the constellation has returned from starting it and told the record, so this waits
    /// for it, for at most `timeout`; it returns `None` if the record is closed or the time is
    /// out (a process that was not started has none).
    pub(crate) fn wait_for_process_id(&self, timeout: Duration) -> Option<u32> {
        let deadline = Instant::now() + timeout;
        let mut held = self.held();
        loop {
            if let Some(process_id) = held.process_id {
                return Some(process_id);
            }
            if held.closed {
                return None;
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            held = self
                .process_id_known
                .wait_timeout(held, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// **Check 31.** Say that the process sent a hang alert now, if it has sent fewer than
    /// [`MOST_HANG_ALERTS`] in the last [`HANG_ALERT_WINDOW`].
    pub(crate) fn note_hang_alert(&self) -> Result<(), String> {
        let mut held = self.held();
        let now = Instant::now();
        while held
            .hang_alerts
            .front()
            .is_some_and(|when| now.duration_since(*when) > HANG_ALERT_WINDOW)
        {
            held.hang_alerts.pop_front();
        }
        if held.hang_alerts.len() >= MOST_HANG_ALERTS {
            return Err(format!(
                "it sent {MOST_HANG_ALERTS} hang alerts in the last {} seconds",
                HANG_ALERT_WINDOW.as_secs()
            ));
        }
        held.hang_alerts.push_back(now);
        Ok(())
    }

    /// **Check 31.** Whether the process may be given a pipeline namespace now, at `rate`. With
    /// `take`, it is counted as given when it may. `Err` says how long until it may.
    pub(crate) fn namespace_wait(&self, rate: NamespaceRate, take: bool) -> Result<(), Duration> {
        let mut held = self.held();
        let now = Instant::now();
        while held
            .namespaces_given
            .front()
            .is_some_and(|when| now.duration_since(*when) >= rate.window)
        {
            held.namespaces_given.pop_front();
        }
        if held.namespaces_given.len() >= rate.most.max(1) {
            // The oldest of those within the window leaves it at its time plus the window.
            let oldest = held.namespaces_given.front().copied().unwrap_or(now);
            return Err((oldest + rate.window).saturating_duration_since(now));
        }
        if take {
            held.namespaces_given.push_back(now);
        }
        Ok(())
    }

    /// The font service gave the process the font key `key`: it may add a font under it
    /// (checks 18 and 32, #1028).
    pub fn hold_font_key(&self, key: FontKey) {
        self.fonts().given_fonts.insert(key);
    }

    /// As [`ProcessRecord::hold_font_key`], for a font instance key.
    pub fn hold_font_instance_key(&self, key: FontInstanceKey) {
        let mut fonts = self.fonts();
        fonts.given_instances.insert(key);
        fonts.drawable.insert(key);
    }

    /// The font service answered the process with `key`, the instance of a system font: the
    /// process may draw text with it (#1238), and add nothing under it.
    pub(crate) fn hold_system_font_instance(&self, key: FontInstanceKey) {
        self.fonts().drawable.insert(key);
    }

    /// **Check 68.** The process asks for a compiler for its compile `number`.
    pub(crate) fn start_compile(&self, number: u64) -> Result<(), String> {
        let mut held = self.held();
        if held.compiles.contains(&number) {
            return Err("it asked twice for one compile".to_owned());
        }
        if held.compiles.len() >= MOST_COMPILES {
            return Err(format!(
                "it asked for a compiler while it has {MOST_COMPILES}"
            ));
        }
        held.compiles.push(number);
        Ok(())
    }

    /// **Check 68.** The compile `number` is over: whether the process had it.
    pub(crate) fn end_compile(&self, number: u64) -> bool {
        let mut held = self.held();
        let before = held.compiles.len();
        held.compiles.retain(|of| *of != number);
        held.compiles.len() < before
    }

    /// **Check 19.** The process asks for a media process: its number, counted from 1, if the
    /// process has none and has not been given too many lately.
    pub(crate) fn start_media(&self, page: Page) -> Result<u64, String> {
        let mut held = self.held();
        if matches!(held.media.get(&page), Some(Media::Running(_))) {
            return Err("it asked for a second media process while it has one".to_owned());
        }
        let running = |media: &Media| matches!(media, Media::Running(_));
        if held.media.values().filter(|media| running(media)).count() >= MOST_MEDIA_PROCESSES {
            return Err(format!(
                "it asked for a media process while it has {MOST_MEDIA_PROCESSES}"
            ));
        }
        let now = Instant::now();
        while held
            .media_starts
            .front()
            .is_some_and(|when| now.duration_since(*when) >= MEDIA_START_WINDOW)
        {
            held.media_starts.pop_front();
        }
        if held.media_starts.len() >= MOST_MEDIA_STARTS {
            return Err(format!(
                "it asked for a media process after {MOST_MEDIA_STARTS} of them in \
                 {MEDIA_START_WINDOW:?}"
            ));
        }
        held.media_starts.push_back(now);
        held.media_number += 1;
        // Ends that were never reported are not kept without bound.
        if held.media.len() >= 4 * MOST_MEDIA_PROCESSES {
            held.media.retain(|_, media| running(media));
        }
        let number = held.media_number;
        held.media.insert(page, Media::Running(number));
        Ok(number)
    }

    /// **Check 19.** The process says that its media process is lost: the number of the one to
    /// end, or `None` if it has ended and been collected already.
    pub(crate) fn report_media_lost(&self, page: Page) -> Result<Option<u64>, String> {
        match self.held().media.remove(&page) {
            Some(Media::Running(number)) => Ok(Some(number)),
            Some(Media::Ended) => Ok(None),
            None => Err("it reported a media process as lost, and it has none".to_owned()),
        }
    }

    /// The process has ended. Said before the constellation hears of it, so that a request of
    /// its that is read afterwards starts nothing.
    pub fn process_ended(&self) {
        self.held().process_ended = true;
    }

    /// Whether the media process that passed the gate as `number` is still to be started. Not
    /// for a process that has ended or been let go meanwhile: nothing would end its media
    /// process (check 19). The number is then recorded as ended.
    pub fn media_start_wanted(&self, number: u64) -> bool {
        let held = self.held();
        let wanted = !held.closed && !held.process_ended;
        drop(held);
        if !wanted {
            self.media_ended(number);
        }
        wanted
    }

    /// The media process `number` of this process has ended, or could not be started, and the
    /// first process has seen it (check 19).
    pub fn media_ended(&self, number: u64) {
        let mut held = self.held();
        for media in held.media.values_mut() {
            if matches!(media, Media::Running(running) if *running == number) {
                *media = Media::Ended;
            }
        }
    }

    /// **Check 32.** Say that the font service gave the process a font key, if it has been given
    /// fewer than [`MOST_FONT_KEYS`].
    pub(crate) fn note_font_key(&self) -> Result<(), String> {
        let mut held = self.held();
        if held.font_keys >= MOST_FONT_KEYS {
            return Err(format!(
                "it has been given {MOST_FONT_KEYS} font keys already"
            ));
        }
        held.font_keys += 1;
        Ok(())
    }

    /// **Check 32.** As [`ProcessRecord::note_font_key`], for a font instance key.
    pub(crate) fn note_font_instance_key(&self) -> Result<(), String> {
        let mut held = self.held();
        if held.font_instance_keys >= MOST_FONT_KEYS {
            return Err(format!(
                "it has been given {MOST_FONT_KEYS} font instance keys already"
            ));
        }
        held.font_instance_keys += 1;
        Ok(())
    }

    /// **Check 32.** Say that the process asked for the instance of a system font that `wanted`
    /// stands for. An instance that it asked for before is not counted again; one more than
    /// [`MOST_FONT_INSTANCES`] different ones is refused. The instances are kept as a 64-bit hash
    /// made with a key that is the record's own and is not known to the process, so that it cannot
    /// make two instances that the record takes for one.
    pub(crate) fn note_font_instance(&self, wanted: impl Hash) -> Result<(), String> {
        let mut held = self.held();
        let hash = held.font_hasher.hash_one(wanted);
        if held.font_instances.contains(&hash) {
            return Ok(());
        }
        if held.font_instances.len() >= MOST_FONT_INSTANCES {
            return Err(format!(
                "it asked for {MOST_FONT_INSTANCES} different instances of fonts already"
            ));
        }
        held.font_instances.insert(hash);
        Ok(())
    }

    /// **Check 31.** The memory reporters that this process registered, by name. Whether the name
    /// may be registered at all is [`crate::profilers`]'s.
    pub(crate) fn add_reporter(&self, name: &str) -> Result<(), String> {
        let mut held = self.held();
        if held.closed {
            return Err("the process has been collected".to_owned());
        }
        if held.reporters.len() >= MOST_REPORTERS {
            held.refused_a_reporter = true;
            return Err(format!(
                "it has registered {MOST_REPORTERS} reporters already"
            ));
        }
        held.reporters.insert(name.to_owned());
        Ok(())
    }

    /// Whether a reporter was one too many: the process then unregisters what it never got to
    /// register.
    pub(crate) fn has_refused_a_reporter(&self) -> bool {
        self.held().refused_a_reporter
    }

    /// Take every reporter off the record and return the names. After [`ProcessRecord::close`]
    /// none is added again, so what this returns is all that the process had in the profiler.
    /// The names are kept as collected ones ([`ProcessRecord::reporter_was_collected`]).
    pub(crate) fn take_reporters(&self) -> Vec<String> {
        let mut held = self.held();
        let names: Vec<String> = held.reporters.drain().collect();
        held.collected_reporters.extend(names.iter().cloned());
        names
    }

    /// **Check 31.** A `RegisterReporter` for `name` that is read after the record was closed:
    /// remember the name, so that its `UnregisterReporter` is dropped without a refusal. False if
    /// the name is remembered already, or the process has [`MOST_REPORTERS`] names. Call it only
    /// for a closed record, or after [`add_reporter`](ProcessRecord::add_reporter) has failed,
    /// which for a record that is not closed means that it has as many as that.
    pub(crate) fn note_late_reporter(&self, name: &str) -> bool {
        let mut held = self.held();
        held.reporters.len() + held.collected_reporters.len() < MOST_REPORTERS &&
            held.collected_reporters.insert(name.to_owned())
    }

    /// Whether [`ProcessRecord::take_reporters`] took the reporter `name` out and the process
    /// has not unregistered it since.
    pub(crate) fn reporter_was_collected(&self, name: &str) -> bool {
        self.held().collected_reporters.contains(name)
    }

    /// The process has sent its own `UnregisterReporter` for a collected name: one for each.
    pub(crate) fn forget_collected_reporter(&self, name: &str) {
        self.held().collected_reporters.remove(name);
    }

    /// Whether this process registered the reporter `name`; take it off the record if it did.
    pub(crate) fn take_reporter(&self, name: &str) -> bool {
        self.held().reporters.remove(name)
    }

    /// Whether this process registered the reporter `name` and has not taken it away.
    pub fn holds_reporter(&self, name: &str) -> bool {
        self.held().reporters.contains(name)
    }

    /// Keep the sending end of this process's client-storage gate.
    pub(crate) fn set_client_storage_gate(&self, gate: GenericSender<ClientStorageThreadMessage>) {
        self.held().client_storage_gate = Some(gate);
    }

    pub(crate) fn client_storage_gate(&self) -> Option<GenericSender<ClientStorageThreadMessage>> {
        self.held().client_storage_gate.clone()
    }

    /// A place for one more connection to client storage (check 69), given back when it is
    /// dropped.
    pub(crate) fn storage_connection_slot(&self) -> Option<Slot> {
        Slot::take(&self.held().storage_connections, MOST_STORAGE_CONNECTIONS)
    }

    /// How many connections to client storage the process has.
    pub fn storage_connections(&self) -> usize {
        self.held().storage_connections.load(Ordering::Relaxed)
    }

    /// The process's number, for what is counted as its own outside the record.
    pub(crate) fn number(&self) -> u64 {
        self.owner.number()
    }

    /// The process is gone, or going: let go of what keeps its gates alive, of the cookie
    /// listeners that it registered (they went with it), and of the numbers of its kept answers,
    /// and give back its file tokens. The record still knows them, so that a revocation that is
    /// on its way (of the process, or of one that it sent a claim to) is not counted.
    pub fn close(&self) {
        let mut tokens = Vec::new();
        let mut revocation = None;
        {
            let mut held = self.held();
            // From here the process has its full time to end, however long its pages took.
            if !held.closed {
                held.told_to_end = Some(Instant::now());
                tokens = held.file_tokens.all();
                revocation = held.token_revocation.clone();
            }
            // Before the listeners are given up below: a rule that finds one gone asks this
            // next.
            held.closed = true;
            held.client_storage_gate = None;
            held.token_gates = None;
            held.navigation_bodies.clear();
            held.carried_bodies.clear();
            held.kept_answers = KeptAnswers::default();
        }
        revoke_tokens(revocation, tokens);
        self.process_id_known.notify_all();
        self.frames_changed.notify_all();
        self.answers.close();
        COOKIE_LISTENERS.release_all(self.owner);
        // The record keeps its own list: messages of the process may still be read.
        for worker in self.held().animation_providers.workers() {
            ANIMATION_PROVIDERS.release(worker, self.owner);
        }
        self.cancel_requests();
        // The gates of the canvas and WebGL threads end with the process, and let go
        // of what the process still held (checks 33 and 34).
        self.close_gpu();
    }

    // -----------------------------------------------------------------------------------------
    // What the process made or was given by a number: requests, listeners, history states, file
    // tokens (checks 19 to 21 and 24 of `docs/design/process-broker.md`).

    /// The bytes that the record holds to know the process's requests, for the memory report.
    /// Both lists stop growing at [`MOST_REQUESTS`].
    pub fn noted_requests_size(&self) -> usize {
        let held = self.held();
        held.requests.capacity() * size_of::<RequestId>() +
            held.request_set.capacity() * (size_of::<RequestId>() + 1)
    }

    /// The process made the request `id`, and the first process passed it on (`Fetch`,
    /// `FetchRedirect`). It may cancel it, and set its backpressure, and no other request.
    pub fn note_request(&self, id: RequestId) {
        let mut held = self.held();
        if !held.request_set.insert(id) {
            return;
        }
        held.requests.push_back(id);
        if held.requests.len() > MOST_REQUESTS &&
            let Some(oldest) = held.requests.pop_front()
        {
            held.request_set.remove(&oldest);
            held.keepalive_requests.remove(&oldest);
        }
    }

    /// The request `id`, which [`note_request`](ProcessRecord::note_request) has noted, is a
    /// `keepalive` one.
    pub(crate) fn note_keepalive(&self, id: RequestId) {
        self.held().keepalive_requests.insert(id);
    }

    /// `network` is where the process's requests are passed on to. When the record is closed,
    /// those that were passed on are cancelled there: the network would keep them, and their
    /// descriptors, for as long as their servers do, and the next process would start with a
    /// share of its own. It is also told that
    /// [`page_of_unknown_numbers`](ProcessRecord::page_of_unknown_numbers) is gone.
    pub fn cancel_at_close(&self, network: GenericSender<CoreResourceMsg>) {
        self.held().network = Some(network);
    }

    /// A `Cancel` for a request that has ended does nothing, so all that are remembered are
    /// named. The `keepalive` ones have [`KEEPALIVE_AFTER_CLOSE`] to be sent.
    fn cancel_requests(&self) {
        let (network, now, later) = {
            let mut held = self.held();
            let Some(network) = held.network.take() else {
                return;
            };
            let live = held
                .live_requests
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            // The remembered ones, and those that are forgotten and still go on.
            let forgotten = live.keys().filter(|id| !held.request_set.contains(id));
            let (later, now): (Vec<RequestId>, Vec<RequestId>) =
                held.requests.iter().chain(forgotten).partition(|id| {
                    held.keepalive_requests.contains(id) || live.get(id) == Some(&true)
                });
            drop(live);
            (network, now, later)
        };
        // A network that is gone has no request left.
        if !now.is_empty() {
            let _ = network.send(CoreResourceMsg::Cancel(now));
        }
        // No pipeline of the constellation's stands for this page, so nobody else says that it
        // is gone. The network then ends its requests some time from now, also those that the
        // record has forgotten and cannot name.
        let _ = network.send(CoreResourceMsg::ForgetPreloadsOfPage(
            self.page_of_unknown_numbers,
        ));
        if later.is_empty() {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("Gate:keepalive".to_owned())
            .spawn(move || {
                std::thread::sleep(KEEPALIVE_AFTER_CLOSE);
                let _ = network.send(CoreResourceMsg::Cancel(later));
            });
        if let Err(error) = spawned {
            eprintln!(
                "preck-broker: content process {}: no thread to cancel its keepalive requests: \
                 {error}",
                self.label
            );
        }
    }

    /// The `keepalive` request `id` went to `network` after the record was closed, so it is not
    /// on the list that the close cancels. It is cancelled [`KEEPALIVE_AFTER_CLOSE`] later, so
    /// that a site cannot end and come back to a fresh share (#532). One thread for the record
    /// takes all that are listed by then; without a thread they are cancelled at once.
    pub(crate) fn cancel_late(&self, network: &GenericSender<CoreResourceMsg>, id: RequestId) {
        let list = Arc::clone(&self.held().cancelled_later);
        {
            let mut ids = list.lock().unwrap_or_else(PoisonError::into_inner);
            ids.push(id);
            if ids.len() > 1 {
                return;
            }
        }
        let take = |list: &Mutex<Vec<RequestId>>| {
            std::mem::take(&mut *list.lock().unwrap_or_else(PoisonError::into_inner))
        };
        let (later, listed) = (network.clone(), Arc::clone(&list));
        let spawned = std::thread::Builder::new()
            .name("Gate:keepalive".to_owned())
            .spawn(move || {
                std::thread::sleep(KEEPALIVE_AFTER_CLOSE);
                // A network that is gone has no request left.
                let _ = later.send(CoreResourceMsg::Cancel(take(&listed)));
            });
        if let Err(error) = spawned {
            eprintln!(
                "preck-broker: content process {}: no thread to cancel its keepalive requests \
                 later: {error}",
                self.label
            );
            let _ = network.send(CoreResourceMsg::Cancel(take(&list)));
        }
    }

    /// The request `id` is on its way to the network with a callback that will hold what this
    /// returns.
    pub(crate) fn live_request(&self, id: RequestId, keep_alive: bool) -> LiveRequest {
        let live = Arc::clone(&self.held().live_requests);
        live.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, keep_alive);
        LiveRequest { live, id }
    }

    /// Whether the process made the request `id`, and it is not forgotten yet or the network
    /// still has it.
    pub fn made_request(&self, id: &RequestId) -> bool {
        let held = self.held();
        held.request_set.contains(id) ||
            held.live_requests
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(id)
    }

    /// The process registers the cookie listener `id`. Says whether it is the process's: it is not
    /// if another process registered it first.
    pub fn claim_cookie_listener(&self, id: CookieStoreId) -> bool {
        COOKIE_LISTENERS.claim(id, self.owner)
    }

    /// Whether another process has registered the cookie listener `id`.
    pub fn cookie_listener_is_taken(&self, id: &CookieStoreId) -> bool {
        COOKIE_LISTENERS.taken_by_another(id, self.owner)
    }

    /// Whether the process registered the cookie listener `id`.
    pub fn owns_cookie_listener(&self, id: &CookieStoreId) -> bool {
        let owns = COOKIE_LISTENERS.owns(id, self.owner);
        #[cfg(test)]
        self.close_if_a_test_says_so();
        owns
    }

    /// Whether [`close`](ProcessRecord::close) was called. The process may still send its last
    /// messages: it ends after the constellation has let go of it.
    pub fn is_closed(&self) -> bool {
        let closed = self.held().closed;
        #[cfg(test)]
        self.close_if_a_test_says_so();
        closed
    }

    /// Close the record just after the question that was asked, as another thread can, if a
    /// test has set [`CLOSE_AFTER_THE_NEXT_QUESTION`].
    #[cfg(test)]
    fn close_if_a_test_says_so(&self) {
        if CLOSE_AFTER_THE_NEXT_QUESTION.take() {
            self.close();
        }
    }

    /// The process removes the cookie listener `id`.
    pub fn release_cookie_listener(&self, id: &CookieStoreId) {
        COOKIE_LISTENERS.release(id, self.owner);
    }

    /// The process has the network keep an answer, and calls it `id`. Returns the number that the
    /// network is to keep it under, which the first process makes: no number that a process chose
    /// reaches the network's store, which is one for all processes. An `id` that the process used
    /// before means the new answer from now on. A record that is closed notes nothing any more.
    pub fn keep_answer(&self, id: &PreloadId) -> PreloadId {
        let in_the_network = PreloadId::default();
        let mut held = self.held();
        if !held.closed {
            held.kept_answers.insert(id.clone(), in_the_network.clone());
        }
        in_the_network
    }

    /// Put the network's number in the place of each number in `names`, which the process wrote,
    /// and take out those that are not of an answer kept for this process (or are forgotten).
    pub fn translate_kept_answers(&self, names: &mut PreloadedResources) {
        if names.is_empty() {
            return;
        }
        let held = self.held();
        names.retain(|_, id| match held.kept_answers.in_the_network.get(id) {
            Some(in_the_network) => {
                *id = in_the_network.clone();
                true
            },
            None => false,
        });
    }

    /// How many kept answers the record remembers.
    pub fn kept_answers(&self) -> usize {
        let held = self.held();
        held.kept_answers
            .order
            .len()
            .max(held.kept_answers.in_the_network.len())
    }

    /// Whether the process may register an animation frame provider of `worker` for `page`
    /// (#1600): no other process has one for that number, and the process's own list allows it
    /// (`Providers::may_register`). `Err` says why not.
    pub(crate) fn may_register_animation_provider(
        &self,
        worker: WorkerId,
        page: PipelineId,
    ) -> Result<(), &'static str> {
        if ANIMATION_PROVIDERS.taken_by_another(&worker, self.owner) {
            return Err("another process has registered that worker");
        }
        self.held().animation_providers.may_register(worker, page)
    }

    /// The registration was passed on. One of a process that has ended, or for a page that has
    /// just gone, is not noted: nothing would take it away again.
    pub(crate) fn note_animation_provider(&self, worker: WorkerId, page: PipelineId) {
        let mut held = self.held();
        if held.closed || Self::recently_released(&held).any(|(id, _)| id == page) {
            return;
        }
        if ANIMATION_PROVIDERS.claim(worker, self.owner) {
            held.animation_providers.note(worker, page);
        }
    }

    /// Whether a message about the provider of `worker` for `page` is about one that the process
    /// registered for that page. A closed record, and a page that has just gone, have let go of
    /// their numbers and may still have messages to be read: these may name any that no process
    /// holds for another page.
    pub(crate) fn may_name_animation_provider(&self, worker: WorkerId, page: PipelineId) -> bool {
        let held = self.held();
        match held.animation_providers.page_of(worker) {
            Some(noted) => noted == page,
            None => {
                (held.closed || Self::recently_released(&held).any(|(id, _)| id == page)) &&
                    !ANIMATION_PROVIDERS.taken_by_another(&worker, self.owner)
            },
        }
    }

    /// The process has taken its provider of `worker` for `page` away. The constellation keeps
    /// one that another page registered, and so does the record.
    pub(crate) fn release_animation_provider(&self, worker: WorkerId, page: PipelineId) {
        let mut held = self.held();
        if held.animation_providers.page_of(worker) == Some(page) {
            held.animation_providers.remove(worker);
            ANIMATION_PROVIDERS.release(&worker, self.owner);
        }
    }

    /// The process sets the history state `id`. Says whether it is the process's: it is not if
    /// another process set it first.
    pub fn claim_history_state(&self, id: HistoryStateId) -> bool {
        HISTORY_STATES.claim(id, self.owner)
    }

    /// Whether another process has set the history state `id`.
    pub fn history_state_is_taken(&self, id: &HistoryStateId) -> bool {
        HISTORY_STATES.taken_by_another(id, self.owner)
    }

    /// Whether the process set the history state `id`.
    pub fn owns_history_state(&self, id: &HistoryStateId) -> bool {
        HISTORY_STATES.owns(id, self.owner)
    }

    /// The process removes the history state `id`.
    pub fn release_history_state(&self, id: &HistoryStateId) {
        HISTORY_STATES.release(id, self.owner);
    }

    /// The first process gave the process a token for the file or blob `blob`.
    pub fn grant_token(&self, blob: Uuid, token: Uuid) {
        let (mut given_back, revocation, closed) = {
            let mut held = self.held();
            let forgotten = held.file_tokens.insert(blob, token);
            (forgotten, held.token_revocation.clone(), held.closed)
        };
        // A token that the record forgets is one that the process cannot revoke any more, and
        // one that is given to a process that has ended has nobody to revoke it.
        if closed {
            given_back.push((blob, token));
        }
        revoke_tokens(revocation, given_back);
    }

    /// Whether the process was given `token` for `blob`, and has not revoked it.
    pub fn holds_token(&self, blob: Uuid, token: Uuid) -> bool {
        self.held().file_tokens.contains(blob, token)
    }

    /// Whether the process holds any token for `blob`.
    pub fn holds_a_token_of(&self, blob: Uuid) -> bool {
        self.held().file_tokens.holds_any_of(blob)
    }

    /// Whether a token that the process was given has been forgotten to make room.
    pub(crate) fn has_forgotten_tokens(&self) -> bool {
        self.held().file_tokens.forgot
    }

    /// Take `token` for `blob` from the process, which revokes it or passes it on. Says whether
    /// the process held it. It is one step under the lock, so of two that take a token at once
    /// (the gate that revokes it and the constellation that hands it over) only one is told yes.
    pub fn take_token(&self, blob: Uuid, token: Uuid) -> bool {
        self.held().file_tokens.remove(blob, token)
    }

    /// The gates for this process's tokens, if it has been given any.
    pub(crate) fn token_gates(&self) -> Option<TokenGates> {
        self.held().token_gates.clone()
    }

    /// The gates for this process's tokens: the ones that were made, or the ones that `make`
    /// makes now (the lock is held, so that two answers at once make one pair).
    pub(crate) fn token_gates_or_make(
        &self,
        make: impl FnOnce() -> Result<TokenGates, String>,
    ) -> Result<TokenGates, String> {
        let mut held = self.held();
        if let Some(gates) = &held.token_gates {
            return Ok(gates.clone());
        }
        let gates = make()?;
        held.token_revocation = Some(gates.network_revoke.clone());
        held.token_gates = Some(gates.clone());
        Ok(gates)
    }

    /// No number of refusals ends this process (check 50 is off for it). For the tests of what a
    /// gate holds while it refuses a flood (check 32): a process that is to be ended is not
    /// listened to (#1334), so its flood would end there. The engine never calls this.
    pub fn never_end_for_testing(&self) {
        self.held().never_ends_for_testing = true;
    }

    /// A WebDriver session sent keys to an element of `pipeline`, and these are the files that
    /// the text names (check 25). The page's process may be given them, once. What an earlier
    /// command named for the page is forgotten.
    ///
    /// Only absolute paths are kept: a word typed into a text field is not to name a file or a
    /// folder in the first process's working directory.
    pub fn name_files(&self, pipeline: PipelineId, mut paths: Vec<PathBuf>) {
        paths.retain(|path| path.is_absolute());
        if let Some(info) = self.held().pipelines.get_mut(&pipeline) {
            info.named_files = paths;
        }
    }

    /// Whether `paths` are the ones that [`name_files`](ProcessRecord::name_files) named for
    /// `pipeline`.
    pub(crate) fn names_files(&self, pipeline: PipelineId, paths: &[PathBuf]) -> bool {
        self.held()
            .pipelines
            .get(&pipeline)
            .is_some_and(|info| info.named_files == paths)
    }

    /// The files that were named for `pipeline` are asked for: they are not named any more.
    pub(crate) fn use_up_named_files(&self, pipeline: PipelineId) {
        if let Some(info) = self.held().pipelines.get_mut(&pipeline) {
            info.named_files.clear();
        }
    }

    /// Whether the testing bindings by which a page's script names files are on
    /// (`HTMLInputElement.selectFiles`). It gives the script nothing (check 25); it says that an
    /// honest process may ask, so that a refusal does not count towards ending it (check 50).
    /// Off unless the first process says so.
    pub fn allow_file_selection_for_testing(&self, allowed: bool) {
        self.held().file_selection_for_testing = allowed;
    }

    pub fn may_select_files_for_testing(&self) -> bool {
        self.held().file_selection_for_testing
    }

    /// The group of the router that what this process writes counts against (issue #645): its
    /// own, the same as the one that a request of it names to the network
    /// ([`UnreadableReport::group`]).
    pub fn router_group(self: &Arc<Self>) -> RouterGroup {
        self.unreadable_report().group()
    }

    /// What goes into a request of this process that is passed on, so that the network can have a
    /// message of the request's own channels counted against the process (issue #835): the body's
    /// chunks and a WebSocket's actions are written by the process and read past the gates.
    pub fn unreadable_report(self: &Arc<Self>) -> UnreadableReport {
        self.unreadable
            .get_or_init(|| {
                // Not the record itself: a listener must not keep a lost process's record.
                let record = Arc::downgrade(self);
                let panicked = record.clone();
                UnreadableListener::new(
                    move |error| {
                        if let Some(record) = record.upgrade() {
                            record.refuse(resource::CHANNEL, "(unreadable)", error.to_owned());
                        }
                    },
                    move || {
                        if let Some(record) = panicked.upgrade() {
                            record.held().callback_panicked = true;
                        }
                    },
                )
            })
            .report()
    }

    /// Say that a message was not passed on: keep it, count it, and write it to the log. A
    /// message that the first process could not take for a cause of its own (no descriptor or
    /// memory left) is kept and logged and does not count towards ending the process, which did
    /// nothing wrong (issue #1372). Every gate comes through here with its `(unreadable)`.
    pub fn refuse(&self, channel: &'static str, message: &'static str, reason: String) {
        // Only for `(unreadable)`, whose reason is the transport's: another reason may quote
        // what a process sent.
        let our_own = message == "(unreadable)" && reason.contains(ipc_channel::RECEIVERS_FAULT);
        self.refuse_as(channel, message, reason, !our_own);
    }

    /// [`refuse`](ProcessRecord::refuse) for what an honest process can run into, such as what a
    /// page's script can make it send: it is not one of the refusals that end a process
    /// (check 50).
    pub fn refuse_asked(&self, channel: &'static str, message: &'static str, reason: String) {
        self.refuse_as(channel, message, reason, false);
    }

    /// Refuse what a rule turned away, counted as [`Refused::counts`] says.
    pub(crate) fn turn_away(&self, channel: &'static str, refused: &Refused) {
        self.refuse_as(
            channel,
            refused.message,
            refused.reason.clone(),
            refused.counts,
        );
    }

    /// As [`refuse`](ProcessRecord::refuse). With `breaks_a_rule` false, the refusal is not one
    /// of those that end a process (check 50): an honest process runs into it.
    pub(crate) fn refuse_as(
        &self,
        channel: &'static str,
        message: &'static str,
        reason: String,
        breaks_a_rule: bool,
    ) {
        let refusal = Refusal {
            process: self.label.clone(),
            channel,
            message,
            reason,
        };
        let number = {
            let mut held = self.held();
            // It is to be ended already: nothing more is counted, kept or logged (#1334).
            if held.broke_the_rules {
                return;
            }
            held.refused += 1;
            if breaks_a_rule {
                held.note_refusal_at(Instant::now());
            }
            if held.refusals.len() < MOST_REFUSALS_KEPT {
                held.refusals.push(refusal.clone());
            }
            held.refused
        };
        if crate::trail::is_kept() {
            crate::trail::note_refusal(refusal.line());
        }
        if !self.log || number > MOST_REFUSALS_LOGGED + 1 {
            return;
        }
        // One write, so that a line is not cut in two by another process's line.
        let line = if number > MOST_REFUSALS_LOGGED {
            format!(
                "preck-broker: content process {}: {MOST_REFUSALS_LOGGED} refusals were logged, that is enough; the count goes on\n",
                self.label
            )
        } else {
            format!("{}\n", refusal.logged_line())
        };
        let _ = std::io::stderr().lock().write_all(line.as_bytes());
    }

    /// Say in the log that `channel` itself failed, and not one message of it, so its gate has
    /// ended. It is no refusal: the process need not have done anything wrong.
    pub(crate) fn note_channel_failed(&self, channel: &'static str, error: &std::io::Error) {
        if !self.log {
            return;
        }
        let line = format!(
            "preck-broker: content process {}: the channel {channel} failed, and its gate ends: {error}\n",
            self.label
        );
        let _ = std::io::stderr().lock().write_all(line.as_bytes());
    }

    /// Say that a message of this process passed the first process's rule on `channel` and was
    /// passed on. Kept once for each channel, and written to the log once for each channel when
    /// [`announce_passes`](ProcessRecord::announce_passes) is on: the line is how a test of the
    /// whole engine knows that a channel of a process really goes through its own gate (a
    /// refusal is the other thing that it can see; a gate that was never put in place refuses
    /// nothing, and so says nothing).
    pub fn note_passed(&self, channel: &'static str) {
        {
            let mut held = self.held();
            if held.passed.contains(&channel) {
                return;
            }
            held.passed.push(channel);
        }
        if self.log && self.announce.load(std::sync::atomic::Ordering::Relaxed) {
            let line = format!(
                "preck-broker: content process {}: first message passed on {channel}\n",
                self.label
            );
            let _ = std::io::stderr().lock().write_all(line.as_bytes());
        }
    }

    /// Whether a message of this process has passed on `channel`
    /// ([`note_passed`](ProcessRecord::note_passed)).
    pub fn has_passed(&self, channel: &str) -> bool {
        self.held().passed.contains(&channel)
    }

    /// Write the first message that passes on each channel to the log. Done for a worker's
    /// manager, whose channels are made when the first page connects to it.
    pub fn announce_passes(&self) {
        self.announce
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// How many messages of this process were not passed on.
    pub fn refused(&self) -> usize {
        self.held().refused
    }

    /// The first refusals of this process (up to 200).
    pub fn refusals(&self) -> Vec<Refusal> {
        self.held().refusals.clone()
    }
}

/// The label only: nothing that the process holds goes into a log.
impl std::fmt::Debug for ProcessRecord {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProcessRecord")
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
thread_local! {
    /// See `ProcessRecord::close_if_a_test_says_so`.
    static CLOSE_AFTER_THE_NEXT_QUESTION: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

#[cfg(test)]
mod tests {
    // The list of public suffixes is read through the resource reader, as in the engine.
    use servo_base::id::TEST_WEBVIEW_ID;
    use servo_default_resources as _;

    use super::*;

    fn url(text: &str) -> ServoUrl {
        ServoUrl::parse(text).expect("a test address")
    }

    #[test]
    fn check_50_a_process_breaks_the_rules_only_with_many_refusals_in_a_short_time() {
        let start = Instant::now();
        let mut held = Held::default();
        for number in 1..MOST_REFUSALS_IN_WINDOW {
            held.note_refusal_at(start);
            assert!(!held.broke_the_rules, "after {number}");
        }
        held.note_refusal_at(start + REFUSAL_WINDOW);
        assert!(held.broke_the_rules);

        // As many, spread over longer than the window, are not too many.
        let mut held = Held::default();
        let most = u32::try_from(MOST_REFUSALS_IN_WINDOW).expect("a small number");
        let step = REFUSAL_WINDOW / (most - 2);
        for number in 0..3 * most {
            held.note_refusal_at(start + step * number);
        }
        assert!(!held.broke_the_rules);
    }

    #[test]
    fn a_service_workers_namespace_is_not_given_to_the_process_of_its_page() {
        let page = ProcessRecord::quiet("page");
        let manager = ProcessRecord::quiet("manager");
        let own = url("https://own.example/");
        page.hold_origin(&own.origin());
        page.note_service_worker_registration(pipeline(1), TEST_WEBVIEW_ID);
        // A number that no other test uses: the namespaces of service workers are global.
        let namespace = PipelineNamespaceId(0x7f00_1760);
        manager.serves_service_workers_of(&own.origin());
        manager.note_namespace(namespace);

        assert!(page.may_name_as_its_own(namespace));
        assert!(!page.was_given_namespace(namespace));
        assert!(manager.was_given_namespace(namespace));
    }

    #[test]
    fn check_50_a_process_is_told_to_end_when_all_its_pages_are_closing() {
        let record = ProcessRecord::quiet("closing");
        let hold = |number| {
            let pipeline = pipeline(number);
            record.hold_pipeline(pipeline, TEST_WEBVIEW_ID, &url("https://own.example/"));
            pipeline
        };
        let told = || record.why_to_end(Duration::ZERO).is_some();
        let (first, second) = (hold(1), hold(2));
        assert!(!told());
        record.close_pipeline(first);
        assert!(!told(), "one page is still open");
        assert!(record.is_closing_pipeline(first));
        assert!(!record.is_closing_pipeline(second));
        record.close_pipeline(second);
        assert!(told());
        assert_eq!(record.why_to_end(Duration::from_secs(60)), None);

        let third = hold(3);
        assert!(!told(), "the process has a page to run again");

        // The page that stays open closes as it should, and only closing ones are left.
        record.release_pipeline(third);
        assert!(told());

        // A record that is closed stays told to end.
        record.close();
        hold(4);
        assert!(told());
    }

    #[test]
    fn a_process_holds_the_sites_of_its_pages_and_nothing_else() {
        let record = ProcessRecord::quiet("test");
        record.hold_url(&url("https://www.shop.example/basket"));
        assert_eq!(record.sites(), vec!["shop.example".to_owned()]);
        // Another host of the same site is the same site.
        assert!(record.holds_site_of_url(&url("https://pay.shop.example/")));
        assert!(!record.holds_site_of_url(&url("https://bank.example/")));
        // An address with no site names no other site's data.
        assert!(record.holds_site_of_url(&url("data:text/plain,hello")));
        assert!(record.holds_site_of_url(&url("about:blank")));
    }

    #[test]
    fn an_origin_is_held_through_its_site() {
        let record = ProcessRecord::quiet("test");
        record.hold_url(&url("http://a.example/"));
        assert!(record.holds_site_of_origin(&url("https://x.a.example:8443/").origin()));
        assert!(!record.holds_site_of_origin(&url("http://b.example/").origin()));
        assert!(record.holds_site_of_origin(&ImmutableOrigin::new_opaque()));
    }

    /// The scheme of an origin is an enum with a variant for any other text, so a process can
    /// write `https` in two ways that are not equal. Only the way that an address gives is held.
    #[test]
    fn an_origin_whose_scheme_is_misspelt_is_not_held() {
        let record = ProcessRecord::quiet("test");
        record.hold_url(&url("https://a.example/"));
        let with =
            |scheme| ImmutableOrigin::Tuple(scheme, Host::Domain("a.example".to_owned()), 443);
        assert_eq!(with(Scheme::Https), url("https://a.example/").origin());
        assert!(record.holds_site_of_origin(&with(Scheme::Https)));
        for text in ["http", "https", "file", "ftp", "ws", "wss", "HTTPS", "Http"] {
            let misspelt = with(Scheme::Other(text.to_owned()));
            assert_ne!(misspelt, with(Scheme::from(text.to_ascii_lowercase())));
            assert!(!record.holds_site_of_origin(&misspelt), "{text}");
        }
        // A scheme that has no variant of its own is another scheme, and goes by its site.
        let own_scheme = with(Scheme::Other("app".to_owned()));
        assert!(record.holds_site_of_origin(&own_scheme));
    }

    #[test]
    fn a_worker_manager_holds_the_site_of_its_origin_and_no_other() {
        let record = ProcessRecord::for_origin("worker", &url("https://sw.shop.example/").origin());
        assert_eq!(record.sites(), vec!["shop.example".to_owned()]);
        assert!(record.holds_site_of_url(&url("https://www.shop.example/basket")));
        assert!(!record.holds_site_of_url(&url("https://bank.example/")));
        assert!(!record.holds_file_page());
        // An opaque origin gives no site: the process holds nothing, and every address that has a
        // site is another's.
        let nothing = ProcessRecord::for_origin("worker", &ImmutableOrigin::new_opaque());
        assert!(nothing.sites().is_empty());
        assert!(!nothing.holds_site_of_url(&url("https://shop.example/")));
    }

    #[test]
    fn an_origin_as_text_is_held_through_its_site_and_only_in_its_own_form() {
        let record = ProcessRecord::quiet("test");
        record.hold_url(&url("https://a.example/"));
        assert!(record.holds_site_of_serialised_origin("https://a.example"));
        assert!(record.holds_site_of_serialised_origin("https://x.a.example:8443"));
        assert!(record.holds_site_of_serialised_origin("null"));
        assert!(!record.holds_site_of_serialised_origin("https://b.example"));
        // Not the serialisation of an origin: not held, though it parses to a held site.
        assert!(!record.holds_site_of_serialised_origin("https://a.example/path"));
        assert!(!record.holds_site_of_serialised_origin("HTTPS://A.EXAMPLE"));
        assert!(!record.holds_site_of_serialised_origin("https://a.example@b.example"));
        assert!(!record.holds_site_of_serialised_origin("a.example"));
        assert!(!record.holds_site_of_serialised_origin(""));
        // A `file:` address has an opaque origin, whose text is `null`, so it is the only form.
        assert!(!record.holds_site_of_serialised_origin("file:///tmp"));
    }

    #[test]
    fn an_origin_with_an_ip_host_is_held_by_the_host() {
        let record = ProcessRecord::quiet("test");
        record.hold_url(&url("http://127.0.0.1:8000/"));
        assert!(record.holds_site_of_origin(&url("http://127.0.0.1:9000/").origin()));
        assert!(!record.holds_site_of_origin(&url("http://127.0.0.2:8000/").origin()));
        assert!(!record.holds_site_of_origin(&url("http://[::1]:8000/").origin()));
        assert!(record.holds_site_of_url(&url("http://127.0.0.1/x")));
        assert!(!record.holds_site_of_url(&url("http://127.0.0.2/x")));
        assert_eq!(record.sites(), vec!["127.0.0.1".to_owned()]);
    }

    fn pipeline(index: u32) -> PipelineId {
        PipelineId {
            namespace_id: servo_base::id::PipelineNamespaceId(1),
            index: servo_base::id::Index::new(index).expect("an index"),
        }
    }

    fn another_webview() -> WebViewId {
        // A web view that none of the tests' records hold a page of.
        servo_base::id::PipelineNamespace::install(servo_base::id::PipelineNamespaceId(60));
        WebViewId::new(PainterId::from(webrender_api::IdNamespace(3)))
    }

    #[test]
    fn a_name_is_for_one_pipeline_and_is_used_up_by_one_navigation() {
        let record = ProcessRecord::quiet("test");
        record.hold_url(&url("http://a.example/page.html#top"));
        // Holding a site names nothing.
        assert!(!record.is_named(pipeline(1), &url("http://a.example/page.html")));
        record.name_page(pipeline(1), &url("http://a.example/page.html#top"));
        // The fragment is not part of what is fetched.
        assert!(record.is_named(pipeline(1), &url("http://a.example/page.html")));
        assert!(record.is_named(pipeline(1), &url("http://a.example/page.html#other")));
        // The site is held, but the address is not named; and a name is for its own pipeline.
        assert!(record.holds_site_of_url(&url("http://a.example/other.html")));
        assert!(!record.is_named(pipeline(1), &url("http://a.example/other.html")));
        assert!(!record.is_named(pipeline(1), &url("http://b.example/")));
        assert!(!record.is_named(pipeline(2), &url("http://a.example/page.html")));
        assert!(!record.use_up_name(pipeline(2), &url("http://a.example/page.html")));
        // One navigation uses it up, and then there is none.
        assert!(record.use_up_name(pipeline(1), &url("http://a.example/page.html")));
        assert!(!record.is_named(pipeline(1), &url("http://a.example/page.html")));
        assert!(!record.use_up_name(pipeline(1), &url("http://a.example/page.html")));
        // Two names for one address (two pages that were put there) are two navigations.
        record.name_page(pipeline(3), &url("http://a.example/page.html"));
        record.name_page(pipeline(4), &url("http://a.example/page.html"));
        assert!(record.use_up_name(pipeline(4), &url("http://a.example/page.html")));
        assert!(record.use_up_name(pipeline(3), &url("http://a.example/page.html")));
        assert!(!record.use_up_name(pipeline(3), &url("http://a.example/page.html")));
    }

    #[test]
    fn an_answer_is_for_one_redirect_of_one_pipeline_and_is_followed_once() {
        let record = ProcessRecord::quiet("test");
        let (a, b) = (
            url("http://a.example/page.html"),
            url("http://b.example/landing"),
        );
        // The network's answer names the address that a redirect led to, and the site.
        record.hold_answer(pipeline(1), &a, Some(&b));
        assert!(record.holds_site_of_url(&url("http://b.example/other")));
        assert!(record.is_answered_with(pipeline(1), &a, &b));
        // It is the redirect from that address, for that pipeline, and no other.
        assert!(!record.is_answered_with(pipeline(2), &a, &b));
        assert!(!record.is_answered_with(pipeline(1), &b, &a));
        assert!(!record.is_answered_with(pipeline(1), &a, &url("http://b.example/other")));
        assert!(!record.use_up_answer(pipeline(2), &a, &b));
        // Following it uses it up. The address that it led to is not one to navigate to.
        assert!(record.use_up_answer(pipeline(1), &a, &b));
        assert!(!record.use_up_answer(pipeline(1), &a, &b));
        assert!(!record.is_named(pipeline(1), &b));
        // An answer with no redirect gives the site and nothing to follow.
        record.hold_answer(pipeline(1), &url("http://c.example/"), None);
        assert!(record.holds_site_of_url(&url("http://c.example/x")));
        assert!(!record.is_answered_with(pipeline(1), &url("http://c.example/"), &b));
    }

    #[test]
    fn an_answer_that_is_not_http_gives_no_file_page_and_no_redirect() {
        let record = ProcessRecord::quiet("test");
        let a = url("http://a.example/");
        record.hold_url(&a);
        for to in [url("file:///etc/passwd"), url("javascript:alert(1)")] {
            record.hold_answer(pipeline(1), &a, Some(&to));
            assert!(!record.is_answered_with(pipeline(1), &a, &to));
        }
        assert!(!record.holds_file_page());
    }

    #[test]
    fn an_initiator_is_named_for_one_page_and_is_not_the_site_of_the_process() {
        let record = ProcessRecord::quiet("test");
        let parent = url("http://a.example/").origin();
        let other = url("http://b.example/").origin();
        let page = url("http://c.example/");
        record.hold_url(&page);
        assert!(!record.is_initiator_of(pipeline(1), &parent));
        record.name_initiator(pipeline(1), &page, &parent);
        assert!(record.is_initiator_of(pipeline(1), &parent));
        // It names the origin, for that page: not another origin, not another page, and not the
        // site (the process does not come to hold it).
        assert!(!record.is_initiator_of(pipeline(1), &other));
        assert!(!record.is_initiator_of(pipeline(2), &parent));
        assert!(!record.holds_site_of_origin(&parent));
        // A page has one initiator: naming another replaces it. An opaque origin names no site and
        // is not kept.
        record.name_initiator(pipeline(1), &page, &other);
        assert!(!record.is_initiator_of(pipeline(1), &parent));
        assert!(record.is_initiator_of(pipeline(1), &other));
        let opaque = ImmutableOrigin::new_opaque();
        record.name_initiator(pipeline(3), &page, &opaque);
        assert!(!record.is_initiator_of(pipeline(3), &opaque));
    }

    #[test]
    fn the_oldest_name_and_the_oldest_answer_are_forgotten_first() {
        let record = ProcessRecord::quiet("test");
        for number in 0..MOST_NAMED_PAGES + 10 {
            record.name_page(pipeline(1), &url(&format!("http://a.example/{number}")));
        }
        assert!(!record.is_named(pipeline(1), &url("http://a.example/0")));
        assert!(record.is_named(
            pipeline(1),
            &url(&format!("http://a.example/{}", MOST_NAMED_PAGES + 9))
        ));
        let from = url("http://a.example/");
        for number in 0..MOST_UNFOLLOWED_ANSWERS + 10 {
            record.hold_answer(
                pipeline(1),
                &from,
                Some(&url(&format!("http://a.example/{number}"))),
            );
        }
        assert!(!record.is_answered_with(pipeline(1), &from, &url("http://a.example/0")));
        assert!(record.is_answered_with(
            pipeline(1),
            &from,
            &url(&format!("http://a.example/{}", MOST_UNFOLLOWED_ANSWERS + 9))
        ));
    }

    #[test]
    fn a_file_page_is_held_only_when_the_constellation_put_one_in() {
        let record = ProcessRecord::quiet("test");
        record.hold_url(&url("http://a.example/"));
        assert!(!record.holds_file_page());
        record.hold_url(&url("file:///tmp/page.html"));
        assert!(record.holds_file_page());
    }

    #[test]
    fn a_write_is_let_through_for_five_seconds_after_an_act_and_not_for_longer() {
        // The windows are written out in seconds, not as the constants, so that a window that
        // grows is seen (check 28 and the five-second rule of the design note).
        assert_eq!(WRITE_WINDOW, Duration::from_secs(5));
        let record = ProcessRecord::quiet("test");
        let webview = TEST_WEBVIEW_ID;
        let page = pipeline(1);
        record.hold_pipeline(page, webview, &url("http://a.example/"));
        let click = UserInput {
            activation: true,
            ..UserInput::default()
        };
        record.note_input_at(page, click, Instant::now() - Duration::from_secs(4));
        assert!(record.user_acted_on_webview(webview, WRITE_WINDOW));
        record.note_input_at(page, click, Instant::now() - Duration::from_secs(6));
        assert!(!record.user_acted_on_webview(webview, WRITE_WINDOW));
        let command = UserInput {
            command: true,
            ..UserInput::default()
        };
        record.note_input_at(page, command, Instant::now() - Duration::from_secs(6));
        assert!(!record.user_acted_on_webview(webview, WRITE_WINDOW));
    }

    #[test]
    fn the_acts_of_the_user_are_kept_for_each_page_and_a_read_uses_one_up() {
        let record = ProcessRecord::quiet("test");
        let webview = TEST_WEBVIEW_ID;
        let page = pipeline(1);
        let other_page = pipeline(2);
        record.hold_pipeline(page, webview, &url("http://a.example/"));
        record.hold_pipeline(other_page, webview, &url("http://a.example/"));
        let click = UserInput {
            activation: true,
            ..UserInput::default()
        };
        // Nothing yet.
        assert!(!record.user_acted_on_webview(webview, WRITE_WINDOW));
        assert!(!record.use_activation(page, webview, READ_WINDOW));
        assert!(!record.use_paste(webview, PASTE_WINDOW));

        // A click on one page is that page's, not the other's (per document).
        record.note_input(page, click);
        assert!(record.user_acted_on_webview(webview, WRITE_WINDOW));
        assert!(!record.use_activation(other_page, webview, READ_WINDOW));
        // A read uses it up; a write does not.
        assert!(record.user_acted_on_webview(webview, WRITE_WINDOW));
        assert!(record.use_activation(page, webview, READ_WINDOW));
        assert!(!record.use_activation(page, webview, READ_WINDOW));
        assert!(record.user_acted_on_webview(webview, WRITE_WINDOW));
        // A new click is a new activation.
        record.note_input(page, click);
        assert!(record.use_activation(page, webview, READ_WINDOW));
        // The page in another web view is not named by the web view that is asked.
        record.note_input(page, click);
        assert!(!record.use_activation(page, another_webview(), READ_WINDOW));

        // An act that is older than the window does not count, and one that is older than a
        // write's window is not one for a write.
        let old = Instant::now() - READ_WINDOW - Duration::from_secs(1);
        record.note_input_at(page, click, old);
        assert!(!record.use_activation(page, webview, READ_WINDOW));
        assert!(record.user_acted_on_webview(webview, WRITE_WINDOW));
        let older = Instant::now() - WRITE_WINDOW - Duration::from_secs(1);
        record.note_input_at(page, click, older);
        assert!(!record.user_acted_on_webview(webview, WRITE_WINDOW));

        // A command of the window lets a page write, and is not an activation for a read.
        record.note_input(
            page,
            UserInput {
                command: true,
                ..UserInput::default()
            },
        );
        assert!(record.user_acted_on_webview(webview, WRITE_WINDOW));
        assert!(!record.use_activation(page, webview, READ_WINDOW));

        // A paste is used once, whichever page of the web view it was given to.
        record.note_input(
            other_page,
            UserInput {
                paste: true,
                ..UserInput::default()
            },
        );
        assert!(record.use_paste(webview, PASTE_WINDOW));
        assert!(!record.use_paste(webview, PASTE_WINDOW));

        // A page that the constellation closed has no acts left, and one that it never put in
        // the process has none to keep.
        record.note_input(page, click);
        record.release_pipeline(page);
        assert!(!record.use_activation(page, webview, READ_WINDOW));
        let stranger = pipeline(9);
        record.note_input(stranger, click);
        assert!(!record.use_activation(stranger, webview, READ_WINDOW));
    }

    #[test]
    fn whether_a_page_is_a_frame_is_what_the_constellation_made_it() {
        let record = ProcessRecord::quiet("test");
        let top = pipeline(1);
        let frame = pipeline(2);
        let unknown = pipeline(3);
        record.hold_pipeline(top, TEST_WEBVIEW_ID, &url("http://a.example/"));
        record.hold_pipeline_as(
            frame,
            TEST_WEBVIEW_ID,
            &url("http://a.example/f"),
            true,
            true,
        );
        assert_eq!(record.is_frame(top), Some(false));
        assert_eq!(record.is_frame(frame), Some(true));
        assert_eq!(record.is_frame(unknown), None);
    }

    #[test]
    fn at_most_so_many_questions_are_open_and_an_answer_closes_one() {
        let record = ProcessRecord::quiet("test");
        // Sixteen, written out: the seventeenth is refused.
        assert_eq!(MOST_OPEN_QUESTIONS, 16);
        for _ in 0..16 {
            assert!(record.open_question());
        }
        assert!(!record.open_question());
        record.close_question();
        assert!(record.open_question());
        assert!(!record.open_question());
    }

    #[test]
    fn a_page_at_the_top_waits_is_active_or_is_left_and_an_iframe_is_none_of_them() {
        let record = ProcessRecord::quiet("test");
        let webview = TEST_WEBVIEW_ID;
        let (first, second, frame) = (pipeline(1), pipeline(2), pipeline(3));
        let tree = |page: PipelineId| accesskit::TreeId::from(page);
        let nothing = || record.speaks_for_the_top_of(webview);
        assert!(!nothing());
        // An iframe has no say, however the constellation names it.
        record.hold_pipeline_as(frame, webview, &url("http://a.example/f"), true, true);
        record.activate_top_level(frame, Epoch(1));
        assert!(!nothing());
        assert!(!record.may_update_accessibility_tree(webview, tree(frame), Epoch(1)));
        // A page whose navigation has started speaks for the title, but has no tree.
        record.hold_pipeline(first, webview, &url("http://a.example/"));
        assert!(nothing());
        assert!(!record.may_update_accessibility_tree(webview, tree(first), Epoch(0)));
        // Made the window's page at epoch 2: its tree, with that epoch and an older one.
        record.activate_top_level(first, Epoch(2));
        assert!(record.may_update_accessibility_tree(webview, tree(first), Epoch(2)));
        assert!(record.may_update_accessibility_tree(webview, tree(first), Epoch(1)));
        assert!(!record.may_update_accessibility_tree(webview, tree(first), Epoch(3)));
        assert!(!record.may_update_accessibility_tree(webview, tree(second), Epoch(2)));
        assert!(!record.may_update_accessibility_tree(another_webview(), tree(first), Epoch(2)));
        // The next page takes its place: the first is left, and speaks for nothing.
        record.hold_pipeline(second, webview, &url("http://a.example/2"));
        record.activate_top_level(second, Epoch(3));
        assert!(!record.may_update_accessibility_tree(webview, tree(first), Epoch(2)));
        assert!(record.may_update_accessibility_tree(webview, tree(second), Epoch(3)));
        record.release_pipeline(second);
        assert!(!nothing(), "only an iframe and a page that was left");
        // A page that is only waiting is not left by the constellation's leaving another.
        record.hold_pipeline(second, webview, &url("http://a.example/2"));
        record.leave_top_level(first);
        assert!(nothing());
        record.leave_top_level(second);
        assert!(nothing(), "a waiting page stays waiting");
    }

    #[test]
    fn a_persons_load_that_is_redirected_is_still_the_persons() {
        let record = ProcessRecord::quiet("test");
        let mut load = LoadData::new_for_new_unrelated_webview(url("http://b.example/"));
        load.user_navigation = true;
        record.name_redirect(pipeline(1), &load, &url("http://a.example/"), &load.url);
        assert!(record.is_user_navigation(pipeline(1)));
    }

    #[test]
    fn a_page_that_was_left_is_active_again_when_it_is_shown_again() {
        let record = ProcessRecord::quiet("test");
        let webview = TEST_WEBVIEW_ID;
        let page = pipeline(1);
        let tree = accesskit::TreeId::from(page);
        record.hold_pipeline(page, webview, &url("http://a.example/"));
        record.activate_top_level(page, Epoch(1));
        record.leave_top_level(page);
        assert!(!record.speaks_for_the_top_of(webview));
        // Back to it: the constellation makes it the web view's page again.
        record.activate_top_level(page, Epoch(2));
        assert!(record.speaks_for_the_top_of(webview));
        assert!(record.may_update_accessibility_tree(webview, tree, Epoch(2)));
    }

    #[test]
    fn a_closed_page_is_named_for_ten_seconds_and_not_longer() {
        assert_eq!(RELEASED_GRACE, Duration::from_secs(10));
        let webview = TEST_WEBVIEW_ID;
        let number = |page: PipelineId| u64::from(page);
        let ago = |seconds| Instant::now() - Duration::from_secs(seconds);
        for (seconds, named) in [(0, true), (9, true), (11, false)] {
            let record = ProcessRecord::quiet("test");
            let page = pipeline(1);
            record.hold_pipeline(page, webview, &url("http://a.example/"));
            record.release_pipeline_at(page, ago(seconds));
            let said = format!("closed {seconds} s ago");
            assert_eq!(record.holds_pipeline_of(page, webview), named, "{said}");
            assert_eq!(record.holds_pipeline(page), named, "{said}");
            assert_eq!(record.holds_webview(webview), named, "{said}");
            assert_eq!(
                record.holds_painter(PainterId::from(webview)),
                named,
                "{said}"
            );
            let (namespace, index) = ((number(page) >> 32) as u32, number(page) as u32);
            assert_eq!(
                record.holds_numbered_pipeline_of(namespace, index, webview),
                named,
                "{said}"
            );
        }
        // A page that is held again is not a closed one.
        let record = ProcessRecord::quiet("test");
        let page = pipeline(1);
        record.hold_pipeline(page, webview, &url("http://a.example/"));
        record.release_pipeline_at(page, ago(0));
        record.hold_pipeline(page, webview, &url("http://a.example/"));
        assert!(record.holds_live_pipeline(page));
    }

    #[test]
    fn an_allow_is_kept_for_the_web_view_of_a_page_the_process_holds() {
        let record = ProcessRecord::quiet("test");
        record.hold_pipeline(pipeline(1), TEST_WEBVIEW_ID, &url("http://a.example/"));
        assert!(!record.was_allowed(TEST_WEBVIEW_ID, Allowed::Geolocation));
        record.note_allowed(TEST_WEBVIEW_ID, Allowed::Geolocation);
        assert!(record.was_allowed(TEST_WEBVIEW_ID, Allowed::Geolocation));
        assert!(!record.was_allowed(TEST_WEBVIEW_ID, Allowed::Notifications));
        assert!(record.was_allowed_anywhere(Allowed::Geolocation));
        assert!(!record.was_allowed_anywhere(Allowed::Notifications));
        // A web view that the process holds no page of is not one that it can be allowed in.
        let foreign = another_webview();
        record.note_allowed(foreign, Allowed::Notifications);
        assert!(!record.was_allowed(foreign, Allowed::Notifications));
    }

    /// The record lists a bounded count of the numbers that were given away, and one that the list
    /// has no room for still counts as given away.
    #[test]
    fn check_13_more_pages_than_the_record_lists_stay_given_away() {
        let record = ProcessRecord::quiet("test");
        record.set_own_namespace(PipelineNamespaceId(1));
        let address = url("http://a.example/");
        // Two pages of the process that are there all the time, one of them a frame. Their numbers
        // are below all that are given away.
        let (page, frame) = (pipeline(1), pipeline(2));
        record.hold_pipeline(page, TEST_WEBVIEW_ID, &address);
        record.hold_pipeline_as(frame, TEST_WEBVIEW_ID, &address, true, true);
        let is_the_processs = |index: u32| {
            let id = pipeline(index);
            let answers = [
                record.holds_pipeline(id),
                record.holds_pipeline_of(id, TEST_WEBVIEW_ID),
                record.holds_numbered_pipeline_of(1, index, TEST_WEBVIEW_ID),
                record.shown_page(id, TEST_WEBVIEW_ID) == Shown::Now,
                record.shown_numbered_page(1, index, TEST_WEBVIEW_ID) == Shown::Now,
                record.is_frame(id).is_some(),
                record.was_made_as_frame(id).is_some(),
            ];
            assert!(
                answers.iter().all(|answer| *answer == answers[0]),
                "{index}: {answers:?}"
            );
            answers[0]
        };

        let most = MOST_GIVEN_AWAY_PIPELINES as u32;
        let first = 1_000;
        // The first two change places: the highest counts, not the latest.
        record.give_away_pipeline(pipeline(first + 1));
        record.give_away_pipeline(pipeline(first));
        for index in 2..most {
            record.give_away_pipeline(pipeline(first + index));
        }
        assert_eq!(record.held().given_away_up_to, None);
        assert!(is_the_processs(first - 1), "the list is just full");

        // From here on, each one more takes one out of the list.
        for more in 0..most {
            let last = first + most + more;
            assert!(record.made_pipeline(pipeline(last)), "{last} is new");
            record.give_away_pipeline(pipeline(last));
            assert_eq!(record.held().given_away.len(), most as usize);
            let highest = first + more.max(1);
            assert_eq!(record.held().given_away_up_to, Some(pipeline(highest)));
        }
        let last = first + 2 * most - 1;
        for index in [first, first + 1, first + 2, first + most - 1, last] {
            assert!(!is_the_processs(index), "{index} was given away");
            assert!(!record.made_pipeline(pipeline(index)));
            assert!(!record.made_and_not_given_away(pipeline(index)));
        }
        assert!(is_the_processs(last + 1), "a new number");

        // One that is given away again takes no place in the list.
        record.give_away_pipeline(pipeline(first));
        let oldest = record.held().given_away.front().copied();
        assert_eq!(oldest, Some(pipeline(first + most)));

        // A display list that embeds one is refused at once: the gate does not wait for it.
        let start = Instant::now();
        let embedding = record.may_embed((1, 1), &[(1, first)], Duration::from_secs(20));
        assert_eq!(embedding, Embedding::Refused(1, first));
        assert!(start.elapsed() < Duration::from_secs(10));

        // The pages that were there all the time are the process's, and may still be named just
        // after they were closed.
        for index in [1, 2] {
            assert!(is_the_processs(index), "{index} is there");
        }
        for index in [2, 1] {
            record.release_pipeline(pipeline(index));
            assert!(record.holds_pipeline_of(pipeline(index), TEST_WEBVIEW_ID));
            let is_painted = record.holds_numbered_pipeline_of(1, index, TEST_WEBVIEW_ID);
            assert!(is_painted, "{index} was closed just now");
        }
    }

    /// The constellation's thread takes the record's lock whenever it makes or closes a page, so
    /// a display list may not keep the lock, however many pages it names.
    #[test]
    fn check_18_a_list_that_embeds_many_unknown_pages_does_not_hold_up_the_constellation() {
        let record = ProcessRecord::quiet("test");
        record.set_own_namespace(PipelineNamespaceId(1));
        let page = pipeline(1);
        record.hold_pipeline(page, TEST_WEBVIEW_ID, &url("http://a.example/"));
        for index in 0..MOST_GIVEN_AWAY_PIPELINES as u32 {
            record.give_away_pipeline(pipeline(1_000_000 + index));
        }
        let unknown: Vec<_> = (0..50_000).map(|index| (1, 2_000_000 + index)).collect();
        let answer = std::thread::scope(|scope| {
            let waiting =
                scope.spawn(|| record.may_embed((1, 1), &unknown, Duration::from_secs(3)));
            std::thread::sleep(Duration::from_millis(200));
            assert!(!waiting.is_finished(), "it waits for the constellation");
            let start = Instant::now();
            // Each wakes the thread that waits, which looks at the list again.
            for index in 0..20 {
                record.hold_frame(page, pipeline(3_000_000 + index));
                std::thread::sleep(Duration::from_millis(1));
            }
            let taken = start.elapsed();
            assert!(taken < Duration::from_secs(1), "{taken:?}");
            waiting.join().expect("an answer")
        });
        assert_eq!(answer, Embedding::Refused(1, 2_000_000));
    }

    /// As above, for the frames that the constellation knows: a page may have had any number of
    /// them, and a list may name them all before one that is waited for.
    #[test]
    fn check_18_a_list_that_embeds_many_known_pages_does_not_hold_up_the_constellation() {
        let record = ProcessRecord::quiet("test");
        record.set_own_namespace(PipelineNamespaceId(1));
        let page = pipeline(1);
        record.hold_pipeline(page, TEST_WEBVIEW_ID, &url("http://a.example/"));
        let mut embedded = Vec::new();
        for index in 10..1_000_010 {
            record.hold_frame(page, pipeline(index));
            embedded.push((1, index));
        }
        embedded.push((1, 2_000_000));
        let answer = std::thread::scope(|scope| {
            let waiting =
                scope.spawn(|| record.may_embed((1, 1), &embedded, Duration::from_secs(8)));
            // Long enough for the one walk over all of them.
            std::thread::sleep(Duration::from_secs(3));
            assert!(!waiting.is_finished(), "it waits for the constellation");
            let start = Instant::now();
            // Each wakes the thread that waits.
            for index in 0..20 {
                record.hold_frame(page, pipeline(3_000_000 + index));
                std::thread::sleep(Duration::from_millis(1));
            }
            let taken = start.elapsed();
            assert!(taken < Duration::from_secs(1), "{taken:?}");
            waiting.join().expect("an answer")
        });
        assert_eq!(answer, Embedding::Refused(1, 2_000_000));
    }

    /// The gate does not look again at each wake at the pages that it knew. One of them can be
    /// forgotten meanwhile, because its number is used again.
    #[test]
    fn check_18_a_page_that_is_forgotten_while_the_gate_waits_for_another_is_refused() {
        for (is_forgotten, expected) in [
            (false, Embedding::Allowed),
            (true, Embedding::Refused(1, 2)),
        ] {
            let record = ProcessRecord::quiet("test");
            record.set_own_namespace(PipelineNamespaceId(1));
            let page = pipeline(1);
            record.hold_pipeline(page, TEST_WEBVIEW_ID, &url("http://a.example/"));
            record.hold_frame(page, pipeline(2));
            let embedded = [(1, 2), (1, 3)];
            let answer = std::thread::scope(|scope| {
                let waiting =
                    scope.spawn(|| record.may_embed((1, 1), &embedded, Duration::from_secs(30)));
                std::thread::sleep(Duration::from_millis(300));
                assert!(!waiting.is_finished(), "it waits for the constellation");
                if is_forgotten {
                    record.forget_frame(pipeline(2));
                }
                let start = Instant::now();
                record.hold_frame(page, pipeline(3));
                let answer = waiting.join().expect("an answer");
                assert!(start.elapsed() < Duration::from_secs(10), "at once");
                answer
            });
            assert_eq!(answer, expected);
        }
    }

    /// Check 20, issue #1581: the last message of a page, the removal of its cookie listener, is
    /// honest also when the record is closed between two questions of the rule.
    #[test]
    fn check_20_a_record_that_closes_while_a_removal_is_checked_does_not_refuse_it() {
        let id = |index| CookieStoreId {
            namespace_id: servo_base::id::PipelineNamespaceId(1581),
            index: servo_base::id::Index::new(index).expect("an index"),
        };
        let record = ProcessRecord::quiet("ending");
        assert!(record.claim_cookie_listener(id(1)));

        CLOSE_AFTER_THE_NEXT_QUESTION.set(true);
        let passed = resource::rule(&record, CoreResourceMsg::RemoveCookieListener(id(1)));
        assert!(record.is_closed(), "it was closed during the check");
        assert!(passed.is_some());
        assert_eq!(record.refused(), 0);

        // Another process's listener stays that process's.
        let (record, another) = (
            ProcessRecord::quiet("ending"),
            ProcessRecord::quiet("running"),
        );
        assert!(another.claim_cookie_listener(id(2)));
        CLOSE_AFTER_THE_NEXT_QUESTION.set(true);
        let passed = resource::rule(&record, CoreResourceMsg::RemoveCookieListener(id(2)));
        assert!(record.is_closed());
        assert!(passed.is_none());
        assert_eq!(record.refused(), 1);
    }

    #[test]
    fn check_20_a_closed_record_removes_no_free_number_of_another_namespace() {
        let id = |namespace| CookieStoreId {
            namespace_id: PipelineNamespaceId(namespace),
            index: servo_base::id::Index::new(1).expect("an index"),
        };
        let record = ProcessRecord::quiet("ending");
        record.set_own_namespace(PipelineNamespaceId(1));
        assert!(record.claim_cookie_listener(id(1)));
        record.close();

        let passed = resource::rule(&record, CoreResourceMsg::RemoveCookieListener(id(1)));
        assert!(passed.is_some());
        assert_eq!(record.refused(), 0);

        let passed = resource::rule(&record, CoreResourceMsg::RemoveCookieListener(id(2)));
        assert!(passed.is_none());
        assert_eq!(record.refused(), 1);
    }

    #[test]
    fn requests_of_no_known_page_are_counted_and_a_page_cannot_fill_the_log() {
        let record = ProcessRecord::quiet("ScriptEventLoopId(7)");
        let lines: Vec<_> = (0..9)
            .filter_map(|_| record.note_request_of_no_known_page())
            .collect();
        assert_eq!(record.requests_of_no_known_page(), 9);
        assert_eq!(lines.len(), 4, "the 1st, 2nd, 4th and 8th: {lines:?}");
        assert_eq!(
            lines[3],
            "preck-broker: content process ScriptEventLoopId(7): a request of no known page is \
             judged by itself, with blocking on (so far: 8)\n"
        );
    }

    #[test]
    fn a_refusal_is_kept_counted_and_named() {
        let record = ProcessRecord::quiet("ScriptEventLoopId(7)");
        record.refuse("resource", "GetCookiesForUrl", "because".to_owned());
        assert_eq!(record.refused(), 1);
        assert_eq!(
            record.refusals()[0].line(),
            "preck-broker: content process ScriptEventLoopId(7): refused \
             resource::GetCookiesForUrl: because"
        );
    }
}
