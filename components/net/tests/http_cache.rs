/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::sync::atomic::Ordering;

use http::header::{
    ACCEPT_LANGUAGE, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, EXPIRES,
    HeaderValue, RANGE, VARY,
};
use http::{HeaderMap, StatusCode};
use net::http_cache::{CacheKey, HttpCache, HttpCacheAssignment, ValidationStatus, refresh};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Referrer, Request, RequestBuilder};
use net_traits::response::{Response, ResponseBody};
use net_traits::{ResourceFetchTiming, ResourceTimingType};
use servo_base::id::TEST_PIPELINE_ID;
use servo_config::prefs::Preferences;
use servo_url::ServoUrl;
use tokio::sync::mpsc::unbounded_channel as unbounded;

#[tokio::test]
async fn test_refreshing_resource_sets_done_chan_the_appropriate_value() {
    let response_bodies = vec![
        ResponseBody::Receiving(vec![]),
        ResponseBody::Empty,
        ResponseBody::Done(vec![]),
    ];
    let url = ServoUrl::parse("https://servo.org").unwrap();
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .origin(url.origin())
    .build();
    let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
    let mut response = Response::new(url.clone(), timing);
    // Expires header makes the response cacheable.
    response
        .headers
        .insert(EXPIRES, HeaderValue::from_str("-10").unwrap());
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    for body in response_bodies {
        *response.body.lock() = body.clone();
        // First, store the 'normal' response.
        let mut resource = {
            let guard = cache.get_or_guard(CacheKey::new(&request)).await;
            guard.insert(&request, &response);
            cache.get_or_guard(CacheKey::new(&request)).await
        };
        // Second, mutate the response into a 304 response, and refresh the stored one.
        response.status = StatusCode::NOT_MODIFIED.into();
        let (send, recv) = unbounded();
        let mut done_chan = Some((send, recv));
        let refreshed_response = refresh(
            &request,
            response.clone(),
            &mut done_chan,
            resource.try_as_mut().unwrap(),
        );
        // Ensure a resource was found, and refreshed.
        assert!(refreshed_response.is_some());
        match body {
            ResponseBody::Receiving(_) => assert!(done_chan.is_some()),
            ResponseBody::Empty | ResponseBody::Done(_) => assert!(done_chan.is_none()),
        }
    }
}

#[tokio::test]
async fn test_skip_incomplete_cache_for_range_request_with_no_end_bound() {
    let actual_body_len = 10;
    let incomplete_response_body = &[1, 2, 3, 4, 5];
    let url = ServoUrl::parse("https://servo.org").unwrap();

    let cache = HttpCache::new(HttpCacheAssignment::Private);
    let mut headers = HeaderMap::new();

    headers.insert(
        RANGE,
        HeaderValue::from_str(&format!("bytes={}-", 0)).unwrap(),
    );
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .origin(url.origin())
    .headers(headers)
    .build();

    // Store incomplete response to http_cache
    let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
    let mut initial_incomplete_response = Response::new(url.clone(), timing);
    *initial_incomplete_response.body.lock() =
        ResponseBody::Done(incomplete_response_body.to_vec());
    initial_incomplete_response.headers.insert(
        CONTENT_RANGE,
        HeaderValue::from_str(&format!(
            "bytes 0-{}/{}",
            actual_body_len - 1,
            actual_body_len
        ))
        .unwrap(),
    );
    initial_incomplete_response.headers.insert(
        CONTENT_LENGTH,
        HeaderValue::from_str(&format!("{}", actual_body_len)).unwrap(),
    );
    initial_incomplete_response
        .headers
        .insert(EXPIRES, HeaderValue::from_str("0").unwrap());
    initial_incomplete_response.status = StatusCode::PARTIAL_CONTENT.into();
    cache.store(&request, &initial_incomplete_response).await;

    // Try to construct response from http_cache
    let mut done_chan = None;
    let consecutive_response = cache.construct_response(&request, &mut done_chan).await;
    assert!(
        consecutive_response.is_none(),
        "Should not construct response from incomplete response!"
    );
}

/// The body of the stored representation of the tests of parts: 100 bytes, each its own offset.
fn whole_body() -> Vec<u8> {
    (0..100).collect()
}

