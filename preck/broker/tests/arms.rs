// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Checks 2, 3 and 6, one arm at a time (issue #95).
//!
//! `rules.rs` shows each check on a few messages. A rule is a `match` with an arm for every
//! message, and a mutation of one arm (`Ok(())` where it should look at the origin) is not seen
//! by a test of another. These tests build **every** arm that a check covers, and say for each
//! one what the check must do with it, so that each arm that is made to pass everything fails
//! here, and by its name.
//!
//! * check 2: every message that carries an origin is refused for another site's origin, and
//!   passed for its own;
//! * check 3: every message that names a bottle is refused for a bottle that the first process did
//!   not give, and passed for one that it did;
//! * check 6: every message that only the first process sends is refused.
//!
//! The counts say how many arms there are in the enums as they are today. A new variant fails the
//! build of the rules (no wildcard arm there); the person who classifies it adds it here, and the
//! count tells them that they must.

use std::collections::HashMap;

use cookie::Cookie;
use hyper_serde::Serde;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::filemanager_thread::FileManagerThreadMsg;
use net_traits::request::{RedirectMode, Referrer, RequestBuilder, RequestMode};
use net_traits::{CookieOperationId, CookieSource, CoreResourceMsg, FetchChannels};
use preck_broker::{ProcessRecord, Refused, resource, storage};
use profile_traits::mem::{ProcessReports, ReportsChan};
use servo_base::generic_channel::{GenericCallback, GenericSender, channel, oneshot};
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::{ImmutableOrigin, ServoUrl};
use storage_traits::cache_storage::{CacheStorageThreadMessage, CacheStorageThreadResponse};
use storage_traits::client_storage::{
    ClientStorageThreadHandle, ClientStorageThreadMessage, StorageIdentifier, StorageKey,
    StorageProxyMap, StorageType,
};
use storage_traits::indexeddb::{
    AsyncOperation, AsyncSchemaOperation, IndexedDBThreadMsg, IndexedDBTxnMode, SyncOperation,
};
use storage_traits::webstorage_thread::{WebStorageThreadMsg, WebStorageType};
use uuid::Uuid;

/// A message of one of the storage channels.
enum Message {
    Web(WebStorageThreadMsg),
    IndexedDb(IndexedDBThreadMsg),
    Client(ClientStorageThreadMessage),
    Cache(CacheStorageThreadMessage),
}

impl Message {
    fn check(&self, record: &ProcessRecord) -> Result<(), Refused> {
        match self {
            Message::Web(message) => storage::check_web_storage(record, message),
            Message::IndexedDb(message) => storage::check_indexed_db(record, message),
            Message::Client(message) => storage::check_client_storage(record, message),
            Message::Cache(message) => storage::check_cache_storage(record, message),
        }
    }
}

/// A named arm, as the channel and the variant say it.
type Arm = (String, Message);

fn url(text: &str) -> ServoUrl {
    ServoUrl::parse(text).expect("an address")
}

fn own() -> ImmutableOrigin {
    url("http://www.own.example/page.html").origin()
}

fn other() -> ImmutableOrigin {
    url("https://shop.other.example/basket").origin()
}

fn holding_one_site() -> std::sync::Arc<ProcessRecord> {
    let record = ProcessRecord::quiet("test");
    record.hold_url(&url("http://www.own.example/page.html"));
    record
}

/// The sending end of a channel whose receiving end is gone: the checks do not send.
fn sender<T>() -> GenericSender<T>
where
    T: serde::Serialize + for<'de> serde::Deserialize<'de> + Send + 'static,
{
    channel().expect("a channel").0
}

fn callback<T>() -> profile_traits::generic_callback::GenericCallback<T>
where
    T: serde::Serialize + for<'de> serde::Deserialize<'de> + Send + 'static,
{
    profile_traits::generic_callback::GenericCallback::new(|_| {}).expect("a callback")
}

fn blocking<T>() -> GenericCallback<T>
where
    T: serde::Serialize + for<'de> serde::Deserialize<'de> + Send + 'static,
{
    GenericCallback::new_blocking().expect("a callback").0
}

fn proxy(bottle_id: i64) -> StorageProxyMap {
    StorageProxyMap {
        bottle_id,
        handle: ClientStorageThreadHandle::new(sender()),
    }
}

fn reports() -> ReportsChan {
    ReportsChan(sender::<ProcessReports>())
}

fn named(channel: &str, name: &str, message: Message) -> Arm {
    (format!("{channel}::{name}"), message)
}

