/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::str::FromStr;

use net_traits::blob_url_store::{UrlWithBlobClaim, parse_blob_url};
use net_traits::request::{Referrer, RequestBuilder};
use net_traits::response::Response;
use net_traits::{
    CoreResourceMsg, NetworkError, ResourceAttribute, ResourceFetchTiming, ResourceTimeValue,
    ResourceTimingType, send_blocking_fetch,
};
use servo_base::cross_process_instant::CrossProcessInstant;
use servo_base::generic_channel;
use servo_url::ServoUrl;
use uuid::Uuid;

#[test]
fn an_answer_is_not_decoded_with_a_chain_of_internal_responses() {
    let response = || {
        Response::new(
            ServoUrl::parse("https://localhost/").unwrap(),
            ResourceFetchTiming::new(ResourceTimingType::Resource),
        )
    };
    let nested = |depth| {
        (0..depth).fold(response(), |inner, _| {
            let mut outer = response();
            outer.internal_response = Some(Box::new(inner));
            outer
        })
    };

    // The last one: a refusal leaves the next decode as it was.
    for (depth, decodes) in [(0, true), (1, true), (2, false), (1, true)] {
        let (sender, receiver) = ipc_channel::ipc::channel::<Response>().unwrap();
        sender.send(nested(depth)).unwrap();
        assert_eq!(receiver.recv().is_ok(), decodes, "{depth}");
    }
}

#[test]
fn test_set_start_time_to_fetch_start_if_nonzero_tao() {
    let mut resource_timing: ResourceFetchTiming =
        ResourceFetchTiming::new(ResourceTimingType::Resource);
    resource_timing.fetch_start = Some(CrossProcessInstant::now());
    assert!(
        resource_timing.start_time.is_none(),
        "`start_time` should be zero"
    );
    assert!(
        resource_timing.fetch_start.is_some(),
        "`fetch_start` should have a positive value"
    );

    // verify that setting `start_time` to `fetch_start` succeeds
    resource_timing.set_attribute(ResourceAttribute::StartTime(ResourceTimeValue::FetchStart));
    assert_eq!(
        resource_timing.start_time, resource_timing.fetch_start,
        "`start_time` should equal `fetch_start`"
    );
}

#[test]
fn test_set_start_time_to_fetch_start_if_zero_tao() {
    let mut resource_timing: ResourceFetchTiming =
        ResourceFetchTiming::new(ResourceTimingType::Resource);
    resource_timing.start_time = Some(CrossProcessInstant::now());
    assert!(
        resource_timing.start_time.is_some(),
        "`start_time` should have a positive value"
    );
    assert!(
        resource_timing.fetch_start.is_none(),
        "`fetch_start` should be zero"
    );

    // verify that setting `start_time` to `fetch_start` succeeds even when `fetch_start` == zero
    resource_timing.set_attribute(ResourceAttribute::StartTime(ResourceTimeValue::FetchStart));
    assert_eq!(
        resource_timing.start_time, resource_timing.fetch_start,
        "`start_time` should equal `fetch_start`"
    );
}

#[test]
fn test_set_start_time_to_fetch_start_if_nonzero_no_tao() {
    let mut resource_timing: ResourceFetchTiming =
        ResourceFetchTiming::new(ResourceTimingType::Resource);
    resource_timing.mark_timing_check_failed();
    resource_timing.fetch_start = Some(CrossProcessInstant::now());
    assert!(
        resource_timing.start_time.is_none(),
        "`start_time` should be zero"
    );
    assert!(
        !resource_timing.fetch_start.is_none(),
        "`fetch_start` should have a positive value"
    );

    // verify that setting `start_time` to `fetch_start` succeeds even when TAO check failed
    resource_timing.set_attribute(ResourceAttribute::StartTime(ResourceTimeValue::FetchStart));
    assert_eq!(
        resource_timing.start_time, resource_timing.fetch_start,
        "`start_time` should equal `fetch_start`"
    );
}

#[test]
fn test_set_start_time_to_fetch_start_if_zero_no_tao() {
    let mut resource_timing: ResourceFetchTiming =
        ResourceFetchTiming::new(ResourceTimingType::Resource);
    resource_timing.mark_timing_check_failed();
    resource_timing.start_time = Some(CrossProcessInstant::now());
    assert!(
        resource_timing.start_time.is_some(),
        "`start_time` should have a positive value"
    );
    assert!(
        resource_timing.fetch_start.is_none(),
        "`fetch_start` should be zero"
    );

    // verify that setting `start_time` to `fetch_start` succeeds even when `fetch_start`==0 and no TAO
    resource_timing.set_attribute(ResourceAttribute::StartTime(ResourceTimeValue::FetchStart));
    assert_eq!(
        resource_timing.start_time, resource_timing.fetch_start,
        "`start_time` should equal `fetch_start`"
    );
}

