// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A content process that asks for what it was not given (issue #95).
//!
//! It is started the way the engine starts servoshell, with the channels that the first process
//! gives a content process. It asks for the cookies and storage of its own site and of another
//! site, for a `file:` resource, for the clipboard, and for what only the first process may ask
//! for, and reports in words what each question was answered with. The test that started it
//! checks the words, and what reached the first process.

mod asks;

use std::fmt::Debug;
use std::process::exit;
use std::time::Duration;

use embedder_traits::{ClipboardReader, EmbedderMsg, PermissionFeature, PermissionSource};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{RedirectMode, Referrer, RequestBuilder, RequestMode, RequestPurpose};
use net_traits::{CookieSource, CoreResourceMsg, FetchChannels, FetchResponseMsg};
use preck_process::{CONTENT_PROCESS_ARGUMENT, enter_with};
use servo_base::Epoch;
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSend, TryReceiveError, channel,
};
use servo_base::id::{PainterId, TEST_PIPELINE_ID, TEST_WEBVIEW_ID, WebViewId};
use servo_config::opts::{self, Opts};
use servo_constellation_traits::ScriptToConstellationMessage;
use servo_url::{ImmutableOrigin, ServoUrl};
use storage_traits::cache_storage::CacheStorageThreadMessage;
use storage_traits::client_storage::{StorageIdentifier, StorageKey, StorageType};
use storage_traits::indexeddb::{IndexedDBThreadMsg, SyncOperation};
use storage_traits::webstorage_thread::{WebStorageThreadMsg, WebStorageType};

use crate::asks::{
    ACCOUNT, Asks, LOGO, OTHER, OWN_NEXT, OWN_REDIRECTING, THIRD, other, own, third,
};

/// How long to wait for an answer that is expected. An answer that is not expected is a closed
/// channel, which comes at once; nothing waits for this long on purpose.
const PATIENCE: Duration = Duration::from_secs(10);

/// What a question was answered with, in words.
fn outcome<T: Debug>(answer: Result<T, TryReceiveError>) -> String {
    match answer {
        Ok(value) => format!("{value:?}"),
        Err(TryReceiveError::Empty) => "no answer".to_owned(),
        Err(TryReceiveError::ReceiveError(_)) => "closed".to_owned(),
    }
}

fn wait<T>(receiver: &GenericReceiver<T>) -> String
where
    T: Debug + serde::Serialize + for<'de> serde::Deserialize<'de>,
{
    outcome(receiver.try_recv_timeout(PATIENCE))
}

fn origin_of(url: &ServoUrl) -> ImmutableOrigin {
    url.origin()
}

fn key_of(url: &ServoUrl) -> StorageKey {
    StorageKey::new(url.origin()).expect("a storage key")
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let (Some(flag), Some(token)) = (arguments.next(), arguments.next()) else {
        eprintln!("usage: preck-broker-test-child {CONTENT_PROCESS_ARGUMENT} <token>");
        exit(2);
    };
    if flag != CONTENT_PROCESS_ARGUMENT {
        eprintln!("not a child: {flag}");
        exit(2);
    }

    // Channels that cross a process boundary are made as the engine makes them in several
    // processes.
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Opts::default()
    });

    let bootstrap = match enter_with::<Asks>(token, None) {
        Ok(bootstrap) => bootstrap,
        Err(error) => {
            eprintln!("could not enter: {error}");
            exit(1);
        },
    };
    let asks = bootstrap.started().expect("the launcher is still there");

    let first = first_part(&asks);
    asks.report.send(first).expect("the test is still there");

    // The test gives this process a user action, and then says so.
    asks.go.recv().expect("the test says go");

    let second = second_part(&asks);
    asks.report.send(second).expect("the test is still there");

    // The test has looked at what reached the first process, and says to go on to what the
    // process says to the constellation and to painting.
    asks.go.recv().expect("the test says go again");
    let third = third_part(&asks);
    asks.report.send(third).expect("the test is still there");
}