/// Every message of the four storage channels that carries an origin, for `of`. The bottle that the
/// ones with a bottle name is `bottle`.
fn arms_with_an_origin(of: &ImmutableOrigin, bottle: i64) -> Vec<Arm> {
    let o = || of.clone();
    let key = || StorageKey::new(of.clone()).expect("a storage key");
    let db = || "d".to_owned();
    let mut arms = vec![
        // Web storage: 7.
        named(
            "web-storage",
            "Length",
            Message::Web(WebStorageThreadMsg::Length(
                sender(),
                WebStorageType::Local,
                TEST_WEBVIEW_ID,
                o(),
            )),
        ),
        named(
            "web-storage",
            "Key",
            Message::Web(WebStorageThreadMsg::Key(
                sender(),
                WebStorageType::Local,
                TEST_WEBVIEW_ID,
                o(),
                0,
            )),
        ),
        named(
            "web-storage",
            "Keys",
            Message::Web(WebStorageThreadMsg::Keys(
                sender(),
                WebStorageType::Local,
                TEST_WEBVIEW_ID,
                o(),
            )),
        ),
        named(
            "web-storage",
            "GetItem",
            Message::Web(WebStorageThreadMsg::GetItem(
                sender(),
                WebStorageType::Local,
                TEST_WEBVIEW_ID,
                o(),
                "k".to_owned(),
            )),
        ),
        named(
            "web-storage",
            "SetItem",
            Message::Web(WebStorageThreadMsg::SetItem(
                sender(),
                WebStorageType::Local,
                TEST_WEBVIEW_ID,
                o(),
                "k".to_owned(),
                "v".to_owned(),
            )),
        ),
        named(
            "web-storage",
            "RemoveItem",
            Message::Web(WebStorageThreadMsg::RemoveItem(
                sender(),
                WebStorageType::Local,
                TEST_WEBVIEW_ID,
                o(),
                "k".to_owned(),
            )),
        ),
        named(
            "web-storage",
            "Clear",
            Message::Web(WebStorageThreadMsg::Clear(
                sender(),
                WebStorageType::Local,
                TEST_WEBVIEW_ID,
                o(),
            )),
        ),
    ];

    // IndexedDB, `SyncOperation`: 16 of its 17 (the 17th is `Exit`).
    let sync = |name: &str, operation: SyncOperation| {
        named(
            "indexed-db",
            name,
            Message::IndexedDb(IndexedDBThreadMsg::Sync(operation)),
        )
    };
    arms.extend([
        sync(
            "GetDatabases",
            SyncOperation::GetDatabases(callback(), key()),
        ),
        sync(
            "UpgradeVersion",
            SyncOperation::UpgradeVersion(sender(), o(), db(), 1, 2),
        ),
        sync(
            "GetObjectStore",
            SyncOperation::GetObjectStore(sender(), o(), db(), "s".to_owned()),
        ),
        sync("Commit", SyncOperation::Commit(callback(), o(), db(), 1)),
        sync("Abort", SyncOperation::Abort(callback(), o(), db(), 1)),
        sync(
            "UpgradeTransactionFinished",
            SyncOperation::UpgradeTransactionFinished {
                origin: o(),
                db_name: db(),
                txn: 1,
                committed: true,
            },
        ),
        sync(
            "RequestHandled",
            SyncOperation::RequestHandled {
                origin: o(),
                db_name: db(),
                txn: 1,
                request_id: 1,
            },
        ),
        sync(
            "CreateTransaction",
            SyncOperation::CreateTransaction {
                sender: sender(),
                origin: o(),
                db_name: db(),
                mode: IndexedDBTxnMode::Readonly,
                scope: Vec::new(),
            },
        ),
        sync(
            "TxnMaybeCommit",
            SyncOperation::TxnMaybeCommit {
                origin: o(),
                db_name: db(),
                txn: 1,
            },
        ),
        sync(
            "TransactionFinished",
            SyncOperation::TransactionFinished {
                origin: o(),
                db_name: db(),
                txn: 1,
            },
        ),
        sync(
            "CloseDatabase",
            SyncOperation::CloseDatabase(o(), Uuid::nil(), db()),
        ),
        sync(
            "OpenDatabase",
            SyncOperation::OpenDatabase(callback(), key(), db(), None, Uuid::nil(), proxy(bottle)),
        ),
        sync(
            "DeleteDatabase",
            SyncOperation::DeleteDatabase(callback(), key(), db(), Uuid::nil(), proxy(bottle)),
        ),
        sync("Version", SyncOperation::Version(sender(), o(), db())),
        sync(
            "AbortPendingUpgrades",
            SyncOperation::AbortPendingUpgrades {
                pending_upgrades: HashMap::new(),
                origin: o(),
            },
        ),
        sync(
            "NotifyEndOfVersionChange",
            SyncOperation::NotifyEndOfVersionChange {
                id: Uuid::nil(),
                name: db(),
                old_version: 1,
                origin: o(),
            },
        ),
    ]);

    // IndexedDB, the other three that carry an origin (the 4th is `CollectMemoryReport`).
    let schema = || AsyncSchemaOperation::DeleteIndex {
        callback: callback(),
        index_name: "i".to_owned(),
    };
    arms.extend([
        named(
            "indexed-db",
            "Async",
            Message::IndexedDb(IndexedDBThreadMsg::Async(
                o(),
                db(),
                "s".to_owned(),
                1,
                1,
                IndexedDBTxnMode::Readonly,
                AsyncOperation::Schema(schema()),
            )),
        ),
        named(
            "indexed-db",
            "AsyncSchemaOperation",
            Message::IndexedDb(IndexedDBThreadMsg::AsyncSchemaOperation {
                origin: o(),
                database_name: db(),
                store_name: "s".to_owned(),
                operation: schema(),
                transaction_serial_number: 1,
            }),
        ),
        named(
            "indexed-db",
            "EngineTxnBatchComplete",
            Message::IndexedDb(IndexedDBThreadMsg::EngineTxnBatchComplete {
                origin: o(),
                db_name: db(),
                txn: 1,
            }),
        ),
    ]);

    // Client storage: one (`CreateDatabase` and `DeleteDatabase` name a bottle only, and the
    // others are the first process's).
    arms.push(named(
        "client-storage",
        "ObtainBottleMap",
        Message::Client(ClientStorageThreadMessage::ObtainBottleMap {
            storage_type: StorageType::Local,
            webview: None,
            storage_key: key(),
            storage_identifier: StorageIdentifier::LocalStorage,
            sender: sender(),
        }),
    ));

    // The Cache API: 3. `OpenCache` and `CachesForMatch` are refused for every origin, and the
    // others are the first process's.
    arms.extend([
        named(
            "cache-storage",
            "HasCache",
            Message::Cache(CacheStorageThreadMessage::HasCache {
                storage_key: key(),
                cache_name: "c".encode_utf16().collect(),
                proxy: proxy(bottle),
                callback: blocking(),
            }),
        ),
        named(
            "cache-storage",
            "DeleteCache",
            Message::Cache(CacheStorageThreadMessage::DeleteCache {
                storage_key: key(),
                cache_name: "c".encode_utf16().collect(),
                proxy: proxy(bottle),
                callback: blocking(),
            }),
        ),
        named(
            "cache-storage",
            "CacheNames",
            Message::Cache(CacheStorageThreadMessage::CacheNames {
                storage_key: key(),
                callback: blocking(),
            }),
        ),
    ]);
    arms
}

