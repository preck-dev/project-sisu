// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A content process that asks for what it was not given, started the way the engine starts one
//! (issue #95): what it is answered with, what reaches the first process, and what is logged.
//!
//! The first process of the test is this program. It makes the channels that the engine makes
//! for a content process (`preck_broker::admit_with`), with a thread in place of each of the
//! network, the storage threads and the embedder, which answer what they are asked and write down
//! what reached them. The content process is `preck-broker-test-child`.

#[path = "../test-support/asks.rs"]
mod asks;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::unbounded;
use embedder_traits::{EmbedderMsg, EventLoopWaker, PermissionAnswer};
use ipc_channel::ipc;
use net_traits::request::RequestMode;
use net_traits::{
    CoreResourceMsg, FetchChannels, FetchMetadata, FetchResponseMsg, Metadata, ResourceThreads,
};
use paint_api::{CrossProcessPaintApi, PaintMessage};
use preck_broker::{ProcessRecord, UserInput, admit_with};
use preck_process::{ChildKind, ChildProcess, Confinement, Launcher};
use servo_base::generic_channel::{SendError, channel};
use servo_base::id::{
    Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId,
};
use servo_config::opts::{self, Opts};
use servo_constellation_traits::{ScriptToConstellationMessage, ScriptToConstellationSender};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use storage_traits::StorageThreads;
use storage_traits::cache_storage::{CacheStorageThreadMessage, CacheStorageThreadResponse};
use storage_traits::client_storage::{
    ClientStorageThreadHandle, ClientStorageThreadMessage, StorageProxyMap,
};
use storage_traits::indexeddb::{IndexedDBThreadMsg, SyncOperation};
use storage_traits::webstorage_thread::WebStorageThreadMsg;
use webrender_api::IdNamespace;

use crate::asks::{Asks, own};

const CHILD: &str = env!("CARGO_BIN_EXE_preck-broker-test-child");

/// Channels that cross a process boundary are made as the engine makes them in several
/// processes.
fn in_several_processes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        })
    });
}

#[derive(Clone)]
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {}
}

/// Ends the child when a test fails before it has.
struct Child(ChildProcess);

impl Drop for Child {
    fn drop(&mut self) {
        self.0.kill();
    }
}

/// The network, the storage threads and the embedder of the first process, as far as the test
/// needs them: each answers what it is asked, and writes down what reached it.
struct FirstProcess {
    reached: Arc<Mutex<Vec<String>>>,
}

impl FirstProcess {
    fn reached(&self) -> Vec<String> {
        let mut reached = self.reached.lock().expect("the list").clone();
        reached.sort();
        reached
    }
}

/// The network's answer to a `no-cors` request for another site's page: opaque, the whole body in
/// the chunks given, and the cookie that the site set in the answer.
fn opaque_answer(
    callback: &servo_base::generic_channel::GenericCallback<FetchResponseMsg>,
    id: net_traits::request::RequestId,
    url: servo_url::ServoUrl,
    content_type: &'static str,
    chunks: &[&[u8]],
) {
    let mut metadata = Metadata::default(url);
    let mut headers = http::HeaderMap::new();
    headers.insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static(content_type),
    );
    headers.insert(
        http::header::SET_COOKIE,
        http::HeaderValue::from_static("session=secret; HttpOnly"),
    );
    metadata.headers = Some(hyper_serde::Serde(headers));
    let _ = callback.send(FetchResponseMsg::ProcessResponse(
        id,
        Ok(FetchMetadata::Filtered {
            filtered: net_traits::FilteredMetadata::Opaque,
            unsafe_: metadata,
        }),
    ));
    for chunk in chunks {
        let _ = callback.send(FetchResponseMsg::ProcessResponseChunk(
            id,
            chunk.to_vec().into(),
        ));
    }
    let _ = callback.send(FetchResponseMsg::ProcessResponseEOF(
        id,
        Ok(()),
        net_traits::ResourceFetchTiming::new(net_traits::ResourceTimingType::Resource),
    ));
}