fn range_request(range: Option<&str>) -> net_traits::request::Request {
    let url = ServoUrl::parse("https://servo.org").unwrap();
    let mut headers = HeaderMap::new();
    if let Some(range) = range {
        headers.insert(RANGE, HeaderValue::from_str(range).unwrap());
    }
    RequestBuilder::new(
        None,
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .origin(url.origin())
    .headers(headers)
    .build()
}

/// A response that holds `body`, with `content_range` and the body's own length.
fn stored_response(status: StatusCode, content_range: Option<&str>, body: Vec<u8>) -> Response {
    let url = ServoUrl::parse("https://servo.org").unwrap();
    let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
    let mut response = Response::new(url, timing);
    response.status = status.into();
    response
        .headers
        .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=3600"));
    response
        .headers
        .insert(CONTENT_LENGTH, HeaderValue::from(body.len()));
    if let Some(content_range) = content_range {
        response
            .headers
            .insert(CONTENT_RANGE, HeaderValue::from_str(content_range).unwrap());
    }
    *response.body.lock() = ResponseBody::Done(body);
    response
}

/// `response` is the bytes `first` to `last` of the 100, and says so.
fn assert_part(response: &Response, first: usize, last: usize) {
    assert_eq!(response.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        *response.body.lock(),
        ResponseBody::Done(whole_body()[first..=last].to_vec())
    );
    assert_eq!(
        response.headers.get(CONTENT_RANGE).unwrap(),
        &format!("bytes {first}-{last}/100")
    );
    assert_eq!(
        response.headers.get(CONTENT_LENGTH).unwrap(),
        &(last - first + 1).to_string()
    );
}

async fn part_from_cache(cache: &HttpCache, range: &str) -> Response {
    cache
        .construct_response(&range_request(Some(range)), &mut None)
        .await
        .expect("the cache has the part")
}

#[tokio::test]
async fn a_part_of_a_stored_206_names_its_own_range() {
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    // What a media element's first request, `bytes=0-`, is answered with.
    let stored = stored_response(
        StatusCode::PARTIAL_CONTENT,
        Some("bytes 0-99/100"),
        whole_body(),
    );
    cache.store(&range_request(Some("bytes=0-")), &stored).await;

    assert_part(&part_from_cache(&cache, "bytes=50-").await, 50, 99);
    assert_part(&part_from_cache(&cache, "bytes=10-19").await, 10, 19);
    // The stored range is what it was: the whole is still there to be had.
    assert_part(&part_from_cache(&cache, "bytes=0-99").await, 0, 99);
}

#[tokio::test]
async fn a_part_of_a_stored_206_that_begins_in_the_middle() {
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    let stored = stored_response(
        StatusCode::PARTIAL_CONTENT,
        Some("bytes 20-99/100"),
        whole_body()[20..].to_vec(),
    );
    cache
        .store(&range_request(Some("bytes=20-")), &stored)
        .await;

    assert_part(&part_from_cache(&cache, "bytes=50-").await, 50, 99);
    assert_part(&part_from_cache(&cache, "bytes=30-39").await, 30, 39);
    assert_part(&part_from_cache(&cache, "bytes=20-").await, 20, 99);
}

#[tokio::test]
async fn a_part_of_a_stored_200_names_its_own_range() {
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    let stored = stored_response(StatusCode::OK, None, whole_body());
    cache.store(&range_request(None), &stored).await;

    assert_part(&part_from_cache(&cache, "bytes=0-").await, 0, 99);
    assert_part(&part_from_cache(&cache, "bytes=50-").await, 50, 99);
    assert_part(&part_from_cache(&cache, "bytes=10-19").await, 10, 19);

    let whole = cache
        .construct_response(&range_request(None), &mut None)
        .await
        .expect("the cache has the whole");
    assert!(whole.headers.get(CONTENT_RANGE).is_none());
    assert_eq!(whole.headers.get(CONTENT_LENGTH).unwrap(), "100");

    // No bytes, no range to name: the server is asked.
    assert!(
        cache
            .construct_response(&range_request(Some("bytes=100-")), &mut None)
            .await
            .is_none()
    );
}

#[tokio::test]
async fn a_part_from_the_middle_of_a_stored_answer_says_where_it_begins() {
    let body: Vec<u8> = (0..9000u32).map(|offset| offset as u8).collect();
    for (status, content_range) in [
        (StatusCode::OK, None),
        (StatusCode::PARTIAL_CONTENT, Some("bytes 0-8999/9000")),
    ] {
        let cache = HttpCache::new(HttpCacheAssignment::Private);
        let stored = stored_response(status, content_range, body.clone());
        cache.store(&range_request(Some("bytes=0-")), &stored).await;

        let part = part_from_cache(&cache, "bytes=5000-").await;
        assert_eq!(part.status, StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            part.headers.get(CONTENT_RANGE).unwrap(),
            "bytes 5000-8999/9000"
        );
        assert_eq!(*part.body.lock(), ResponseBody::Done(body[5000..].to_vec()));
    }
}

#[tokio::test]
async fn a_part_keeps_its_range_after_a_304() {
    for (status, content_range, range) in [
        (StatusCode::OK, None, "bytes=50-"),
        (StatusCode::OK, None, "Bytes=50-"),
        (
            StatusCode::PARTIAL_CONTENT,
            Some("bytes 0-99/100"),
            "bytes=50-",
        ),
        (
            StatusCode::PARTIAL_CONTENT,
            Some("bytes 0-99/100"),
            "Bytes=50-",
        ),
    ] {
        let cache = HttpCache::new(HttpCacheAssignment::Private);
        let request = range_request(Some(range));
        let stored = stored_response(status, content_range, whole_body());
        cache.store(&request, &stored).await;

        let mut not_modified = stored_response(StatusCode::NOT_MODIFIED, None, vec![]);
        not_modified.headers.remove(CONTENT_LENGTH);
        let mut resources = cache.get_or_guard(CacheKey::new(&request)).await;
        let refreshed = refresh(
            &request,
            not_modified,
            &mut None,
            resources.try_as_mut().unwrap(),
        )
        .expect("the stored response is refreshed");
        drop(resources);

        assert_part(&refreshed, 50, 99);
        assert_part(&part_from_cache(&cache, "bytes=10-19").await, 10, 19);
    }
}

fn build_stale_while_revalidate_test_request() -> net_traits::request::Request {
    let url = ServoUrl::parse("https://servo.org").unwrap();
    RequestBuilder::new(
        None,
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .origin(url.origin())
    .build()
}

/// Store a response with the given `Cache-Control` value, then return the
/// freshness state [`ValidationStatus`] reported by the cache for a subsequent request.
async fn stale_while_revalidate_freshness_for_cache_control(
    cache_control: &str,
) -> ValidationStatus {
    let url = ServoUrl::parse("https://servo.org").unwrap();
    let request = build_stale_while_revalidate_test_request();

    let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
    let mut response = Response::new(url, timing);
    *response.body.lock() = ResponseBody::Done(vec![1, 2, 3]);
    response
        .headers
        .insert(CACHE_CONTROL, HeaderValue::from_str(cache_control).unwrap());

    let cache = HttpCache::new(HttpCacheAssignment::Private);
    cache.store(&request, &response).await;

    let mut done_chan = None;
    cache
        .construct_response_freshness(&request, &mut done_chan)
        .await
        .expect("a response should be constructable from the cache")
}

#[tokio::test]
async fn test_stale_within_stale_while_revalidate_window_serves_immediately_and_revalidates_in_background()
 {
    let validation_status =
        stale_while_revalidate_freshness_for_cache_control("max-age=0, stale-while-revalidate=30")
            .await;
    assert_eq!(
        validation_status,
        ValidationStatus::Stale {
            revalidate_in_background: true
        },
        "stale response within the stale-while-revalidate window should be served immediately \
         and revalidated in the background"
    );
}

#[tokio::test]
async fn test_stale_without_stale_while_revalidate_requires_synchronous_validation() {
    let validation_status = stale_while_revalidate_freshness_for_cache_control("max-age=0").await;
    assert_eq!(
        validation_status,
        ValidationStatus::Stale {
            revalidate_in_background: false
        },
        "stale response without stale-while-revalidate must be synchronously revalidated"
    );
}

#[tokio::test]
async fn test_stale_while_revalidate_not_used_when_request_demands_revalidation() {
    let url = ServoUrl::parse("https://servo.org").unwrap();

    let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
    let mut response = Response::new(url.clone(), timing);
    *response.body.lock() = ResponseBody::Done(vec![1, 2, 3]);
    response.headers.insert(
        CACHE_CONTROL,
        HeaderValue::from_str("max-age=0, stale-while-revalidate=30").unwrap(),
    );

    let store_request = build_stale_while_revalidate_test_request();
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    cache.store(&store_request, &response).await;

    let mut req_headers = HeaderMap::new();
    req_headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .origin(url.origin())
    .headers(req_headers)
    .build();

    let mut done_chan = None;
    let validation_status = cache
        .construct_response_freshness(&request, &mut done_chan)
        .await
        .expect("a response should be constructable from the cache");
    assert_eq!(
        validation_status,
        ValidationStatus::Stale {
            revalidate_in_background: false
        },
        "a no-cache request must trigger synchronous validation, not background revalidation"
    );
}

#[tokio::test]
async fn http_cache_get_items() {
    servo_config::prefs::set(Preferences {
        network_http_cache_size: 4,
        ..Default::default()
    });
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    let url = ServoUrl::parse(&format!("https://www.servo.org/really_long_request")).unwrap();
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .origin(url.origin())
    .build();
    let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
    let mut response = Response::new(url, timing);
    response
        .headers
        .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
    *response.body.lock() = ResponseBody::Done(vec![1, 2, 3]);
    cache.store(&request, &response).await;

    let cache_result = cache.construct_response(&request, &mut None).await;

    assert!(cache_result.is_some());
    let cache_result = cache_result.unwrap();
    assert_eq!(
        &*cache_result.body.lock(),
        &ResponseBody::Done(vec![1, 2, 3])
    );
}

#[tokio::test]
async fn http_cache_size() {
    servo_config::prefs::set(Preferences {
        network_http_cache_size: 4,
        ..Default::default()
    });
    let cache = HttpCache::new(HttpCacheAssignment::Private);

    // Fill requests that are not done
    for i in 0..4 {
        let url = ServoUrl::parse(&format!("https://www.servo.org/{i}")).unwrap();
        let request = RequestBuilder::new(
            None,
            UrlWithBlobClaim::new(url.clone(), None),
            Referrer::NoReferrer,
        )
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .origin(url.origin())
        .build();
        let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
        let mut response = Response::new(url, timing);
        response
            .headers
            .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
        *response.body.lock() = ResponseBody::Done(vec![1, 2, 3]);

        cache.store(&request, &response).await;
    }

    assert_eq!(cache.len(), 4);
}

#[tokio::test]
async fn http_cache_do_not_evict_unfinished_requests() {
    servo_config::prefs::set(Preferences {
        network_http_cache_size: 4,
        ..Default::default()
    });
    let cache = HttpCache::new(HttpCacheAssignment::Private);

    // Store a not yet finished request
    let not_finished_request = {
        let url = ServoUrl::parse(&format!("https://www.servo.org/really_long_request")).unwrap();
        let request = RequestBuilder::new(
            None,
            UrlWithBlobClaim::new(url.clone(), None),
            Referrer::NoReferrer,
        )
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .origin(url.origin())
        .build();
        let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
        let mut response = Response::new(url, timing);
        response
            .headers
            .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
        *response.body.lock() = ResponseBody::Receiving(vec![1, 2, 3]);
        cache.store(&request, &response).await;
        request
    };

    // Fill requests that are not done
    for i in 0..12 {
        let url = ServoUrl::parse(&format!("https://www.servo.org/{i}")).unwrap();
        let request = RequestBuilder::new(
            None,
            UrlWithBlobClaim::new(url.clone(), None),
            Referrer::NoReferrer,
        )
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .origin(url.origin())
        .build();
        let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
        let mut response = Response::new(url, timing);
        response
            .headers
            .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
        *response.body.lock() = ResponseBody::Done(vec![1, 2, 3]);

        cache.store(&request, &response).await;
    }

    let result = cache
        .construct_response(&not_finished_request, &mut None)
        .await;
    println!("cache {:?}", cache);
    assert!(result.is_some());
}

/// A cache that holds `body` as the answer with `status` to a request with `range`.
async fn cache_with(
    range: Option<&str>,
    status: StatusCode,
    content_range: Option<&str>,
    body: Vec<u8>,
) -> HttpCache {
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    let stored = stored_response(status, content_range, body);
    cache.store(&range_request(range), &stored).await;
    cache
}

/// The whole of the 100 bytes, stored in the two ways there are.
async fn caches_of_the_whole() -> [HttpCache; 2] {
    [
        cache_with(None, StatusCode::OK, None, whole_body()).await,
        cache_with(
            Some("bytes=0-"),
            StatusCode::PARTIAL_CONTENT,
            Some("bytes 0-99/100"),
            whole_body(),
        )
        .await,
    ]
}

/// The bytes `first` to `last` of the 100, stored as a part.
async fn cache_of_a_part(first: usize, last: usize) -> HttpCache {
    cache_with(
        Some(&format!("bytes={first}-{last}")),
        StatusCode::PARTIAL_CONTENT,
        Some(&format!("bytes {first}-{last}/100")),
        whole_body()[first..=last].to_vec(),
    )
    .await
}

/// The cache has no answer to a request with `range`, so the server is asked.
async fn assert_asks_the_server(cache: &HttpCache, range: &str) {
    let answer = cache
        .construct_response(&range_request(Some(range)), &mut None)
        .await;
    assert!(
        answer.is_none(),
        "{range:?} is answered with {:?}",
        answer.map(|response| response.headers)
    );
}

#[tokio::test]
async fn a_range_from_a_start() {
    for cache in caches_of_the_whole().await {
        assert_part(&part_from_cache(&cache, "bytes=0-").await, 0, 99);
        assert_part(&part_from_cache(&cache, "bytes=99-").await, 99, 99);
    }
}

#[tokio::test]
async fn a_range_between_two_numbers() {
    for cache in caches_of_the_whole().await {
        assert_part(&part_from_cache(&cache, "bytes=0-0").await, 0, 0);
        assert_part(&part_from_cache(&cache, "bytes=10-19").await, 10, 19);
    }
}

#[tokio::test]
async fn a_range_that_reaches_beyond_the_end_stops_at_the_end() {
    for cache in caches_of_the_whole().await {
        assert_part(&part_from_cache(&cache, "bytes=90-100").await, 90, 99);
        assert_part(
            &part_from_cache(&cache, "bytes=90-18446744073709551615").await,
            90,
            99,
        );
        assert_part(
            &part_from_cache(&cache, "bytes=90-99999999999999999999").await,
            90,
            99,
        );
    }
}

#[tokio::test]
async fn a_range_counted_from_the_end() {
    for cache in caches_of_the_whole().await {
        assert_part(&part_from_cache(&cache, "bytes=-1").await, 99, 99);
        assert_part(&part_from_cache(&cache, "bytes=-10").await, 90, 99);
        assert_part(&part_from_cache(&cache, "bytes=-100").await, 0, 99);
        // More than there is means all of it.
        assert_part(&part_from_cache(&cache, "bytes=-101").await, 0, 99);
        assert_part(
            &part_from_cache(&cache, "bytes=-99999999999999999999").await,
            0,
            99,
        );
    }
}

#[tokio::test]
async fn the_unit_and_the_list_may_be_written_in_other_ways() {
    for cache in caches_of_the_whole().await {
        assert_part(&part_from_cache(&cache, "Bytes=10-19").await, 10, 19);
        assert_part(&part_from_cache(&cache, "bytes=10-19,").await, 10, 19);
        assert_part(&part_from_cache(&cache, "bytes=, \t10-19 ,").await, 10, 19);
    }
}

#[tokio::test]
async fn several_ranges_go_to_the_server() {
    for cache in caches_of_the_whole().await {
        assert_asks_the_server(&cache, "bytes=0-1,5-6").await;
        assert_asks_the_server(&cache, "bytes=0-1, -5").await;
        assert_asks_the_server(&cache, "bytes=200-,0-1").await;

        // In two header lines.
        let mut request = range_request(Some("bytes=0-1"));
        request
            .headers
            .append(RANGE, HeaderValue::from_static("bytes=5-6"));
        assert!(
            cache
                .construct_response(&request, &mut None)
                .await
                .is_none()
        );
    }
}

#[tokio::test]
async fn a_range_that_cannot_be_satisfied_goes_to_the_server() {
    for cache in caches_of_the_whole().await {
        assert_asks_the_server(&cache, "bytes=100-").await;
        assert_asks_the_server(&cache, "bytes=100-200").await;
        assert_asks_the_server(&cache, "bytes=99999999999999999999-").await;
        assert_asks_the_server(&cache, "bytes=-0").await;
    }

    let empty = cache_with(None, StatusCode::OK, None, vec![]).await;
    assert_asks_the_server(&empty, "bytes=0-").await;
    assert_asks_the_server(&empty, "bytes=-5").await;
}

#[tokio::test]
async fn a_range_that_is_not_well_formed_goes_to_the_server() {
    for cache in caches_of_the_whole().await {
        for range in [
            "bytes=",
            "bytes=,",
            "bytes=-",
            "bytes=x",
            "bytes=5",
            "bytes=a-b",
            "bytes=-x",
            "bytes=5-x",
            "bytes=+5-9",
            "bytes=5-+9",
            "bytes=5 - 9",
            "bytes=1-2-3",
            "bytes=10-2",
            "bytes = 0-1",
            "bytes 0-1",
            "items=0-1",
            "",
        ] {
            assert_asks_the_server(&cache, range).await;
        }

        let mut request = range_request(None);
        request
            .headers
            .insert(RANGE, HeaderValue::from_bytes(b"bytes=0-\xff").unwrap());
        assert!(
            cache
                .construct_response(&request, &mut None)
                .await
                .is_none()
        );
    }
}

#[tokio::test]
async fn a_stored_part_answers_only_what_it_holds() {
    let cache = cache_of_a_part(20, 59).await;
    assert_part(&part_from_cache(&cache, "bytes=20-59").await, 20, 59);
    assert_part(&part_from_cache(&cache, "bytes=30-39").await, 30, 39);
    for range in [
        "bytes=19-30",
        "bytes=50-60",
        "bytes=50-",
        "bytes=20-",
        "bytes=-10",
        "bytes=-80",
        "bytes=60-70",
        "bytes=100-",
        "bytes=10-2",
        "bytes=30-25",
        "bytes=30-10",
        "bytes=-0",
        "bytes=x",
        "bytes=30-31,40-41",
    ] {
        assert_asks_the_server(&cache, range).await;
    }
}

#[tokio::test]
async fn a_stored_part_that_ends_at_the_end_answers_from_the_end() {
    let cache = cache_of_a_part(60, 99).await;
    assert_part(&part_from_cache(&cache, "bytes=-1").await, 99, 99);
    assert_part(&part_from_cache(&cache, "bytes=-10").await, 90, 99);
    assert_part(&part_from_cache(&cache, "bytes=-40").await, 60, 99);
    assert_part(&part_from_cache(&cache, "bytes=60-").await, 60, 99);
    assert_part(&part_from_cache(&cache, "bytes=90-1000").await, 90, 99);
    assert_asks_the_server(&cache, "bytes=-41").await;
    assert_asks_the_server(&cache, "bytes=-1000").await;
    assert_asks_the_server(&cache, "bytes=59-").await;
}

#[tokio::test]
async fn another_stored_part_is_asked_when_one_does_not_hold_the_range() {
    let cache = cache_of_a_part(0, 19).await;
    let request = range_request(Some("bytes=60-"));
    let stored = stored_response(
        StatusCode::PARTIAL_CONTENT,
        Some("bytes 60-99/100"),
        whole_body()[60..].to_vec(),
    );
    cache.store(&request, &stored).await;

    assert_part(&part_from_cache(&cache, "bytes=5-9").await, 5, 9);
    assert_part(&part_from_cache(&cache, "bytes=-5").await, 95, 99);
}

#[tokio::test]
async fn a_stored_part_that_does_not_say_enough_is_not_used() {
    for content_range in [
        "bytes 0-9/*",
        "bytes */0",
        "bytes */100",
        "bytes 0-0/0",
        "none",
    ] {
        let cache = cache_with(
            Some("bytes=0-9"),
            StatusCode::PARTIAL_CONTENT,
            Some(content_range),
            whole_body()[..10].to_vec(),
        )
        .await;
        assert_asks_the_server(&cache, "bytes=0-").await;
        assert_asks_the_server(&cache, "bytes=0-0").await;
        assert_asks_the_server(&cache, "bytes=-5").await;
    }
}

#[tokio::test]
async fn a_stored_part_with_fewer_bytes_than_it_names_is_not_stretched() {
    let cache = cache_with(
        Some("bytes=60-"),
        StatusCode::PARTIAL_CONTENT,
        Some("bytes 60-99/100"),
        whole_body()[60..90].to_vec(),
    )
    .await;
    assert_asks_the_server(&cache, "bytes=60-").await;
    assert_asks_the_server(&cache, "bytes=95-").await;
    assert_asks_the_server(&cache, "bytes=-5").await;
    assert_part(&part_from_cache(&cache, "bytes=60-89").await, 60, 89);
}

#[tokio::test]
async fn a_stored_part_with_more_bytes_than_it_names_gives_no_more_than_it_names() {
    let cache = cache_with(
        Some("bytes=20-29"),
        StatusCode::PARTIAL_CONTENT,
        Some("bytes 20-29/100"),
        whole_body()[20..60].to_vec(),
    )
    .await;
    assert_asks_the_server(&cache, "bytes=20-35").await;
    assert_part(&part_from_cache(&cache, "bytes=20-29").await, 20, 29);
}

#[tokio::test]
async fn a_body_that_is_still_arriving_goes_to_the_server() {
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    let stored = stored_response(StatusCode::OK, None, vec![]);
    *stored.body.lock() = ResponseBody::Receiving(vec![1, 2, 3]);
    cache.store(&range_request(None), &stored).await;

    assert_asks_the_server(&cache, "bytes=0-").await;
    assert_asks_the_server(&cache, "bytes=-2").await;
}

#[tokio::test]
async fn an_answer_that_a_range_could_not_be_satisfied_is_not_used_again() {
    let cache = cache_with(
        Some("bytes=200-"),
        StatusCode::RANGE_NOT_SATISFIABLE,
        Some("bytes */100"),
        vec![],
    )
    .await;

    assert_asks_the_server(&cache, "bytes=0-").await;
    assert!(
        cache
            .construct_response(&range_request(None), &mut None)
            .await
            .is_none()
    );
}

/// As [`stored_response`], but stale from the start, and with a validator and a type of its own.
fn stale_response(
    status: StatusCode,
    content_range: Option<&str>,
    content_type: &'static str,
    body: Vec<u8>,
) -> Response {
    let mut response = stored_response(status, content_range, body);
    response.headers.remove(CACHE_CONTROL);
    response.headers.insert(
        EXPIRES,
        HeaderValue::from_static("Thu, 01 Jan 1970 00:00:00 GMT"),
    );
    response
        .headers
        .insert(ETAG, HeaderValue::from_static("\"a\""));
    response
        .headers
        .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

/// The server answers the request with `range` with a 304; the answer that the cache gives then.
async fn answer_after_a_304(cache: &HttpCache, range: &str) -> Response {
    let request = range_request(Some(range));
    let mut not_modified = stored_response(StatusCode::NOT_MODIFIED, None, vec![]);
    not_modified.headers.remove(CONTENT_LENGTH);
    let mut resources = cache.get_or_guard(CacheKey::new(&request)).await;
    refresh(
        &request,
        not_modified,
        &mut None,
        resources.try_as_mut().unwrap(),
    )
    .expect("a stored response is refreshed")
}

async fn freshness(cache: &HttpCache, range: &str) -> ValidationStatus {
    cache
        .construct_response_freshness(&range_request(Some(range)), &mut None)
        .await
        .expect("the cache has the part")
}

#[tokio::test]
async fn a_304_renews_the_whole_answer_that_the_part_is_cut_from() {
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    let stored = stale_response(StatusCode::OK, None, "video/webm", whole_body());
    cache.store(&range_request(None), &stored).await;
    let mut unsatisfied = stored_response(
        StatusCode::RANGE_NOT_SATISFIABLE,
        Some("bytes */100"),
        vec![],
    );
    unsatisfied
        .headers
        .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
    cache
        .store(&range_request(Some("bytes=200-")), &unsatisfied)
        .await;

    let answer = answer_after_a_304(&cache, "bytes=10-19").await;

    assert_part(&answer, 10, 19);
    assert_eq!(answer.headers.get(CONTENT_TYPE).unwrap(), "video/webm");
    assert_eq!(
        freshness(&cache, "bytes=10-19").await,
        ValidationStatus::Valid
    );
}

#[tokio::test]
async fn a_304_renews_a_whole_answer_that_was_stored_after_a_part() {
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    let part = stale_response(
        StatusCode::PARTIAL_CONTENT,
        Some("bytes 0-49/100"),
        "text/plain",
        whole_body()[..50].to_vec(),
    );
    cache.store(&range_request(Some("bytes=0-49")), &part).await;
    let whole = stale_response(StatusCode::OK, None, "video/webm", whole_body());
    cache.store(&range_request(None), &whole).await;

    let answer = answer_after_a_304(&cache, "bytes=10-19").await;

    assert_part(&answer, 10, 19);
    assert_eq!(answer.headers.get(CONTENT_TYPE).unwrap(), "video/webm");
    assert_eq!(
        freshness(&cache, "bytes=10-19").await,
        ValidationStatus::Valid
    );
}

#[tokio::test]
async fn a_304_renews_the_stored_part_that_the_answer_is_cut_from() {
    for (range, first, content_type, other) in [
        ("bytes=0-9", 0, "video/webm", "bytes=50-59"),
        ("bytes=50-59", 50, "video/mp4", "bytes=0-9"),
    ] {
        let cache = HttpCache::new(HttpCacheAssignment::Private);
        // An answer for another language, which these requests cannot be given.
        let mut in_german = range_request(None);
        in_german
            .headers
            .insert(ACCEPT_LANGUAGE, HeaderValue::from_static("de"));
        let mut german = stored_response(StatusCode::OK, None, whole_body());
        german
            .headers
            .insert(VARY, HeaderValue::from_static("accept-language"));
        cache.store(&in_german, &german).await;
        for (content_range, content_type, body) in [
            ("bytes 0-49/100", "video/webm", &whole_body()[..50]),
            ("bytes 50-99/100", "video/mp4", &whole_body()[50..]),
        ] {
            let part = stale_response(
                StatusCode::PARTIAL_CONTENT,
                Some(content_range),
                content_type,
                body.to_vec(),
            );
            cache.store(&range_request(Some("bytes=0-")), &part).await;
        }

        let answer = answer_after_a_304(&cache, range).await;

        assert_part(&answer, first, first + 9);
        assert_eq!(answer.headers.get(CONTENT_TYPE).unwrap(), content_type);
        assert_eq!(freshness(&cache, range).await, ValidationStatus::Valid);
        // The other part was not asked about, and is as stale as it was.
        assert_eq!(
            freshness(&cache, other).await,
            ValidationStatus::Stale {
                revalidate_in_background: false
            }
        );
    }
}

fn limited_request(name: &str) -> Request {
    let url = ServoUrl::parse(&format!("https://www.servo.org/{name}")).unwrap();
    RequestBuilder::new(
        None,
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .origin(url.origin())
    .build()
}

/// Stores a finished answer of `length` bytes and trims, as the loader does when a body ends.
async fn store_and_trim(cache: &HttpCache, name: &str, length: usize) {
    let request = limited_request(name);
    let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
    let mut response = Response::new(request.current_url(), timing);
    response
        .headers
        .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
    *response.body.lock() = ResponseBody::Done(vec![0; length]);
    cache.store(&request, &response).await;
    let body = response.body.clone();
    drop(response);
    cache.trim(&body, false);
}

async fn held(cache: &HttpCache, names: &[&'static str]) -> Vec<&'static str> {
    let mut held = vec![];
    for &name in names {
        if cache.holds(&limited_request(name)).await {
            held.push(name);
        }
    }
    held
}

#[tokio::test]
async fn above_the_limit_of_bytes_what_was_used_longest_ago_leaves() {
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    cache.set_max_bytes(800);
    for name in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        store_and_trim(&cache, name, 100).await;
    }
    assert_eq!(cache.len(), 8);

    // The first is used again, so the second is now the one used longest ago.
    drop(
        cache
            .get_or_guard(CacheKey::new(&limited_request("a")))
            .await,
    );
    store_and_trim(&cache, "i", 100).await;

    // Down to seven eighths of the limit, so two leave.
    assert_eq!(
        held(&cache, &["a", "b", "c", "d", "e", "f", "g", "h", "i"]).await,
        ["a", "d", "e", "f", "g", "h", "i"]
    );
    // The next fits, and nothing more leaves for it.
    store_and_trim(&cache, "j", 100).await;
    assert_eq!(cache.len(), 8);
}

#[tokio::test]
async fn one_large_answer_does_not_push_out_the_rest() {
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    cache.set_max_bytes(800);
    store_and_trim(&cache, "a", 100).await;
    store_and_trim(&cache, "b", 100).await;
    // More than an eighth of the limit, and less than the limit.
    store_and_trim(&cache, "large", 101).await;

    assert_eq!(held(&cache, &["a", "b", "large"]).await, ["a", "b"]);

    // Nor from a cache that is at its limit without it.
    for name in ["c", "d", "e", "f", "g", "h"] {
        store_and_trim(&cache, name, 100).await;
    }
    store_and_trim(&cache, "large", 101).await;
    assert_eq!(cache.len(), 8);
}

#[tokio::test]
async fn a_body_that_is_arriving_or_being_read_stays() {
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    cache.set_max_bytes(800);
    let request = limited_request("arriving");
    let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
    let mut response = Response::new(request.current_url(), timing);
    response
        .headers
        .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
    *response.body.lock() = ResponseBody::Receiving(vec![0; 100]);
    cache.store(&request, &response).await;
    drop(response);
    store_and_trim(&cache, "read", 100).await;
    let reader = cache
        .construct_response(&limited_request("read"), &mut None)
        .await
        .unwrap();

    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
    for name in names {
        store_and_trim(&cache, name, 100).await;
    }

    assert_eq!(
        held(&cache, &["arriving", "read", "a", "b", "c", "d", "e", "j"]).await,
        ["arriving", "read", "e", "j"]
    );
    drop(reader);
}

#[tokio::test]
async fn a_body_that_broke_off_is_not_kept() {
    let cache = HttpCache::new(HttpCacheAssignment::Private);
    let request = limited_request("broken");
    let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
    let mut response = Response::new(request.current_url(), timing);
    response
        .headers
        .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
    *response.body.lock() = ResponseBody::Done(vec![0; 100]);
    cache.store(&request, &response).await;
    store_and_trim(&cache, "whole", 100).await;

    response.aborted.store(true, Ordering::Release);
    cache.trim(&response.body, true);

    assert_eq!(held(&cache, &["broken", "whole"]).await, ["whole"]);
    // The address itself stays, without answers, for the disk cache to take over.
    assert_eq!(cache.len(), 2);
}