/// Every message of the storage channels that names a bottle, for `bottle` and the origin of the
/// process (so that it is the bottle that is looked at and not the origin).
fn arms_with_a_bottle(bottle: i64) -> Vec<Arm> {
    let with_bottle = |arm: &Arm| {
        matches!(
            arm.0.as_str(),
            "indexed-db::OpenDatabase" |
                "indexed-db::DeleteDatabase" |
                "cache-storage::HasCache" |
                "cache-storage::DeleteCache"
        )
    };
    let mut arms: Vec<Arm> = arms_with_an_origin(&own(), bottle)
        .into_iter()
        .filter(with_bottle)
        .collect();
    // The two that name a bottle and no origin.
    arms.extend([
        named(
            "client-storage",
            "CreateDatabase",
            Message::Client(ClientStorageThreadMessage::CreateDatabase {
                bottle_id: bottle,
                name: "d".to_owned(),
                sender: sender(),
            }),
        ),
        named(
            "client-storage",
            "DeleteDatabase",
            Message::Client(ClientStorageThreadMessage::DeleteDatabase {
                bottle_id: bottle,
                name: "d".to_owned(),
                sender: sender(),
            }),
        ),
    ]);
    arms
}

/// Every message of the storage channels that only the first process sends.
fn storage_arms_of_the_first_process() -> Vec<Arm> {
    vec![
        named(
            "web-storage",
            "ListOrigins",
            Message::Web(WebStorageThreadMsg::ListOrigins(
                sender(),
                WebStorageType::Local,
            )),
        ),
        named(
            "web-storage",
            "ClearDataForSites",
            Message::Web(WebStorageThreadMsg::ClearDataForSites(
                sender(),
                WebStorageType::Local,
                Vec::new(),
            )),
        ),
        named(
            "web-storage",
            "Exit",
            Message::Web(WebStorageThreadMsg::Exit(sender())),
        ),
        named(
            "web-storage",
            "EndPrivateSession",
            Message::Web(WebStorageThreadMsg::EndPrivateSession),
        ),
        named(
            "web-storage",
            "CollectMemoryReport",
            Message::Web(WebStorageThreadMsg::CollectMemoryReport(reports())),
        ),
        named(
            "indexed-db",
            "Exit",
            Message::IndexedDb(IndexedDBThreadMsg::Sync(SyncOperation::Exit(sender()))),
        ),
        named(
            "indexed-db",
            "EndPrivateSession",
            Message::IndexedDb(IndexedDBThreadMsg::EndPrivateSession),
        ),
        named(
            "indexed-db",
            "CollectMemoryReport",
            Message::IndexedDb(IndexedDBThreadMsg::CollectMemoryReport(reports())),
        ),
        named(
            "indexed-db",
            "ClearDataForSites",
            Message::IndexedDb(IndexedDBThreadMsg::ClearDataForSites {
                sites: vec!["own.example".to_owned()],
                client_storage: ClientStorageThreadHandle::new(sender()),
                sender: sender(),
            }),
        ),
        named(
            "indexed-db",
            "MakeRoom",
            Message::IndexedDb(IndexedDBThreadMsg::MakeRoom(channel().0)),
        ),
        named(
            "client-storage",
            "DatabaseOrigins",
            Message::Client(ClientStorageThreadMessage::DatabaseOrigins { sender: sender() }),
        ),
        named(
            "client-storage",
            "DeleteDatabasesOfSites",
            Message::Client(ClientStorageThreadMessage::DeleteDatabasesOfSites {
                sites: vec!["own.example".to_owned()],
                evicting: false,
                sender: sender(),
            }),
        ),
        named(
            "client-storage",
            "SitesInTabs",
            Message::Client(ClientStorageThreadMessage::SitesInTabs(Vec::new())),
        ),
        named(
            "client-storage",
            "NewConnection",
            Message::Client(ClientStorageThreadMessage::NewConnection {
                storage_key: StorageKey::new(own()).expect("a storage key"),
                client: blocking(),
            }),
        ),
        named(
            "client-storage",
            "Exit",
            Message::Client(ClientStorageThreadMessage::Exit(sender())),
        ),
        named(
            "client-storage",
            "EndPrivateSession",
            Message::Client(ClientStorageThreadMessage::EndPrivateSession),
        ),
        named(
            "cache-storage",
            "Exit",
            Message::Cache(CacheStorageThreadMessage::Exit(sender())),
        ),
        named(
            "cache-storage",
            "EndPrivateSession",
            Message::Cache(CacheStorageThreadMessage::EndPrivateSession),
        ),
    ]
}

