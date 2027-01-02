// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which pages are embedded in another site, and so get and set no cookies and keep no storage
//! (`docs/design/third-party.md`). A site is a scheme and a registered domain.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, RwLock};
use std::time::{Duration, Instant};

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use servo_base::id::{PipelineId, ScriptEventLoopId};
use servo_config::{pref, prefs};
use servo_url::{ImmutableOrigin, ServoUrl};
use tokio::sync::Notify;

use crate::pub_domains::Site;

/// What the pages above a page are, up to the tab's own page. It is set when the page is made and
/// does not change, whatever the tab shows later.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum Above {
    /// Nothing: the page of a tab.
    #[default]
    Nothing,
    /// Every page above is of this site.
    OneSite(Site),
    /// Pages of more than one site, or of an opaque origin. It names the top one.
    SeveralSites(Site),
}

impl Above {
    /// These pages, and below them one of the origin `origin`.
    pub fn with(&self, origin: &ImmutableOrigin) -> Above {
        let site = Site::from_origin(origin);
        match self {
            Above::Nothing if origin.is_tuple() => Above::OneSite(site),
            Above::Nothing => Above::SeveralSites(site),
            Above::OneSite(top) if *top == site => self.clone(),
            Above::OneSite(top) | Above::SeveralSites(top) => Above::SeveralSites(top.clone()),
        }
    }

    /// Whether what has these pages above it, or is made of them, is of the site of `url` alone.
    pub fn allows(&self, url: &ServoUrl) -> bool {
        self.allows_origin(&url.origin())
    }

    fn allows_origin(&self, origin: &ImmutableOrigin) -> bool {
        match self {
            Above::Nothing => true,
            Above::OneSite(site) => *site == Site::from_origin(origin),
            Above::SeveralSites(_) => false,
        }
    }

    /// The site in the address field.
    fn top(&self) -> Option<&Site> {
        match self {
            Above::Nothing => None,
            Above::OneSite(top) | Above::SeveralSites(top) => Some(top),
        }
    }
}

/// How long an entry is kept after its page is gone: longer than a `keepalive` request of it
/// waits (`network_keepalive_time_after_page_ms`), so that the request still gets its cookies.
const FORGOTTEN_AFTER: Duration = Duration::from_secs(60);

/// How many pages are kept for one script at one scope of a service worker. The worker asks in
/// the name of the page that first registered it; the next few are kept in case that
/// registration failed. A page that registers the same again is forgotten as any other.
const MOST_KEPT_REGISTRANTS: usize = 4;

/// The most pages that are gone and still remembered in the first process. More go at once, the
/// one that went first before the others; a page that is forgotten is refused.
const MOST_GONE_PAGES: usize = 16_384;

/// The pages that registered the service workers of one origin, by scope and script.
type Registrants = FxHashMap<(ServoUrl, ServoUrl), Vec<PipelineId>>;

/// An origin, and whether it is that of private pages: each has service workers of its own.
type RegistrantsKey = (ImmutableOrigin, bool);

#[derive(Default)]
struct Pages {
    above: FxHashMap<PipelineId, Above>,
    /// Those of them that are private pages. Forgotten with the entry in `above`.
    private: FxHashSet<PipelineId>,
    /// In a content process, which is not given the list of excepted sites: the pages that the
    /// first process said an exception holds for. Forgotten with the entry in `above`.
    told_excepted: FxHashSet<PipelineId>,
    /// The pages that are gone, the one that went first at the front.
    gone: VecDeque<(PipelineId, Instant)>,
    /// The pages that registered a service worker of an origin. The worker asks in their name,
    /// also after they are gone, so they are not forgotten.
    registered: FxHashMap<RegistrantsKey, Registrants>,
    /// The pages that have connected to a shared worker of a manager. A shared worker asks in the
    /// name of the page that started it for as long as it runs, so they are not forgotten before
    /// its manager ends.
    connected: FxHashMap<ScriptEventLoopId, FxHashSet<PipelineId>>,
    /// The pages whose time was up while a manager or a registration held them.
    outlived: FxHashSet<PipelineId>,
    /// The bound on `gone`. `None` where a page that is not known is let through: such a
    /// process must not forget a page early.
    most_gone: Option<usize>,
}

impl Pages {
    fn forget(&mut self, now: Instant) {
        while let Some(&(page, at)) = self.gone.front() {
            if now.saturating_duration_since(at) <= FORGOTTEN_AFTER &&
                self.most_gone.is_none_or(|most| self.gone.len() <= most)
            {
                break;
            }
            self.gone.pop_front();
            if self.is_held(page) {
                self.outlived.insert(page);
            } else {
                self.above.remove(&page);
                self.private.remove(&page);
                self.told_excepted.remove(&page);
            }
        }
    }

    fn is_held(&self, page: PipelineId) -> bool {
        self.is_connected(page) || self.is_registrant(page)
    }

    fn is_registrant(&self, page: PipelineId) -> bool {
        self.registered
            .values()
            .flat_map(|registrants| registrants.values())
            .any(|pages| pages.contains(&page))
    }

    /// `pages` are held by one holder less. One that nothing holds any more, and whose time was
    /// up, is forgotten a while from `now`.
    fn let_go(&mut self, pages: impl IntoIterator<Item = PipelineId>, now: Instant) {
        for page in pages {
            if !self.is_held(page) && self.outlived.remove(&page) {
                self.gone.push_back((page, now));
            }
        }
        self.forget(now);
    }

