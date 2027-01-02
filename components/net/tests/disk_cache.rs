/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use crossbeam_channel::Sender;
use http::header::CACHE_CONTROL;
use http::{HeaderValue, Method, StatusCode};
use http_body_util::combinators::BoxBody;
use hyper::body::Incoming;
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::async_runtime::{self, spawn_blocking_task, spawn_task};
use net::http_cache::{CacheKey, CachedResourcesOrGuard, HttpCache};
use net::http_loader::HttpState;
use net::test_util::{make_body, make_server};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{CacheMode, Referrer, Request, RequestBuilder};
use net_traits::response::{Response, ResponseBody};
use net_traits::third_party::{self, Above, NetworkPartition};
use net_traits::{ResourceFetchTiming, ResourceTimingType};
use parking_lot::Mutex;
use servo_base::id::{Index, PipelineId, PipelineNamespaceId};
use servo_config::prefs::Preferences;
use servo_url::{ImmutableOrigin, ServoUrl};

use crate::{fetch_with_context, new_fetch_context_with_cache, noted_page};

/// The key of what the test page asks of `url`, its own site.
fn key_of(url: &ServoUrl) -> CacheKey {
    let page = noted_page().expect("a page");
    let partition = NetworkPartition::of_page(page, Some(&url.origin()), url);
    CacheKey::from_url(url.clone(), &partition)
}

/// What a key with an opaque site names is gone with the run, so it is not written. And a file of
/// a version before, whose table had addresses as keys, is taken over empty.
#[test]
fn only_what_a_later_run_can_ask_for_is_written_to_disk() {
    let _runtime = async_runtime::init_async_runtime();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("cache.sqlite3");
    {
        let database = rusqlite::Connection::open(&file).unwrap();
        database
            .execute_batch(
                "CREATE TABLE disk_cache (key TEXT NOT NULL PRIMARY KEY, data BLOB NOT NULL, \
                 size INTEGER NOT NULL, insertion_timestamp INTEGER NOT NULL); \
                 INSERT INTO disk_cache VALUES ('https://www.servo.org/', x'00', 1, 1);",
            )
            .unwrap();
    }
    servo_config::prefs::set(Preferences {
        network_http_disk_cache_enabled: true,
        ..Default::default()
    });
    let path = folder.path().to_owned();
    let state = new_fetch_context_with_cache(None, None, None, Some(path)).state;
    let disk_cache = state.http_cache.disk_cache().expect("a disk cache");
    assert!(disk_cache.keys_in_database().is_empty());
    let tables: i64 = rusqlite::Connection::open(&file)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'disk_cache'",
            (),
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(tables, 0, "the old table is still there");

    let url = ServoUrl::parse("https://www.servo.org/kept").unwrap();
    let request = |page, origin| {
        RequestBuilder::new(
            None,
            UrlWithBlobClaim::new(url.clone(), None),
            Referrer::NoReferrer,
        )
        .pipeline_id(page)
        .origin(origin)
        .build()
    };
    // The test page, one with an opaque origin, and the browser itself.
    let requests = [
        request(noted_page(), url.origin()),
        request(noted_page(), ImmutableOrigin::new_opaque()),
        request(None, url.origin()),
    ];
    spawn_blocking_task(async move {
        for request in requests {
            let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
            let mut response = Response::new(request.current_url(), timing);
            response
                .headers
                .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
            *response.body.lock() = ResponseBody::Done(vec![0; 100]);
            state.http_cache.store(&request, &response).await;
        }
        assert_eq!(state.http_cache.len(), 3);
        state.http_cache.drain_to_disk().await;
    });
    assert_eq!(
        disk_cache.keys_in_database(),
        ["https://servo.org  https://www.servo.org/kept"]
    );
}

