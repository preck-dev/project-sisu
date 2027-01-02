// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The bound on open connections.
//!
//! A connection takes a [`Place`] where its socket is made (the door) and keeps it as long as the
//! socket lives ([`Counted`]), so idle ones count too. There is a bound for all of them and a
//! smaller one for those of one site. A connection that finds no place waits, and while something
//! waits, idle connections are closed, the oldest first.
//!
//! Who asks for a connection ([`Asker`]) matters too. A tab may hold a share of the places, so
//! that one page leaves room for the others. A connection counts for the tab that opened it until
//! it closes, also when hyper hands it to a request of another tab. Some places are kept for the
//! page of a tab itself, which is held to no share; when even those are taken, a busy connection
//! is closed for it and the fetches on it end in a network error. A tab or site can get over its
//! share through the connections of its pages; what is over may be closed when others wait.
//!
//! hyper keeps the idle connections and has no call to close one. So a connection is closed from
//! below: its next read says that the other end closed, and hyper drops it. Which connections are
//! idle is followed here: [`track`] marks the one that a request is put on until the body of the
//! response has been read or dropped.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::io::{self, IoSlice};
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use futures::task::AtomicWaker;
use hyper::Response;
use hyper::body::{Body, Bytes, Frame, Incoming, SizeHint};
use hyper_util::client::legacy::connect::{CaptureConnection, Connected, Connection};
use net_traits::pub_domains::{Site as PageSite, reg_suffix};
use net_traits::request::{Origin, Request};
use net_traits::third_party::NetworkPartition;
use parking_lot::Mutex;
use servo_base::id::{PipelineId, WebViewId};
use servo_url::ImmutableOrigin;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{Notify, oneshot};

use crate::download::is_navigation_of_a_tab;
use crate::fetch::methods::{CancellationListener, MOST_GONE_PAGES};

/// The most connections at once, where the system sets no lower limit. Chrome's limit for one of
/// its pools is the same.
const MOST_CONNECTIONS: usize = 256;

/// A connection is not closed until it has been idle for this long: hyper may just be handing it
/// to a request that waited for it.
const LEAST_IDLE: Duration = Duration::from_millis(250);

/// How often the queue looks again for connections that have become idle.
const LOOK_AGAIN: Duration = Duration::from_millis(100);

/// How long the requests of a page that is gone are left alone, so that what has to outlive the
/// page (`sendBeacon`, `keepalive`) can arrive.
const GONE_GRACE: Duration = Duration::from_secs(3);

/// Whose share of the places a connection counts against.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Share {
    /// Everything that a tab loads, its frames and workers included.
    Tab(WebViewId),
    /// What no tab is named for (a service worker): the site of its origin.
    Site(Arc<str>),
}

/// What the connections of one destination count under: its site, and the site in the address field
/// of the tab that asks, so that a page neither fills nor watches what the page of another site
/// has at the same destination (`docs/design/kept-apart.md`).
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct Target {
    site: Arc<str>,
    top: Option<PageSite>,
}

impl Target {
    pub(crate) fn of(host: &str, asker: &Asker) -> Self {
        Self {
            site: site_of(host),
            top: asker.top.clone(),
        }
    }
}

#[cfg(test)]
impl From<&str> for Target {
    fn from(site: &str) -> Self {
        Self {
            site: site.into(),
            top: None,
        }
    }
}

/// Who a connection, or a request on one, is for.
#[derive(Clone, Default)]
pub(crate) struct Asker {
    /// The site in the address field. All those of `None`, where it is not known, are together.
    top: Option<PageSite>,
    /// All those of `None` together are held to one share.
    share: Option<Share>,
    pipeline: Option<PipelineId>,
    /// The page of a tab itself: what the person asked for.
    own_page: bool,
    /// Cancels the fetch, so that a connection that is closed under it is let go.
    cancel: Option<Arc<CancellationListener>>,
    /// Told when the connection has its place.
    pub(crate) admitted: Option<Arc<Notify>>,
}

tokio::task_local! {
    /// hyper-util gives its connector only an address, so who asks is carried beside it.
    pub(crate) static ASKER: Asker;
}

impl Asker {
    pub(crate) fn of(
        request: &Request,
        partition: &NetworkPartition,
        cancel: Arc<CancellationListener>,
    ) -> Self {
        let share = match (request.target_webview_id, &request.origin) {
            (Some(tab), _) => Some(Share::Tab(tab)),
            (None, Origin::Origin(ImmutableOrigin::Tuple(_, host, _))) => {
                Some(Share::Site(site_of(&host.to_string())))
            },
            _ => None,
        };
        Self {
            top: (!partition.is_of_nobody()).then(|| partition.top().clone()),
            share,
            pipeline: request.pipeline_id,
            // The destination alone does not say it: a frame that goes on by a link or its own
            // script asks for a `Document` too.
            own_page: is_navigation_of_a_tab(request) && request.target_webview_id.is_some(),
            cancel: Some(cancel),
            admitted: None,
        }
    }

    fn is_download(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|cancel| cancel.is_kept_for_download())
    }

    /// The one whose task is being polled.
    pub(crate) fn current() -> Self {
        ASKER.try_with(Clone::clone).unwrap_or_default()
    }
}

/// The bound for a process that may have `descriptors` open, or `None` where the system names no
/// such number (Windows, whose sockets are limited by far more than this).
///
/// An eighth: idle connections are the first process's own descriptors, two for each (the gate
/// of a proxy configuration holds a second handle), and it keeps a quarter of its limit for those
/// (the other three quarters are the budget of the content processes, #532).
fn most_for(descriptors: Option<u64>) -> usize {
    descriptors.map_or(MOST_CONNECTIONS, |descriptors| {
        usize::try_from(descriptors / 8)
            .unwrap_or(MOST_CONNECTIONS)
            .clamp(16, MOST_CONNECTIONS)
    })
}