    fn register(&mut self, key: &RegistrantsKey, job: (ServoUrl, ServoUrl), page: PipelineId) {
        let pages = self
            .registered
            .entry(key.clone())
            .or_default()
            .entry(job)
            .or_default();
        if pages.len() < MOST_KEPT_REGISTRANTS && !pages.contains(&page) {
            pages.push(page);
        }
    }

    fn unregister(&mut self, key: &RegistrantsKey, scope: &ServoUrl, now: Instant) {
        let mut removed = Vec::new();
        if let Some(registrants) = self.registered.get_mut(key) {
            registrants.retain(|(registered_scope, _), pages| {
                let keep = registered_scope != scope;
                if !keep {
                    removed.append(pages);
                }
                keep
            });
        }
        self.let_go(removed, now);
    }

    /// The private session has ended, and its service workers with it.
    fn private_session_ended(&mut self, now: Instant) {
        let mut removed = Vec::new();
        self.registered.retain(|(_, is_private), registrants| {
            if *is_private {
                removed.extend(registrants.drain().flat_map(|(_, pages)| pages));
            }
            !*is_private
        });
        self.let_go(removed, now);
    }

    fn pages_that_registered(&self, origin: &ImmutableOrigin) -> Vec<PipelineId> {
        [false, true]
            .into_iter()
            .filter_map(|is_private| self.registered.get(&(origin.clone(), is_private)))
            .flat_map(|registrants| registrants.values().flatten().copied())
            .collect()
    }

    fn is_connected(&self, page: PipelineId) -> bool {
        self.connected.values().any(|pages| pages.contains(&page))
    }

    /// The manager has ended. A page that only it kept is forgotten a while from `now`.
    fn manager_ended(&mut self, manager: ScriptEventLoopId, now: Instant) {
        let pages = self.connected.remove(&manager).unwrap_or_default();
        self.let_go(pages, now);
    }
}

/// The pages that this process knows. In the first process the constellation writes it and the
/// network reads it; a content process knows its own pages.
static PAGES: LazyLock<RwLock<Pages>> = LazyLock::new(Default::default);

/// Whether a page that is not in [`PAGES`] is refused. A constellation says so.
static EVERY_PAGE_IS_NOTED: AtomicBool = AtomicBool::new(false);

/// Told of each page that is noted, for whoever waits for one ([`awaits_note`]).
static NOTED: LazyLock<Notify> = LazyLock::new(Notify::new);

/// What [`note_page`] wakes.
pub fn noted() -> &'static Notify {
    &NOTED
}

/// From now on every page is noted before it asks for anything.
pub fn every_page_is_noted() {
    EVERY_PAGE_IS_NOTED.store(true, Ordering::Relaxed);
    write().most_gone = Some(MOST_GONE_PAGES);
}

fn write() -> std::sync::RwLockWriteGuard<'static, Pages> {
    PAGES
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn read() -> std::sync::RwLockReadGuard<'static, Pages> {
    PAGES
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The pages above `page`, and whether it is a private one. One write: nothing is ever judged by
/// half of it.
pub fn note_page(page: PipelineId, above: Above, private: bool) {
    note_told_page(page, above, private, false);
}

/// [`note_page`] in a content process, which does not have the list of excepted sites:
/// `excepted` is the first process's answer for this page ([`excepts`]).
#[expect(clippy::fn_params_excessive_bools)]
pub fn note_told_page(page: PipelineId, above: Above, private: bool, excepted: bool) {
    fn put(set: &mut FxHashSet<PipelineId>, page: PipelineId, is_in: bool) {
        if is_in {
            set.insert(page);
        } else {
            set.remove(&page);
        }
    }
    {
        let mut pages = write();
        pages.forget(Instant::now());
        pages.above.insert(page, above);
        put(&mut pages.private, page, private);
        put(&mut pages.told_excepted, page, excepted);
    }
    NOTED.notify_waiters();
}

/// What [`note_told_page`] was told of `page`. A frame that a process makes itself takes it over:
/// the site at the top above it is the same.
pub fn told_excepted(page: PipelineId) -> bool {
    read().told_excepted.contains(&page)
}

/// Whether the person has made an exception for the site at the top of `above`. For the first
/// process, which has the list, to say to the process of a page. The page of a tab has nothing
/// above it and no use for the answer: it is of its own site with or without one.
pub fn excepts(above: &Above) -> bool {
    above
        .top()
        .is_some_and(|top| excepted(top, &prefs::get().network_cookies_third_party_allowed_sites))
}

fn is_private_page(page: PipelineId) -> bool {
    read().private.contains(&page)
}

/// `page` is closed. It is forgotten a while later.
pub fn page_is_gone(page: PipelineId) {
    let mut pages = write();
    let now = Instant::now();
    pages.gone.push_back((page, now));
    pages.forget(now);
}

/// `page` connected to a shared worker of the manager `manager`.
pub fn note_worker_connection(manager: ScriptEventLoopId, page: PipelineId) {
    write().connected.entry(manager).or_default().insert(page);
}

/// The shared worker manager `manager` has ended.
pub fn worker_manager_ended(manager: ScriptEventLoopId) {
    write().manager_ended(manager, Instant::now());
}

/// What was noted of `page`.
pub fn above(page: PipelineId) -> Option<Above> {
    read().above.get(&page).cloned()
}

