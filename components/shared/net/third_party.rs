// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which pages are embedded in another site, and so get and set no cookies
//! (`docs/design/third-party.md`). A site is a scheme and a registered domain.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, RwLock};
use std::time::{Duration, Instant};

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use servo_base::id::{PipelineId, ScriptEventLoopId};
use servo_config::pref;
use servo_url::{ImmutableOrigin, ServoUrl};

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
        match self {
            Above::Nothing => true,
            Above::OneSite(site) => *site == Site::from_origin(&url.origin()),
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

#[derive(Default)]
struct Pages {
    above: FxHashMap<PipelineId, Above>,
    /// The pages that are gone, the one that went first at the front.
    gone: VecDeque<(PipelineId, Instant)>,
    /// The pages that registered a service worker of an origin. The worker asks in their name,
    /// also after they are gone, so they are not forgotten.
    registered: FxHashMap<ImmutableOrigin, FxHashSet<PipelineId>>,
    /// The pages that have connected to a shared worker of a manager. A shared worker asks in the
    /// name of the page that started it for as long as it runs, so they are not forgotten before
    /// its manager ends.
    connected: FxHashMap<ScriptEventLoopId, FxHashSet<PipelineId>>,
    /// The pages whose time was up while a manager held them.
    outlived: FxHashSet<PipelineId>,
}

impl Pages {
    fn forget(&mut self, now: Instant) {
        while let Some(&(page, at)) = self.gone.front() {
            if now.saturating_duration_since(at) <= FORGOTTEN_AFTER {
                break;
            }
            self.gone.pop_front();
            if self.registered.values().any(|pages| pages.contains(&page)) {
                continue;
            }
            if self.is_connected(page) {
                self.outlived.insert(page);
            } else {
                self.above.remove(&page);
            }
        }
    }

    fn is_connected(&self, page: PipelineId) -> bool {
        self.connected.values().any(|pages| pages.contains(&page))
    }

    /// The manager has ended. A page that only it kept is forgotten a while from `now`.
    fn manager_ended(&mut self, manager: ScriptEventLoopId, now: Instant) {
        for page in self.connected.remove(&manager).unwrap_or_default() {
            if !self.is_connected(page) && self.outlived.remove(&page) {
                self.gone.push_back((page, now));
            }
        }
        self.forget(now);
    }
}

/// The pages that this process knows. In the first process the constellation writes it and the
/// network reads it; a content process knows its own pages.
static PAGES: LazyLock<RwLock<Pages>> = LazyLock::new(Default::default);

/// Whether a page that is not in [`PAGES`] is refused. A constellation says so.
static EVERY_PAGE_IS_NOTED: AtomicBool = AtomicBool::new(false);

/// From now on every page is noted before it asks for anything.
pub fn every_page_is_noted() {
    EVERY_PAGE_IS_NOTED.store(true, Ordering::Relaxed);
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

/// The pages above `page`.
pub fn note_page(page: PipelineId, above: Above) {
    let mut pages = write();
    pages.forget(Instant::now());
    pages.above.insert(page, above);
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

/// Whether cookies are refused to embedded sites in a session. A private one (`private`)
/// always refuses, whatever the person chose, and no exception holds in it.
///
/// This is the one place that says so. Who asks knows which session it is: a script thread
/// (`ScriptThread::is_private`), the constellation (`EventLoop::is_private`), the network
/// (`HttpState::is_private`) or the record of a content process.
pub fn refuses(private: bool) -> bool {
    private || pref!(network_cookies_third_party_blocked)
}

/// Whether the note of `page` may still be on its way. A process makes the number of a blank
/// frame itself, and the frame's first request can reach the first process before the message
/// that makes the constellation note the page: the two go on different channels.
pub fn awaits_note(page: PipelineId, private: bool) -> bool {
    refuses(private) && EVERY_PAGE_IS_NOTED.load(Ordering::Relaxed) && above(page).is_none()
}

/// `page` registered a service worker of `origin`.
pub fn note_worker_registration(origin: &ImmutableOrigin, page: PipelineId) {
    write()
        .registered
        .entry(origin.clone())
        .or_default()
        .insert(page);
}

/// The pages that registered a service worker of `origin`.
pub fn pages_that_registered(origin: &ImmutableOrigin) -> Vec<PipelineId> {
    read()
        .registered
        .get(origin)
        .map(|pages| pages.iter().copied().collect())
        .unwrap_or_default()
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
fn excepted(top: &Site, allowed_sites: &str) -> bool {
    let Site::Tuple { host, .. } = top else {
        return false;
    };
    let host = host.to_string();
    allowed_sites
        .split(',')
        .any(|allowed| allowed.trim().eq_ignore_ascii_case(&host))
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
    if !refuses(private) {
        return true;
    }
    let Some(page) = page else {
        return true;
    };
    let Some(above) = above(page) else {
        return !EVERY_PAGE_IS_NOTED.load(Ordering::Relaxed);
    };
    let chain = match document {
        Some(origin) => above.with(origin),
        None => above,
    };
    chain.allows(url) ||
        (!private &&
            chain.top().is_some_and(|top| {
                excepted(top, &pref!(network_cookies_third_party_allowed_sites))
            }))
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
    fn an_exception_names_the_site_in_the_address_field() {
        let top = Site::from_origin(&url("https://shop.a.com/").origin());
        assert!(excepted(&top, "c.com, A.com"));
        assert!(!excepted(&top, "b.com,shop.a.com.evil"));
        assert!(!excepted(&top, ""));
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
        let origin = url("https://a.com/").origin();
        pages.registered.entry(origin).or_default().insert(page(2));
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
}