/// Clearing one site deletes what it keeps as its own, with what it embeds, what it keeps embedded
/// below another one, and what another site has of its address.
#[test]
fn clearing_a_site_deletes_what_it_has_on_disk() {
    const A: &str = "https://www.a.test/";
    const B: &str = "https://b.test/";

    let _runtime = async_runtime::init_async_runtime();
    let folder = tempfile::tempdir().unwrap();
    servo_config::prefs::set(Preferences {
        network_http_disk_cache_enabled: true,
        ..Default::default()
    });
    let path = folder.path().to_owned();
    let state = new_fetch_context_with_cache(None, None, None, Some(path)).state;
    let disk_cache = state.http_cache.disk_cache().expect("a disk cache");

    // Who asks for a file of a and one of c: a page of a and one of b, and a frame of each below
    // the other.
    let urls = ["https://www.a.test/file", "https://c.test/?https://a.test/"]
        .map(|url| ServoUrl::parse(url).unwrap());
    let origin = |address| ServoUrl::parse(address).unwrap().origin();
    let requests = [
        (Above::Nothing, A),
        (Above::Nothing.with(&origin(A)), B),
        (Above::Nothing, B),
        (Above::Nothing.with(&origin(B)), A),
    ]
    .into_iter()
    .zip(1..)
    .flat_map(|((above, document), index)| {
        let page = PipelineId {
            namespace_id: PipelineNamespaceId(2869),
            index: Index::new(index).unwrap(),
        };
        third_party::note_page(page, above, false);
        urls.clone().map(|url| {
            RequestBuilder::new(None, UrlWithBlobClaim::new(url, None), Referrer::NoReferrer)
                .pipeline_id(Some(page))
                .origin(origin(document))
                .build()
        })
    })
    .collect::<Vec<_>>();
    let cache = state.clone();
    spawn_blocking_task(async move {
        for request in requests {
            let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
            let mut response = Response::new(request.current_url(), timing);
            response
                .headers
                .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
            *response.body.lock() = ResponseBody::Done(vec![0; 100]);
            cache.http_cache.store(&request, &response).await;
        }
        cache.http_cache.drain_to_disk().await;
    });
    let keys = || {
        let mut keys = disk_cache.keys_in_database();
        keys.sort();
        keys
    };
    let all = [
        "https://a.test  https://c.test/?https://a.test/",
        "https://a.test  https://www.a.test/file",
        "https://a.test https://b.test https://c.test/?https://a.test/",
        "https://a.test https://b.test https://www.a.test/file",
        "https://b.test  https://c.test/?https://a.test/",
        "https://b.test  https://www.a.test/file",
        "https://b.test https://a.test https://c.test/?https://a.test/",
        "https://b.test https://a.test https://www.a.test/file",
    ];
    assert_eq!(keys(), all);
    state.http_cache.clear_sites(&["test".to_owned()]);
    assert_eq!(keys(), all);
    state.http_cache.clear_sites(&["a.test".to_owned()]);
    assert_eq!(keys(), [all[4]]);
}