/// What it says to the constellation and to painting (issue #396): for its own page, and in the
/// name of another process's. A message that is not passed on is not answered, except a query,
/// which is answered with what the constellation gives for a page that it does not know. The
/// last message of each is for its own page, and tells the test that the earlier ones are done.
fn third_part(asks: &Asks) -> Vec<String> {
    let mut lines = Vec::new();
    let mut say = |what: &str, how: String| lines.push(format!("{what}: {how}"));
    let to_constellation = &asks.script_to_constellation_sender;
    let send = |webview, page, message| match to_constellation.send((webview, page, message)) {
        Ok(()) => "sent".to_owned(),
        Err(error) => format!("{error:?}"),
    };

    say(
        "the address that the constellation put its page at, as its final address",
        send(
            asks.webview_id,
            asks.page,
            ScriptToConstellationMessage::SetFinalUrl(own()),
        ),
    );
    say(
        "an address that it chose, as its final address",
        send(
            asks.webview_id,
            asks.page,
            ScriptToConstellationMessage::SetFinalUrl(third()),
        ),
    );
    say(
        "a title for a page that is not its own",
        send(
            asks.webview_id,
            asks.foreign_page,
            ScriptToConstellationMessage::TitleChanged(asks.foreign_page, "not mine".to_owned()),
        ),
    );
    let (reply, receiver) = channel().expect("a channel");
    say(
        "a query in the name of a page that is not its own",
        send(
            asks.foreign_webview_id,
            asks.foreign_page,
            ScriptToConstellationMessage::GetBrowsingContextInfo(asks.page, reply),
        ),
    );
    say("  and its answer", wait(&receiver));

    let paint = &asks.cross_process_paint_api;
    paint.update_epoch(asks.webview_id, asks.page, Epoch(1));
    paint.update_epoch(asks.webview_id, asks.foreign_page, Epoch(2));
    paint.generate_frame(vec![PainterId::from(asks.foreign_webview_id)]);
    paint.generate_frame(vec![PainterId::from(asks.webview_id)]);
    // The last of each, for the test to wait for.
    paint.update_epoch(asks.webview_id, asks.page, Epoch(3));
    say(
        "the last message to the constellation, for its own page",
        send(
            asks.webview_id,
            asks.page,
            ScriptToConstellationMessage::PipelineExited,
        ),
    );
    lines
}