/// Every message of the network that only the first process sends.
fn network_arms_of_the_first_process() -> Vec<(&'static str, CoreResourceMsg)> {
    let id = CookieOperationId(1);
    let of = url("http://www.own.example/");
    vec![
        (
            "EmbedderGetCookiesForUrl",
            CoreResourceMsg::EmbedderGetCookiesForUrl(id, of.clone(), CookieSource::NonHTTP),
        ),
        (
            "EmbedderSetCookieForUrl",
            CoreResourceMsg::EmbedderSetCookieForUrl(
                id,
                of,
                Serde(Cookie::new("a", "b")),
                CookieSource::NonHTTP,
            ),
        ),
        (
            "EmbedderClearCookies",
            CoreResourceMsg::EmbedderClearCookies(id),
        ),
        (
            "EmbedderClearSessionCookies",
            CoreResourceMsg::EmbedderClearSessionCookies(id),
        ),
        (
            "DeleteCookie",
            CoreResourceMsg::DeleteCookie(url("http://www.own.example/"), "a".to_owned()),
        ),
        (
            "ForgetPreloadsOfPage",
            CoreResourceMsg::ForgetPreloadsOfPage(TEST_PIPELINE_ID),
        ),
        (
            "DeleteCookiesForSites",
            CoreResourceMsg::DeleteCookiesForSites(Vec::new(), sender()),
        ),
        ("DeleteCookies", CoreResourceMsg::DeleteCookies(None, None)),
        (
            "DeleteSessionCookies",
            CoreResourceMsg::DeleteSessionCookies(sender()),
        ),
        ("ListCookies", CoreResourceMsg::ListCookies(sender())),
        (
            "GetCacheEntries",
            CoreResourceMsg::GetCacheEntries(sender()),
        ),
        ("ClearCache", CoreResourceMsg::ClearCache(None)),
        (
            "StoreCacheToDisk",
            CoreResourceMsg::StoreCacheToDisk(sender()),
        ),
        (
            "CollectMemoryReport",
            CoreResourceMsg::CollectMemoryReport(reports()),
        ),
        ("EndPrivateSession", CoreResourceMsg::EndPrivateSession),
        (
            "RetirePrivateSession",
            CoreResourceMsg::RetirePrivateSession,
        ),
        (
            "Exit",
            CoreResourceMsg::Exit(oneshot().expect("a one-shot channel").0),
        ),
        (
            "FileManagerForProcess",
            CoreResourceMsg::FileManagerForProcess(
                1,
                FileManagerThreadMsg::RevokeTokenForFile(Uuid::new_v4(), Uuid::new_v4()),
            ),
        ),
        ("ProcessFilesEnded", CoreResourceMsg::ProcessFilesEnded(1)),
    ]
}