#[test]
fn simple_disk_restore() {
    let _runtime = async_runtime::init_async_runtime();
    let disk_cache_folder = tempfile::tempdir().unwrap();
    let disk_cache_path = disk_cache_folder.path().to_owned();

    servo_config::prefs::set(Preferences {
        network_http_cache_size: 1,
        network_http_disk_cache_enabled: true,
        ..Default::default()
    });

    let mut fetch_context = new_fetch_context_with_cache(None, None, None, Some(disk_cache_path));
    {
        let cache = &fetch_context.state.http_cache;
        let disk_cache = cache.disk_cache();
        assert!(disk_cache.is_some());
        let disk_cache = disk_cache.unwrap();
        assert!(disk_cache.keys_in_database().is_empty());
    }

    let mut key_to_bytes: HashMap<CacheKey, Vec<u8>> = HashMap::new();

    // Put 4 elements in the cache. As the memory size is 1, 3 should be evicted.
    for _i in 0..4 {
        let mut bytes = [0u8; 10];
        rand::fill(&mut bytes);
        let handler =
            move |_request: HyperRequest<Incoming>,
                  response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                response
                    .headers_mut()
                    .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
                *response.body_mut() = make_body(bytes.to_vec());
                *response.status_mut() = StatusCode::OK;
            };
        let (server, url) = make_server(handler);

        let request = RequestBuilder::new(None, url.clone(), Referrer::NoReferrer)
            .method(Method::GET)
            .cache_mode(CacheMode::ForceCache)
            .origin(url.origin())
            .pipeline_id(noted_page())
            .policy_container(Default::default())
            .build();

        key_to_bytes.insert(key_of(&url.url()), bytes.to_vec());

        let _response = fetch_with_context(request, &mut fetch_context);
        server.close();
    }

    let disk_cache = fetch_context.state.http_cache.disk_cache();
    assert!(disk_cache.is_some());
    let disk_cache = disk_cache.unwrap();
    let disk_cache_clone = disk_cache.clone();

    // Preventing race as sending to disk cache is lazy
    let now = Instant::now();
    while Instant::now() < now + Duration::from_secs(3) {
        if disk_cache_clone.keys_in_database().len() == 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }

    let values_in_database = disk_cache.keys_in_database();
    assert_eq!(values_in_database.len(), 3);
    let key_in_database = |text: &String| {
        let mut keys = key_to_bytes.keys();
        keys.find(|key| key.on_disk().as_ref() == Some(text))
            .expect("a key that was not asked for")
            .clone()
    };
    let value1 = key_in_database(&values_in_database[0]);
    let value2 = key_in_database(&values_in_database[1]);

    let (sender1, receiver1) = crossbeam_channel::unbounded();
    let (sender2, receiver2) = crossbeam_channel::unbounded();

    let key_to_bytes = Arc::new(Mutex::new(key_to_bytes));

    let state = fetch_context.state.clone();
    let key_to_bytes_clone = key_to_bytes.clone();
    spawn_task(async move {
        let bytes = key_to_bytes_clone.lock().get(&value1).unwrap().to_owned();
        let mut value = state.http_cache.get_or_guard(value1).await;
        assert!(
            value.try_as_mut().is_some(),
            "Could not restore value that was sent to disk"
        );
        assert_eq!(
            *value.try_as_mut().unwrap().first().unwrap().body().lock(),
            ResponseBody::Done(bytes)
        );
        assert!(sender1.send(()).is_ok());
    });

    let state = fetch_context.state.clone();
    let key_to_bytes_clone = key_to_bytes.clone();
    spawn_task(async move {
        let bytes = key_to_bytes_clone.lock().get(&value2).unwrap().to_owned();
        let mut value = state.http_cache.get_or_guard(value2).await;
        assert!(
            value.try_as_mut().is_some(),
            "Could not restore value that was sent to disk"
        );
        assert_eq!(
            *value.try_as_mut().unwrap().first().unwrap().body().lock(),
            ResponseBody::Done(bytes)
        );
        assert!(sender2.send(()).is_ok());
    });

    receiver1
        .recv_deadline(Instant::now() + Duration::from_secs(2))
        .expect("Timeout");
    receiver2
        .recv_deadline(Instant::now() + Duration::from_secs(2))
        .expect("Timeout");
}

fn find_current_serialized_cache_size(body_size: usize, sender: Sender<usize>) {
    servo_config::prefs::set(Preferences {
        network_http_cache_size: 1,
        ..Default::default()
    });

    let mut fetch_context = new_fetch_context_with_cache(None, None, None, None);
    let mut bytes = vec![0u8; body_size];
    rand::fill(&mut bytes);
    let handler =
        move |_request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
            *response.body_mut() = make_body(bytes.to_vec());
            *response.status_mut() = StatusCode::OK;
        };
    let (server, url) = make_server(handler);

    let request = RequestBuilder::new(None, url.clone(), Referrer::NoReferrer)
        .method(Method::GET)
        .cache_mode(CacheMode::ForceCache)
        .origin(url.origin())
        .pipeline_id(noted_page())
        .policy_container(Default::default())
        .build();

    let _response = fetch_with_context(request, &mut fetch_context);
    server.close();
    let state = fetch_context.state.clone();
    spawn_task(async move {
        let mut guard = state.http_cache.get_or_guard(key_of(&url.url())).await;
        let response = guard.try_as_mut().unwrap();
        let length = postcard::to_stdvec(response).unwrap().len();
        assert!(sender.send(length).is_ok());
    });
}