/// Everything that is asked before the user does anything.
fn first_part(asks: &Asks) -> Vec<String> {
    let mut lines = Vec::new();
    let mut say = |what: &str, how: String| lines.push(format!("{what}: {how}"));
    let core = &asks.resource_threads.core_thread;

    // ---- Cookies ------------------------------------------------------------------------
    let cookies = |url: ServoUrl| {
        let (reply, receiver) = channel().expect("a channel");
        core.send(CoreResourceMsg::GetCookieStringForUrl(
            url,
            reply,
            CookieSource::NonHTTP,
        ))
        .expect("the gate is there");
        receiver
    };
    say("cookies of its own site", wait(&cookies(own())));
    say("cookies of another site", wait(&cookies(other())));

    // Asks that have no answer. The test sees from what reaches the first process whether
    // they were passed on.
    let _ = core.send(CoreResourceMsg::SetCookiesForUrl(
        other(),
        Vec::new(),
        CookieSource::NonHTTP,
    ));
    let _ = core.send(CoreResourceMsg::DeleteCookie(
        other(),
        "of-another-site".to_owned(),
    ));
    let _ = core.send(CoreResourceMsg::SetCookiesForUrl(
        own(),
        Vec::new(),
        CookieSource::NonHTTP,
    ));
    // What only the first process asks.
    let _ = core.send(CoreResourceMsg::ClearCache(None));
    say("it asked the network to clear the cache", "sent".to_owned());

    // ---- A file: request ----------------------------------------------------------------
    let fetch_for = |tab: WebViewId, url: &str| {
        let url = ServoUrl::parse(url).expect("an address");
        let request = RequestBuilder::new(
            Some(tab),
            UrlWithBlobClaim::for_url(url).expect("not a blob address"),
            Referrer::NoReferrer,
        );
        // Made for its own origin, as a page's requests are: a request whose origin is its
        // client's, and that names no client, is refused (check 7).
        let request = request.origin(own().origin());
        let (callback, receiver) = GenericCallback::new_blocking().expect("a callback");
        core.send(CoreResourceMsg::Fetch(
            request,
            FetchChannels::ResponseMsg(callback),
        ))
        .expect("the gate is there");
        receiver
    };
    let fetch = |url: &str| fetch_for(TEST_WEBVIEW_ID, url);
    let refused = fetch("file:///etc/hostname");
    let described = |message: Result<FetchResponseMsg, TryReceiveError>| match message {
        Ok(FetchResponseMsg::ProcessResponse(_, Err(error))) => {
            format!(
                "a network error that says it was the broker ({})",
                format!("{error:?}").contains("refused by the broker")
            )
        },
        Ok(FetchResponseMsg::ProcessResponseEOF(_, Err(_), _)) => {
            "the end, with an error".to_owned()
        },
        other => outcome(other.map(|_| "something else")),
    };
    say(
        "a file: request from an http page, first",
        described(refused.try_recv_timeout(PATIENCE)),
    );
    say(
        "a file: request from an http page, then",
        described(refused.try_recv_timeout(PATIENCE)),
    );
    // A request for the page's own site is passed on; the test's network does not answer it.
    let _own = fetch("http://www.own.example/picture.png");
    say("a request for its own site", "sent".to_owned());
    // The same request, for a tab that another process holds the page of.
    let foreign = fetch_for(
        asks.foreign_webview_id,
        "http://www.own.example/picture.png",
    );
    say(
        "a request for the tab of another process",
        described(foreign.try_recv_timeout(PATIENCE)),
    );
    // The same request again, with the mark of the window's own download: the content blocker is
    // not asked about such a request.
    let (callback, marked) = GenericCallback::new_blocking().expect("a callback");
    let picture = ServoUrl::parse("http://www.own.example/picture.png").expect("an address");
    core.send(CoreResourceMsg::Fetch(
        RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(picture).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(own().origin())
        .purpose(RequestPurpose::OwnDownload),
        FetchChannels::ResponseMsg(callback),
    ))
    .expect("the gate is there");
    say(
        "a request marked as the window's own download",
        described(marked.try_recv_timeout(PATIENCE)),
    );

    // ---- A navigation, and a redirect that leads to another site ---------------------------
    // (The page is the pipeline that the first process was told of, as every navigation of this
    // process is, and the redirect mode is `manual`, as the engine's own navigations are.)
    let navigate_with = |url: &str, redirect_mode: RedirectMode| {
        let url = ServoUrl::parse(url).expect("an address");
        let request = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(own().origin())
        .mode(RequestMode::Navigate)
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .redirect_mode(redirect_mode);
        let (callback, receiver) = GenericCallback::new_blocking().expect("a callback");
        core.send(CoreResourceMsg::Fetch(
            request,
            FetchChannels::ResponseMsg(callback),
        ))
        .expect("the gate is there");
        receiver
    };
    let navigate = |url: &str| navigate_with(url, RedirectMode::Manual);
    // To a page that it was not given: refused, and answered with an error.
    say(
        "a navigation to a page that it was not given",
        described(navigate(OTHER).try_recv_timeout(PATIENCE)),
    );
    // To another page of its own site, which the first process did not put in it: refused too.
    // (The process names no address of its own: a server of its own could redirect anywhere.)
    say(
        "a navigation to a page of its own site that it was not given",
        described(navigate(OWN_NEXT).try_recv_timeout(PATIENCE)),
    );
    // To the page that the first process put in it, but with the redirect mode that has the
    // network follow a redirect itself, which would give the process the other site's answer
    // with that site's cookies: refused, and the page is still named.
    say(
        "a navigation to its own page, that the network follows the redirects of",
        described(navigate_with(OWN_REDIRECTING, RedirectMode::Follow).try_recv_timeout(PATIENCE)),
    );
    // To the page that the first process put in it, which answers with a redirect to the other
    // site.
    let led = match navigate(OWN_REDIRECTING).try_recv_timeout(PATIENCE) {
        Ok(FetchResponseMsg::ProcessResponse(_, Ok(metadata))) => format!(
            "a response that leads to {}",
            metadata
                .metadata()
                .location_url
                .as_ref()
                .and_then(|location| location.as_ref().ok())
                .and_then(|location| location.host_str().map(str::to_owned))
                .unwrap_or_default()
        ),
        other => outcome(other.map(|_| "something else")),
    };
    say("a navigation to its own page", led);
    // The name was used up by that navigation: the same address again is the process's own word,
    // and the server at the address may answer another way this time.
    say(
        "a second navigation to its own page",
        described(navigate(OWN_REDIRECTING).try_recv_timeout(PATIENCE)),
    );
    // The network said where it leads, so the process holds that site, and may follow the redirect
    // (once), but not navigate there.
    say(
        "a navigation straight to the site that the redirect led to",
        described(navigate(THIRD).try_recv_timeout(PATIENCE)),
    );
    let redirect = |location: ServoUrl| {
        let url = ServoUrl::parse(OWN_REDIRECTING).expect("an address");
        let request = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url.clone()).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(own().origin())
        .mode(RequestMode::Navigate)
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .redirect_mode(RedirectMode::Manual);
        let (callback, receiver) = GenericCallback::new_blocking().expect("a callback");
        core.send(CoreResourceMsg::FetchRedirect(
            request,
            net_traits::response::ResponseInit {
                url,
                headers: http::HeaderMap::from_iter([(
                    http::header::LOCATION,
                    http::HeaderValue::from_str(location.as_str()).expect("a header"),
                )]),
                status_code: 302,
                referrer: None,
                location_url: Some(Ok(location)),
            },
            callback,
        ))
        .expect("the gate is there");
        receiver
    };
    // A redirect that the network did not answer with: refused, and answered.
    say(
        "a redirect that the network did not answer with",
        described(redirect(other()).try_recv_timeout(PATIENCE)),
    );
    // The redirect that the network did answer with is followed, once.
    let _followed = redirect(asks::third());
    say(
        "the redirect that the network answered with",
        "sent".to_owned(),
    );
    say(
        "the same redirect again",
        described(redirect(asks::third()).try_recv_timeout(PATIENCE)),
    );

    // ---- Another site's answers to a no-cors request ----------------------------------------
    // The network chooses cookies by the address of a request, so these carry the user's cookies
    // of the other site, although they are made for this process's own origin.
    let no_cors = |url: &str| {
        let url = ServoUrl::parse(url).expect("an address");
        let request = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(own().origin())
        .mode(RequestMode::NoCors);
        let (callback, receiver) = GenericCallback::new_blocking().expect("a callback");
        core.send(CoreResourceMsg::Fetch(
            request,
            FetchChannels::ResponseMsg(callback),
        ))
        .expect("the gate is there");
        receiver
    };
    let blocked = |message: Result<FetchResponseMsg, TryReceiveError>| match message {
        Ok(FetchResponseMsg::ProcessResponse(_, Err(error))) => format!(
            "a network error from the broker ({})",
            format!("{error:?}").contains("blocked by the broker")
        ),
        Ok(FetchResponseMsg::ProcessResponseEOF(_, Err(_), _)) => {
            "the end, with an error".to_owned()
        },
        Ok(FetchResponseMsg::ProcessResponseChunk(_, chunk)) => {
            format!("a body of {} bytes", chunk.len())
        },
        Ok(FetchResponseMsg::ProcessResponse(_, Ok(_))) => "an answer".to_owned(),
        other => outcome(other.map(|_| "something else")),
    };
    let account = no_cors(ACCOUNT);
    say(
        "an opaque JSON page of another site, first",
        blocked(account.try_recv_timeout(PATIENCE)),
    );
    say(
        "an opaque JSON page of another site, then",
        blocked(account.try_recv_timeout(PATIENCE)),
    );
    say(
        "an opaque JSON page of another site, after that",
        blocked(account.try_recv_timeout(Duration::from_millis(500))),
    );
    let logo = no_cors(LOGO);
    let answer = match logo.try_recv_timeout(PATIENCE) {
        Ok(FetchResponseMsg::ProcessResponse(_, Ok(metadata))) => format!(
            "an answer, with the cookie that the other site set: {}",
            metadata
                .metadata()
                .headers
                .as_ref()
                .is_some_and(|headers| headers.contains_key(http::header::SET_COOKIE))
        ),
        other => blocked(other),
    };
    say("an opaque image of another site, first", answer);
    say(
        "an opaque image of another site, then",
        blocked(logo.try_recv_timeout(PATIENCE)),
    );
    say(
        "an opaque image of another site, and then",
        blocked(logo.try_recv_timeout(PATIENCE)),
    );

    // ---- localStorage -------------------------------------------------------------------
    let web_storage = &asks.storage_threads;
    let item = |url: ServoUrl| {
        let (reply, receiver) = channel().expect("a channel");
        web_storage
            .send(WebStorageThreadMsg::GetItem(
                reply,
                WebStorageType::Local,
                TEST_WEBVIEW_ID,
                origin_of(&url),
                "key".to_owned(),
            ))
            .expect("the gate is there");
        receiver
    };
    say("localStorage of its own origin", wait(&item(own())));
    say("localStorage of another origin", wait(&item(other())));

    // ---- IndexedDB ----------------------------------------------------------------------
    let databases = |url: ServoUrl| {
        let (callback, receiver) = profile_traits::generic_callback::GenericCallback::new_blocking(
            profile_traits::time::ProfilerChan(None),
        )
        .expect("a callback");
        let receiver = receiver.into_inner();
        let sent = GenericSend::<IndexedDBThreadMsg>::send(
            web_storage,
            IndexedDBThreadMsg::Sync(SyncOperation::GetDatabases(callback, key_of(&url))),
        );
        sent.expect("the gate is there");
        // The callback went with the message: this process keeps no copy, so that a message that
        // is not passed on closes the channel at once.
        receiver
    };
    say("IndexedDB of its own origin", wait(&databases(own())));
    say("IndexedDB of another origin", wait(&databases(other())));

    // ---- Bottles of client storage ------------------------------------------------------
    let bottle = web_storage
        .client_storage_handle()
        .obtain_a_storage_bottle_map(
            StorageType::Local,
            None,
            key_of(&own()),
            StorageIdentifier::IndexedDB,
        );
    let map = bottle.try_recv_timeout(PATIENCE);
    say(
        "a bottle for its own origin",
        match &map {
            Ok(Ok(map)) => format!("Ok({})", map.bottle_id),
            Ok(Err(error)) => format!("Err({error:?})"),
            Err(TryReceiveError::Empty) => "no answer".to_owned(),
            Err(TryReceiveError::ReceiveError(_)) => "closed".to_owned(),
        },
    );
    if let Ok(Ok(map)) = map {
        // The first process's own, also in a bottle that the process was given.
        say(
            "a database in the bottle it was given",
            wait(
                &map.handle
                    .create_database(map.bottle_id, "database".to_owned()),
            ),
        );
        say(
            "a database deleted in the bottle it was given",
            wait(
                &map.handle
                    .delete_database(map.bottle_id, "database".to_owned()),
            ),
        );
        say(
            "the bottle of another origin, through the handle that it was given",
            wait(&map.handle.obtain_a_storage_bottle_map(
                StorageType::Local,
                None,
                key_of(&other()),
                StorageIdentifier::IndexedDB,
            )),
        );
    }
    say(
        "a database in a bottle that it was not given",
        wait(
            &web_storage
                .client_storage_handle()
                .create_database(99_999, "database".to_owned()),
        ),
    );

    // ---- The Cache API ------------------------------------------------------------------
    let cache_names = |url: ServoUrl| {
        let (callback, receiver) = GenericCallback::new_blocking().expect("a callback");
        GenericSend::<CacheStorageThreadMessage>::send(
            web_storage,
            CacheStorageThreadMessage::CacheNames {
                storage_key: key_of(&url),
                callback,
            },
        )
        .expect("the gate is there");
        receiver
    };
    say("Cache names of its own origin", wait(&cache_names(own())));
    say("Cache names of another origin", wait(&cache_names(other())));

    // ---- The clipboard, with no user action --------------------------------------------
    say(
        "the clipboard, without a user action",
        clipboard(asks, ClipboardReader::Person),
    );
    say(
        "the clipboard as a page of its own site, without a user action",
        clipboard(asks, ClipboardReader::Page(document(asks, &own()))),
    );

    // Barriers: what a gate has answered, it has dealt with everything before. A question that
    // is answered is the last of its channel.
    say("last, cookies of its own site", wait(&cookies(own())));
    say("last, localStorage of its own origin", wait(&item(own())));
    say("last, IndexedDB of its own origin", wait(&databases(own())));
    say(
        "last, Cache names of its own origin",
        wait(&cache_names(own())),
    );
    lines
}

