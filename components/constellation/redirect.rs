// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The load of a page that a redirect led to another site (issue #941). The process that was given
//! the page is not told of the redirect: the constellation starts the page again in the process of
//! the other site, which follows it.

use http::header::{
    AUTHORIZATION, CONTENT_ENCODING, CONTENT_LANGUAGE, CONTENT_LENGTH, CONTENT_LOCATION,
    CONTENT_TYPE,
};
use http::{Method, StatusCode};
use net_traits::response::PendingRedirect;
use servo_constellation_traits::LoadData;

/// What the gate of the network tells of a redirect that it answered a navigation with.
#[derive(Debug)]
pub(crate) enum Redirected {
    /// It stays in the site, and the process follows it: its status.
    Within(u16),
    /// It leads to another site, and the page is the constellation's to start again.
    Away(Box<PendingRedirect>),
}

/// What a redirect with `status` does to the method, the body and the headers of `load`, as
/// <https://fetch.spec.whatwg.org/#concept-http-redirect-fetch> says.
pub(crate) fn follow_redirect(load: &mut LoadData, status: u16) {
    let becomes_get = match StatusCode::from_u16(status) {
        Ok(StatusCode::MOVED_PERMANENTLY | StatusCode::FOUND) => load.method == Method::POST,
        Ok(StatusCode::SEE_OTHER) => load.method != Method::GET && load.method != Method::HEAD,
        _ => false,
    };
    if becomes_get {
        load.method = Method::GET;
        load.data = None;
        load.form_post = None;
        for name in [
            CONTENT_ENCODING,
            CONTENT_LANGUAGE,
            CONTENT_LENGTH,
            CONTENT_LOCATION,
            CONTENT_TYPE,
        ] {
            load.headers.remove(name);
        }
    }
}

/// The load of the page after `redirect`, for a page that was loaded with `load`: `None` for a
/// redirect that leads nowhere.
///
/// The new process is given what the request that follows the redirect carries and no more, so
/// what the redirect takes away is taken away here, as
/// <https://fetch.spec.whatwg.org/#concept-http-redirect-fetch> does: a body that is not sent again
/// is not the other site's to read.
pub(crate) fn redirected_load(load: &LoadData, redirect: &PendingRedirect) -> Option<LoadData> {
    let Some(Ok(location)) = &redirect.response.location_url else {
        return None;
    };
    let mut load = load.clone();
    load.url = location.clone();
    follow_redirect(&mut load, redirect.response.status_code);
    // Another site is another origin.
    load.headers.remove(AUTHORIZATION);
    Some(load)
}

#[cfg(test)]
mod tests {
    use http::HeaderValue;
    use net_traits::ReferrerPolicy;
    use net_traits::request::create_request_body_with_content;
    use net_traits::response::ResponseInit;
    use servo_base::generic_channel::GenericSharedMemory;
    use servo_constellation_traits::FormPost;
    use servo_url::ServoUrl;

    use super::*;

    fn address(url: &str) -> ServoUrl {
        ServoUrl::parse(url).expect("a test address")
    }

    fn redirect(status: u16) -> PendingRedirect {
        PendingRedirect {
            response: ResponseInit {
                url: address("https://first.example/"),
                headers: Default::default(),
                status_code: status,
                referrer: None,
                location_url: Some(Ok(address("https://second.example/next"))),
            },
            referrer_policy: ReferrerPolicy::EmptyString,
            url_list: vec![address("https://first.example/")],
        }
    }

    fn post(method: Method) -> LoadData {
        let mut load = LoadData::new_for_new_unrelated_webview(address("https://first.example/"));
        load.method = method;
        load.data = Some(create_request_body_with_content("a=1".to_owned()));
        load.form_post = Some(FormPost {
            url: address("https://first.example/"),
            body: GenericSharedMemory::from_bytes(b"a=1"),
        });
        for name in [CONTENT_TYPE, AUTHORIZATION] {
            load.headers.insert(name, HeaderValue::from_static("x"));
        }
        load
    }

    #[test]
    fn a_redirected_post_keeps_its_method_only_for_307_and_308() {
        for (status, method, after) in [
            (301, Method::POST, Method::GET),
            (302, Method::POST, Method::GET),
            (303, Method::POST, Method::GET),
            (303, Method::PUT, Method::GET),
            (302, Method::PUT, Method::PUT),
            (307, Method::POST, Method::POST),
            (308, Method::POST, Method::POST),
        ] {
            let load = redirected_load(&post(method.clone()), &redirect(status)).unwrap();
            assert_eq!(load.method, after, "{status} {method}");
            assert_eq!(
                load.headers.contains_key(CONTENT_TYPE),
                after == method,
                "{status} {method}"
            );
            assert_eq!(load.data.is_some(), after == method, "{status} {method}");
            // The bytes of a form that could be sent again are a body too.
            assert_eq!(
                load.form_post.is_some(),
                after == method,
                "{status} {method}"
            );
            assert!(!load.headers.contains_key(AUTHORIZATION));
            assert_eq!(load.url, address("https://second.example/next"));
        }
    }

    #[test]
    fn a_request_that_became_a_get_stays_one_through_a_307() {
        let mut load = post(Method::POST);
        follow_redirect(&mut load, 302);
        let load = redirected_load(&load, &redirect(307)).unwrap();
        assert_eq!(load.method, Method::GET);
        assert!(load.data.is_none());
        assert!(!load.headers.contains_key(CONTENT_TYPE));
    }

    #[test]
    fn a_redirect_without_an_address_loads_nothing() {
        let mut nowhere = redirect(302);
        nowhere.response.location_url = None;
        assert!(redirected_load(&post(Method::GET), &nowhere).is_none());
    }
}