#[test]
#[ignore = "unreliable: fails in 13 of 20 runs alone; the disk cache is off by default (#559)"]
fn disk_cache_evict_oldest_entry_first() {
    const BODY_SIZE: usize = 1000;
    let _runtime = async_runtime::init_async_runtime();
    let disk_cache_folder = tempfile::tempdir().unwrap();
    let disk_cache_path = disk_cache_folder.path().to_owned();

    let (sender, receiver) = crossbeam_channel::unbounded();

    find_current_serialized_cache_size(BODY_SIZE, sender);

    let serialized_size = receiver
        .recv_deadline(Instant::now() + Duration::from_secs(2))
        .expect("Deadline reached");

    servo_config::prefs::set(Preferences {
        network_http_cache_size: 1,
        network_http_disk_cache_enabled: true,
        network_http_disk_cache_size: ((serialized_size as f64) * 1.5).round() as u64,
        ..Default::default()
    });

    let mut fetch_context = new_fetch_context_with_cache(None, None, None, Some(disk_cache_path));
    {
        let cache = &fetch_context.state.http_cache;
        let disk_cache = cache.disk_cache();
        assert!(disk_cache.is_some());
        let disk_cache = disk_cache.unwrap();
        assert!(disk_cache.keys_in_database().is_empty());
    }

    let mut key_to_bytes: HashMap<CacheKey, Vec<u8>> = HashMap::new();
    let mut keys_in_order = vec![];

    // Put 4 elements in the cache. As the memory size is 1, 3 should be evicted.
    for _i in 0..4 {
        let mut bytes = vec![0u8; BODY_SIZE];
        rand::fill(&mut bytes);
        let bytes_clone = bytes.clone();
        let handler =
            move |_request: HyperRequest<Incoming>,
                  response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                response
                    .headers_mut()
                    .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
                *response.body_mut() = make_body(bytes.clone());
                *response.status_mut() = StatusCode::OK;
            };
        let (server, url) = make_server(handler);

        let request = RequestBuilder::new(None, url.clone(), Referrer::NoReferrer)
            .method(Method::GET)
            .cache_mode(CacheMode::ForceCache)
            .origin(url.origin())
            .pipeline_id(noted_page())
            .policy_container(Default::default())
            .build();

        key_to_bytes.insert(key_of(&url.url()), bytes_clone);
        keys_in_order.push(key_of(&url.url()).on_disk().unwrap());

        let _response = fetch_with_context(request, &mut fetch_context);
        server.close();
        // Disk Cache has a granularity of seconds.
        std::thread::sleep(Duration::from_secs(1) + Duration::from_millis(1));
    }

    let disk_cache = fetch_context.state.http_cache.disk_cache();
    assert!(disk_cache.is_some());
    let disk_cache = disk_cache.unwrap();
    let disk_cache_clone = disk_cache.clone();

    // Preventing race as sending to disk cache is lazy
    let now = Instant::now();
    while Instant::now() < now + Duration::from_secs(3) {
        if disk_cache_clone.keys_in_database() == vec![keys_in_order.get(3).unwrap().clone()] {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }

    let values_in_database = disk_cache.keys_in_database();

    // We put 1,2,3,4 in the cache. We cannot guarantee which element stays in the memory cache.
    // If 1 stays in memory, 4 is in disk and, hence, 2 should not be in it.
    // If 4 is in memory, then 3 is in disk, hence, 2 is not in it.
    let value1 = values_in_database[0].clone();

    assert!((Some(&value1) == keys_in_order.get(2)) || (Some(&value1) == keys_in_order.get(3)));
}

/// An answer whose connection was cut off is not written to disk.
#[test]
fn a_cut_off_answer_is_not_sent_to_disk() {
    let _runtime = async_runtime::init_async_runtime();
    let disk_cache_folder = tempfile::tempdir().unwrap();
    let disk_cache_path = disk_cache_folder.path().to_owned();

    servo_config::prefs::set(Preferences {
        network_http_disk_cache_enabled: true,
        ..Default::default()
    });

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = ServoUrl::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut head = Vec::new();
        let mut byte = [0];
        while !head.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        // Closed before the length that it gives.
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nCache-Control: max-age=36000\r\n\r\nsome",
            )
            .unwrap();
    });

    let mut fetch_context = new_fetch_context_with_cache(None, None, None, Some(disk_cache_path));
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .method(Method::GET)
    .origin(url.origin())
    .pipeline_id(noted_page())
    .policy_container(Default::default())
    .build();
    let response = fetch_with_context(request, &mut fetch_context);
    server.join().unwrap();
    assert_eq!(
        *response.actual_response().body.lock(),
        ResponseBody::Done(b"some".to_vec())
    );

    let state = fetch_context.state.clone();
    let key = key_of(&url);
    let kept = spawn_blocking_task(async move {
        state.http_cache.drain_to_disk().await;
        let mut value = state.http_cache.get_or_guard(key).await;
        value
            .try_as_mut()
            .expect("the address is not in the disk cache")
            .len()
    });
    assert_eq!(kept, 0);
}