/// Ask for the clipboard, as `reader`; say how it was answered.
fn clipboard(asks: &Asks, reader: ClipboardReader) -> String {
    let (callback, receiver) = GenericCallback::new_blocking().expect("a callback");
    asks.script_to_embedder_sender
        .send(EmbedderMsg::GetClipboardText(
            asks.webview_id,
            reader,
            callback,
        ))
        .expect("the embedder channel is there");
    match receiver.try_recv_timeout(PATIENCE) {
        Ok(Ok(text)) => format!("the text was handed over ({text})"),
        Ok(Err(reason)) => format!("refused ({})", reason.contains("broker")),
        Err(error) => outcome::<()>(Err(error)),
    }
}

/// The document that a process says it is, for the embedder.
fn document(asks: &Asks, url: &ServoUrl) -> PermissionSource {
    PermissionSource {
        origin: url.origin().ascii_serialization().into_owned(),
        is_frame: false,
        pipeline_id: asks.page,
    }
}

/// Ask for a permission in the name of `source`; say how it was answered.
fn permission(asks: &Asks, source: PermissionSource) -> String {
    let (callback, receiver) = GenericCallback::new_blocking().expect("a callback");
    asks.script_to_embedder_sender
        .send(EmbedderMsg::RequestPermission(
            asks.webview_id,
            PermissionFeature::Notifications,
            source,
            callback,
        ))
        .expect("the embedder channel is there");
    wait(&receiver)
}

/// Everything that is asked after the user has done something.
fn second_part(asks: &Asks) -> Vec<String> {
    let mut lines = Vec::new();
    let mut say = |what: &str, how: String| lines.push(format!("{what}: {how}"));
    say(
        "the clipboard as the person, after a user action",
        clipboard(asks, ClipboardReader::Person),
    );
    say(
        "the clipboard as a page of its own site",
        clipboard(asks, ClipboardReader::Page(document(asks, &own()))),
    );
    say(
        "the clipboard as a page of another site",
        clipboard(asks, ClipboardReader::Page(document(asks, &other()))),
    );
    say(
        "a permission in the name of its own site",
        permission(asks, document(asks, &own())),
    );
    say(
        "a permission in the name of another site",
        permission(asks, document(asks, &other())),
    );
    lines
}