/// Check 2, for every arm that carries an origin: `storage_of` in `src/storage.rs`.
#[test]
fn check_2_every_arm_that_carries_an_origin_is_refused_for_another_site() {
    let record = holding_one_site();
    // The bottle is one that the process was given, so that it is the origin that is looked at.
    record.grant_bottle(41);

    let foreign = arms_with_an_origin(&other(), 41);
    // 7 of web storage, 16 + 3 of IndexedDB, 4 of client storage, 3 of the Cache API.
    assert_eq!(foreign.len(), 7 + 16 + 3 + 1 + 3);
    for (name, message) in &foreign {
        let refused = message
            .check(&record)
            .expect_err(&format!("{name} for another site's origin must be refused"));
        let short = name.split("::").nth(1).expect("a name");
        assert_eq!(refused.message, short, "{name}");
        assert!(
            refused
                .reason
                .contains("the storage of https://shop.other.example"),
            "{name}: {}",
            refused.reason
        );
    }

    for (name, message) in &arms_with_an_origin(&own(), 41) {
        message
            .check(&record)
            .unwrap_or_else(|refused| panic!("{name} for its own origin: {}", refused.reason));
    }
}

/// Check 3, for every arm that names a bottle: `bottle_of` in `src/storage.rs`.
#[test]
fn check_3_every_arm_that_names_a_bottle_is_refused_for_one_that_was_not_given() {
    let record = holding_one_site();

    // 3 of IndexedDB, 2 of the Cache API, 2 of client storage.
    assert_eq!(arms_with_a_bottle(41).len(), 2 + 2 + 2);
    for (name, message) in &arms_with_a_bottle(41) {
        let refused = message.check(&record).expect_err(&format!(
            "{name} for a bottle it was not given must be refused"
        ));
        let short = name.split("::").nth(1).expect("a name");
        assert_eq!(refused.message, short, "{name}");
        assert!(
            refused.reason.contains("storage bottle 41"),
            "{name}: {}",
            refused.reason
        );
    }

    // A bottle of another process is not this one's either.
    record.grant_bottle(42);
    for (name, message) in &arms_with_a_bottle(41) {
        assert!(message.check(&record).is_err(), "{name}");
    }

    // Once the first process has given it the bottle, they all go on.
    record.grant_bottle(41);
    for (name, message) in &arms_with_a_bottle(41) {
        message
            .check(&record)
            .unwrap_or_else(|refused| panic!("{name}: {}", refused.reason));
    }
}