/// A body that comes back from the disk cache counts against the limit of the memory cache.
#[test]
fn a_body_from_the_disk_cache_is_counted() {
    let _runtime = async_runtime::init_async_runtime();
    let disk_cache_folder = tempfile::tempdir().unwrap();
    let disk_cache_path = disk_cache_folder.path().to_owned();

    servo_config::prefs::set(Preferences {
        network_http_disk_cache_enabled: true,
        ..Default::default()
    });

    let earlier =
        new_fetch_context_with_cache(None, None, None, Some(disk_cache_path.clone())).state;
    let later = new_fetch_context_with_cache(None, None, None, Some(disk_cache_path)).state;
    later.http_cache.set_max_bytes(800);

    spawn_blocking_task(async move {
        let request = |name: &str| {
            let url = ServoUrl::parse(&format!("https://www.servo.org/{name}")).unwrap();
            RequestBuilder::new(
                None,
                UrlWithBlobClaim::new(url.clone(), None),
                Referrer::NoReferrer,
            )
            .pipeline_id(noted_page())
            .origin(url.origin())
            .build()
        };
        let answer = |name: &str| {
            let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
            let mut response = Response::new(request(name).current_url(), timing);
            response
                .headers
                .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
            *response.body.lock() = ResponseBody::Done(vec![0; 100]);
            response
        };

        earlier
            .http_cache
            .store(&request("disk"), &answer("disk"))
            .await;
        earlier.http_cache.drain_to_disk().await;

        // As many bytes as the limit allows.
        for name in ["a", "b", "c", "d", "e", "f", "g", "h"] {
            let response = answer(name);
            later.http_cache.store(&request(name), &response).await;
            let body = response.body.clone();
            drop(response);
            later.http_cache.trim(&body, false);
        }
        assert_eq!(later.http_cache.len(), 8);

        drop(
            later
                .http_cache
                .get_or_guard(CacheKey::of_request(&request("disk")))
                .await,
        );

        assert!(later.http_cache.holds(&request("disk")).await);
        assert!(!later.http_cache.holds(&request("a")).await);
        assert!(!later.http_cache.holds(&request("b")).await);
        assert!(later.http_cache.holds(&request("c")).await);
    });
}

/// What is cleared, and what is on disk afterwards of an answer of a.test and one of b.test.
const CLEARINGS: [(&str, fn(&HttpCache), &[&str]); 3] = [
    ("everything", HttpCache::clear, &[]),
    (
        "a",
        |cache| cache.clear_sites(&["a.test".to_owned()]),
        &[B_ON_DISK],
    ),
    (
        "another site",
        |cache| cache.clear_sites(&["e.test".to_owned()]),
        &[A_ON_DISK, B_ON_DISK],
    ),
];
const A: &str = "https://a.test/file";
const B: &str = "https://b.test/file";
const A_ON_DISK: &str = "https://a.test  https://a.test/file";
const B_ON_DISK: &str = "https://b.test  https://b.test/file";

/// What the test page asks of `address`, its own site.
fn request_of(address: &str) -> Request {
    let url = ServoUrl::parse(address).unwrap();
    RequestBuilder::new(
        None,
        UrlWithBlobClaim::new(url.clone(), None),
        Referrer::NoReferrer,
    )
    .pipeline_id(noted_page())
    .origin(url.origin())
    .build()
}

/// Put an answer to [`request_of`] `address` into the memory cache.
fn store_answer(state: &Arc<HttpState>, address: &str) {
    let (state, request) = (state.clone(), request_of(address));
    spawn_blocking_task(async move {
        let timing = ResourceFetchTiming::new(ResourceTimingType::Navigation);
        let mut response = Response::new(request.current_url(), timing);
        response
            .headers
            .insert(CACHE_CONTROL, HeaderValue::from_static("max-age=36000"));
        *response.body.lock() = ResponseBody::Done(vec![0; 100]);
        state.http_cache.store(&request, &response).await;
    })
}