/// Whether cookies and storage are refused to embedded sites in a session. A private one (`private`)
/// always refuses, whatever the person chose, and no exception holds in it.
///
/// This is the one place that says so. Who asks knows which session it is: a script thread
/// (`ScriptThread::is_private`), the constellation (`EventLoop::is_private`), the network
/// (`HttpState::is_private`) or the record of a content process. Storage and worker threads go
/// by the page ([`note_page`]).
pub fn refuses(private: bool) -> bool {
    private || pref!(network_cookies_third_party_blocked)
}

/// Whether the note of `page` may still be on its way. A process makes the number of a blank
/// frame itself, and the frame's first request can reach the first process before the message
/// that makes the constellation note the page: the two go on different channels.
pub fn awaits_note(page: PipelineId) -> bool {
    EVERY_PAGE_IS_NOTED.load(Ordering::Relaxed) && above(page).is_none()
}

/// `page` asked to register the script `script` at `scope`, of `origin`.
pub fn note_worker_registration(
    origin: &ImmutableOrigin,
    is_private: bool,
    scope: &ServoUrl,
    script: &ServoUrl,
    page: PipelineId,
) {
    let key = (origin.clone(), is_private);
    write().register(&key, (scope.clone(), script.clone()), page);
}

/// The registration of `scope`, of `origin`, is removed.
pub fn note_worker_unregistration(origin: &ImmutableOrigin, is_private: bool, scope: &ServoUrl) {
    let key = (origin.clone(), is_private);
    write().unregister(&key, scope, Instant::now());
}

/// The private session has ended: the pages that registered its service workers are let go.
pub fn private_session_ended() {
    write().private_session_ended(Instant::now());
}

/// The pages that registered a service worker of `origin`, in either session.
pub fn pages_that_registered(origin: &ImmutableOrigin) -> Vec<PipelineId> {
    read().pages_that_registered(origin)
}

/// What is above a page that is made in the page `parent`, whose document is of `origin`. An
/// `about:` page with no origin of its own gives `None`, and adds nothing.
pub fn above_a_child_of(parent: PipelineId, origin: Option<&ImmutableOrigin>) -> Above {
    let Some(above) = above(parent) else {
        // Nothing is known of the parent: nothing is shared with what it embeds.
        return Above::SeveralSites(Site::from_origin(&ImmutableOrigin::new_opaque()));
    };
    match origin {
        Some(origin) => above.with(origin),
        None => above,
    }
}

/// Whether the person has let the sites inside the site `top` have their cookies.
fn excepted(top: &Site, allowed_sites: &[String]) -> bool {
    let Site::Tuple { host, .. } = top else {
        return false;
    };
    let host = host.to_string();
    allowed_sites
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(&host))
}

/// Whether cookies go with what is asked of `url`, and are taken from its answer.
///
/// `page` is the page that asks, `None` for what no page asks for (the embedder). `document` is
/// the origin of the document that asks. It is `None` for a navigation, which is judged by the
/// pages above the one that is loaded. `private` says whether the session is ([`refuses`]).
pub fn cookies_allowed(
    page: Option<PipelineId>,
    document: Option<&ImmutableOrigin>,
    url: &ServoUrl,
    private: bool,
) -> bool {
    page.is_none_or(|page| shares_with(page, document, &url.origin(), private))
}

/// Whether the document or worker of `origin` in `page` is embedded in another site: then it has
/// no storage and no channel that it shares with its own site (`docs/design/third-party.md`).
pub fn is_embedded(page: PipelineId, origin: &ImmutableOrigin) -> bool {
    // A tab's own page is inside no other, also with an opaque origin (a `data:` address).
    above(page) != Some(Above::Nothing) && !has_storage_of(page, origin, origin)
}

/// Which part of what is kept for its origin a document or worker has, its `blob:` URLs for
/// example. `None`: that of its site as a site of its own. `Some`: that of its site embedded below
/// this one, the site in the address field.
pub type Partition = Option<Site>;

/// The [`Partition`] of the `blob:` URLs of `origin` in `page`. A page that is embedded and not
/// known shares with nobody.
pub fn blob_partition(page: PipelineId, origin: &ImmutableOrigin) -> Partition {
    is_embedded(page, origin).then(|| top_of(page).unwrap_or_else(site_of_nobody))
}

/// The [`Partition`] of the workers of `origin` in `page`. It goes by the pages above alone, not
/// by the setting or the exceptions: a worker asks the network in the name of the page that
/// started it, so one worker for two top sites would carry answers from one to the other. A page
/// that is not known shares with nobody.
pub fn worker_partition(page: PipelineId, origin: &ImmutableOrigin) -> Partition {
    let Some(above) = above(page) else {
        return Some(site_of_nobody());
    };
    above
        .top()
        .filter(|_| !above.allows_origin(origin))
        .cloned()
}

/// A site that nothing else is of. Each call gives another one.
fn site_of_nobody() -> Site {
    Site::from_origin(&ImmutableOrigin::new_opaque())
}

/// What stands for the site in the address field where the browser itself asks.
static SITE_OF_THE_BROWSER: LazyLock<Site> = LazyLock::new(site_of_nobody);

/// With whom a request shares what the network keeps: with those of an equal partition
/// (`docs/design/kept-apart.md`, "For the network"). The first process works it out from what it
/// noted of the page ([`note_page`]).
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct NetworkPartition {
    /// The site in the address field.
    top: Site,
    /// The asking document's own site, if it is embedded in another one.
    inner: Option<Site>,
    of_nobody: bool,
}