#[test]
fn test_set_start_time_to_redirect_start_if_nonzero_tao() {
    let mut resource_timing: ResourceFetchTiming =
        ResourceFetchTiming::new(ResourceTimingType::Resource);
    resource_timing.redirect_start = Some(CrossProcessInstant::now());
    assert!(
        resource_timing.start_time.is_none(),
        "`start_time` should be zero"
    );
    assert!(
        resource_timing.redirect_start.is_some(),
        "`redirect_start` should have a positive value"
    );

    // verify that setting `start_time` to `redirect_start` succeeds for nonzero `redirect_start`, TAO pass
    resource_timing.set_attribute(ResourceAttribute::StartTime(
        ResourceTimeValue::RedirectStart,
    ));
    assert_eq!(
        resource_timing.start_time, resource_timing.redirect_start,
        "`start_time` should equal `redirect_start`"
    );
}

#[test]
fn test_not_set_start_time_to_redirect_start_if_zero_tao() {
    let mut resource_timing: ResourceFetchTiming =
        ResourceFetchTiming::new(ResourceTimingType::Resource);
    resource_timing.start_time = Some(CrossProcessInstant::now());
    assert!(
        resource_timing.start_time.is_some(),
        "`start_time` should have a positive value"
    );
    assert!(
        resource_timing.redirect_start.is_none(),
        "`redirect_start` should be zero"
    );

    // verify that setting `start_time` to `redirect_start` fails if `redirect_start` == 0
    resource_timing.set_attribute(ResourceAttribute::StartTime(
        ResourceTimeValue::RedirectStart,
    ));
    assert_ne!(
        resource_timing.start_time, resource_timing.redirect_start,
        "`start_time` should *not* equal `redirect_start`"
    );
}

#[test]
fn test_set_start_time_to_redirect_start_if_nonzero_no_tao() {
    let mut resource_timing: ResourceFetchTiming =
        ResourceFetchTiming::new(ResourceTimingType::Resource);
    resource_timing.mark_timing_check_failed();
    resource_timing.redirect_start = Some(CrossProcessInstant::now());
    assert!(
        resource_timing.start_time.is_none(),
        "`start_time` should be zero"
    );
    assert!(
        resource_timing.redirect_start.is_some(),
        "`redirect_start` should have a positive value"
    );

    // Timing is recorded even when the timing allow check fails and the entry is
    // created from an opaque timing info instead.
    resource_timing.set_attribute(ResourceAttribute::StartTime(
        ResourceTimeValue::RedirectStart,
    ));
    assert_eq!(
        resource_timing.start_time, resource_timing.redirect_start,
        "`start_time` should equal `redirect_start`"
    );
}

#[test]
fn test_not_set_start_time_to_redirect_start_if_zero_no_tao() {
    let mut resource_timing: ResourceFetchTiming =
        ResourceFetchTiming::new(ResourceTimingType::Resource);
    resource_timing.mark_timing_check_failed();
    resource_timing.start_time = Some(CrossProcessInstant::now());
    assert!(
        resource_timing.start_time.is_some(),
        "`start_time` should have a positive value"
    );
    assert!(
        resource_timing.redirect_start.is_none(),
        "`redirect_start` should be zero"
    );

    // verify that setting `start_time` to `redirect_start` fails if `redirect_start`==0 and no TAO
    resource_timing.set_attribute(ResourceAttribute::StartTime(
        ResourceTimeValue::RedirectStart,
    ));
    assert_ne!(
        resource_timing.start_time, resource_timing.redirect_start,
        "`start_time` should *not* equal `redirect_start`"
    );
}

#[test]
fn test_set_start_time() {
    let mut resource_timing: ResourceFetchTiming =
        ResourceFetchTiming::new(ResourceTimingType::Resource);
    assert!(
        resource_timing.start_time.is_none(),
        "`start_time` should be zero"
    );

    // verify setting `start_time` to current time succeeds
    resource_timing.set_attribute(ResourceAttribute::StartTime(ResourceTimeValue::Now));
    assert!(
        resource_timing.start_time.is_some(),
        "failed to set `start_time`"
    );
}
#[test]
fn test_reset_start_time() {
    let mut resource_timing: ResourceFetchTiming =
        ResourceFetchTiming::new(ResourceTimingType::Resource);
    assert!(
        resource_timing.start_time.is_none(),
        "`start_time` should be zero"
    );

    resource_timing.start_time = Some(CrossProcessInstant::now());
    assert!(
        resource_timing.start_time.is_some(),
        "`start_time` should have a positive value"
    );

    // verify resetting `start_time` (to zero) succeeds
    resource_timing.set_attribute(ResourceAttribute::StartTime(ResourceTimeValue::Zero));
    assert!(
        resource_timing.start_time.is_none(),
        "failed to reset `start_time`"
    );
}