#[cfg(unix)]
#[expect(unsafe_code)]
fn descriptor_limit() -> Option<u64> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` only writes to the structure that it is given.
    let result = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) };
    #[allow(clippy::unnecessary_cast)] // `rlim_t` is not `u64` on every Unix.
    let current = limit.rlim_cur as u64;
    (result == 0).then_some(current)
}

#[cfg(not(unix))]
fn descriptor_limit() -> Option<u64> {
    None
}

/// What the connections of one destination count under: the registrable domain of a name, so that
/// ever new names of one domain are one site, or else the address.
pub(crate) fn site_of(host: &str) -> Arc<str> {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let address = host.trim_start_matches('[').trim_end_matches(']');
    if address.parse::<IpAddr>().is_ok() {
        return address.into();
    }
    reg_suffix(&host).into()
}

/// The count of the open connections and the queue of those that wait.
pub struct ConnectionLimits {
    total: usize,
    per_site: usize,
    per_share: usize,
    /// Places of `total` that only the page of a tab may take.
    for_pages: usize,
    state: Mutex<State>,
    /// When the queue is to be looked over next. Its lock is the turn to do so.
    due: tokio::sync::Mutex<Instant>,
}

#[derive(Default)]
struct State {
    next_id: u64,
    open: HashMap<u64, Open>,
    /// The sites that have a connection open or waiting.
    sites: HashMap<Target, Site>,
    /// The shares that have a connection open, or one that waits and whose site is not full.
    shares: HashMap<Option<Share>, Held>,
    /// The shares that wait and have not used up their places, by the id of the one that has
    /// waited longest: the first is the next to get a place.
    ready: BTreeMap<u64, Option<Share>>,
    /// The pages of tabs that wait. No share holds them back.
    pages: BTreeMap<u64, Waiting>,
    /// The pages that are gone, and since when.
    gone: HashMap<PipelineId, Instant>,
    /// How often the queue was looked over because it was time.
    #[cfg(test)]
    looks: usize,
}

/// The connections of one site, counted as they come and go.
#[derive(Default)]
struct Site {
    open: usize,
    /// For each share, in the order they came: ids only grow.
    waiting: HashMap<Option<Share>, BTreeMap<u64, oneshot::Sender<()>>>,
}

/// The connections of one share.
#[derive(Default)]
struct Held {
    open: usize,
    /// The sites that are not full and that this share waits for, by the id of the one of this
    /// share that has waited longest for that site.
    ready: BTreeMap<u64, Target>,
}

/// The page of a tab that waits for a place.
struct Waiting {
    site: Target,
    share: Option<Share>,
    since: Instant,
    admitted: oneshot::Sender<()>,
}

struct Open {
    site: Target,
    share: Option<Share>,
    closer: Arc<Closer>,
    /// Since when no request is on it. `None` while it is being set up, and for good for a
    /// connection that never says that it is (WebSocket): only the page of a tab closes those.
    idle_since: Option<Instant>,
    /// Whether it was made for the page of a tab.
    for_page: bool,
    /// The requests that are on it.
    requests: Vec<(u64, Asker)>,
}

impl Open {
    /// Whether what it does now is for the page of a tab. A navigation that became a download
    /// is no page any more.
    fn serves_a_page(&self) -> bool {
        if self.requests.is_empty() {
            self.idle_since.is_none() && self.for_page
        } else {
            self.requests
                .iter()
                .any(|(_, asker)| asker.own_page && !asker.is_download())
        }
    }

    /// The other tabs and sites that have a request on it, each once: the pool may hand it to
    /// them. While they do, it counts for their shares too.
    fn guests(&self) -> impl Iterator<Item = &Option<Share>> {
        self.requests
            .iter()
            .enumerate()
            .filter(|&(index, (_, asker))| {
                asker.share != self.share &&
                    self.requests[..index]
                        .iter()
                        .all(|(_, earlier)| earlier.share != asker.share)
            })
            .map(|(_, (_, asker))| &asker.share)
    }

    /// Whether a file that the person downloads is on it.
    fn serves_a_download(&self) -> bool {
        self.requests.iter().any(|(_, asker)| asker.is_download())
    }

    /// Whether no request is on it any more, though one was, or it was set up.
    fn is_idle(&self) -> bool {
        self.requests.is_empty() && self.idle_since.is_some()
    }

    /// Whether every request on it is of a page that has been gone for a while. A download
    /// belongs to the person, not to its page.
    fn serves_only_gone_pages(&self, gone: &HashMap<PipelineId, Instant>) -> bool {
        !self.requests.is_empty() &&
            self.requests.iter().all(|(_, asker)| {
                !asker.is_download() &&
                    asker
                        .pipeline
                        .and_then(|pipeline| gone.get(&pipeline))
                        .is_some_and(|since| since.elapsed() >= GONE_GRACE)
            })
    }
}

/// Tells a connection to end.
#[derive(Default)]
struct Closer {
    closing: AtomicBool,
    reader: AtomicWaker,
    writer: AtomicWaker,
}

impl Closer {
    fn is_closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    fn close(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.reader.wake();
        self.writer.wake();
    }
}

/// What a look over the queue has decided so far.
struct Plan {
    /// Places below the bound, those of connections that are closing included.
    free: usize,
    /// The connections that are closing or will, counted against `total`.
    live: usize,
    /// The connections of a site or a share that stay or come.
    sites: HashMap<Target, usize>,
    shares: HashMap<Option<Share>, usize>,
    /// For each share, the connections of others that have a request of it on them. They count
    /// only towards whether a share is over, not towards whether it may get another place.
    guests: HashMap<Option<Share>, usize>,
    /// Those that may be closed: first the idle ones, oldest first, then those of gone pages.
    spare: Vec<u64>,
    /// Busy ones, of no page, that are over a share (see [`ConnectionLimits::is_over`]): the
    /// oldest first, those of a download last.
    over: Vec<u64>,
    close: Vec<u64>,
    steps: usize,
}

impl State {
    /// Change one site and one share, and keep the `ready` maps in step with them.
    fn change(
        &mut self,
        name: &Target,
        share: &Option<Share>,
        per_site: usize,
        per_share: usize,
        change: impl FnOnce(&mut Site, &mut Held),
    ) {
        let site = self.sites.entry(name.clone()).or_default();
        let mut affected: Vec<_> = site.waiting.keys().cloned().collect();
        if !site.waiting.contains_key(share) {
            affected.push(share.clone());
        }
        for share in &affected {
            let held = self.shares.entry(share.clone()).or_default();
            if let Some(first) = held.ready.keys().next() {
                self.ready.remove(first);
            }
            if let Some(first) = site
                .waiting
                .get(share)
                .and_then(|queue| queue.keys().next())
            {
                held.ready.remove(first);
            }
        }
        change(site, self.shares.entry(share.clone()).or_default());
        site.waiting.retain(|_, queue| !queue.is_empty());
        for share in affected {
            let held = self.shares.entry(share.clone()).or_default();
            if site.open < per_site &&
                let Some(&first) = site
                    .waiting
                    .get(&share)
                    .and_then(|queue| queue.keys().next())
            {
                held.ready.insert(first, name.clone());
            }
            match held.ready.keys().next().copied() {
                Some(first) if held.open < per_share => {
                    self.ready.insert(first, share);
                },
                None if held.open == 0 => {
                    self.shares.remove(&share);
                },
                _ => {},
            }
        }
        if site.open == 0 && site.waiting.is_empty() {
            self.sites.remove(name);
        }
    }

    /// Tell an open connection to end, and cancel what is on it: a response that nobody reads
    /// would keep hyper from ever seeing the end of the connection. The fetches end in a network
    /// error, as their pages may still be there.
    fn close(&mut self, id: u64) {
        let open = &self.open[&id];
        for (_, asker) in &open.requests {
            if let Some(cancel) = &asker.cancel {
                cancel.close_for_room();
            }
        }
        open.closer.close();
    }
}

impl ConnectionLimits {
    /// `total` connections at once, `per_site` of them for one site.
    pub fn new(total: usize, per_site: usize) -> Arc<Self> {
        Self::with_shares(total, per_site, usize::MAX, 0)
    }

    /// [`ConnectionLimits::new`], where one tab may hold `per_share` of the places and
    /// `for_pages` of them are kept for the pages of tabs.
    pub fn with_shares(
        total: usize,
        per_site: usize,
        per_share: usize,
        for_pages: usize,
    ) -> Arc<Self> {
        Arc::new(Self {
            total,
            per_site,
            per_share,
            for_pages,
            state: Default::default(),
            due: tokio::sync::Mutex::new(Instant::now()),
        })
    }

    /// The bounds of this process, which all its connections share.
    pub fn of_the_process() -> Arc<Self> {
        // Made at the first use, when the process has raised its limit on descriptors.
        static LIMITS: LazyLock<Arc<ConnectionLimits>> = LazyLock::new(|| {
            let total = most_for(descriptor_limit());
            // A quarter for one site and a half for one tab, so that neither alone can keep the
            // others out. An eighth is kept for the pages of tabs.
            ConnectionLimits::with_shares(total, total / 4, total / 2, total / 8)
        });
        LIMITS.clone()
    }

    /// The number of connections that have a place now.
    pub fn open(&self) -> usize {
        self.state.lock().open.len()
    }

    /// The number of connections that wait for a place.
    pub fn waiting(&self) -> usize {
        let state = self.state.lock();
        let others: usize = state
            .sites
            .values()
            .flat_map(|site| site.waiting.values())
            .map(BTreeMap::len)
            .sum();
        others + state.pages.len()
    }

    /// The requests of this page give way first from now on.
    pub fn page_gone(&self, pipeline: PipelineId) {
        let mut state = self.state.lock();
        if state.gone.len() >= MOST_GONE_PAGES &&
            let Some(&oldest) = state
                .gone
                .iter()
                .min_by_key(|&(_, since)| since)
                .map(|(pipeline, _)| pipeline)
        {
            state.gone.remove(&oldest);
        }
        state.gone.insert(pipeline, Instant::now());
    }

    /// Whether this page was named as gone.
    pub fn is_gone(&self, pipeline: PipelineId) -> bool {
        self.state.lock().gone.contains_key(&pipeline)
    }

    fn enqueue(
        &self,
        state: &mut State,
        id: u64,
        site: &Target,
        asker: &Asker,
        admitted: oneshot::Sender<()>,
    ) {
        let share = asker.share.clone();
        if asker.own_page {
            state.pages.insert(
                id,
                Waiting {
                    site: site.clone(),
                    share,
                    since: Instant::now(),
                    admitted,
                },
            );
            return;
        }
        state.change(site, &share, self.per_site, self.per_share, |site, _| {
            site.waiting
                .entry(share.clone())
                .or_default()
                .insert(id, admitted);
        });
    }

    /// Give a connection its place.
    fn take(
        &self,
        state: &mut State,
        id: u64,
        name: Target,
        share: Option<Share>,
        for_page: bool,
        admitted: Option<oneshot::Sender<()>>,
    ) {
        let mut admitted = admitted;
        state.change(
            &name,
            &share,
            self.per_site,
            self.per_share,
            |site, held| {
                if !for_page {
                    admitted = site
                        .waiting
                        .get_mut(&share)
                        .and_then(|queue| queue.remove(&id));
                }
                site.open += 1;
                held.open += 1;
            },
        );
        state.open.insert(
            id,
            Open {
                site: name,
                share,
                closer: Default::default(),
                idle_since: None,
                for_page,
                requests: Vec::new(),
            },
        );
        // Fails if the wait was given up; its `Queued` then gives the place back.
        if let Some(admitted) = admitted {
            let _ = admitted.send(());
        }
    }

    /// Give places to those that wait: the pages of tabs first, then the others in the order
    /// they came. One that waits only for its own share does not hold back the others.
    fn admit(&self, state: &mut State) {
        while state.open.len() < self.total {
            let Some((id, page)) = state.pages.pop_first() else {
                break;
            };
            self.take(state, id, page.site, page.share, true, Some(page.admitted));
        }
        while state.open.len() < self.total - self.for_pages {
            let Some((&id, share)) = state.ready.first_key_value() else {
                break;
            };
            let share = share.clone();
            let name = state.shares[&share].ready[&id].clone();
            self.take(state, id, name, share, false, None);
        }
    }

    /// Close as many connections as those that wait need, counting those that are closing
    /// already.
    ///
    /// Its cost grows with the open connections, which have a bound, and not with those that
    /// wait, which have none. Returns how many connections and waits it looked at.
    fn reclaim(&self, state: &mut State) -> usize {
        let mut plan = Plan {
            free: 0,
            live: 0,
            sites: HashMap::new(),
            shares: HashMap::new(),
            guests: HashMap::new(),
            spare: Vec::new(),
            over: Vec::new(),
            close: Vec::new(),
            steps: state.open.len(),
        };
        let mut spare = Vec::new();
        for (&id, open) in &state.open {
            if open.closer.is_closing() {
                plan.sites.entry(open.site.clone()).or_default();
                plan.shares.entry(open.share.clone()).or_default();
                continue;
            }
            plan.live += 1;
            *plan.sites.entry(open.site.clone()).or_default() += 1;
            *plan.shares.entry(open.share.clone()).or_default() += 1;
            for guest in open.guests() {
                *plan.guests.entry(guest.clone()).or_default() += 1;
            }
            if open.serves_only_gone_pages(&state.gone) {
                spare.push((true, Instant::now(), id));
            } else if let Some(since) = open.idle_since &&
                open.requests.is_empty() &&
                since.elapsed() >= LEAST_IDLE
            {
                spare.push((false, since, id));
            }
        }
        spare.sort_unstable();
        plan.spare = spare.into_iter().map(|(.., id)| id).collect();
        plan.free = (self.total - self.for_pages).saturating_sub(plan.live);
        plan.over = state
            .open
            .iter()
            .filter(|(_, open)| {
                !open.closer.is_closing() &&
                    !open.is_idle() &&
                    !open.serves_a_page() &&
                    self.is_over(&plan, open)
            })
            .map(|(&id, _)| id)
            .collect();
        plan.over
            .sort_unstable_by_key(|&id| (state.open[&id].serves_a_download(), id));

        for page in state.pages.values() {
            plan.steps += 1;
            if !self.make_room_for_a_page(state, &mut plan, page) {
                break;
            }
        }
        // First the sites that have connections: what one cannot get within its share of the
        // places, it closes of its own.
        let mut queues = Vec::new();
        for name in plan.sites.keys() {
            let Some(site) = state.sites.get(name) else {
                continue;
            };
            for (share, queue) in &site.waiting {
                if let Some(&first) = queue.keys().next() {
                    queues.push((first, name.clone(), share.clone(), queue.len()));
                }
            }
        }
        queues.sort_unstable_by_key(|queue| queue.0);
        for (_, name, share, length) in queues {
            for _ in 0..length {
                if !self.make_room(state, &mut plan, &name, &share) {
                    break;
                }
            }
        }
        // Then those that have none, until there is nothing more to close for them.
        for (share, held) in &state.shares {
            for name in held.ready.values() {
                if plan.sites.contains_key(name) && state.sites[name].open > 0 {
                    continue;
                }
                let length = state.sites[name].waiting[share].len().min(self.per_site);
                if !(0..length).all(|_| self.make_room(state, &mut plan, name, share)) {
                    break;
                }
            }
        }

        for id in plan.close {
            state.close(id);
        }
        plan.steps
    }

    /// Plan the place of one that waits for `name` and `share`: nothing to do if there is room,
    /// else one connection to close. `false` if neither is possible.
    fn make_room(
        &self,
        state: &State,
        plan: &mut Plan,
        name: &Target,
        share: &Option<Share>,
    ) -> bool {
        plan.steps += 1;
        loop {
            let site_full = plan.sites.get(name).is_some_and(|&n| n >= self.per_site);
            let share_full = plan.shares.get(share).is_some_and(|&n| n >= self.per_share);
            if !site_full && !share_full && plan.free > 0 && plan.live < self.total {
                plan.free -= 1;
                plan.live += 1;
                *plan.sites.entry(name.clone()).or_default() += 1;
                *plan.shares.entry(share.clone()).or_default() += 1;
                return true;
            }
            let spare = plan.spare.iter().position(|id| {
                let open = &state.open[id];
                (!site_full || open.site == *name) && (!share_full || open.share == *share)
            });
            let id = if let Some(at) = spare {
                plan.spare.remove(at)
            } else if !site_full && !share_full {
                // Only the bound on all holds this one back: what is over a share goes. One that
                // waits for its own share or a full site cancels nothing that is busy for it.
                let Some(id) = self.over_a_share(state, plan) else {
                    return false;
                };
                id
            } else {
                return false;
            };
            self.plan_to_close(state, plan, id);
        }
    }

    /// Whether the site or the share that a connection counts for is over its bound, and so is
    /// the share of every other tab that has a request on it: what a tab within its share has
    /// on it is not cut for another, and a request of another tab does not keep it for good.
    fn is_over(&self, plan: &Plan, open: &Open) -> bool {
        let share_is_over = |share: &Option<Share>| {
            let own = plan.shares.get(share).copied().unwrap_or(0);
            let guest = plan.guests.get(share).copied().unwrap_or(0);
            own + guest > self.per_share
        };
        (plan.sites[&open.site] > self.per_site || share_is_over(&open.share)) &&
            open.guests().all(share_is_over)
    }

    /// The first busy connection that is still over a share, as the plan stands.
    fn over_a_share(&self, state: &State, plan: &Plan) -> Option<u64> {
        plan.over
            .iter()
            .copied()
            .find(|id| self.is_over(plan, &state.open[id]))
    }

    /// The same for the page of a tab, for which a busy connection is closed if it must be.
    fn make_room_for_a_page(&self, state: &State, plan: &mut Plan, page: &Waiting) -> bool {
        if plan.live >= self.total {
            let victim = if !plan.spare.is_empty() {
                Some(plan.spare.remove(0))
            } else if page.since.elapsed() < LEAST_IDLE + LOOK_AGAIN &&
                state
                    .open
                    .values()
                    .any(|open| !open.closer.is_closing() && open.is_idle())
            {
                // One has only just become idle, and can be closed in a moment. Not waited for
                // longer: there may always be another one like that.
                None
            } else {
                // What is over a share goes before the work of a tab that is within its own.
                self.over_a_share(state, plan).or_else(|| {
                    state
                        .open
                        .iter()
                        .filter(|(id, open)| !open.closer.is_closing() && !plan.close.contains(id))
                        .min_by_key(|&(&id, open)| {
                            (
                                open.serves_a_download(),
                                open.serves_a_page(),
                                open.is_idle(),
                                id,
                            )
                        })
                        .map(|(&id, _)| id)
                })
            };
            let Some(victim) = victim else {
                return false;
            };
            self.plan_to_close(state, plan, victim);
        }
        plan.free = plan.free.saturating_sub(1);
        plan.live += 1;
        *plan.sites.entry(page.site.clone()).or_default() += 1;
        *plan.shares.entry(page.share.clone()).or_default() += 1;
        true
    }

    fn plan_to_close(&self, state: &State, plan: &mut Plan, id: u64) {
        let open = &state.open[&id];
        plan.live -= 1;
        // Room below the bound for the others appears only under the places kept for pages.
        if plan.live < self.total - self.for_pages {
            plan.free += 1;
        }
        if let Some(count) = plan.sites.get_mut(&open.site) {
            *count -= 1;
        }
        if let Some(count) = plan.shares.get_mut(&open.share) {
            *count -= 1;
        }
        for guest in open.guests() {
            if let Some(count) = plan.guests.get_mut(guest) {
                *count -= 1;
            }
        }
        plan.over.retain(|&over| over != id);
        plan.close.push(id);
    }

    /// Look the queue over every [`LOOK_AGAIN`], for as long as this is polled. Every waiting
    /// connection polls this, and one at a time does the work; if that one leaves the queue,
    /// the next takes over, at the time the look is due.
    async fn look_again(&self) {
        let mut due = self.due.lock().await;
        loop {
            tokio::time::sleep_until((*due).into()).await;
            {
                let mut state = self.state.lock();
                #[cfg(test)]
                {
                    state.looks += 1;
                }
                self.reclaim(&mut state);
            }
            *due = Instant::now() + LOOK_AGAIN;
        }
    }

    #[cfg(test)]
    async fn place(self: Arc<Self>, site: Target) -> Place {
        self.place_for(site, Asker::default()).await
    }

    /// Tell every open connection to end, as when one of them has to make room.
    #[cfg(test)]
    pub(crate) fn close_all(&self) {
        let mut state = self.state.lock();
        let open: Vec<u64> = state.open.keys().copied().collect();
        for id in open {
            state.close(id);
        }
    }

    /// Wait for a place for a connection to `site`. Dropping the future gives up the wait.
    pub(crate) async fn place_for(self: Arc<Self>, site: Target, asker: Asker) -> Place {
        let (admitted, mut wait) = oneshot::channel();
        let id = {
            let mut state = self.state.lock();
            state.next_id += 1;
            let id = state.next_id;
            self.enqueue(&mut state, id, &site, &asker, admitted);
            self.admit(&mut state);
            self.reclaim(&mut state);
            id
        };
        let mut queued = Queued {
            limits: self.clone(),
            id,
            site,
            share: asker.share,
            taken: false,
        };
        tokio::select! {
            biased;
            _ = &mut wait => {},
            () = self.look_again() => {},
        }
        queued.taken = true;
        let closer = self.state.lock().open[&id].closer.clone();
        Place {
            limits: self,
            id,
            closer,
        }
    }

    /// Take a connection out, whether it has a place or still waits for one.
    fn give_back(&self, id: u64, waits_for: Option<(&Target, &Option<Share>)>) {
        let mut state = self.state.lock();
        if let Some(open) = state.open.remove(&id) {
            state.change(
                &open.site,
                &open.share,
                self.per_site,
                self.per_share,
                |site, held| {
                    site.open -= 1;
                    held.open -= 1;
                },
            );
        } else if state.pages.remove(&id).is_none() &&
            let Some((name, share)) = waits_for
        {
            state.change(name, share, self.per_site, self.per_share, |site, _| {
                if let Some(queue) = site.waiting.get_mut(share) {
                    queue.remove(&id);
                }
            });
        }
        self.admit(&mut state);
    }
}

/// A wait for a place, which leaves the queue if it is dropped.
struct Queued {
    limits: Arc<ConnectionLimits>,
    id: u64,
    site: Target,
    share: Option<Share>,
    taken: bool,
}

impl Drop for Queued {
    fn drop(&mut self) {
        if !self.taken {
            self.limits
                .give_back(self.id, Some((&self.site, &self.share)));
        }
    }
}

/// One of the open connections that the bound allows.
pub(crate) struct Place {
    limits: Arc<ConnectionLimits>,
    id: u64,
    closer: Arc<Closer>,
}

impl Place {
    /// Ready when the connection was told to close: what is not reading it yet has to look.
    pub(crate) async fn closed(&self) {
        std::future::poll_fn(|cx| {
            self.closer.reader.register(cx.waker());
            if self.closer.is_closing() {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await
    }

    pub(crate) fn handle(&self) -> ConnectionHandle {
        ConnectionHandle {
            limits: self.limits.clone(),
            id: self.id,
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.limits.give_back(self.id, None);
    }
}

/// Names a connection without keeping it open. hyper carries it with the connection.
#[derive(Clone)]
pub(crate) struct ConnectionHandle {
    limits: Arc<ConnectionLimits>,
    id: u64,
}

impl ConnectionHandle {
    /// The connection is set up: from now on it is idle when no request is on it.
    pub(crate) fn established(&self) {
        if let Some(open) = self.limits.state.lock().open.get_mut(&self.id) {
            open.idle_since.get_or_insert_with(Instant::now);
        }
    }

    /// Closes the connection, with whatever is on it: a read finds its end, a write fails.
    pub(crate) fn close(&self) {
        if let Some(open) = self.limits.state.lock().open.get(&self.id) {
            open.closer.close();
        }
    }

    pub(crate) fn begin_request(&self, asker: Asker) -> RequestOn {
        let mut state = self.limits.state.lock();
        state.next_id += 1;
        let serial = state.next_id;
        if let Some(open) = state.open.get_mut(&self.id) {
            open.requests.push((serial, asker));
        }
        RequestOn(self.clone(), serial)
    }
}

/// A request is on a connection while this lives.
pub(crate) struct RequestOn(ConnectionHandle, u64);

impl Drop for RequestOn {
    fn drop(&mut self) {
        let handle = &self.0;
        if let Some(open) = handle.limits.state.lock().open.get_mut(&handle.id) {
            open.requests.retain(|&(serial, _)| serial != self.1);
            open.idle_since = Some(Instant::now());
        }
    }
}

/// The body of a response, which keeps its connection marked as in use until it ends.
pub(crate) struct TrackedBody {
    body: Incoming,
    request: Option<RequestOn>,
}

impl Body for TrackedBody {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let frame = Pin::new(&mut self.body).poll_frame(cx);
        if matches!(frame, Poll::Ready(None | Some(Err(_)))) || self.body.is_end_stream() {
            self.request = None;
        }
        frame
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

/// Follow which connection a request of hyper-util's client is on. `captured` is that request's
/// [`hyper_util::client::legacy::connect::capture_connection`].
pub(crate) async fn track<E>(
    response: impl Future<Output = Result<Response<Incoming>, E>>,
    captured: CaptureConnection,
    asker: Asker,
) -> Result<Response<TrackedBody>, E> {
    let mut response = std::pin::pin!(response);
    let mut on: Option<(u64, RequestOn)> = None;
    let response = std::future::poll_fn(|cx| {
        let polled = response.as_mut().poll(cx);
        // hyper-util names the connection before it puts the request on it, in the same poll. It
        // names another one if it has to try again.
        let mut extras = http::Extensions::new();
        if let Some(connected) = captured.connection_metadata().as_ref() {
            connected.get_extras(&mut extras);
        }
        if let Some(handle) = extras.get::<ConnectionHandle>() &&
            on.as_ref().is_none_or(|(id, _)| *id != handle.id)
        {
            on = Some((handle.id, handle.begin_request(asker.clone())));
        }
        polled
    })
    .await?;
    Ok(response.map(|body| TrackedBody {
        request: on
            .map(|(_, request)| request)
            .filter(|_| !body.is_end_stream()),
        body,
    }))
}

/// A stream that holds a place for as long as it is open.
pub struct Counted<T> {
    stream: T,
    place: Place,
}

impl<T> Counted<T> {
    pub(crate) fn new(stream: T, place: Place) -> Self {
        Self { stream, place }
    }

    pub(crate) fn handle(&self) -> ConnectionHandle {
        self.place.handle()
    }
}

impl<T: Connection> Connection for Counted<T> {
    fn connected(&self) -> Connected {
        self.stream.connected()
    }
}

fn closed_here() -> io::Error {
    io::Error::new(
        io::ErrorKind::BrokenPipe,
        "an idle connection was closed to make room",
    )
}

impl<T: AsyncRead + Unpin> AsyncRead for Counted<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        // Registered first, so that no call to close is lost.
        self.place.closer.reader.register(cx.waker());
        if self.place.closer.is_closing() {
            // Nothing read: the end of the stream.
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Counted<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.place.closer.writer.register(cx.waker());
        if self.place.closer.is_closing() {
            return Poll::Ready(Err(closed_here()));
        }
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        self.place.closer.writer.register(cx.waker());
        if self.place.closer.is_closing() {
            return Poll::Ready(Err(closed_here()));
        }
        Pin::new(&mut self.stream).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.place.closer.writer.register(cx.waker());
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use servo_base::id::{PipelineNamespace, PipelineNamespaceId};

    use super::*;

    fn run(test: impl Future<Output = ()>) {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(test);
    }

    async fn place(limits: &Arc<ConnectionLimits>, site: &str) -> Option<Place> {
        let wait = limits.clone().place(site.into());
        tokio::time::timeout(Duration::from_millis(600), wait)
            .await
            .ok()
    }

    #[test]
    fn the_bound_follows_the_limit_on_descriptors() {
        assert_eq!(most_for(None), 256);
        assert_eq!(most_for(Some(8192)), 256);
        assert_eq!(most_for(Some(u64::MAX)), 256);
        assert_eq!(most_for(Some(1024)), 128);
        assert_eq!(most_for(Some(64)), 16);
    }

    #[test]
    fn names_of_one_domain_are_one_site() {
        assert_eq!(site_of("a.example.com"), site_of("B.Example.com."));
        assert_ne!(site_of("example.com"), site_of("example.org"));
        assert_ne!(site_of("one.co.uk"), site_of("two.co.uk"));
        assert_ne!(site_of("127.0.0.1"), site_of("192.0.2.1"));
        assert_eq!(&*site_of("[::1]"), "::1");
    }

    #[test]
    fn a_site_leaves_room_and_its_wait_holds_nobody_back() {
        run(async {
            let limits = ConnectionLimits::new(3, 2);
            let _first = place(&limits, "a").await.unwrap();
            let second = place(&limits, "a").await.unwrap();
            let waiting = tokio::spawn(limits.clone().place("a".into()));
            tokio::task::yield_now().await;
            let _other = place(&limits, "b").await.unwrap();
            assert_eq!(limits.open(), 3);
            assert!(!waiting.is_finished());
            drop(second);
            waiting.await.unwrap();
        });
    }

    #[test]
    fn the_oldest_idle_connection_is_closed_first_and_only_it() {
        run(async {
            let limits = ConnectionLimits::new(3, 3);
            let busy = place(&limits, "a").await.unwrap();
            let older = place(&limits, "b").await.unwrap();
            let newer = place(&limits, "c").await.unwrap();
            busy.handle().established();
            let _request = busy.handle().begin_request(Asker::default());
            older.handle().established();
            tokio::time::sleep(Duration::from_millis(5)).await;
            newer.handle().established();
            let waiting = tokio::spawn(limits.clone().place("d".into()));
            tokio::time::sleep(Duration::from_millis(600)).await;
            assert!(older.closer.is_closing());
            assert!(!newer.closer.is_closing());
            assert!(!busy.closer.is_closing());
            assert!(!waiting.is_finished(), "the place is still taken");
            drop(older);
            waiting.await.unwrap();
        });
    }

    #[test]
    fn a_full_site_closes_its_own_idle_connection() {
        run(async {
            let limits = ConnectionLimits::new(10, 1);
            let other = place(&limits, "b").await.unwrap();
            other.handle().established();
            tokio::time::sleep(Duration::from_millis(5)).await;
            let own = place(&limits, "a").await.unwrap();
            own.handle().established();
            assert!(place(&limits, "a").await.is_none());
            assert!(own.closer.is_closing());
            assert!(!other.closer.is_closing());
        });
    }

    #[test]
    fn a_connection_in_setup_and_one_just_used_are_left_alone() {
        run(async {
            let limits = ConnectionLimits::new(2, 2);
            let in_setup = place(&limits, "a").await.unwrap();
            let used = place(&limits, "b").await.unwrap();
            used.handle().established();
            tokio::time::sleep(LEAST_IDLE).await;
            // The idle time counts from the end of the last request.
            drop(used.handle().begin_request(Asker::default()));
            let wait = limits.clone().place("c".into());
            assert!(
                tokio::time::timeout(Duration::from_millis(50), wait)
                    .await
                    .is_err()
            );
            assert!(!used.closer.is_closing());
            assert!(!in_setup.closer.is_closing());
        });
    }

    #[test]
    fn a_wait_that_is_given_up_leaves_no_trace() {
        run(async {
            let limits = ConnectionLimits::new(1, 1);
            let first = place(&limits, "a").await.unwrap();
            assert!(place(&limits, "b").await.is_none());
            assert_eq!(limits.waiting(), 0);

            // Admitted, and given up before it saw that.
            let mut wait = Box::pin(limits.clone().place("b".into()));
            let first_poll = std::future::poll_fn(|cx| Poll::Ready(wait.as_mut().poll(cx)));
            assert!(first_poll.await.is_pending());
            drop(first);
            assert_eq!(limits.open(), 1);
            drop(wait);
            assert_eq!(limits.open(), 0);
        });
    }

    /// Put `count` into the queue without a task for each, for the sites that `site` names.
    fn queue(limits: &ConnectionLimits, count: usize, site: impl Fn(usize) -> String) {
        let mut state = limits.state.lock();
        for index in 0..count {
            let (admitted, _) = oneshot::channel();
            state.next_id += 1;
            let id = state.next_id;
            limits.enqueue(
                &mut state,
                id,
                &site(index).as_str().into(),
                &Asker::default(),
                admitted,
            );
        }
    }

    /// `limits.total` connections, shared by four sites, and those four.
    async fn full(limits: &Arc<ConnectionLimits>) -> Vec<Place> {
        let mut held = Vec::new();
        for index in 0..limits.total {
            held.push(
                place(limits, ["a", "b", "c", "d"][index % 4])
                    .await
                    .unwrap(),
            );
        }
        held
    }

    #[test]
    fn a_look_over_a_long_queue_costs_no_more_than_over_a_short_one() {
        run(async {
            // Four full sites, and 10,000 more for them: one pass over what is open.
            let limits = ConnectionLimits::new(256, 64);
            let _held = full(&limits).await;
            queue(&limits, 10_000, |index| {
                ["a", "b", "c", "d"][index % 4].into()
            });
            let steps = limits.reclaim(&mut limits.state.lock());
            assert!(steps <= 2 * 256, "{steps} steps");

            // 10,000 sites wait, and every connection is idle: all are closed for them.
            let limits = ConnectionLimits::new(256, 64);
            let held = full(&limits).await;
            for place in &held {
                place.handle().established();
            }
            tokio::time::sleep(LEAST_IDLE).await;
            queue(&limits, 10_000, |index| format!("site{index}"));
            let steps = limits.reclaim(&mut limits.state.lock());
            assert!(steps <= 4 * 256, "{steps} steps");
            assert!(held.iter().all(|place| place.closer.is_closing()));

            // Those that are closing count as free: the next look takes no more.
            let steps = limits.reclaim(&mut limits.state.lock());
            assert!(steps <= 3 * 256, "{steps} steps");
        });
    }

    #[test]
    fn only_as_many_are_closed_as_can_be_used() {
        run(async {
            let limits = ConnectionLimits::new(8, 2);
            let held = full(&limits).await;
            for place in &held {
                place.handle().established();
            }
            tokio::time::sleep(LEAST_IDLE).await;
            // One full site waits with three, two new sites with one each.
            queue(&limits, 3, |_| "a".into());
            queue(&limits, 2, |index| format!("site{index}"));
            limits.reclaim(&mut limits.state.lock());
            limits.reclaim(&mut limits.state.lock());
            let closing = held.iter().filter(|place| place.closer.is_closing());
            // Its two own for the full site, and one for each new one.
            assert_eq!(closing.count(), 4);
        });
    }

    #[test]
    fn the_queue_is_looked_over_by_one_and_not_by_each() {
        run(async {
            let limits = ConnectionLimits::new(1, 1);
            let _first = place(&limits, "a").await.unwrap();
            let waiting: Vec<_> = (0..50)
                .map(|_| tokio::spawn(limits.clone().place("b".into())))
                .collect();
            tokio::time::sleep(LOOK_AGAIN * 4).await;
            let looks = limits.state.lock().looks;
            assert!((2..=6).contains(&looks), "{looks} looks");
            waiting.iter().for_each(|wait| wait.abort());
        });
    }

    #[test]
    fn another_takes_over_the_looking_when_the_one_that_did_it_leaves() {
        run(async {
            let limits = ConnectionLimits::new(1, 1);
            let busy = place(&limits, "a").await.unwrap();
            busy.handle().established();
            let request = busy.handle().begin_request(Asker::default());
            // Each leaves before a whole wait of its own would be over: the looks go on.
            let mut waiting = tokio::spawn(limits.clone().place("b".into()));
            for _ in 0..8 {
                tokio::time::sleep(LOOK_AGAIN / 2).await;
                let next = tokio::spawn(limits.clone().place("b".into()));
                tokio::task::yield_now().await;
                waiting.abort();
                waiting = next;
            }
            let looks = limits.state.lock().looks;
            assert!(looks >= 3, "{looks} looks");

            // The last one did not do the looking until now. It finds what has become idle.
            let last = tokio::spawn(limits.clone().place("b".into()));
            tokio::task::yield_now().await;
            waiting.abort();
            let _ = waiting.await;
            drop(request);
            tokio::time::sleep(LEAST_IDLE + LOOK_AGAIN * 3).await;
            assert!(busy.closer.is_closing());
            last.abort();
        });
    }

    #[test]
    fn a_wait_that_is_given_up_is_taken_out_of_the_queue() {
        run(async {
            let limits = ConnectionLimits::new(1, 1);
            let first = place(&limits, "a").await.unwrap();
            let second = tokio::spawn(limits.clone().place("b".into()));
            tokio::task::yield_now().await;
            let third = tokio::spawn(limits.clone().place("c".into()));
            tokio::task::yield_now().await;
            assert_eq!(limits.waiting(), 2);
            second.abort();
            let _ = second.await;
            assert_eq!(limits.waiting(), 1);
            drop(first);
            third.await.unwrap();
        });
    }

    fn of(share: &str) -> Asker {
        Asker {
            share: Some(Share::Site(share.into())),
            ..Default::default()
        }
    }

    fn page(share: &str) -> Asker {
        Asker {
            own_page: true,
            ..of(share)
        }
    }

    async fn place_of(limits: &Arc<ConnectionLimits>, site: &str, asker: Asker) -> Option<Place> {
        let wait = limits.clone().place_for(site.into(), asker);
        tokio::time::timeout(Duration::from_millis(600), wait)
            .await
            .ok()
    }

    #[test]
    fn a_share_leaves_room_and_its_wait_holds_nobody_back() {
        run(async {
            let limits = ConnectionLimits::with_shares(4, 4, 2, 0);
            let _first = place_of(&limits, "a", of("one")).await.unwrap();
            let second = place_of(&limits, "b", of("one")).await.unwrap();
            let waiting = tokio::spawn(limits.clone().place_for("c".into(), of("one")));
            tokio::task::yield_now().await;
            // Another share gets a place for the same site.
            let _other = place_of(&limits, "c", of("two")).await.unwrap();
            assert_eq!((limits.open(), limits.waiting()), (3, 1));
            drop(second);
            waiting.await.unwrap();
        });
    }

    #[test]
    fn a_full_share_closes_its_own_idle_connection() {
        run(async {
            let limits = ConnectionLimits::with_shares(10, 10, 1, 0);
            let other = place_of(&limits, "a", of("two")).await.unwrap();
            other.handle().established();
            tokio::time::sleep(Duration::from_millis(5)).await;
            let own = place_of(&limits, "b", of("one")).await.unwrap();
            own.handle().established();
            assert!(place_of(&limits, "c", of("one")).await.is_none());
            assert!(own.closer.is_closing());
            assert!(!other.closer.is_closing());
        });
    }

    #[test]
    fn places_are_kept_for_the_pages_of_tabs() {
        run(async {
            let limits = ConnectionLimits::with_shares(3, 1, 1, 1);
            let _first = place_of(&limits, "a", of("one")).await.unwrap();
            let _second = place_of(&limits, "b", of("two")).await.unwrap();
            assert!(place_of(&limits, "c", of("three")).await.is_none());
            // Its site and its share are both full.
            let _page = place_of(&limits, "a", page("one")).await.unwrap();
            assert_eq!(limits.open(), 3);
        });
    }

    #[test]
    fn a_page_closes_other_work_before_an_older_page() {
        run(async {
            let limits = ConnectionLimits::with_shares(2, 2, 2, 0);
            let older_page = place_of(&limits, "a", page("one")).await.unwrap();
            let work = place_of(&limits, "b", of("one")).await.unwrap();
            let waiting = tokio::spawn(limits.clone().place_for("c".into(), page("two")));
            tokio::time::sleep(LOOK_AGAIN * 3).await;
            assert!(work.closer.is_closing());
            assert!(!older_page.closer.is_closing(), "one is enough");
            drop(work);
            let newer = waiting.await.unwrap();

            // Only pages are left: the oldest of them goes.
            let waiting = tokio::spawn(limits.clone().place_for("d".into(), page("three")));
            tokio::time::sleep(LOOK_AGAIN * 3).await;
            assert!(older_page.closer.is_closing());
            assert!(!newer.closer.is_closing());
            waiting.abort();
        });
    }

    #[test]
    fn a_page_waits_for_a_connection_that_has_only_just_become_idle() {
        run(async {
            let limits = ConnectionLimits::with_shares(2, 2, 2, 0);
            let busy = place_of(&limits, "a", of("one")).await.unwrap();
            let idle = place_of(&limits, "b", of("one")).await.unwrap();
            idle.handle().established();
            let waiting = tokio::spawn(limits.clone().place_for("c".into(), page("two")));
            tokio::task::yield_now().await;
            assert!(!busy.closer.is_closing());
            assert!(!idle.closer.is_closing());
            tokio::time::sleep(LEAST_IDLE + LOOK_AGAIN * 3).await;
            assert!(idle.closer.is_closing());
            assert!(!busy.closer.is_closing());
            waiting.abort();
        });
    }

    #[test]
    fn a_page_does_not_wait_for_ever_for_one_to_stay_idle() {
        run(async {
            let limits = ConnectionLimits::with_shares(2, 2, 2, 0);
            let busy = place_of(&limits, "a", of("one")).await.unwrap();
            let flapping = place_of(&limits, "b", of("one")).await.unwrap();
            flapping.handle().established();
            let handle = flapping.handle();
            let requests = tokio::spawn(async move {
                loop {
                    drop(handle.begin_request(of("one")));
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            });
            let waiting = tokio::spawn(limits.clone().place_for("c".into(), page("two")));
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert!(busy.closer.is_closing());
            assert!(!flapping.closer.is_closing());
            requests.abort();
            waiting.abort();
        });
    }

    /// Four connections made for pages of one tab, each with a request on it that is no page.
    async fn over(limits: &Arc<ConnectionLimits>, sites: [&str; 4]) -> Vec<(Place, RequestOn)> {
        let mut held = Vec::new();
        for site in sites {
            let connection = place_of(limits, site, page("one")).await.unwrap();
            connection.handle().established();
            let request = connection.handle().begin_request(of("one"));
            held.push((connection, request));
        }
        held
    }

    fn closing(held: &[(Place, RequestOn)]) -> Vec<bool> {
        held.iter()
            .map(|(place, _)| place.closer.is_closing())
            .collect()
    }

    #[test]
    fn what_is_over_a_share_gives_way_when_others_wait() {
        run(async {
            let limits = ConnectionLimits::with_shares(4, 4, 2, 0);
            let held = over(&limits, ["a", "b", "c", "d"]).await;
            // The tab's own wait closes nothing that is busy, and nobody else waits.
            assert!(place_of(&limits, "e", of("one")).await.is_none());
            assert_eq!(closing(&held), [false; 4]);
            let waiting = tokio::spawn(limits.clone().place_for("e".into(), of("two")));
            tokio::time::sleep(LOOK_AGAIN * 3).await;
            assert_eq!(closing(&held), [true, false, false, false]);
            waiting.abort();

            // No more than are over, however many wait.
            let waiting: Vec<_> = ["e", "f", "g"]
                .map(|site| tokio::spawn(limits.clone().place_for(site.into(), of(site))))
                .into();
            tokio::time::sleep(LOOK_AGAIN * 3).await;
            assert_eq!(closing(&held), [true, true, false, false]);
            waiting.iter().for_each(|wait| wait.abort());
        });
    }

    #[test]
    fn what_is_over_the_share_of_a_site_gives_way_too() {
        run(async {
            let limits = ConnectionLimits::with_shares(4, 2, 4, 0);
            let held = over(&limits, ["a"; 4]).await;
            // One for the same site cancels nothing: the site stays full.
            assert!(place_of(&limits, "a", of("two")).await.is_none());
            assert_eq!(closing(&held), [false; 4]);
            let waiting = tokio::spawn(limits.clone().place_for("b".into(), of("two")));
            tokio::time::sleep(LOOK_AGAIN * 3).await;
            assert_eq!(closing(&held), [true, false, false, false]);
            waiting.abort();
        });
    }

    /// With the share of a destination filled below one site, a page of another connects there.
    #[test]
    fn a_destination_is_counted_for_each_site_at_the_top() {
        run(async {
            let below = |top: &str| Asker {
                top: Some(PageSite::from_origin(
                    &servo_url::ServoUrl::parse(top).unwrap().origin(),
                )),
                ..of(top)
            };
            let limits = ConnectionLimits::with_shares(8, 2, 8, 0);
            let place = async |asker: Asker| {
                let wait = limits
                    .clone()
                    .place_for(Target::of("www.c.test", &asker), asker);
                tokio::time::timeout(Duration::from_millis(600), wait)
                    .await
                    .ok()
            };
            let _first = place(below("https://a.test/")).await.unwrap();
            let _second = place(below("https://a.test/")).await.unwrap();
            assert!(place(below("https://a.test/")).await.is_none());
            let _other = place(below("https://b.test/")).await.unwrap();
        });
    }

    #[test]
    fn a_page_is_not_closed_for_being_over_a_share() {
        run(async {
            let limits = ConnectionLimits::with_shares(2, 2, 1, 0);
            let first = place_of(&limits, "a", page("one")).await.unwrap();
            let second = place_of(&limits, "b", page("one")).await.unwrap();
            let _requests = [
                first.handle().begin_request(page("one")),
                second.handle().begin_request(page("one")),
            ];
            assert!(place_of(&limits, "c", of("two")).await.is_none());
            assert!(!first.closer.is_closing());
            assert!(!second.closer.is_closing());
        });
    }

    /// An asker whose answer became a download.
    fn download(asker: Asker) -> Asker {
        let cancel = Arc::new(CancellationListener::default());
        cancel.keep_for_download();
        Asker {
            cancel: Some(cancel),
            ..asker
        }
    }

    #[test]
    fn downloads_beyond_a_share_give_way_when_others_wait() {
        run(async {
            let limits = ConnectionLimits::with_shares(4, 4, 2, 0);
            let mut held = Vec::new();
            for site in ["a", "b", "c", "d"] {
                let connection = place_of(&limits, site, page("one")).await.unwrap();
                connection.handle().established();
                let request = connection.handle().begin_request(download(page("one")));
                held.push((connection, request));
            }
            let waiting = tokio::spawn(limits.clone().place_for("e".into(), of("two")));
            tokio::time::sleep(LOOK_AGAIN * 3).await;
            assert_eq!(closing(&held), [true, false, false, false]);
            waiting.abort();
        });
    }

    #[test]
    fn a_download_is_the_last_of_what_is_over_a_share() {
        run(async {
            let limits = ConnectionLimits::with_shares(4, 4, 2, 0);
            let mut held = Vec::new();
            for site in ["a", "b", "c", "d"] {
                let connection = place_of(&limits, site, page("one")).await.unwrap();
                connection.handle().established();
                let asker = if site == "a" {
                    download(of("one"))
                } else {
                    of("one")
                };
                let request = connection.handle().begin_request(asker);
                held.push((connection, request));
            }
            let waiting = tokio::spawn(limits.clone().place_for("e".into(), of("two")));
            tokio::time::sleep(LOOK_AGAIN * 3).await;
            assert_eq!(closing(&held), [false, true, false, false]);
            waiting.abort();
        });
    }

    #[test]
    fn a_page_closes_what_is_over_a_share_before_the_work_of_another_tab() {
        run(async {
            let limits = ConnectionLimits::with_shares(5, 5, 2, 0);
            let other = place_of(&limits, "x", of("two")).await.unwrap();
            other.handle().established();
            let _work = other.handle().begin_request(of("two"));
            let held = over(&limits, ["a", "b", "c", "d"]).await;
            let waiting = tokio::spawn(limits.clone().place_for("e".into(), page("three")));
            tokio::time::sleep(LOOK_AGAIN * 3).await;
            assert!(!other.closer.is_closing());
            assert_eq!(closing(&held), [true, false, false, false]);
            waiting.abort();
        });
    }

    #[test]
    fn work_of_another_tab_is_not_closed_for_a_share_that_is_over() {
        run(async {
            let limits = ConnectionLimits::with_shares(4, 4, 2, 0);
            let mut held = Vec::new();
            for site in ["a", "b", "c", "d"] {
                let connection = place_of(&limits, site, page("one")).await.unwrap();
                connection.handle().established();
                held.push(connection);
            }
            // The pool put a request of tab two on the oldest.
            let _guests = [0; 3].map(|_| held[0].handle().begin_request(of("two")));
            let handles = [1, 2, 3].map(|index| held[index].handle());
            let _own = handles.map(|handle| handle.begin_request(of("one")));
            let waiting = tokio::spawn(limits.clone().place_for("e".into(), of("three")));
            tokio::time::sleep(LOOK_AGAIN * 3).await;
            assert!(!held[0].closer.is_closing());
            assert!(held[1].closer.is_closing());
            waiting.abort();
        });
    }

    #[test]
    fn another_tab_on_its_connections_does_not_keep_a_share_over_for_good() {
        run(async {
            let limits = ConnectionLimits::with_shares(4, 4, 2, 0);
            let mut held = Vec::new();
            for site in ["a", "b", "c", "d"] {
                let connection = place_of(&limits, site, page("one")).await.unwrap();
                connection.handle().established();
                held.push(connection);
            }
            // The pool put a request of tab two on each: two's own share counts none of them.
            let _guests: Vec<_> = held
                .iter()
                .map(|connection| connection.handle().begin_request(of("two")))
                .collect();
            let waiting = tokio::spawn(limits.clone().place_for("e".into(), of("three")));
            tokio::time::sleep(LOOK_AGAIN * 3).await;
            assert!(held[0].closer.is_closing());
            assert!(!held[3].closer.is_closing());
            waiting.abort();
        });
    }

    #[test]
    fn another_tab_that_is_back_within_its_share_keeps_the_rest() {
        run(async {
            let limits = ConnectionLimits::with_shares(4, 4, 2, 0);
            let mut held = Vec::new();
            for site in ["a", "b", "c", "d"] {
                let connection = place_of(&limits, site, page("one")).await.unwrap();
                held.push(connection);
            }
            // Two need a place before any can be closed, so that one look finds both.
            let first = tokio::spawn(limits.clone().place_for("e".into(), of("three")));
            let second = tokio::spawn(limits.clone().place_for("f".into(), of("three")));
            tokio::time::sleep(LOOK_AGAIN).await;
            for connection in &held {
                connection.handle().established();
            }
            let _guests = [0, 1, 2].map(|index| held[index].handle().begin_request(of("two")));
            let _own = held[3].handle().begin_request(of("one"));
            // After the oldest, tab two is within its share again.
            tokio::time::sleep(LOOK_AGAIN * 3).await;
            let closed: Vec<_> = held.iter().map(|place| place.closer.is_closing()).collect();
            assert_eq!(closed, [true, false, false, true]);
            first.abort();
            second.abort();
        });
    }

    #[test]
    fn a_download_is_no_request_of_a_gone_page() {
        run(async {
            let limits = ConnectionLimits::new(1, 1);
            let pipeline = servo_base::id::TEST_PIPELINE_ID;
            let connection = place_of(&limits, "a", of("one")).await.unwrap();
            let _request = connection.handle().begin_request(download(Asker {
                pipeline: Some(pipeline),
                ..page("one")
            }));
            limits
                .state
                .lock()
                .gone
                .insert(pipeline, Instant::now() - GONE_GRACE);
            assert!(place_of(&limits, "b", of("two")).await.is_none());
            assert!(!connection.closer.is_closing());
        });
    }

    #[test]
    fn a_download_is_the_last_that_a_page_closes() {
        run(async {
            let limits = ConnectionLimits::with_shares(2, 2, 2, 0);
            let older = place_of(&limits, "a", page("one")).await.unwrap();
            let _download = older.handle().begin_request(download(page("one")));
            let newer = place_of(&limits, "b", page("one")).await.unwrap();
            let waiting = tokio::spawn(limits.clone().place_for("c".into(), page("two")));
            tokio::time::sleep(LOOK_AGAIN * 3).await;
            assert!(newer.closer.is_closing());
            assert!(!older.closer.is_closing());
            waiting.abort();
        });
    }

    #[test]
    fn the_pages_that_are_gone_have_a_bound() {
        let limits = ConnectionLimits::new(1, 1);
        PipelineNamespace::install(PipelineNamespaceId(4323));
        let first = PipelineId::new();
        limits.page_gone(first);
        for _ in 0..MOST_GONE_PAGES {
            limits.page_gone(PipelineId::new());
        }
        assert_eq!(limits.state.lock().gone.len(), MOST_GONE_PAGES);
        assert!(!limits.is_gone(first));
    }

    #[test]
    fn idle_connections_give_way_before_the_requests_of_a_gone_page() {
        run(async {
            let limits = ConnectionLimits::new(3, 3);
            let pipeline = servo_base::id::TEST_PIPELINE_ID;
            let of_the_page = Asker {
                pipeline: Some(pipeline),
                ..of("one")
            };
            let idle = place_of(&limits, "a", of("one")).await.unwrap();
            idle.handle().established();
            // One with a request of another page as well, and one with only that page's.
            let mixed = place_of(&limits, "b", of("one")).await.unwrap();
            let gone = place_of(&limits, "c", of("one")).await.unwrap();
            let _requests = [
                mixed.handle().begin_request(of_the_page.clone()),
                mixed.handle().begin_request(of("one")),
                gone.handle().begin_request(of_the_page),
            ];
            limits.page_gone(pipeline);
            limits
                .state
                .lock()
                .gone
                .insert(pipeline, Instant::now() - GONE_GRACE);
            tokio::time::sleep(LEAST_IDLE).await;
            let first = tokio::spawn(limits.clone().place("d".into()));
            tokio::task::yield_now().await;
            assert!(idle.closer.is_closing());
            assert!(!gone.closer.is_closing());
            let second = tokio::spawn(limits.clone().place("e".into()));
            tokio::task::yield_now().await;
            assert!(gone.closer.is_closing());
            assert!(!mixed.closer.is_closing());
            first.abort();
            second.abort();
        });
    }

    #[test]
    fn only_the_top_page_is_the_page_of_a_tab() {
        use net_traits::blob_url_store::UrlWithBlobClaim;
        use net_traits::request::{
            Destination, InsecureRequestsPolicy, Referrer, RequestBuilder, RequestClient,
            RequestMode,
        };
        use servo_base::id::TEST_WEBVIEW_ID;
        use servo_url::ServoUrl;

        let url = ServoUrl::parse("https://www.example.com/").unwrap();
        let asker_in = |tab, destination, mode, nested| {
            let client = RequestClient {
                preloaded_resources: Default::default(),
                policy_container: Default::default(),
                origin: Origin::Origin(url.origin()),
                is_nested_browsing_context: nested,
                insecure_requests_policy: InsecureRequestsPolicy::DoNotUpgrade,
                upgrade_insecure_navigations_set: Default::default(),
                has_trustworthy_ancestor_origin: false,
                network_partition_key: None,
                top_level_url: None,
            };
            let request = RequestBuilder::new(
                tab,
                UrlWithBlobClaim::from_url_without_having_claimed_blob(url.clone()),
                Referrer::NoReferrer,
            )
            .destination(destination)
            .mode(mode)
            .origin(url.origin())
            .policy_container(Default::default())
            .client(client)
            .build();
            Asker::of(
                &request,
                &NetworkPartition::of_the_browser(),
                Default::default(),
            )
        };
        let asker = |tab, destination, mode| asker_in(tab, destination, mode, false);
        let tab = Some(TEST_WEBVIEW_ID);
        let page = asker(tab, Destination::Document, RequestMode::Navigate);
        assert!(page.own_page);
        assert_eq!(page.share, Some(Share::Tab(TEST_WEBVIEW_ID)));
        assert!(!asker(tab, Destination::IFrame, RequestMode::Navigate).own_page);
        // A frame that goes on by a link.
        assert!(!asker_in(tab, Destination::Document, RequestMode::Navigate, true).own_page);
        assert!(!asker(None, Destination::Document, RequestMode::Navigate).own_page);
        assert!(!asker(tab, Destination::Document, RequestMode::NoCors).own_page);
        assert_eq!(
            asker(None, Destination::Script, RequestMode::NoCors).share,
            Some(Share::Site("example.com".into()))
        );
    }
}