impl NetworkPartition {
    /// That of requests that name no page. No page shares it.
    pub fn of_the_browser() -> Self {
        NetworkPartition {
            top: SITE_OF_THE_BROWSER.clone(),
            inner: None,
            of_nobody: false,
        }
    }

    /// One that nothing else has, for a request of which it is not known who asks.
    pub fn of_nobody() -> Self {
        NetworkPartition {
            top: site_of_nobody(),
            inner: None,
            of_nobody: true,
        }
    }

    /// That of what `page` asks of `url`. `document` is the origin of the document or worker that
    /// asks. It is `None` for a navigation, which is judged by its address and the pages above the
    /// one that is loaded, anew for each address of a redirect.
    pub fn of_page(page: PipelineId, document: Option<&ImmutableOrigin>, url: &ServoUrl) -> Self {
        let Some(above) = above(page) else {
            return Self::of_nobody();
        };
        let origin = document.cloned().unwrap_or_else(|| url.origin());
        let own = Site::from_origin(&origin);
        match above.top() {
            None => NetworkPartition {
                top: own,
                inner: None,
                of_nobody: false,
            },
            Some(top) => NetworkPartition {
                top: top.clone(),
                inner: (!above.allows_origin(&origin)).then_some(own),
                of_nobody: false,
            },
        }
    }

    /// Whether this is [`NetworkPartition::of_nobody`]: no later request has it.
    pub fn is_of_nobody(&self) -> bool {
        self.of_nobody
    }

    /// The site in the address field.
    pub fn top(&self) -> &Site {
        &self.top
    }

    /// Whether the site of `url` is asked here as a site of its own: for a tab, by its own page
    /// that is embedded nowhere, or by the browser itself. Only then counts what its host asked
    /// for itself (HSTS). A page of another site that asks for a picture there is not embedded
    /// either, so that alone does not say it.
    pub fn is_of_the_site_of(&self, url: &ServoUrl) -> bool {
        self.inner.is_none() &&
            (self.top == Site::from_origin(&url.origin()) || *self == Self::of_the_browser())
    }

    /// The asking document's own site, if it is embedded in another one.
    pub fn inner(&self) -> Option<&Site> {
        self.inner.as_ref()
    }

    /// Whether what is kept here goes when the person clears the sites that are named `names`: what
    /// such a site, and all that it embeds, keeps while it is in the address field, and what it
    /// keeps embedded below another one.
    pub fn is_of_sites(&self, names: &[String]) -> bool {
        self.top.is_named(names) ||
            self.inner
                .as_ref()
                .is_some_and(|inner| inner.is_named(names))
    }

    /// The two sites with a space between them, for a key on disk. No site has a space in it, and
    /// nothing stands for the second one if there is none. `None` if a site is opaque, as the
    /// browser's own is: it is none outside this run.
    pub fn in_words(&self) -> Option<String> {
        fn word(site: &Site) -> Option<String> {
            match site {
                Site::Opaque(_) => None,
                Site::Tuple { scheme, host } => Some(format!("{}://{host}", scheme.as_str())),
            }
        }
        let inner = match &self.inner {
            Some(inner) => word(inner)?,
            None => String::new(),
        };
        Some(format!("{} {inner}", word(&self.top)?))
    }
}

/// The site in the address field above `page`, `None` for the page of a tab and for one that is
/// not known.
pub fn top_of(page: PipelineId) -> Option<Site> {
    read().above.get(&page).and_then(Above::top).cloned()
}

/// Whether `url` is a `blob:` address of another site than `top`.
fn is_blob_of_another_site_than(top: &Site, url: &ServoUrl) -> bool {
    let origin = url.origin();
    url.scheme() == "blob" && origin.is_tuple() && Site::from_origin(&origin) != *top
}

/// Whether `url` is a `blob:` address of another site than the one in the address field above
/// `page`, whose document is of `origin`. A window that is opened at one has no tie to its opener.
/// <https://html.spec.whatwg.org/multipage/#get-noopener-for-window-open>
pub fn is_blob_of_another_site(page: PipelineId, origin: &ImmutableOrigin, url: &ServoUrl) -> bool {
    let top = top_of(page).unwrap_or_else(|| Site::from_origin(origin));
    is_blob_of_another_site_than(&top, url)
}

/// For the first process, when `asker`, whose document is of `origin`, sends a tab to `url`, a
/// `blob:` address whose entry is open to `open_to`: the site that the new page counts as being
/// below, if any. The page is then one of those that read the entry, and is embedded: it has
/// nothing else of its site's.
///
/// `None`, an ordinary tab, for an entry that pages of its site made in tabs of their own, and
/// for whoever may not show one that only frames made: a frame of another site, the site's frame
/// below another site, or the page of a tab of a site below which no frame made it, the address's
/// own site too. The page of a tab shows what frames below its site made.
pub fn site_above_an_opened_blob(
    asker: PipelineId,
    origin: &ImmutableOrigin,
    url: &ServoUrl,
    open_to: &[Partition],
) -> Option<Site> {
    if open_to.contains(&None) {
        return None;
    }
    let above = above(asker)?;
    let of_the_asker = Site::from_origin(origin);
    if above != Above::Nothing && of_the_asker != Site::from_origin(&url.origin()) {
        return None;
    }
    let top = above.top().unwrap_or(&of_the_asker);
    open_to.iter().flatten().find(|&site| site == top).cloned()
}

