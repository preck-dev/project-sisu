// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Whether an address that the person asks for takes a tab to another site, so that the pages
//! which had a hold on the tab, or which it had a hold on, lose it.

use net_traits::pub_domains::Site;
use servo_url::{ImmutableOrigin, ServoUrl};

/// Whether `destination`, asked for through the embedder, is of another
/// [site](https://html.spec.whatwg.org/multipage/#same-site) than the page that the tab shows.
/// The scheme belongs to the site.
///
/// `shown_url` is that page's address, and `shown_origin` the origin that it got from whoever
/// made it, which is what an `about:blank` page is judged by. What has no site, as a `data:`
/// address, is of another site than everything.
pub(crate) fn goes_to_another_site(
    shown_url: &ServoUrl,
    shown_origin: Option<&ImmutableOrigin>,
    destination: &ServoUrl,
) -> bool {
    // A script in the address runs in the page that is shown, and goes nowhere.
    if destination.scheme() == "javascript" {
        return false;
    }
    // Files have no sites. One file from the next is not another site.
    if destination.scheme() == "file" && shown_url.scheme() == "file" {
        return false;
    }
    let shown = match shown_origin {
        Some(origin) if shown_url.matches_about_blank() || shown_url.matches_about_srcdoc() => {
            origin.clone()
        },
        _ => shown_url.origin(),
    };
    match (
        Site::from_origin(&shown),
        Site::from_origin(&destination.origin()),
    ) {
        (Site::Opaque(_), _) | (_, Site::Opaque(_)) => true,
        (shown, destination) => shown != destination,
    }
}

#[cfg(test)]
mod tests {
    use servo_url::ServoUrl;

    use super::goes_to_another_site;

    fn url(url: &str) -> ServoUrl {
        ServoUrl::parse(url).expect("The URL should be valid")
    }

    fn goes(from: &str, to: &str) -> bool {
        goes_to_another_site(&url(from), None, &url(to))
    }

    #[test]
    fn the_same_site_is_scheme_and_registrable_domain() {
        assert!(!goes("https://example.com/a", "https://example.com/b"));
        assert!(!goes(
            "https://www.example.com/",
            "https://login.example.com:8443/"
        ));
        assert!(!goes("http://127.0.0.1:1/", "http://127.0.0.1:2/"));
        assert!(goes("https://example.com/", "https://example.org/"));
        assert!(goes("https://a.github.io/", "https://b.github.io/"));
        assert!(goes("http://example.com/", "https://example.com/"));
        assert!(goes("http://127.0.0.1/", "http://localhost/"));
    }

    #[test]
    fn what_has_no_site_is_another_one() {
        assert!(goes("https://example.com/", "data:text/html,a"));
        assert!(goes("data:text/html,a", "data:text/html,a"));
        assert!(goes("https://example.com/", "about:blank"));
        assert!(goes("https://example.com/", "file:/a"));
        assert!(!goes("file:///a", "file:///b"));
    }

    #[test]
    fn a_script_goes_nowhere() {
        assert!(!goes("https://example.com/", "javascript:void(0)"));
    }

    #[test]
    fn an_empty_page_is_of_the_site_that_made_it() {
        let creator = url("https://example.com/").origin();
        for address in ["about:blank", "about:blank?query#top", "about:srcdoc#top"] {
            let blank = url(address);
            assert!(!goes_to_another_site(
                &blank,
                Some(&creator),
                &url("https://example.com/a")
            ));
            assert!(goes_to_another_site(
                &blank,
                Some(&creator),
                &url("https://example.org/")
            ));
        }
        // Nothing but an empty page takes its maker's origin.
        assert!(goes_to_another_site(
            &url("https://example.org/"),
            Some(&creator),
            &url("https://example.com/")
        ));
    }
}