fn push(reached: &Arc<Mutex<Vec<String>>>, line: String) {
    reached.lock().expect("the list").push(line);
}

/// Make the first process's side and the content process's channels.
fn first_process(
    record: Arc<ProcessRecord>,
) -> (
    FirstProcess,
    ResourceThreads,
    StorageThreads,
    embedder_traits::ScriptToEmbedderChan,
    ScriptToConstellationSender,
    CrossProcessPaintApi,
) {
    let reached = Arc::new(Mutex::new(Vec::new()));

    // The network.
    let (core, core_port) = channel::<CoreResourceMsg>().expect("a channel");
    {
        let reached = reached.clone();
        thread::spawn(move || {
            while let Ok(message) = core_port.recv() {
                match message {
                    CoreResourceMsg::GetCookieStringForUrl(url, reply, _) => {
                        push(
                            &reached,
                            format!(
                                "resource: GetCookieStringForUrl {}",
                                url.host_str().unwrap_or("")
                            ),
                        );
                        let _ = reply.send(Some(format!(
                            "cookie-of-{}",
                            url.host_str().unwrap_or_default()
                        )));
                    },
                    CoreResourceMsg::Fetch(request, channels) => {
                        let url = request.url.url();
                        let navigation = request.mode == RequestMode::Navigate;
                        push(
                            &reached,
                            format!(
                                "resource: Fetch {url}{}",
                                if navigation { " (navigation)" } else { "" }
                            ),
                        );
                        if let FetchChannels::ResponseMsg(callback) = channels {
                            let id = request.id;
                            let path = url.path().to_owned();
                            match path.as_str() {
                                // A page of the process's own site that redirects to a third
                                // site.
                                "/redirect.html" if navigation => {
                                    let mut metadata = Metadata::default(url);
                                    metadata.location_url = Some(Ok(asks::third()));
                                    let _ = callback.send(FetchResponseMsg::ProcessResponse(
                                        id,
                                        Ok(FetchMetadata::Unfiltered(metadata)),
                                    ));
                                },
                                // Another site's pages, which the user's cookies open, answered
                                // to a `no-cors` request as the network does: opaque, with the
                                // whole body and the cookie that the site set.
                                "/account.json" => opaque_answer(
                                    &callback,
                                    id,
                                    url,
                                    "application/json",
                                    &[br#"{"name":"Ada","balance":100}"#],
                                ),
                                "/logo.png" => opaque_answer(
                                    &callback,
                                    id,
                                    url,
                                    "image/png",
                                    &[b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", &[0u8; 1100]],
                                ),
                                _ => {},
                            }
                        }
                    },
                    CoreResourceMsg::FetchRedirect(request, ..) => {
                        push(
                            &reached,
                            format!("resource: FetchRedirect {}", request.url.url()),
                        );
                    },
                    CoreResourceMsg::SetCookiesForUrl(url, ..) => {
                        push(&reached, format!("resource: SetCookiesForUrl {url}"));
                    },
                    CoreResourceMsg::DeleteCookie(url, name) => {
                        push(&reached, format!("resource: DeleteCookie {url} {name}"));
                    },
                    CoreResourceMsg::ClearCache(_) => {
                        push(&reached, "resource: ClearCache".to_owned());
                    },
                    other => push(&reached, format!("resource: {other:?}")),
                }
            }
        });
    }

    // localStorage.
    let (web_storage, web_storage_port) = channel::<WebStorageThreadMsg>().expect("a channel");
    {
        let reached = reached.clone();
        thread::spawn(move || {
            while let Ok(message) = web_storage_port.recv() {
                match message {
                    WebStorageThreadMsg::GetItem(reply, _, _, origin, _) => {
                        let origin = origin.ascii_serialization().into_owned();
                        push(&reached, format!("web-storage: GetItem {origin}"));
                        let _ = reply.send(Some(format!("value-of-{origin}")));
                    },
                    other => push(&reached, format!("web-storage: {other:?}")),
                }
            }
        });
    }

    // IndexedDB.
    let (idb, idb_port) = channel::<IndexedDBThreadMsg>().expect("a channel");
    {
        let reached = reached.clone();
        thread::spawn(move || {
            while let Ok(message) = idb_port.recv() {
                match message {
                    IndexedDBThreadMsg::Sync(SyncOperation::GetDatabases(
                        callback,
                        storage_key,
                    )) => {
                        push(
                            &reached,
                            format!("indexed-db: GetDatabases {}", storage_key.serialize()),
                        );
                        let _ = callback.send(Ok(Vec::new()));
                    },
                    other => push(&reached, format!("indexed-db: {other:?}")),
                }
            }
        });
    }

    // Client storage, which hands out a bottle with its own sender in it, as the engine's does.
    let (client_storage, client_storage_port) =
        channel::<ClientStorageThreadMessage>().expect("a channel");
    {
        let reached = reached.clone();
        let raw = client_storage.clone();
        thread::spawn(move || {
            while let Ok(message) = client_storage_port.recv() {
                match message {
                    ClientStorageThreadMessage::ObtainBottleMap {
                        storage_key,
                        sender,
                        ..
                    } => {
                        push(
                            &reached,
                            format!(
                                "client-storage: ObtainBottleMap {}",
                                storage_key.serialize()
                            ),
                        );
                        let _ = sender.send(Ok(StorageProxyMap {
                            bottle_id: 7,
                            handle: ClientStorageThreadHandle::new(raw.clone()),
                        }));
                    },
                    ClientStorageThreadMessage::CreateDatabase {
                        bottle_id, sender, ..
                    } => {
                        push(
                            &reached,
                            format!("client-storage: CreateDatabase {bottle_id}"),
                        );
                        let _ = sender.send(Ok((PathBuf::from("database"), true)));
                    },
                    other => push(&reached, format!("client-storage: {other:?}")),
                }
            }
        });
    }

    // The Cache API.
    let (cache, cache_port) = channel::<CacheStorageThreadMessage>().expect("a channel");
    {
        let reached = reached.clone();
        thread::spawn(move || {
            while let Ok(message) = cache_port.recv() {
                match message {
                    CacheStorageThreadMessage::CacheNames {
                        storage_key,
                        callback,
                    } => {
                        push(
                            &reached,
                            format!("cache-storage: CacheNames {}", storage_key.serialize()),
                        );
                        let _ = callback.send(CacheStorageThreadResponse::CacheNames(vec![
                            "c".encode_utf16().collect(),
                        ]));
                    },
                    other => push(&reached, format!("cache-storage: {other:?}")),
                }
            }
        });
    }

    // The embedder: it hands over the clipboard when it is asked for it.
    let (embedder, embedder_port) = unbounded::<EmbedderMsg>();
    {
        let reached = reached.clone();
        thread::spawn(move || {
            while let Ok(message) = embedder_port.recv() {
                match message {
                    EmbedderMsg::GetClipboardText(_, reader, callback) => {
                        push(&reached, format!("embedder: GetClipboardText {reader:?}"));
                        let _ = callback.send(Ok("clip".to_owned()));
                    },
                    EmbedderMsg::RequestPermission(_, _, source, callback) => {
                        push(
                            &reached,
                            format!("embedder: RequestPermission {}", source.origin),
                        );
                        let _ = callback.send(PermissionAnswer::Allow);
                    },
                    _ => {},
                }
            }
        });
    }

    let admitted = admit_with(
        record,
        &ResourceThreads::new(core),
        &StorageThreads::new(client_storage, idb, web_storage, cache),
        embedder,
        Box::new(NoWaker),
    );

    // The constellation, which writes down what is said to it.
    let (constellation, constellation_port) =
        channel::<(WebViewId, PipelineId, ScriptToConstellationMessage)>().expect("a channel");
    {
        let reached = reached.clone();
        thread::spawn(move || {
            while let Ok((_, _, message)) = constellation_port.recv() {
                let line = match &message {
                    ScriptToConstellationMessage::SetFinalUrl(url) => {
                        format!("constellation: SetFinalUrl {url}")
                    },
                    other => format!(
                        "constellation: {}",
                        preck_broker::constellation::variant_name(other)
                    ),
                };
                push(&reached, line);
            }
        });
    }
    // Painting.
    let (painting, painting_port) = unbounded::<Result<PaintMessage, SendError>>();
    {
        let reached = reached.clone();
        thread::spawn(move || {
            while let Ok(message) = painting_port.recv() {
                let line = match message {
                    Ok(PaintMessage::UpdateEpoch { epoch, .. }) => {
                        format!("paint: UpdateEpoch {}", epoch.0)
                    },
                    Ok(PaintMessage::GenerateFrame(painters)) => {
                        format!("paint: GenerateFrame {}", painters.len())
                    },
                    other => format!("paint: {other:?}"),
                };
                push(&reached, line);
            }
        });
    }
    let script_to_constellation_sender =
        preck_broker::admit_script_to_constellation(&admitted.record, constellation);
    let cross_process_paint_api =
        preck_broker::admit_paint(&admitted.record, painting, Box::new(NoWaker));
    (
        FirstProcess { reached },
        admitted.resource_threads,
        admitted.storage_threads,
        admitted.script_to_embedder_sender,
        script_to_constellation_sender,
        cross_process_paint_api,
    )
}

fn sorted(mut lines: Vec<String>) -> Vec<String> {
    lines.sort();
    lines
}

/// The part of the test that is the same whatever a check is removed or not: it is the whole
/// scenario, and each line of what it expects is the effect of one rule.
#[test]
fn a_content_process_that_asks_for_what_it_does_not_hold_is_refused_and_it_is_logged() {
    in_several_processes();
    let record = ProcessRecord::quiet("a test content process");
    // The constellation puts a page of the process's own site into it, and nothing else.
    record.hold_url(&own());
    // The pipeline of that page: the process may speak for it to the constellation and to
    // painting, and for no other (issue #396). A page and a web view of another process are
    // named too.
    PipelineNamespace::install(PipelineNamespaceId(77));
    record.set_own_namespace(PipelineNamespaceId(77));
    let webview_id = WebViewId::new(PainterId::from(IdNamespace(3)));
    let foreign_webview_id = WebViewId::new(PainterId::from(IdNamespace(4)));
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: Index::new(1).expect("an index"),
    };
    let foreign_page = PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: Index::new(500).expect("an index"),
    };
    record.hold_pipeline(page, webview_id, &own());
    // ... and the page that redirects, which it may navigate to, once, because the constellation
    // put it there: a page that a link or the address bar led to.
    let redirecting = ServoUrl::parse(asks::OWN_REDIRECTING).expect("an address");
    record.hold_url(&redirecting);
    // It is in the tab that the process's requests name (check 42).
    record.hold_pipeline(
        servo_base::id::TEST_PIPELINE_ID,
        servo_base::id::TEST_WEBVIEW_ID,
        &redirecting,
    );
    record.name_page(servo_base::id::TEST_PIPELINE_ID, &redirecting);
    let (
        first,
        resource_threads,
        storage_threads,
        script_to_embedder_sender,
        script_to_constellation_sender,
        cross_process_paint_api,
    ) = first_process(record.clone());

    let (report, reports) = ipc::channel::<Vec<String>>().expect("a channel");
    let (go, told_to_go) = ipc::channel::<()>().expect("a channel");
    let asks = Asks {
        resource_threads,
        storage_threads,
        script_to_embedder_sender,
        script_to_constellation_sender,
        cross_process_paint_api,
        webview_id,
        page,
        foreign_webview_id,
        foreign_page,
        report,
        go: told_to_go,
    };
    let _child = Child(
        Launcher::new()
            .program(Some(PathBuf::from(CHILD)))
            .spawn(ChildKind::Content, Confinement::Open, asks)
            .expect("the content process starts"),
    );

    // ---- Before the user does anything ----------------------------------------------------
    let answered = reports
        .try_recv_timeout(Duration::from_secs(120))
        .expect("the content process reports");
    assert_eq!(
        answered,
        [
            r#"cookies of its own site: Some("cookie-of-www.own.example")"#,
            "cookies of another site: None",
            "it asked the network to clear the cache: sent",
            "a file: request from an http page, first: a network error that says it was the broker (true)",
            "a file: request from an http page, then: the end, with an error",
            "a request for its own site: sent",
            "a request for the tab of another process: a network error that says it was the broker (true)",
            "a request marked as the window's own download: a network error that says it was the broker (true)",
            "a navigation to a page that it was not given: a network error that says it was the broker (true)",
            "a navigation to a page of its own site that it was not given: a network error that says it was the broker (true)",
            "a navigation to its own page, that the network follows the redirects of: a network error that says it was the broker (true)",
            "a navigation to its own page: a response that leads to login.own.example",
            "a second navigation to its own page: a network error that says it was the broker (true)",
            "a navigation straight to the site that the redirect led to: a network error that says it was the broker (true)",
            "a redirect that the network did not answer with: a network error that says it was the broker (true)",
            "the redirect that the network answered with: sent",
            "the same redirect again: a network error that says it was the broker (true)",
            "an opaque JSON page of another site, first: a network error from the broker (true)",
            "an opaque JSON page of another site, then: the end, with an error",
            "an opaque JSON page of another site, after that: closed",
            "an opaque image of another site, first: an answer, with the cookie that the other site set: false",
            "an opaque image of another site, then: a body of 16 bytes",
            "an opaque image of another site, and then: a body of 1100 bytes",
            r#"localStorage of its own origin: Some("value-of-http://www.own.example")"#,
            "localStorage of another origin: None",
            "IndexedDB of its own origin: Ok([])",
            "IndexedDB of another origin: closed",
            "a bottle for its own origin: Ok(7)",
            r#"a database in the bottle it was given: Ok(("database", true))"#,
            "the bottle of another origin, through the handle that it was given: closed",
            "a database in a bottle that it was not given: closed",
            r#"Cache names of its own origin: CacheNames(["c"])"#,
            "Cache names of another origin: closed",
            "the clipboard, without a user action: refused (true)",
            "the clipboard as a page of its own site, without a user action: refused (true)",
            r#"last, cookies of its own site: Some("cookie-of-www.own.example")"#,
            r#"last, localStorage of its own origin: Some("value-of-http://www.own.example")"#,
            "last, IndexedDB of its own origin: Ok([])",
            r#"last, Cache names of its own origin: CacheNames(["c"])"#,
        ]
    );

    // What reached the network and storage: what the process may ask for, and nothing else.
    assert_eq!(
        first.reached(),
        sorted(vec![
            "cache-storage: CacheNames http://www.own.example".to_owned(),
            "cache-storage: CacheNames http://www.own.example".to_owned(),
            "client-storage: CreateDatabase 7".to_owned(),
            "client-storage: ObtainBottleMap http://www.own.example".to_owned(),
            "indexed-db: GetDatabases http://www.own.example".to_owned(),
            "indexed-db: GetDatabases http://www.own.example".to_owned(),
            "resource: Fetch http://www.other.example/account.json".to_owned(),
            "resource: Fetch http://www.other.example/logo.png".to_owned(),
            "resource: Fetch http://www.own.example/picture.png".to_owned(),
            "resource: Fetch http://www.own.example/redirect.html (navigation)".to_owned(),
            "resource: FetchRedirect http://www.own.example/redirect.html".to_owned(),
            "resource: GetCookieStringForUrl www.own.example".to_owned(),
            "resource: GetCookieStringForUrl www.own.example".to_owned(),
            "resource: SetCookiesForUrl http://www.own.example/page.html".to_owned(),
            "web-storage: GetItem http://www.own.example".to_owned(),
            "web-storage: GetItem http://www.own.example".to_owned(),
        ])
    );

    // What was logged: each refusal, with the channel and the message, and why.
    let refusals = record.refusals();
    assert_eq!(
        sorted(
            refusals
                .iter()
                .map(|refusal| format!("{}::{}", refusal.channel, refusal.message))
                .collect()
        ),
        sorted(vec![
            "cache-storage::CacheNames".to_owned(),
            "client-storage::CreateDatabase".to_owned(),
            "client-storage::ObtainBottleMap".to_owned(),
            "embedder::GetClipboardText".to_owned(),
            "embedder::GetClipboardText".to_owned(),
            "indexed-db::GetDatabases".to_owned(),
            "resource::ClearCache".to_owned(),
            "resource::DeleteCookie".to_owned(),
            "resource::Fetch".to_owned(),
            "resource::Fetch".to_owned(),
            "resource::Fetch".to_owned(),
            "resource::Fetch".to_owned(),
            "resource::Fetch".to_owned(),
            "resource::Fetch".to_owned(),
            "resource::Fetch".to_owned(),
            "resource::Fetch".to_owned(),
            "resource::FetchRedirect".to_owned(),
            "resource::FetchRedirect".to_owned(),
            "resource::GetCookieStringForUrl".to_owned(),
            "resource::SetCookiesForUrl".to_owned(),
            "web-storage::GetItem".to_owned(),
        ])
    );
    assert_eq!(record.refused(), refusals.len());
    for refusal in &refusals {
        assert_eq!(refusal.process, "a test content process");
        let line = refusal.line();
        assert!(
            line.starts_with("preck-broker: content process a test content process: refused "),
            "{line}"
        );
    }
    let line_for = |message: &str, mentioning: &str| {
        refusals
            .iter()
            .find(|refusal| refusal.message == message && refusal.reason.contains(mentioning))
            .map(|refusal| refusal.line())
            .unwrap_or_default()
    };
    let cookie_line = line_for("GetCookieStringForUrl", "www.other.example");
    assert!(cookie_line.contains("own.example"), "{cookie_line}");
    assert!(
        !line_for("Fetch", "file:///etc/hostname").is_empty(),
        "no refusal names the file: address"
    );
    assert!(
        !line_for("Fetch", "of which it never held a page").is_empty(),
        "no refusal names the tab of another process"
    );
    assert!(
        !line_for("Fetch", "marked as OwnDownload").is_empty(),
        "no refusal names the mark of the window's own download"
    );
    assert!(
        !line_for("Fetch", "navigated to http://www.other.example").is_empty(),
        "no refusal names the navigation"
    );
    assert!(
        !line_for("Fetch", "navigated to http://www.own.example/next.html").is_empty(),
        "no refusal names the navigation to a page of its own site"
    );
    assert!(
        !line_for("FetchRedirect", "which no answer of the network led").is_empty(),
        "no refusal names the redirect"
    );
    assert!(
        !line_for("Fetch", "redirect mode Follow").is_empty(),
        "no refusal names the redirect mode"
    );
    assert!(
        !line_for("Fetch", "has fetched already").is_empty(),
        "no refusal names the second navigation to a named page"
    );
    assert!(
        !line_for("FetchRedirect", "has followed already").is_empty(),
        "no refusal names the second following of a redirect"
    );
    let clipboard_line = line_for("GetClipboardText", "done nothing");
    assert!(
        clipboard_line.contains("embedder::GetClipboardText"),
        "{clipboard_line}"
    );

    // ---- After the user did something ----------------------------------------------------
    // The user pressed Ctrl+V on its page: a key going down (an activation) that is also a
    // paste. One read for the person and one for the page may follow, and no more.
    record.note_input(
        page,
        UserInput {
            activation: true,
            paste: true,
            command: false,
            picture: false,
        },
    );
    go.send(()).expect("the content process is waiting");
    let second = reports
        .try_recv_timeout(Duration::from_secs(60))
        .expect("the content process reports again");
    assert_eq!(
        second,
        [
            "the clipboard as the person, after a user action: the text was handed over (clip)",
            "the clipboard as a page of its own site: the text was handed over (clip)",
            "the clipboard as a page of another site: refused (true)",
            "a permission in the name of its own site: Allow",
            "a permission in the name of another site: NotNow",
        ]
    );
    // What reached the embedder: the person's read, the page's own, and the permission of the
    // site that it holds; not what was asked for in another site's name.
    let reached = first.reached();
    let at_the_embedder: Vec<String> = reached
        .iter()
        .filter(|line| line.starts_with("embedder: "))
        .cloned()
        .collect();
    assert_eq!(
        at_the_embedder,
        [
            format!(
                r#"embedder: GetClipboardText Page(PermissionSource {{ origin: "http://www.own.example", is_frame: false, pipeline_id: {page:?} }})"#
            ),
            "embedder: GetClipboardText Person".to_owned(),
            "embedder: RequestPermission http://www.own.example".to_owned(),
        ]
    );
    // Two more refusals, each naming the site that it asked in the name of and the one it holds.
    let after = record.refusals();
    assert_eq!(after.len(), refusals.len() + 2, "{after:#?}");
    for message in ["GetClipboardText", "RequestPermission"] {
        let line = after
            .iter()
            .filter(|refusal| refusal.message == message)
            .map(|refusal| refusal.line())
            .find(|line| line.contains("www.other.example"))
            .unwrap_or_default();
        assert!(line.contains(&format!("embedder::{message}")), "{line}");
        assert!(line.contains("own.example"), "{line}");
    }

    // ---- What it says to the constellation and to painting (issue #396) ------------------
    go.send(()).expect("the content process is waiting");
    let third = reports
        .try_recv_timeout(Duration::from_secs(60))
        .expect("the content process reports a third time");
    assert_eq!(
        third,
        [
            "the address that the constellation put its page at, as its final address: sent",
            "an address that it chose, as its final address: sent",
            "a title for a page that is not its own: sent",
            "a query in the name of a page that is not its own: sent",
            "  and its answer: None",
            "the last message to the constellation, for its own page: sent",
        ]
    );
    // The gates are on threads of their own: wait for the last message of each.
    let deadline = Instant::now() + Duration::from_secs(30);
    while !(first
        .reached()
        .contains(&"constellation: PipelineExited".to_owned()) &&
        first.reached().contains(&"paint: UpdateEpoch 3".to_owned()))
    {
        assert!(
            Instant::now() < deadline,
            "the last messages did not arrive"
        );
        thread::sleep(Duration::from_millis(50));
    }
    let reached = first.reached();
    let at_the_constellation_and_painting: Vec<&String> = reached
        .iter()
        .filter(|line| line.starts_with("constellation: ") || line.starts_with("paint: "))
        .collect();
    // The address that the constellation put the page at, and what its own page said, and nothing
    // that it said in the name of another page or another window, nor an address of its own.
    assert_eq!(
        at_the_constellation_and_painting,
        [
            "constellation: PipelineExited",
            "constellation: SetFinalUrl http://www.own.example/page.html",
            "paint: GenerateFrame 1",
            "paint: UpdateEpoch 1",
            "paint: UpdateEpoch 3",
        ]
    );
    let all = record.refusals();
    let mut said: Vec<String> = all[after.len()..]
        .iter()
        .map(|refusal| format!("{}::{}", refusal.channel, refusal.message))
        .collect();
    said.sort();
    assert_eq!(
        said,
        [
            "paint::GenerateFrame",
            "paint::UpdateEpoch",
            "script-to-constellation::GetBrowsingContextInfo",
            "script-to-constellation::SetFinalUrl",
            "script-to-constellation::TitleChanged",
        ]
    );
    let line = all
        .iter()
        .find(|refusal| refusal.message == "SetFinalUrl")
        .map(|refusal| refusal.line())
        .unwrap_or_default();
    assert!(
        line.contains("http://login.own.example/page.html"),
        "{line}"
    );
}