/// Whether the document or worker of `document` in `page` has the storage of `origin` as a site
/// of its own has it. In a private page no exception gives it to an embedded one.
pub fn has_storage_of(
    page: PipelineId,
    document: &ImmutableOrigin,
    origin: &ImmutableOrigin,
) -> bool {
    // Of a page that is forgotten it is not known whether it was private, and a private one
    // refuses whatever the person chose.
    if awaits_note(page) {
        return false;
    }
    shares_with(page, Some(document), origin, is_private_page(page))
}

/// Whether what `document` in `page` asks of `address` is that of a site of its own.
fn shares_with(
    page: PipelineId,
    document: Option<&ImmutableOrigin>,
    address: &ImmutableOrigin,
    private: bool,
) -> bool {
    if !refuses(private) {
        return true;
    }
    let Some(above) = above(page) else {
        return !EVERY_PAGE_IS_NOTED.load(Ordering::Relaxed);
    };
    let chain = match document {
        Some(origin) => above.with(origin),
        None => above,
    };
    chain.allows_origin(address) || (!private && (told_excepted(page) || excepts(&chain)))
}

#[cfg(test)]
mod tests {
    use servo_base::id::{Index, PipelineNamespaceId};
    // The list of public suffixes is read through the resource reader, as in the engine.
    use servo_default_resources as _;

    use super::*;

    fn url(address: &str) -> ServoUrl {
        ServoUrl::parse(address).unwrap()
    }

    fn job(scope: &str, script: &str) -> (ServoUrl, ServoUrl) {
        let at = |path| url(&format!("https://a.com{path}"));
        (at(scope), at(script))
    }

    fn chain(pages: &[&str]) -> Above {
        pages.iter().fold(Above::Nothing, |above, page| {
            above.with(&url(page).origin())
        })
    }

    #[test]
    fn a_site_is_a_scheme_and_a_registered_domain() {
        let above = chain(&["https://www.a.com/"]);
        assert!(above.allows(&url("https://sub.a.com:8443/x")));
        assert!(!above.allows(&url("http://www.a.com/")));
        assert!(!above.allows(&url("https://b.com/")));
    }

    #[test]
    fn the_whole_chain_counts() {
        let above = chain(&["https://a.com/", "https://b.com/", "https://a.com/"]);
        assert!(!above.allows(&url("https://a.com/")));
        assert!(!above.allows(&url("https://b.com/")));
    }

    #[test]
    fn an_opaque_origin_is_no_site() {
        assert!(!chain(&["data:text/html,x"]).allows(&url("https://a.com/")));
    }

    #[test]
    fn a_document_below_another_site_is_embedded() {
        let page = PipelineId {
            namespace_id: PipelineNamespaceId(7),
            index: Index::new(4).unwrap(),
        };
        let own = url("https://a.com/").origin();
        note_page(page, Above::Nothing, false);
        assert!(!is_embedded(page, &own));
        note_page(page, chain(&["https://www.a.com/"]), false);
        assert!(!is_embedded(page, &own));
        note_page(page, chain(&["https://b.com/"]), false);
        assert!(is_embedded(page, &own));
        // A tab's own page at a `data:` address is inside no other; a frame at one is.
        let opaque = url("data:text/html,x").origin();
        note_page(page, Above::Nothing, false);
        assert!(!is_embedded(page, &opaque));
        note_page(page, chain(&["https://a.com/"]), false);
        assert!(is_embedded(page, &opaque));
    }

    #[test]
    fn an_exception_names_the_site_in_the_address_field() {
        let top = Site::from_origin(&url("https://shop.a.com/").origin());
        let list = |sites: &[&str]| {
            sites
                .iter()
                .map(|&site| site.to_owned())
                .collect::<Vec<_>>()
        };
        assert!(excepted(&top, &list(&["c.com", "A.com"])));
        assert!(!excepted(&top, &list(&["b.com", "shop.a.com.evil"])));
        assert!(!excepted(&top, &[]));
    }

    #[test]
    fn a_comma_in_a_host_name_excepts_no_other_site() {
        let top = |address| Site::from_origin(&url(address).origin());
        let list = ["a,b".to_owned()];
        assert!(excepted(&top("https://a,b/"), &list));
        assert!(!excepted(&top("https://a/"), &list));
        assert!(!excepted(&top("https://b/"), &list));
    }

    #[test]
    fn a_page_that_was_told_of_an_exception_has_it_unless_private() {
        let own = url("https://b.com/").origin();
        let top = chain(&["https://a.com/"]);
        note_told_page(numbered(20), top.clone(), false, true);
        assert!(!is_embedded(numbered(20), &own));
        note_told_page(numbered(20), top.clone(), true, true);
        assert!(is_embedded(numbered(20), &own));
        note_page(numbered(20), top, false);
        assert!(is_embedded(numbered(20), &own));
    }

    #[test]
    fn a_page_that_is_gone_is_forgotten_after_a_while() {
        let page = |index| PipelineId {
            namespace_id: PipelineNamespaceId(7),
            index: Index::new(index).unwrap(),
        };
        let now = Instant::now();
        let mut pages = Pages::default();
        for index in [1, 2] {
            pages.above.insert(page(index), Above::Nothing);
            pages.gone.push_back((page(index), now));
        }
        let ordinary = (url("https://a.com/").origin(), false);
        pages.register(&ordinary, job("/", "/sw.js"), page(2));
        pages.forget(now + FORGOTTEN_AFTER);
        assert_eq!(pages.above.len(), 2);
        pages.forget(now + FORGOTTEN_AFTER + Duration::from_millis(1));
        assert!(!pages.above.contains_key(&page(1)));
        // It registered a service worker, which may still ask in its name.
        assert!(pages.above.contains_key(&page(2)));
    }

