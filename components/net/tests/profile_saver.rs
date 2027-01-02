// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The files of the ordinary pages are written while the browser runs. No test here ends the
//! threads: what the disk holds is what an end that was not in order would leave.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{fs, thread};

use http::{HeaderValue, header};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::connector::CACertificates;
use net::protocols::ProtocolRegistry;
use net::resource_thread::new_core_resource_thread;
use net::test_util::{make_body, make_ssl_server};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Referrer, RequestBuilder};
use net_traits::{CookieSource, CoreResourceThread, ResourceThreads};
use profile_traits::mem::ProfilerChan as MemProfilerChan;
use profile_traits::time::ProfilerChan;
use servo_base::generic_channel;
#[cfg(unix)]
use servo_base::write_json_to_file;
use servo_url::ServoUrl;
use tempfile::TempDir;

use crate::create_generic_embedder_proxy;
use crate::resource_thread::is_answered;

const COOKIES: &str = "cookie_jar.json";
const HSTS: &str = "hsts_list.json";

/// The (public, private) network threads of a browser whose profile is `directory`.
fn threads_of(directory: &Path) -> (CoreResourceThread, CoreResourceThread) {
    let (tx, _rx) = generic_channel::channel().unwrap();
    let (mtx, _mrx) = generic_channel::channel().unwrap();
    new_core_resource_thread(
        None,
        ProfilerChan(Some(tx)),
        MemProfilerChan(mtx),
        create_generic_embedder_proxy(),
        directory.to_owned(),
        directory.to_owned(),
        CACertificates::Default,
        true, /* ignore_certificate_errors */
        Arc::new(ProtocolRegistry::default()),
    )
}

fn url_of(site: &str) -> ServoUrl {
    ServoUrl::parse(&format!("http://{site}/")).unwrap()
}

/// Set a cookie that lasts `days`, or until the browser closes.
fn set(thread: &CoreResourceThread, site: &str, value: &str, days: Option<i64>) {
    let mut cookie = cookie::Cookie::new(value.to_owned(), "1");
    if let Some(days) = days {
        cookie.set_max_age(cookie::time::Duration::days(days));
    }
    ResourceThreads::new(thread.clone()).set_cookie_for_url(
        url_of(site),
        cookie,
        CookieSource::HTTP,
    );
}

fn count(thread: &CoreResourceThread, site: &str) -> usize {
    ResourceThreads::new(thread.clone())
        .cookies_for_url(url_of(site), CookieSource::HTTP)
        .len()
}

fn read(directory: &TempDir, file: &str) -> String {
    fs::read_to_string(directory.path().join(file)).unwrap_or_default()
}