/// Check 6, for every arm that only the first process sends: `first_process_only` in
/// `src/resource.rs` and `src/storage.rs`.
#[test]
fn check_6_every_arm_that_only_the_first_process_sends_is_refused() {
    let record = holding_one_site();
    // Whatever the process holds, and whatever it was given.
    record.grant_bottle(41);

    let storage = storage_arms_of_the_first_process();
    // 5 of web storage, 5 of IndexedDB, 6 of client storage, 2 of the Cache API.
    assert_eq!(storage.len(), 5 + 5 + 6 + 2);
    for (name, message) in &storage {
        let refused = message
            .check(&record)
            .expect_err(&format!("{name} must be refused"));
        let short = name.split("::").nth(1).expect("a name");
        assert_eq!(refused.message, short, "{name}");
        assert!(
            refused.reason.contains("only the first process"),
            "{name}: {}",
            refused.reason
        );
    }

    let network = network_arms_of_the_first_process();
    // 19 of the 40 messages of the network.
    assert_eq!(network.len(), 19);
    for (name, message) in &network {
        let refused = resource::check(&record, message)
            .expect_err(&format!("network::{name} must be refused"));
        assert_eq!(refused.message, *name);
        assert!(
            refused.reason.contains("only the first process"),
            "network::{name}: {}",
            refused.reason
        );
    }
}

/// Check 2, the handle of a cache (F43): with `dom_serviceworker_enabled` on, the process is
/// still given none, not even for its own origin and a bottle of its own. An honest page asks
/// then, so the refusal does not end a process, and the page is answered.
///
/// This is the only test of this program that changes a preference, and no other one here sends
/// `OpenCache`.
#[test]
fn check_2_no_handle_to_a_cache_is_given_with_service_workers_on() {
    let mut preferences = servo_config::prefs::get().clone();
    preferences.dom_serviceworker_enabled = true;
    servo_config::prefs::set(preferences);
    let record = holding_one_site();
    record.grant_bottle(41);
    let (callback, answers) = GenericCallback::new_blocking().expect("a callback");
    let open = || CacheStorageThreadMessage::OpenCache {
        storage_key: StorageKey::new(own()).expect("a storage key"),
        cache_name: "c".encode_utf16().collect(),
        proxy: proxy(41),
        callback: callback.clone(),
        writer: Default::default(),
    };

    let refused = storage::check_cache_storage(&record, &open()).expect_err("no gate looks at it");
    assert_eq!(refused.message, "OpenCache");
    assert!(!refused.counts, "an honest page asks this");
    assert!(storage::cache_storage_rule(&record, open()).is_none());
    assert_eq!(record.refused(), 1);
    assert!(matches!(
        answers.recv(),
        Ok(CacheStorageThreadResponse::OpenCacheResult(Err(_)))
    ));

    // Nor the handles to all of them at once (`caches.match()`).
    let (callback, answers) = GenericCallback::new_blocking().expect("a callback");
    let all = || CacheStorageThreadMessage::CachesForMatch {
        storage_key: StorageKey::new(own()).expect("a storage key"),
        cache_name: None,
        callback: callback.clone(),
        writer: Default::default(),
    };
    let refused = storage::check_cache_storage(&record, &all()).expect_err("no gate looks at it");
    assert_eq!(refused.message, "CachesForMatch");
    assert!(!refused.counts, "an honest page asks this");
    assert!(storage::cache_storage_rule(&record, all()).is_none());
    assert_eq!(record.refused(), 2);
    assert!(matches!(answers.recv(), Ok(Err(_))));

    // Nor is an answer kept for a cache (check 12): with the mark, the network would give the
    // process a handle that reads the body past the gate.
    let at = "http://www.own.example/";
    let request = || {
        let mut builder = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url(at)).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(own())
        .pipeline_id(Some(TEST_PIPELINE_ID));
        builder.retain_response_for_cache = true;
        builder
    };
    let next = url("http://www.own.example/next.html");
    let redirect = net_traits::response::ResponseInit {
        url: url(at),
        headers: http::HeaderMap::from_iter([(
            http::header::LOCATION,
            http::HeaderValue::from_static("http://www.own.example/next.html"),
        )]),
        status_code: 302,
        referrer: None,
        location_url: Some(Ok(next.clone())),
    };
    let answered = GenericCallback::new(|_| {}).expect("a callback");
    for message in [
        CoreResourceMsg::Fetch(request(), FetchChannels::Prefetch),
        CoreResourceMsg::FetchRedirect(
            request()
                .mode(RequestMode::Navigate)
                .redirect_mode(RedirectMode::Manual),
            redirect,
            answered,
        ),
    ] {
        let record = holding_one_site();
        record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &url(at));
        record.name_page(TEST_PIPELINE_ID, &url(at));
        record.hold_answer(TEST_PIPELINE_ID, &url(at), Some(&next));
        match resource::rule(&record, message) {
            Some(
                CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..),
            ) => assert!(!builder.retain_response_for_cache),
            other => panic!("not passed on: {other:?}, {:?}", record.refusals()),
        }
    }
}