    #[test]
    fn a_page_that_connected_to_a_shared_worker_is_kept_until_the_manager_ends() {
        let page = PipelineId {
            namespace_id: PipelineNamespaceId(7),
            index: Index::new(3).unwrap(),
        };
        let (first, second) = (ScriptEventLoopId::new(), ScriptEventLoopId::new());
        let start = Instant::now();
        let millisecond = Duration::from_millis(1);
        let mut pages = Pages::default();
        pages.above.insert(page, Above::Nothing);
        for manager in [first, second] {
            pages.connected.entry(manager).or_default().insert(page);
        }
        pages.gone.push_back((page, start));

        let later = start + 10 * FORGOTTEN_AFTER;
        pages.forget(later);
        assert!(pages.above.contains_key(&page));
        pages.manager_ended(first, later);
        pages.forget(later + FORGOTTEN_AFTER + millisecond);
        assert!(pages.above.contains_key(&page));
        // The last manager ends: the page has its while from then on.
        let end = later + 2 * FORGOTTEN_AFTER;
        pages.manager_ended(second, end);
        pages.forget(end + FORGOTTEN_AFTER);
        assert!(pages.above.contains_key(&page));
        pages.forget(end + FORGOTTEN_AFTER + millisecond);
        assert!(!pages.above.contains_key(&page));
    }

    #[test]
    fn a_page_that_registers_a_service_worker_again_is_not_kept_for_ever() {
        let page = |index| PipelineId {
            namespace_id: PipelineNamespaceId(7),
            index: Index::new(index).unwrap(),
        };
        let now = Instant::now();
        let later = now + 2 * FORGOTTEN_AFTER;
        let ordinary = (url("https://a.com/").origin(), false);
        let mut pages = Pages::default();
        for index in 1..=20 {
            pages.above.insert(page(index), Above::Nothing);
            pages.register(&ordinary, job("/", "/sw.js"), page(index));
            pages.gone.push_back((page(index), now));
        }
        pages.forget(later);
        assert_eq!(pages.above.len(), MOST_KEPT_REGISTRANTS);
        assert!(pages.above.contains_key(&page(1)));

        // Another scope is another worker.
        pages.unregister(&ordinary, &job("/other", "/sw.js").0, later);
        pages.forget(later + 2 * FORGOTTEN_AFTER);
        assert_eq!(pages.above.len(), MOST_KEPT_REGISTRANTS);
        // Unregistered, its pages have their while from then on.
        pages.unregister(&ordinary, &job("/", "/sw.js").0, later);
        assert_eq!(pages.above.len(), MOST_KEPT_REGISTRANTS);
        pages.forget(later + 2 * FORGOTTEN_AFTER);
        assert!(pages.above.is_empty());
    }

    #[test]
    fn the_first_process_remembers_only_so_many_pages_that_are_gone() {
        let now = Instant::now();
        let mut pages = Pages {
            most_gone: Some(2),
            ..Pages::default()
        };
        let ordinary = (url("https://a.com/").origin(), false);
        pages.register(&ordinary, job("/", "/sw.js"), numbered(1));
        for index in 1..=4 {
            pages.above.insert(numbered(index), Above::Nothing);
            pages.private.insert(numbered(index));
            pages.gone.push_back((numbered(index), now));
            pages.forget(now);
        }
        assert_eq!(pages.gone.len(), 2);
        // The one that registered a service worker stays, the next oldest goes.
        assert!(pages.above.contains_key(&numbered(1)));
        assert!(!pages.above.contains_key(&numbered(2)));
        assert!(!pages.private.contains(&numbered(2)));
        assert!(pages.above.contains_key(&numbered(3)));
        assert!(pages.above.contains_key(&numbered(4)));
    }

    fn numbered(index: u32) -> PipelineId {
        PipelineId {
            namespace_id: PipelineNamespaceId(8),
            index: Index::new(index).unwrap(),
        }
    }

    /// Four ordinary pages have the places of one script; a private page registers it too.
    fn four_ordinary_and_one_private() -> (Pages, RegistrantsKey, RegistrantsKey) {
        let origin = url("https://a.com/").origin();
        let (ordinary, private) = ((origin.clone(), false), (origin, true));
        let mut pages = Pages::default();
        for index in 1..=4 {
            pages.register(&ordinary, job("/", "/sw.js"), numbered(index));
        }
        pages.register(&private, job("/", "/sw.js"), numbered(5));
        (pages, ordinary, private)
    }

    #[test]
    fn ordinary_pages_do_not_take_the_places_of_private_ones() {
        let (pages, ordinary, _) = four_ordinary_and_one_private();
        assert!(pages.is_registrant(numbered(5)));
        assert_eq!(pages.pages_that_registered(&ordinary.0).len(), 5);
    }

    #[test]
    fn a_private_unregistration_leaves_the_ordinary_worker_its_pages() {
        let (mut pages, _, private) = four_ordinary_and_one_private();
        pages.unregister(&private, &job("/", "/sw.js").0, Instant::now());
        assert!(!pages.is_registrant(numbered(5)));
        assert!((1..=4).all(|index| pages.is_registrant(numbered(index))));
    }