/// Wait until `file` is as `wanted` says. It is written within some seconds of a change.
fn wait_for(directory: &TempDir, file: &str, wanted: impl Fn(&str) -> bool) -> String {
    let start = Instant::now();
    loop {
        let content = read(directory, file);
        if wanted(&content) {
            return content;
        }
        assert!(
            // Less than the 20 s after which nextest ends a test, so that this is read.
            start.elapsed() < Duration::from_secs(12),
            "{file} stayed: {content:?}"
        );
        thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn test_cookies_are_written_after_a_change_and_before_a_clearing_is_answered() {
    let directory = TempDir::new().unwrap();
    let (public, _private) = threads_of(directory.path());
    set(&public, "first.test", "of-the-session", None);
    set(&public, "first.test", "goes-by-itself", Some(1));
    set(&public, "first.test", "stays-one", Some(1));
    set(&public, "second.test", "stays-two", Some(1));

    let written = wait_for(&directory, COOKIES, |file| file.contains("stays-two"));
    assert!(written.contains("stays-one"), "{written}");
    assert!(
        !written.contains("of-the-session"),
        "a session cookie would come back after a crash: {written}"
    );

    // A page that ends a cookie is a change too.
    set(&public, "first.test", "goes-by-itself", Some(0));
    wait_for(&directory, COOKIES, |file| !file.contains("goes-by-itself"));

    ResourceThreads::new(public.clone()).clear_cookies_for_sites(&["first.test"]);
    let written = read(&directory, COOKIES);
    assert!(!written.contains("stays-one"), "{written}");
    assert!(written.contains("stays-two"), "{written}");
    let (next_start, _private) = threads_of(directory.path());
    assert_eq!(count(&next_start, "first.test"), 0);
    assert_eq!(count(&next_start, "second.test"), 1);

    ResourceThreads::new(public).clear_cookies();
    let written = read(&directory, COOKIES);
    assert!(!written.contains("stays-two"), "{written}");
}

#[test]
fn test_private_pages_write_no_file() {
    let directory = TempDir::new().unwrap();
    let (_public, private) = threads_of(directory.path());
    set(&private, "first.test", "private-one", Some(1));
    ResourceThreads::new(private.clone()).clear_cookies_for_sites(&["second.test"]);
    ResourceThreads::new(private.clone()).clear_cookies();
    set(&private, "first.test", "private-two", Some(1));
    // Longer than a change waits for the disk.
    thread::sleep(Duration::from_secs(7));
    assert_eq!(count(&private, "first.test"), 1);
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
    // A thread of private pages has no folder: what it wrote would be beside the program.
    assert!(!Path::new(COOKIES).exists());
}

/// Ask a server that wants HTTPS from then on, as a page that is opened does.
fn visit_a_host_that_asks_for_https(thread: &CoreResourceThread) {
    let (_server, url) = make_ssl_server(
        |_: HyperRequest<Incoming>, response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response.headers_mut().insert(
                header::STRICT_TRANSPORT_SECURITY,
                HeaderValue::from_static("max-age=600"),
            );
            *response.body_mut() = make_body(b"page".to_vec());
        },
    );
    let mut url = (*url).clone();
    url.as_mut_url().set_scheme("https").unwrap();
    // No page is named, so this is the browser's own request: its answer counts for HSTS.
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::from_url_without_having_claimed_blob(url.clone()),
        Referrer::NoReferrer,
    )
    .destination(content_security_policy::Destination::Document)
    .origin(url.origin())
    .policy_container(Default::default());
    assert!(is_answered(thread, request));
}

#[test]
fn test_the_hsts_list_is_written_after_a_change() {
    let directory = TempDir::new().unwrap();
    let (public, _private) = threads_of(directory.path());
    visit_a_host_that_asks_for_https(&public);
    wait_for(&directory, HSTS, |file| file.contains("localhost"));

    // Clearing the site takes the host out of the file before it is answered.
    ResourceThreads::new(public).clear_cookies_for_sites(&["localhost"]);
    let written = read(&directory, HSTS);
    assert!(!written.contains("localhost"), "{written}");
}

/// After all cookies are cleared, an embedder may remove the file of the list, which the
/// engine cannot empty. It is not written again before the orderly end.
#[test]
fn test_the_hsts_list_waits_for_the_end_after_all_cookies_are_cleared() {
    let directory = TempDir::new().unwrap();
    let (public, _private) = threads_of(directory.path());
    let threads = ResourceThreads::new(public.clone());
    threads.clear_cookies();
    let _ = fs::remove_file(directory.path().join(HSTS));

    visit_a_host_that_asks_for_https(&public);
    set(&public, "first.test", "written-after", Some(1));
    wait_for(&directory, COOKIES, |file| file.contains("written-after"));
    // Waits for a write that is under way, and clears again.
    threads.clear_session_cookies();
    assert!(!directory.path().join(HSTS).exists());
}

/// A folder that may not be read cannot be synced, but a file in it is still written and renamed.
/// For root nothing is forbidden, and the test shows nothing then.
#[cfg(unix)]
#[test]
fn test_a_file_counts_as_written_when_its_folder_cannot_be_synced() {
    use std::os::unix::fs::PermissionsExt;

    let directory = TempDir::new().unwrap();
    let mode = |mode| fs::set_permissions(directory.path(), fs::Permissions::from_mode(mode));
    mode(0o300).unwrap();
    let written = write_json_to_file(&"kept", directory.path(), "file.json");
    mode(0o700).unwrap();
    assert!(written);
    assert_eq!(read(&directory, "file.json"), "\"kept\"");
}
