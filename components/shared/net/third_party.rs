// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which pages are embedded in another site, and so get and set no cookies
//! (`docs/design/third-party.md`). A site is a scheme and a registered domain.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, RwLock};

use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use servo_base::id::PipelineId;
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

/// The pages that this process knows. In the first process the constellation writes it and the
/// network reads it; a content process knows its own pages. An entry is kept when its page is
/// gone: a `keepalive` request of it may still be on its way.
static PAGES: LazyLock<RwLock<FxHashMap<PipelineId, Above>>> = LazyLock::new(Default::default);

/// Whether a page that is not in [`PAGES`] is refused. A constellation says so.
static EVERY_PAGE_IS_NOTED: AtomicBool = AtomicBool::new(false);

/// From now on every page is noted before it asks for anything.
pub fn every_page_is_noted() {
    EVERY_PAGE_IS_NOTED.store(true, Ordering::Relaxed);
}

/// The pages above `page`.
pub fn note_page(page: PipelineId, above: Above) {
    PAGES
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(page, above);
}

/// What was noted of `page`.
pub fn above(page: PipelineId) -> Option<Above> {
    PAGES
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&page)
        .cloned()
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
/// pages above the one that is loaded.
pub fn cookies_allowed(
    page: Option<PipelineId>,
    document: Option<&ImmutableOrigin>,
    url: &ServoUrl,
) -> bool {
    if !pref!(network_cookies_third_party_blocked) {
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
        chain
            .top()
            .is_some_and(|top| excepted(top, &pref!(network_cookies_third_party_allowed_sites)))
}

#[cfg(test)]
mod tests {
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
}