#[test]
fn test_create_opaque_timing_info() {
    let mut resource_timing: ResourceFetchTiming =
        ResourceFetchTiming::new(ResourceTimingType::Resource);
    let start_time = CrossProcessInstant::now();
    resource_timing.start_time = Some(start_time);
    resource_timing.fetch_start = Some(CrossProcessInstant::now());
    resource_timing.response_end = Some(CrossProcessInstant::now());
    resource_timing.redirect_count = 2;
    resource_timing.redirect_start = Some(CrossProcessInstant::now());
    resource_timing.redirect_end = Some(CrossProcessInstant::now());
    resource_timing.request_start = Some(CrossProcessInstant::now());
    resource_timing.response_start = Some(CrossProcessInstant::now());
    resource_timing.set_attribute(ResourceAttribute::SecureConnectionStart);
    resource_timing.preloaded = true;
    resource_timing.mark_timing_check_failed();

    let opaque = resource_timing.create_opaque_timing_info();

    assert_eq!(
        opaque.start_time,
        Some(start_time),
        "`start_time` should be preserved"
    );
    assert_eq!(
        opaque.fetch_start,
        Some(start_time),
        "`fetch_start` should equal `start_time`"
    );
    assert_eq!(
        opaque.response_end, resource_timing.response_end,
        "`response_end` should be preserved"
    );
    assert_eq!(opaque.redirect_count, 0, "`redirect_count` should be zero");
    assert!(
        opaque.redirect_start.is_none(),
        "`redirect_start` should be zero"
    );
    assert!(
        opaque.redirect_end.is_none(),
        "`redirect_end` should be zero"
    );
    assert!(
        opaque.request_start.is_none(),
        "`request_start` should be zero"
    );
    assert!(
        opaque.response_start.is_none(),
        "`response_start` should be zero"
    );
    assert!(
        opaque.final_connection_timing_info.is_none(),
        "`final_connection_timing_info` should be null"
    );
    assert!(!opaque.preloaded, "`preloaded` should be false");
}

#[test]
fn parse_blob_url_with_opaque_origin() {
    let input = ServoUrl::parse("blob:null/93947d57-a49f-4b00-bdcc-fbf1ed8b60ab").unwrap();
    let expected_uuid = Uuid::from_str("93947d57-a49f-4b00-bdcc-fbf1ed8b60ab").unwrap();
    let uuid = parse_blob_url(&input).unwrap();

    assert_eq!(uuid, expected_uuid);
}

#[test]
fn test_a_request_to_a_resource_thread_that_has_ended_is_a_network_error() {
    let (core_resource_thread, receiver) = generic_channel::channel::<CoreResourceMsg>().unwrap();
    drop(receiver);
    let url = ServoUrl::parse("http://localhost/late.js").unwrap();
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::from_url_without_having_claimed_blob(url),
        Referrer::NoReferrer,
    );

    assert!(matches!(
        send_blocking_fetch(&core_resource_thread, request),
        Err(NetworkError::ConnectionFailure)
    ));
}

/// What a failed timing allow check leaves for the process that asked: the mark of a preload, and
/// for a new document nothing of the redirects, also when one came after the check.
#[test]
fn test_what_the_asker_is_told_after_a_failed_timing_check() {
    let mut timing = ResourceFetchTiming::new(ResourceTimingType::Resource);
    timing.mark_timing_check_failed();
    timing.preloaded = true;
    timing.redirect_count = 2;
    timing.redirect_start = Some(CrossProcessInstant::now());
    timing.redirect_end = Some(CrossProcessInstant::now());
    timing.request_start = Some(CrossProcessInstant::now());

    let told = timing.for_the_asker(false);
    assert!(told.preloaded);
    assert!(!told.timing_check_passed);
    assert!(told.request_start.is_none());

    let told = timing.for_the_asker(true);
    assert!(!told.timing_check_passed);
    assert_eq!(told.redirect_count, 0);
    assert!(told.redirect_start.is_none());
    assert!(told.redirect_end.is_none());
    assert_eq!(told.request_start, timing.request_start);
}