    #[test]
    fn the_end_of_the_private_session_lets_its_pages_go() {
        let (mut pages, _, _) = four_ordinary_and_one_private();
        let now = Instant::now();
        pages.above.insert(numbered(5), Above::Nothing);
        pages.private.insert(numbered(5));
        pages.gone.push_back((numbered(5), now));
        let later = now + 2 * FORGOTTEN_AFTER;
        pages.forget(later);
        assert!(pages.above.contains_key(&numbered(5)));
        pages.private_session_ended(later);
        assert!((1..=4).all(|index| pages.is_registrant(numbered(index))));
        assert!(!pages.is_registrant(numbered(5)));
        pages.forget(later + 2 * FORGOTTEN_AFTER);
        assert!(!pages.above.contains_key(&numbered(5)));
        assert!(!pages.private.contains(&numbered(5)));
    }

    #[test]
    fn a_tab_opened_at_a_blob_of_a_frame_counts_as_below_the_frames_top() {
        let site = |address| Site::from_origin(&url(address).origin());
        let origin = |address| url(address).origin();
        let blob = url("blob:https://b.com/0");
        note_page(numbered(30), Above::Nothing, false);
        note_page(numbered(31), chain(&["https://a.com/"]), false);
        note_page(numbered(33), chain(&["https://c.com/"]), false);
        let below_a = [Some(site("https://a.com/"))];
        let asked = |page, document, open_to: &[Partition]| {
            site_above_an_opened_blob(numbered(page), &origin(document), &blob, open_to)
        };
        let shown = Some(site("https://a.com/"));
        // The frame that made it and the page of the tab.
        assert_eq!(asked(31, "https://b.com/", &below_a), shown);
        assert_eq!(asked(30, "https://a.com/", &below_a), shown);
        // A tab of the address's own site is below no other site.
        assert_eq!(asked(30, "https://b.com/", &below_a), None);
        // A frame of another site, also of the one in the address field; the site's frame below
        // another site; a tab of a third site; and a page that is not known.
        assert_eq!(asked(31, "https://c.com/", &below_a), None);
        assert_eq!(asked(31, "https://a.com/", &below_a), None);
        assert_eq!(asked(33, "https://b.com/", &below_a), None);
        assert_eq!(asked(30, "https://c.com/", &below_a), None);
        assert_eq!(asked(32, "https://b.com/", &below_a), None);
        // What a page made in a tab of its own is shown as ever, and no entry is no page.
        assert_eq!(
            asked(31, "https://b.com/", &[below_a[0].clone(), None]),
            None
        );
        assert_eq!(asked(30, "https://b.com/", &[]), None);
        assert!(is_blob_of_another_site(
            numbered(31),
            &origin("https://b.com/"),
            &blob
        ));
        assert!(!is_blob_of_another_site(
            numbered(30),
            &origin("https://b.com/"),
            &blob
        ));
    }

    fn site(address: &str) -> Site {
        Site::from_origin(&url(address).origin())
    }

    fn partition(top: &str, inner: Option<&str>) -> NetworkPartition {
        NetworkPartition {
            top: site(top),
            inner: inner.map(site),
            of_nobody: false,
        }
    }

    const A: &str = "https://a.com/";
    const B: &str = "https://b.com/";
    const C: &str = "https://c.com/";

    #[test]
    fn a_tab_has_the_partition_of_each_address_it_goes_to() {
        note_page(numbered(40), Above::Nothing, false);
        let of = |address| NetworkPartition::of_page(numbered(40), None, &url(address));
        // The addresses of a redirect, one after the other.
        assert_eq!(of("https://www.a.com:8443/x"), partition(A, None));
        assert_eq!(of(B), partition(B, None));
        assert_ne!(of("http://a.com/"), of(A));
    }

    #[test]
    fn a_tabs_page_asks_as_its_own_site_whatever_it_asks_for() {
        note_page(numbered(41), Above::Nothing, false);
        let document = url("https://www.a.com/").origin();
        for address in [A, B] {
            assert_eq!(
                NetworkPartition::of_page(numbered(41), Some(&document), &url(address)),
                partition(A, None)
            );
        }
    }

    #[test]
    fn a_frame_is_embedded_by_each_address_it_goes_to() {
        note_page(numbered(42), chain(&[A]), false);
        let of = |address| NetworkPartition::of_page(numbered(42), None, &url(address));
        assert_eq!(of("https://sub.a.com/"), partition(A, None));
        assert_eq!(of(B), partition(A, Some(B)));
        assert_eq!(of(C), partition(A, Some(C)));
        assert_eq!(of("http://a.com/"), partition(A, Some("http://a.com/")));
    }

    #[test]
    fn a_document_in_a_frame_asks_as_its_own_site_below_the_top_one() {
        note_page(numbered(43), chain(&[A]), false);
        let of = |document, address| {
            let document = url(document).origin();
            NetworkPartition::of_page(numbered(43), Some(&document), &url(address))
        };
        assert_eq!(of("https://sub.a.com/", C), partition(A, None));
        // Also for what it asks of the top site or its own.
        for address in [A, B, C] {
            assert_eq!(of(B, address), partition(A, Some(B)));
        }
    }

    #[test]
    fn a_page_of_the_top_site_inside_another_one_is_embedded() {
        note_page(numbered(44), chain(&[A, B]), false);
        let document = url(A).origin();
        for asks in [None, Some(&document)] {
            assert_eq!(
                NetworkPartition::of_page(numbered(44), asks, &url(A)),
                partition(A, Some(A))
            );
        }
        assert_ne!(partition(A, Some(A)), partition(A, None));
    }