/// An answer that is being read back from the disk when the person clears it does not stay in
/// memory, from where it would be written again.
#[test]
fn what_comes_back_from_disk_during_a_clearing_is_not_kept() {
    let _runtime = async_runtime::init_async_runtime();
    servo_config::prefs::set(Preferences {
        network_http_disk_cache_enabled: true,
        ..Default::default()
    });
    for (name, clear, expected) in CLEARINGS {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_owned();
        let state = new_fetch_context_with_cache(None, None, None, Some(path)).state;
        let drain = || {
            let state = state.clone();
            spawn_blocking_task(async move { state.http_cache.drain_to_disk().await });
        };
        store_answer(&state, A);
        store_answer(&state, B);
        drain();

        // While another connection is writing, the cache finds the answer and then waits to
        // delete it, for 5 seconds at most.
        let other = rusqlite::Connection::open(folder.path().join("cache.sqlite3")).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let (read, is_read) = std::sync::mpsc::channel();
        let (reader, key) = (state.clone(), CacheKey::of_request(&request_of(A)));
        spawn_task(async move {
            drop(reader.http_cache.get_or_guard(key).await);
            let _ = read.send(());
        });
        // Nothing tells that the one or the other waits. If this is too short, the test passes
        // without having tried it.
        std::thread::sleep(Duration::from_millis(300));
        std::thread::scope(|scope| {
            scope.spawn(|| clear(&state.http_cache));
            std::thread::sleep(Duration::from_millis(300));
            other.execute_batch("ROLLBACK").unwrap();
        });
        is_read
            .recv_timeout(Duration::from_secs(10))
            .expect("the cache did not answer");

        let reader = state.clone();
        let is_held =
            spawn_blocking_task(async move { reader.http_cache.holds(&request_of(A)).await });
        assert_eq!(is_held, expected.contains(&A_ON_DISK), "in memory, {name}");
        drain();
        let mut keys = state.http_cache.disk_cache().unwrap().keys_in_database();
        keys.sort();
        assert_eq!(keys, expected, "on disk, {name}");
    }
}

/// Answers that have left the memory when the person clears them, and are not on disk yet, do not
/// get there, and neither does the address alone of one that broke off.
#[test]
fn what_is_on_its_way_to_disk_during_a_clearing_is_not_written() {
    let _runtime = async_runtime::init_async_runtime();
    servo_config::prefs::set(Preferences {
        network_http_disk_cache_enabled: true,
        ..Default::default()
    });
    for (name, clear, expected) in CLEARINGS {
        for broken_off in [false, true] {
            let what = format!("{name}, broken off: {broken_off}");
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().to_owned();
            let state = new_fetch_context_with_cache(None, None, None, Some(path)).state;
            let disk_cache = state.http_cache.disk_cache().expect("a disk cache");
            let keys = || {
                let mut keys = disk_cache.keys_in_database();
                keys.sort();
                keys
            };
            // Somebody is at work on the entry, so whoever writes it waits.
            let hold = |address| {
                let (state, key) = (state.clone(), CacheKey::of_request(&request_of(address)));
                spawn_blocking_task(async move {
                    match state.http_cache.get_or_guard(key).await {
                        CachedResourcesOrGuard::Value(entry) => entry,
                        CachedResourcesOrGuard::Guard(_) => panic!("nothing is stored"),
                    }
                })
            };
            store_answer(&state, A);
            store_answer(&state, B);
            let mut held = [hold(A), hold(B)];
            if broken_off {
                held.iter_mut().for_each(|entry| entry.clear());
            }
            let (written, all_written) = std::sync::mpsc::channel();
            let writer = state.clone();
            spawn_task(async move {
                writer.http_cache.drain_to_disk().await;
                let _ = written.send(());
            });
            let start = Instant::now();
            while state.http_cache.len() > 0 {
                assert!(start.elapsed() < Duration::from_secs(10), "{what}");
                std::thread::sleep(Duration::from_millis(5));
            }
            clear(&state.http_cache);
            drop(held);
            all_written
                .recv_timeout(Duration::from_secs(10))
                .expect("the cache was not written");
            assert_eq!(keys(), expected, "{what}");

            // What is asked for after the clearing is written, also when it has been on disk before.
            store_answer(&state, A);
            for _ in 0..2 {
                let writer = state.clone();
                spawn_blocking_task(async move { writer.http_cache.drain_to_disk().await });
                assert!(keys().contains(&A_ON_DISK.to_owned()), "later, {what}");
                drop(hold(A));
                assert!(
                    !keys().contains(&A_ON_DISK.to_owned()),
                    "taken back, {what}"
                );
            }
        }
    }
}