    #[test]
    fn a_sandboxed_page_shares_with_no_other() {
        let (sandboxed, other) = (ImmutableOrigin::new_opaque(), ImmutableOrigin::new_opaque());
        let own = Site::from_origin(&sandboxed);
        let of =
            |page, document| NetworkPartition::of_page(numbered(page), Some(document), &url(A));
        // In a tab, and in a frame of a page of a.com.
        note_page(numbered(45), Above::Nothing, false);
        note_page(numbered(46), chain(&[A]), false);
        for (page, top, inner) in [(45, own.clone(), None), (46, site(A), Some(own.clone()))] {
            // The same for all that the one document asks.
            assert_eq!(
                of(page, &sandboxed),
                NetworkPartition {
                    top,
                    inner,
                    of_nobody: false
                }
            );
            assert_ne!(of(page, &sandboxed), of(page, &other));
        }
        // What it embeds is below no site that another page has.
        note_page(numbered(47), Above::Nothing.with(&sandboxed), false);
        assert_eq!(
            NetworkPartition::of_page(numbered(47), None, &url(A)),
            NetworkPartition {
                top: own,
                inner: Some(site(A)),
                of_nobody: false,
            }
        );
    }

    #[test]
    fn a_page_that_was_never_noted_shares_with_nobody() {
        let document = url(A).origin();
        for asks in [None, Some(&document)] {
            let of = || NetworkPartition::of_page(numbered(48), asks, &url(A));
            assert_ne!(of(), of());
            assert!(of().is_of_nobody());
            assert_ne!(of(), partition(A, None));
            assert_ne!(of(), NetworkPartition::of_the_browser());
        }
        let worker = || worker_partition(numbered(48), &document);
        assert!(worker().is_some());
        assert_ne!(worker(), worker());
    }

    #[test]
    fn the_browser_shares_with_itself_alone() {
        let browser = NetworkPartition::of_the_browser();
        assert_eq!(browser, NetworkPartition::of_the_browser());
        assert_ne!(browser, NetworkPartition::of_nobody());
        assert_ne!(NetworkPartition::of_nobody(), NetworkPartition::of_nobody());
    }

    #[test]
    fn a_site_is_asked_as_its_own_only_where_nothing_else_is_around_it() {
        let sub = url("https://sub.a.com:8443/x");
        assert!(partition(A, None).is_of_the_site_of(&sub));
        assert!(NetworkPartition::of_the_browser().is_of_the_site_of(&sub));
        for other in [
            partition(B, None),
            partition("http://a.com/", None),
            partition(B, Some(A)),
            // Its own page inside another site's frame.
            partition(A, Some(A)),
            partition(A, Some(B)),
            NetworkPartition::of_nobody(),
        ] {
            assert!(!other.is_of_the_site_of(&sub), "{other:?}");
        }
    }

    #[test]
    fn a_partition_in_words_says_both_sites_and_none_that_is_opaque() {
        let own = "http://127.0.0.1:8000/";
        assert_eq!(
            partition(A, None).in_words().as_deref(),
            Some("https://a.com ")
        );
        assert_eq!(
            partition(A, Some(own)).in_words().as_deref(),
            Some("https://a.com http://127.0.0.1")
        );
        assert_eq!(partition("data:,x", None).in_words(), None);
        assert_eq!(partition(A, Some("data:,x")).in_words(), None);
        assert_eq!(NetworkPartition::of_the_browser().in_words(), None);
    }

    #[test]
    fn a_partition_is_of_the_sites_that_it_names() {
        let names = ["a.com".to_owned(), "127.0.0.1".to_owned()];
        for (partition, is_of_them) in [
            (partition(A, None), true),
            (partition("http://www.a.com:8000/", None), true),
            (partition(A, Some(B)), true),
            (partition(B, Some(A)), true),
            (partition("http://127.0.0.1:8000/", None), true),
            (partition(B, None), false),
            (partition(B, Some(C)), false),
            (partition("https://nota.com/", None), false),
            (partition("data:,x", None), false),
            (NetworkPartition::of_the_browser(), false),
        ] {
            assert_eq!(partition.is_of_sites(&names), is_of_them, "{partition:?}");
        }
        assert!(!partition(A, None).is_of_sites(&[]));
    }

    #[test]
    fn workers_are_apart_also_under_an_exception() {
        let own = url(B).origin();
        for (index, above, expected) in [
            (50, Above::Nothing, None),
            (51, chain(&["https://www.b.com/"]), None),
            (52, chain(&[A]), Some(site(A))),
            (53, chain(&[B, A]), Some(site(B))),
        ] {
            note_told_page(numbered(index), above, false, true);
            assert_eq!(worker_partition(numbered(index), &own), expected, "{index}");
            // What goes by the setting is not.
            assert_eq!(blob_partition(numbered(index), &own), None, "{index}");
        }
    }

    #[test]
    fn a_private_page_below_another_site_is_embedded() {
        let own = url("https://a.com/").origin();
        note_page(numbered(9), chain(&["https://a.com/"]), true);
        assert!(!is_embedded(numbered(9), &own));
        note_page(numbered(9), chain(&["https://b.com/"]), true);
        assert!(is_embedded(numbered(9), &own));
    }
}
