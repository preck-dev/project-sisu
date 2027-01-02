// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The rules that the first process applies to what a content process asks the network for: the
//! cookies of an address, a `file:` resource, and the messages that only the first process sends.
//!
//! `check` has no wildcard arm: a new kind of message in `CoreResourceMsg` does not compile here
//! until someone has said which of the three it is. The table of
//! `docs/design/process-broker.md` is this match.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use http::header::{self, LOCATION, REFERRER_POLICY};
use http::{HeaderMap, HeaderName, HeaderValue, Method};
use net_traits::fetch::headers::{get_decode_and_split_header_value, is_forbidden_method};
use net_traits::filemanager_thread::FileManagerThreadMsg;
use net_traits::pub_domains::registered_domain_name;
use net_traits::request::{
    BodyChunkRequest, CredentialsMode, Destination, Origin, RedirectMode, Referrer, RequestBuilder,
    RequestClient, RequestId, RequestMode, RequestPurpose, ResponseTainting,
    get_cors_unsafe_header_names, is_cors_safelisted_method,
};
use net_traits::response::{PendingRedirect, ResponseInit};
use net_traits::{
    CookieSource, CoreResourceMsg, DatagramEvent, DatagramRefusal, FetchChannels, FetchResponseMsg,
    NetworkError, ResourceFetchTiming, ResourceTimingType, WebSocketNetworkEvent, third_party,
};
use profile_traits::generic_callback::GenericCallback as ProfileCallback;
use servo_base::generic_channel::{
    GenericCallback, GenericSender, LaterScope, SendError, StreamOf, forward_ipc_stream,
    proxy_ipc_stream,
};
use servo_base::id::{CookieStoreId, HistoryStateId, PipelineId};
use servo_url::{ImmutableOrigin, ServoUrl};

use crate::answers::broken_off;
use crate::budget::{
    DESCRIPTORS_OF_A_CHANNEL, DESCRIPTORS_OF_A_SENDER, MOST_DATAGRAM_SOCKETS, MOST_WEBSOCKETS,
};
use crate::gate::{Owed, gate_answering_notify};
use crate::orb::OpaqueResponseBlocking;
use crate::record::{LiveRequest, ProcessRecord, navigation_key};
use crate::redirects::Told;
use crate::{Refused, files};

/// The channel's name in the log.
pub const CHANNEL: &str = "resource";

/// **Check 1, cookies.** A process may ask for, set and listen to the cookies of an address only
/// if it holds the address's site, and only as a script does: never as the network's own HTTP
/// API. (`DeleteCookie` is not among them: see [`check`].)
fn cookies_of(
    record: &ProcessRecord,
    message: &'static str,
    url: &ServoUrl,
) -> Result<(), Refused> {
    if !record.holds_site_of_url(url) {
        return Err(Refused::new(
            message,
            format!(
                "it asked for the cookies of {url}, whose site it does not hold (it holds {:?})",
                record.sites()
            ),
        ));
    }
    // A process that holds the site only in frames of other sites. An honest page asks then
    // only if an exception was removed since its load (`Document::may_use_cookies`).
    if !record.has_a_page_with_cookies_of(url) {
        // Not counted: a service worker that an embedded page registered asks for them.
        return Err(Refused::asked_by_a_page(
            message,
            format!("it asked for the cookies of {url}, which only embedded pages of it show"),
        ));
    }
    Ok(())
}

/// **Check 1, the source.** The source of a cookie message is the sender's to say. `HTTP` is what
/// the network uses for cookies it reads from and writes to headers, and it is the only source
/// that sees and sets `HttpOnly` cookies. A page's script has no need of them, so a content
/// process may not use it, even for a site that it holds.
fn cookie_source(
    message: &'static str,
    url: &ServoUrl,
    source: &CookieSource,
) -> Result<(), Refused> {
    match source {
        CookieSource::NonHTTP => Ok(()),
        CookieSource::HTTP => Err(Refused::new(
            message,
            format!(
                "it used the HTTP source for the cookies of {url}, which is the only one that reads and sets HttpOnly cookies"
            ),
        )),
    }
}

/// Both parts of check 1, for a message that has a source.
fn cookies_with_source(
    record: &ProcessRecord,
    message: &'static str,
    url: &ServoUrl,
    source: &CookieSource,
) -> Result<(), Refused> {
    cookies_of(record, message, url)?;
    cookie_source(message, url, source)
}

/// Every address that a request is for. The network fetches the **last** of a request's address
/// list (`url_list`), which the content process fills in, and uses the request's `url` only if the
/// list is empty. So the address that a request names is not the one in `url` alone: a rule that
/// looked only at `url` was passed by a request whose `url` was its own and whose list held
/// another's. Every address of both is looked at.
fn addresses(builder: &RequestBuilder) -> Vec<ServoUrl> {
    let mut addresses = vec![builder.url.url()];
    addresses.extend(builder.url_list.iter().map(|url| url.url()));
    addresses
}

/// **Check 4, `file:`.** A request for a `file:` address is passed on only for a process that
/// holds a `file:` page. Every address of the request counts (see [`addresses`]).
fn file_request(
    record: &ProcessRecord,
    message: &'static str,
    builder: &RequestBuilder,
) -> Result<(), Refused> {
    if record.holds_file_page() {
        return Ok(());
    }
    match addresses(builder)
        .into_iter()
        .find(|url| url.scheme() == "file")
    {
        None => Ok(()),
        Some(url) => Err(Refused::asked_by_a_page(
            message,
            format!("it asked for {url}, and it holds no file: page"),
        )),
    }
}

/// **Check 40, the browser's own addresses.** A `chrome:` address is not for the web: the only one
/// that the network answers is `chrome:allowcert`, which adds a certificate to those that are
/// accepted despite their errors, for every page. No content process needs it, so none may ask for
/// any `chrome:` address. The request is refused before the network sees it, so nothing waits for
/// its body. Every address of the request counts (see [`addresses`]).
fn no_address_of_the_browser(
    message: &'static str,
    builder: &RequestBuilder,
) -> Result<(), Refused> {
    match addresses(builder)
        .into_iter()
        .find(|url| url.scheme() == "chrome")
    {
        None => Ok(()),
        Some(url) => Err(Refused::asked_by_a_page(
            message,
            format!("it asked for {url}, which is not for a content process"),
        )),
    }
}

/// **Check 7, on whose behalf.** A request is made *for* an origin, which the network uses for the
/// `Origin` header, for the checks of CORS (an answer that a server allows to one origin is
/// readable by a process that says it is that origin) and for whether the request is same-site.
/// It does **not** choose the cookies: the network attaches the cookies of the request's *URL*
/// (section 3 of `docs/design/process-broker.md` says what that leaves open). A process may make
/// a request for an origin only if it holds that origin's site: the origin of the request, and
/// the origin of the client that the request names. A request whose origin is its client's must
/// name a client, and a client's own origin must be an origin: the network panics on either
/// otherwise.
///
/// **One origin is added by name, for a navigation.** A navigation is made for its initiator (the
/// Fetch Standard: the client of a navigation request is the page that started it), and the
/// initiator of an iframe of another site is its parent, in another process, whose site this
/// process does not hold. The constellation names that origin for the page when it puts the page
/// into the process ([`ProcessRecord::name_initiator`], whose sender holds the site, check 15),
/// and a request in mode `Navigate` for that page may be made for it. Nothing else is: not another
/// request, not another page's navigation, not another origin.
fn made_for_a_held_origin(
    record: &ProcessRecord,
    message: &'static str,
    builder: &RequestBuilder,
) -> Result<(), Refused> {
    if matches!(builder.origin, Origin::Client) && builder.client.is_none() {
        return Err(Refused::new(
            message,
            "it made a request whose origin is that of its client, and named no client".to_owned(),
        ));
    }
    // The origin of a client is never "the client's": it is the origin of the settings object
    // (`Origin::Origin`, opaque or not). The network panics on a request whose client says
    // `Origin::Client` (`do_settings_prohibit_mixed_security_contexts`), whatever the request's
    // own origin is, so this is refused for both.
    if let Some(client) = &builder.client &&
        matches!(client.origin, Origin::Client)
    {
        return Err(Refused::new(
            message,
            "it made a request whose client has the origin \"client\", which no client has"
                .to_owned(),
        ));
    }
    let named = [
        Some(&builder.origin),
        builder.client.as_ref().map(|client| &client.origin),
    ];
    for origin in named.into_iter().flatten() {
        let Origin::Origin(origin) = origin else {
            continue;
        };
        if !record.holds_site_of_origin(origin) &&
            !named_initiator_of_navigation(record, builder, origin)
        {
            return Err(Refused::new(
                message,
                format!(
                    "it made a request for {}, an origin whose site it does not hold (it holds {:?})",
                    origin.ascii_serialization(),
                    record.sites()
                ),
            )
            .asked_by_a_page_if(record.has_forgotten_names()));
        }
    }
    Ok(())
}

/// Whether `origin` is the initiator that the constellation named for the page that `builder` is
/// the navigation of. Only a request in mode `Navigate` that says which page it is for can have
/// one; whether it is the page's own navigation, at its named address, is check 8's.
fn named_initiator_of_navigation(
    record: &ProcessRecord,
    builder: &RequestBuilder,
    origin: &ImmutableOrigin,
) -> bool {
    builder.mode == RequestMode::Navigate &&
        builder
            .pipeline_id
            .is_some_and(|pipeline| record.is_initiator_of(pipeline, origin))
}

/// Whether the first process only looks at a name or an answer (what [`check`] does), or uses it
/// up, because it passes the message on (what [`rule`] does). A name is for one navigation and an
/// answer is for one redirect, so the message that is passed on uses its own up, once.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Use {
    Look,
    UseUp,
}

/// The address that the network fetches for a request: the last of its address list
/// (`url_list`), which the content process fills in, or `url` if the list is empty.
fn fetched_address(builder: &RequestBuilder) -> ServoUrl {
    builder
        .url_list
        .last()
        .map_or_else(|| builder.url.url(), |url| url.url())
}

/// **Check 8, who follows the redirects.** A navigation is made with the redirect mode `manual`:
/// the answer comes back to the process, which sends it back (`FetchRedirect`) for the first
/// process to look at. With `follow` (or `error`) the network would follow a redirect itself, and
/// the process would be given the answer of the site that it led to, with that site's cookies,
/// and the first process would not have seen any of it. Servo's own navigations are always
/// `manual` (`components/script/navigation.rs`).
fn redirects_are_the_processs_to_follow(
    message: &'static str,
    builder: &RequestBuilder,
) -> Result<(), Refused> {
    if builder.redirect_mode == RedirectMode::Manual {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it made a navigation with the redirect mode {:?}, so that the network would follow \
             a redirect itself, and a navigation's redirects are the first process's to look at",
            builder.redirect_mode
        ),
    ))
}

/// **Check 8, navigation.** A request that loads a page into the process (mode `Navigate`) is for
/// an address that the constellation named, for the page that it named it for, when it put that
/// page into the process (`ProcessRecord::name_page`). The process's own word for the address of
/// a navigation is not enough: it would choose a server of its own that redirects anywhere, and
/// hold the site that the redirect led to (F14 of `docs/design/process-broker.md`).
///
/// A name is **used up** by the one navigation that it was given for, and it is for the one
/// pipeline: a process that asked for the named address again, and again, would be asking its own
/// server, which can answer differently each time. The redirect mode must be `manual` (see
/// [`redirects_are_the_processs_to_follow`]).
///
/// Every address of the request counts, the `url` and each one of the list (see [`addresses`]),
/// and they must be one address: the network fetches the last of them.
fn navigation_to_a_named_address(
    record: &ProcessRecord,
    message: &'static str,
    builder: &RequestBuilder,
    using: Use,
) -> Result<(), Refused> {
    if builder.mode != RequestMode::Navigate {
        return Ok(());
    }
    redirects_are_the_processs_to_follow(message, builder)?;
    let addresses = addresses(builder);
    let fetched = fetched_address(builder);
    if let Some(other) = addresses
        .iter()
        .find(|url| navigation_key(url) != navigation_key(&fetched))
    {
        return Err(Refused::new(
            message,
            format!("it navigated to {fetched} with an address list that names {other} as well"),
        ));
    }
    let named = match (builder.pipeline_id, using) {
        (None, _) => false,
        (Some(pipeline), Use::Look) => record.is_named(pipeline, &fetched),
        (Some(pipeline), Use::UseUp) => record.use_up_name(pipeline, &fetched),
    };
    if named {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it navigated to {fetched} for {:?}, a page that the first process did not put in it \
             at that address, or that it has fetched already (it holds {:?})",
            builder.pipeline_id,
            record.sites()
        ),
    )
    .asked_by_a_page_if(record.has_forgotten_names()))
}

/// **Check 52, the headers of a navigation.** A navigation has the headers of its load and the
/// two that the engine adds (`Accept`, `Accept-Language`, `components/script/navigation.rs`). The
/// load is the constellation's to say ([`ProcessRecord::note_load`]): its headers are those of a
/// form, or those that the window gave it. A header of another name, or another value of one of
/// those, is the process's own.
fn a_navigation_has_the_headers_of_its_load(
    record: &ProcessRecord,
    message: &'static str,
    builder: &RequestBuilder,
) -> Result<(), Refused> {
    if builder.mode != RequestMode::Navigate {
        return Ok(());
    }
    let Some(pipeline) = builder.pipeline_id else {
        return Ok(());
    };
    let of_the_load = record.headers_of_load(pipeline);
    let written = builder.headers.keys().find(|name| {
        if of_the_load.contains_key(*name) {
            !builder
                .headers
                .get_all(*name)
                .iter()
                .eq(of_the_load.get_all(*name).iter())
        } else {
            **name != header::ACCEPT && **name != header::ACCEPT_LANGUAGE
        }
    });
    match written {
        None => Ok(()),
        Some(name) => Err(Refused::new(
            message,
            format!(
                "it made a navigation with the header {name}, which the load of its page does \
                 not have"
            ),
        )),
    }
}

/// The page that the first process writes into a request for which it knows none: an address of
/// no site, the window's own word for an unknown page (`preck_blocker::request::UNKNOWN_PAGE`).
/// No site's switch is off for it, and a rule `$third-party` sees a request without a referrer
/// as another site's. An empty place would not do: the window would fill it with the tab's
/// address.
const UNKNOWN_PAGE: &str = "https://unknown-page.invalid/";

/// **Checks 45 and 46, what the first process writes into a request.** The page that the content
/// blocker judges the request by (the address of the tab, `top_level_url`) and whether the
/// person's act led to a navigation (`user_activation`, the header `Sec-Fetch-User`). What the
/// process wrote there is not looked at: it is written over.
fn say_what_the_first_process_knows(record: &ProcessRecord, message: &mut CoreResourceMsg) {
    let (CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..)) =
        message
    else {
        return;
    };
    let page = record.page_of_request(builder.pipeline_id).or_else(|| {
        if let Some(line) = record.note_request_of_no_known_page() {
            record.write_to_log(&line);
        }
        ServoUrl::parse(UNKNOWN_PAGE).ok()
    });
    if let Some(client) = &mut builder.client {
        client.top_level_url = page;
    }
    // The network judges a request by the page that it names. One that names no page takes its
    // cookies only if a page of the process has those of its address, and one that names a page
    // that is not the process's to speak for takes none.
    let has_its_cookies = match builder.pipeline_id {
        None => record.has_a_page_with_cookies_of(&builder.url.url()),
        Some(page) => {
            builder.mode == RequestMode::Navigate || record.may_use_the_cookies_of_page(page)
        },
    };
    if !has_its_cookies {
        builder.credentials_mode = CredentialsMode::Omit;
    }
    builder.user_activation = builder.mode == RequestMode::Navigate &&
        builder
            .pipeline_id
            .is_some_and(|pipeline| record.is_load_by_the_person(pipeline));
}

/// **Check 8, the redirect.** A navigation that the network answered with a redirect is followed
/// by the process: it sends the answer back (`FetchRedirect`, with the address that answered in
/// `ResponseInit::url` and the redirect's address in `ResponseInit::location_url`), and the
/// network fetches what the answer says, with that site's cookies. The answer is the process's to
/// write, so only a redirect that the network itself answered a navigation of this pipeline with
/// is followed, **once**, for a request that is at the address that answered
/// ([`ProcessRecord::hold_answer`]), and only for a navigation whose redirects are the process's
/// to follow.
fn redirect_that_the_network_answered(
    record: &ProcessRecord,
    message: &'static str,
    builder: &RequestBuilder,
    answer: &ResponseInit,
    using: Use,
) -> Result<(), Refused> {
    if builder.mode != RequestMode::Navigate {
        return Err(Refused::new(
            message,
            "it followed a redirect for a request that is not a navigation".to_owned(),
        ));
    }
    redirects_are_the_processs_to_follow(message, builder)?;
    let fetched = fetched_address(builder);
    if navigation_key(&fetched) != navigation_key(&answer.url) {
        return Err(Refused::new(
            message,
            format!(
                "it followed a redirect that {} answered, for a request that is at {fetched}",
                answer.url
            ),
        ));
    }
    if !matches!(answer.status_code, 301 | 302 | 303 | 307 | 308) {
        return Err(Refused::new(
            message,
            format!(
                "it followed a redirect with the status {}, which is not one of a redirect",
                answer.status_code
            ),
        ));
    }
    // The address is read as the network reads it (`location_url_for_response`).
    let goes_to = answer
        .headers
        .get(LOCATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| ServoUrl::parse_with_base(Some(&answer.url), value).ok());
    if let Some(Ok(location)) = &answer.location_url &&
        goes_to.as_ref().map(navigation_key) != Some(navigation_key(location))
    {
        return Err(Refused::new(
            message,
            format!("it followed a redirect to {location}, and its answer reads as {goes_to:?}"),
        ));
    }
    let followed = match (&answer.location_url, builder.pipeline_id, using) {
        (Some(Ok(location)), Some(pipeline), Use::Look) => {
            record.is_answered_with(pipeline, &answer.url, location)
        },
        (Some(Ok(location)), Some(pipeline), Use::UseUp) => {
            record.use_up_answer(pipeline, &answer.url, location)
        },
        _ => false,
    };
    if followed {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it followed a redirect to {:?}, which no answer of the network led its navigation \
             of {:?} to, or that it has followed already",
            answer.location_url, builder.pipeline_id
        ),
    )
    .asked_by_a_page_if(record.has_forgotten_names()))
}

/// **Check 9, the mediator.** A service worker's manager tells the network that it answers the
/// requests of an origin (`NetworkMediator`); the network then hands it those requests. A process
/// may name only an origin whose site it holds, or it would be sent another site's requests.
fn mediator_for_a_held_origin(
    record: &ProcessRecord,
    message: &'static str,
    origin: &ImmutableOrigin,
) -> Result<(), Refused> {
    if record.holds_site_of_origin(origin) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it asked to answer the requests of {}, an origin whose site it does not hold (it holds {:?})",
            origin.ascii_serialization(),
            record.sites()
        ),
    ))
}

/// **Check 19, the requests of the process.** A request is named by a number that the page's
/// script makes (`RequestId`, random), and `Cancel` and `SetResponseBackpressure` name it. A process
/// may name only a request that it made and the first process passed on (`Fetch`, `FetchRedirect`):
/// not another process's, which it could not have been given.
fn requests_of_the_process(
    record: &ProcessRecord,
    message: &'static str,
    ids: &[RequestId],
) -> Result<(), Refused> {
    match ids.iter().find(|id| !record.made_request(id)) {
        None => Ok(()),
        // Not one that ends the process: the engine cancels a request that a page's script aborts,
        // also one that was refused and so is not noted.
        Some(id) => Err(Refused::asked_by_a_page(
            message,
            format!(
                "it named request {}, which it did not make (or made so long ago that it is forgotten)",
                id.0
            ),
        )),
    }
}

/// **Check 19, a new request has a new number** (issue #1519). `Cancel` names a request by the
/// number that the process made for it, so a `Fetch` or `FetchRedirect` may not have a number
/// that a request of this process has or had ([`ProcessRecord::made_request`]). The engine makes a
/// new one for each request that it sends, also for each redirect that it follows.
fn request_number_is_new(
    record: &ProcessRecord,
    message: &'static str,
    id: RequestId,
) -> Result<(), Refused> {
    if !record.made_request(&id) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it made a request with the number {}, which a request of its own has or had",
            id.0
        ),
    ))
}

/// **Check 19, the pages of the process.** The network adds up the keep-alive bytes that the
/// pages of one pipeline have in flight. A process may ask about a pipeline that it holds.
fn pipeline_of_the_process(
    record: &ProcessRecord,
    message: &'static str,
    pipeline: PipelineId,
) -> Result<(), Refused> {
    if record.holds_pipeline(pipeline) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it asked about {pipeline:?}, a page that the first process did not put in it"),
    )
    // A service worker's `fetch` with `keepalive` asks for the page that registered it.
    .asked_by_a_page_if(record.service_worker_outlived(pipeline)))
}

/// **Check 20, the cookie listeners of the process.** A cookie store is named by a number, a pair
/// of counters, that the process makes and the network answers to: the answer to
/// `GetCookieDataForUrlAsync` and the changes of a site's cookies go to the callback that the
/// number was registered with. A process may name only a listener that it registered; one that
/// another process registered is refused, and so is registering a number that another process has.
fn cookie_listener_of_the_process(
    record: &ProcessRecord,
    message: &'static str,
    id: &CookieStoreId,
) -> Result<(), Refused> {
    if record.owns_cookie_listener(id) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it named cookie listener {id:?}, which it did not register"),
    ))
}

/// As [`cookie_listener_of_the_process`], for the removal of a listener, which a process sends as
/// it ends (the script thread's cookie store unregisters its listeners when it is dropped). The
/// constellation lets go of the process, and the record gives its listeners up (`close`), before
/// that message arrives, so a record that is closed may remove a number that nobody holds now, in a
/// namespace that it may make numbers in (a process registers no others). It still may not remove
/// one that another process holds, and a record that is not closed may remove only its own.
///
/// The record can be closed on another thread between two questions. So whether the number is the
/// process's is asked first, and whether the record is closed only before a refusal: `close` says
/// that it is closed before it gives the listeners up.
fn cookie_listener_of_the_process_or_left_behind(
    record: &ProcessRecord,
    message: &'static str,
    id: &CookieStoreId,
) -> Result<(), Refused> {
    let own = cookie_listener_of_the_process(record, message, id);
    if own.is_err() &&
        record.is_closed() &&
        record.may_make_numbers_in(id.namespace_id) &&
        !record.cookie_listener_is_taken(id)
    {
        return Ok(());
    }
    own
}

fn cookie_listener_that_is_free(
    record: &ProcessRecord,
    message: &'static str,
    id: &CookieStoreId,
) -> Result<(), Refused> {
    if record.cookie_listener_is_taken(id) {
        return Err(Refused::new(
            message,
            format!("it registered cookie listener {id:?}, which another process has registered"),
        ));
    }
    if !record.may_make_numbers_in(id.namespace_id) {
        return Err(Refused::new(
            message,
            format!(
                "it registered cookie listener {id:?}, a number of a namespace that is not its own \
                 (the next numbers of another process are easy to guess)"
            ),
        ));
    }
    Ok(())
}

/// **Check 21, the history states of the process.** A history state is what a page saved with
/// `pushState`, as structured data, under a number that the process makes. A process may read and
/// remove only a state that it set; setting one that another process set is refused (it would
/// replace the page's state).
fn history_state_of_the_process(
    record: &ProcessRecord,
    message: &'static str,
    id: &HistoryStateId,
) -> Result<(), Refused> {
    if record.owns_history_state(id) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it named history state {id:?}, which it did not set"),
    ))
}

pub(crate) fn history_state_that_is_free(
    record: &ProcessRecord,
    message: &'static str,
    id: &HistoryStateId,
) -> Result<(), Refused> {
    if record.history_state_is_taken(id) {
        return Err(Refused::new(
            message,
            format!("it set history state {id:?}, which another process has set"),
        ));
    }
    if !record.may_make_numbers_in(id.namespace_id) {
        return Err(Refused::new(
            message,
            format!(
                "it set history state {id:?}, a number of a namespace that is not its own (the \
                 next numbers of another process are easy to guess)"
            ),
        ));
    }
    Ok(())
}

/// **Check 23 and 24, a request for a `blob:` address.** The network reads the file or the memory
/// blob that the address names, for the origin that the address (or the claim on it) says: the
/// file manager compares that origin with the one that made the entry, so the origin that the
/// process writes is the one that decides whose file it reads. A process may make the request only
/// if it holds that origin's site, and may claim an address only with a token that the first
/// process gave it, for that file. Every address of the request counts (see [`addresses`]).
///
/// The network also goes by the page that the request names (`net_traits::third_party`), to keep
/// apart what was made below different sites in the address field. So a process names none, or a
/// tab's page, only if it shows the site as a site of its own, and otherwise a page it may speak
/// for.
fn blob_of_a_held_site(
    record: &ProcessRecord,
    message: &'static str,
    builder: &RequestBuilder,
) -> Result<(), Refused> {
    for claim in std::iter::once(&builder.url).chain(&builder.url_list) {
        if claim.url().scheme() != "blob" {
            continue;
        }
        let origin = claim.origin();
        if !record.holds_site_of_origin(&origin) {
            return Err(Refused::asked_by_a_page(
                message,
                format!(
                    "it asked for {}, a blob of {}, an origin whose site it does not hold (it \
                     holds {:?})",
                    claim.url(),
                    origin.ascii_serialization(),
                    record.sites()
                ),
            ));
        }
        let speaks_for_the_page = match builder.pipeline_id {
            Some(page) if third_party::blob_partition(page, &origin).is_some() => {
                builder.mode == RequestMode::Navigate || record.may_use_the_cookies_of_page(page)
            },
            _ => !record.shows_only_embedded(&origin),
        };
        if !speaks_for_the_page {
            return Err(Refused::asked_by_a_page(
                message,
                format!(
                    "it asked for {} in the name of a page that is not its",
                    claim.url()
                ),
            ));
        }
        if let Some(token) = claim.token() &&
            !record.holds_token(token.file_id, token.token)
        {
            return Err(Refused::new(
                message,
                format!(
                    "it asked for {} with token {} of file {}, which the first process did not \
                     give it",
                    claim.url(),
                    token.token,
                    token.file_id
                ),
            )
            .asked_by_a_page_if(record.has_forgotten_tokens()));
        }
    }
    Ok(())
}

/// **Every field of a request is known here.** The content process writes all of them, and the
/// network does what they say. This names each one, and each one of the request's client, without
/// `..`, so that a field that Servo adds does not compile here until someone has said what it lets
/// a process ask for. It refuses nothing itself, and a field in the second list of either is one
/// that no rule looks at, not one that was shown to be harmless.
fn every_field_is_known(builder: &RequestBuilder) {
    let RequestBuilder {
        // Looked at by a rule: the request's number (19), its addresses (4, 8, 23, 40), its origin
        // and its client (7), its mode (8, 12), its redirect mode and its page (8), the number that
        // its answer is kept under (12, `number_kept_answers`), the sender in its body (39,
        // `replace_body_stream`), its tab (42), and whether a person made it (8,
        // `only_a_person_says_a_person_asked`).
        user_navigation: _,
        id: _,
        url: _,
        url_list: _,
        origin: _,
        client,
        mode: _,
        redirect_mode: _,
        pipeline_id: _,
        preload_id: _,
        body: _,
        target_webview_id: _,
        // The first process's or the network's to say, and refused if the process says it (43,
        // `nothing_that_the_first_process_says`): why the request is made, how its answer is
        // filtered, the headers that only the network writes, and a method that no script may use.
        purpose: _,
        response_tainting: _,
        // Looked at as well for whether a preflight is needed and made (47).
        headers: _,
        method: _,
        unsafe_request: _,
        use_cors_preflight: _,
        destination: _,
        // No rule looks at these. None of them holds a sender or a number that the first process
        // gave to another process. `docs/design/process-broker/877-marks-of-the-first-process.md` says of
        // each what a process gains by writing it.
        reload_navigation: _,
        history_navigation: _,
        service_workers_mode: _,
        synchronous: _,
        cache_mode: _,
        keep_alive: _,
        credentials_mode: _,
        use_url_credentials: _,
        policy_container: _,
        user_activation: _,
        referrer: _,
        referrer_policy: _,
        integrity_metadata: _,
        cryptographic_nonce_metadata: _,
        parser_metadata: _,
        initiator: _,
        crash: _,
        is_internal_request: _,
        backpressure_mode: _,
        // Only asks for one more answer to the process itself (`to_accept`).
        wants_acceptance: _,
        // Written over by the first process (`rule`), so that what the content process wrote in
        // it is never used.
        unreadable_report: _,
        // Always cleared (`keep_nothing_for_the_cache_api`).
        retain_response_for_cache: _,
    } = builder;
    if let Some(client) = client {
        let RequestClient {
            // Looked at: the origin (7), whether the page is a frame (42), and the answers that
            // were kept (12,
            // `a_navigation_names_no_kept_answer` and `number_kept_answers`).
            origin: _,
            preloaded_resources: _,
            is_nested_browsing_context: _,
            // No rule looks at these.
            policy_container: _,
            insecure_requests_policy: _,
            upgrade_insecure_navigations_set: _,
            has_trustworthy_ancestor_origin: _,
            network_partition_key: _,
            top_level_url: _,
        } = client;
    }
}

/// The headers that the network writes, and that no script may: the names of the Fetch Standard's
/// "forbidden request-header", with the one that Private Network Access adds. The script crate
/// keeps the same list for `Headers` and `XMLHttpRequest` (`is_forbidden_request_header`), so a
/// page's script gets none of them into a request. The names that begin with `sec-` and `proxy-`
/// are in [`only_the_network_writes`].
const HEADERS_OF_THE_NETWORK: [&str; 22] = [
    "accept-charset",
    "accept-encoding",
    "access-control-request-headers",
    "access-control-request-method",
    "access-control-request-private-network",
    "connection",
    "content-length",
    "cookie",
    "cookie2",
    "date",
    "dnt",
    "expect",
    "host",
    "keep-alive",
    "origin",
    "referer",
    "set-cookie",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "via",
];

/// Whether only the network writes a header of this name (a [`HeaderName`] is in small letters).
fn only_the_network_writes(name: &HeaderName) -> bool {
    let name = name.as_str();
    HEADERS_OF_THE_NETWORK.contains(&name) || name.starts_with("sec-") || name.starts_with("proxy-")
}

/// The headers that ask a server to take the request for one of another method. A script may write
/// them, but not with a method that it may not use itself.
const HEADERS_THAT_NAME_A_METHOD: [&str; 3] = [
    "x-http-method",
    "x-http-method-override",
    "x-method-override",
];

/// Whether a header asks for a method that no script may use: the third step of the Fetch
/// Standard's "forbidden request-header", as in the script crate's `is_forbidden_request_header`.
fn names_a_forbidden_method(name: &HeaderName, value: &HeaderValue) -> bool {
    HEADERS_THAT_NAME_A_METHOD.contains(&name.as_str()) &&
        get_decode_and_split_header_value(value.as_bytes().to_vec())
            .iter()
            .any(|method| is_forbidden_method(method.as_bytes()))
}

/// **Check 43, what only the first process says of a request.** The content process writes the
/// whole request, also what is not its to say. The engine's own code in a content process never
/// writes any of these, so a request that has one is refused and not mended:
///
/// - **Why it is made** (`purpose`). The window's own download is marked so, and the content
///   blocker is not asked about it; the network marks what is read ahead and what refreshes a
///   kept copy, and the blocker does not count what it stops of these.
/// - **How its answer is filtered** (`response_tainting`), which the network works out.
/// - **A header that only the network writes** ([`only_the_network_writes`]). The network does not
///   write each of them on every request (a `GET` that is not for CORS has no `Origin`), and what
///   the process wrote would go out: another origin than the one that check 7 looked at, or a
///   cookie of its choice. A **navigation** may have them: the window can give a load any header
///   (`UrlRequest::headers`), and it is the page's process that sends it. Which headers a
///   navigation has is check 52's ([`a_navigation_has_the_headers_of_its_load`]).
/// - **A method that no script may use** (`CONNECT`, `TRACE` and `TRACK`, in any case), or a
///   header that asks for one ([`names_a_forbidden_method`]). The network does not look at the
///   method. A navigation may have neither: it is a `GET` or a `POST`.
fn nothing_that_the_first_process_says(
    message: &'static str,
    builder: &RequestBuilder,
) -> Result<(), Refused> {
    if builder.purpose != RequestPurpose::Normal {
        return Err(Refused::new(
            message,
            format!(
                "it asked for {} with a request marked as {:?}, which only the first process says",
                fetched_address(builder),
                builder.purpose
            ),
        ));
    }
    if builder.response_tainting != ResponseTainting::Basic {
        return Err(Refused::new(
            message,
            format!(
                "it asked for {} and said how its answer is to be filtered ({:?}), which the \
                 network works out",
                fetched_address(builder),
                builder.response_tainting
            ),
        ));
    }
    if is_forbidden_method(builder.method.as_str().as_bytes()) {
        return Err(Refused::new(
            message,
            format!(
                "it asked for {} with the method {}, which no script may use",
                fetched_address(builder),
                builder.method
            ),
        ));
    }
    if let Some((name, _)) = builder
        .headers
        .iter()
        .find(|(name, value)| names_a_forbidden_method(name, value))
    {
        return Err(Refused::new(
            message,
            format!(
                "it asked for {} with the header {name} and a method that no script may use",
                fetched_address(builder)
            ),
        ));
    }
    if builder.mode == RequestMode::Navigate {
        return Ok(());
    }
    match builder
        .headers
        .keys()
        .find(|name| only_the_network_writes(name))
    {
        None => Ok(()),
        Some(name) => Err(Refused::new(
            message,
            format!(
                "it asked for {} with the header {name}, which only the network writes",
                fetched_address(builder)
            ),
        )),
    }
}

/// **Check 8, who asked.** A navigation that says the person made it is sent with
/// `Sec-Fetch-Site: none`, which a server takes to be no page's doing. Only a navigation of a page
/// that the constellation put into the process with such a load may say so.
fn only_a_person_says_a_person_asked(
    record: &ProcessRecord,
    message: &'static str,
    builder: &RequestBuilder,
) -> Result<(), Refused> {
    if !builder.user_navigation ||
        (builder.mode == RequestMode::Navigate &&
            builder
                .pipeline_id
                .is_some_and(|page| record.is_user_navigation(page)))
    {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it asked for {} as if a person had, which the first process did not say",
            fetched_address(builder)
        ),
    ))
}

/// **Check 47, preflights.** A server of another site is asked first (a preflight) before it gets
/// a method or a header that not every page may send. The network does that only in mode `cors`,
/// and only if the request says so (`use_cors_preflight`, `unsafe_request`), which the content
/// process writes. So a request that has such a method or header, and will not be asked about, is
/// refused. What the engine sends so for an honest page is let through:
///
/// - **`EventSource` that connects again** (mode `cors`, `GET`) has `Last-Event-ID` and neither
///   flag. A preflight would ask its server something that it does not expect.
/// - **A report to `report-uri`** of a Content Security Policy (mode `no-cors`, `POST`) says that
///   its body is `application/csp-report`. Any page can have the browser send one to any address.
///
/// A navigation is never asked about, so its method is `GET`, `HEAD` or `POST`; its headers are
/// check 52's. A request in mode `same-origin` does not leave its origin, and one in mode
/// `websocket` is a WebSocket's handshake (check 12), which needs no rule here: the network
/// writes all of its headers itself (`create_handshake_request`) and never uses the method of
/// the process.
fn nothing_that_needs_a_preflight_goes_without_one(
    message: &'static str,
    builder: &RequestBuilder,
) -> Result<(), Refused> {
    let (mode_is_cors, mode_is_navigation) = match builder.mode {
        RequestMode::CorsMode if builder.use_cors_preflight || builder.unsafe_request => {
            return Ok(());
        },
        RequestMode::CorsMode => (true, false),
        RequestMode::NoCors => (false, false),
        RequestMode::Navigate => (false, true),
        RequestMode::SameOrigin | RequestMode::WebSocket { .. } => return Ok(()),
    };
    if !is_cors_safelisted_method(&builder.method) {
        return Err(Refused::new(
            message,
            format!(
                "it asked for {} with the method {} and no preflight",
                fetched_address(builder),
                builder.method
            ),
        ));
    }
    if mode_is_navigation {
        return Ok(());
    }
    // The list of the standard, which also counts the bytes of all safelisted headers together.
    let written = get_cors_unsafe_header_names(&builder.headers)
        .into_iter()
        .find(|name| {
            let of_an_event_source =
                mode_is_cors && builder.method == Method::GET && name.as_str() == "last-event-id";
            let of_a_report = !mode_is_cors &&
                builder.method == Method::POST &&
                builder.destination == Destination::Report &&
                *name == header::CONTENT_TYPE &&
                builder
                    .headers
                    .get_all(name)
                    .iter()
                    .all(|value| value.as_bytes() == b"application/csp-report");
            !of_an_event_source && !of_a_report
        });
    match written {
        None => Ok(()),
        Some(name) => Err(Refused::new(
            message,
            format!(
                "it asked for {} with the header {name} and no preflight",
                fetched_address(builder)
            ),
        )),
    }
}

/// Everything that is checked of a request.
fn request_rules(
    record: &ProcessRecord,
    message: &'static str,
    builder: &RequestBuilder,
    channels: &FetchChannels,
) -> Result<(), Refused> {
    every_field_is_known(builder);
    nothing_that_the_first_process_says(message, builder)?;
    nothing_that_needs_a_preflight_goes_without_one(message, builder)?;
    no_address_of_the_browser(message, builder)?;
    file_request(record, message, builder)?;
    made_for_a_held_origin(record, message, builder)?;
    blob_of_a_held_site(record, message, builder)?;
    a_navigation_names_no_kept_answer(message, builder)?;
    only_a_person_says_a_person_asked(record, message, builder)?;
    websocket_mode_is_a_websockets(message, builder, channels)?;
    tab_of_the_process(record, message, builder)?;
    a_page_of_the_process_asks(record, message, builder)?;
    a_keepalive_request_can_be_counted(message, builder)
}

/// **Check 19, what can be added up** (issue #1541). The network counts a `keepalive` request by
/// the length that its body declares, and the process writes that, as it writes the kind
/// (`destination`). So a `keepalive` request is passed on only with the kind that script sends
/// (none: `fetch`, `sendBeacon` and `fetchLater`), with a body only if its length is known (a
/// stream's is not, and the Fetch Standard refuses it), and with no more bytes kept than that
/// length. What the
/// body streams is held to the length by the network. A navigation is never a `keepalive`
/// request, also not when the process follows its redirect (`FetchRedirect`).
fn a_keepalive_request_can_be_counted(
    message: &'static str,
    builder: &RequestBuilder,
) -> Result<(), Refused> {
    if !builder.keep_alive {
        return Ok(());
    }
    let refused = |what: &str| {
        format!(
            "it made a `keepalive` request for {} {what}",
            fetched_address(builder)
        )
    };
    // A navigation is loaded for its page; it does not outlive it.
    if builder.mode == RequestMode::Navigate {
        return Err(Refused::new(message, refused("that loads a page")));
    }
    if builder.destination != Destination::None {
        return Err(Refused::new(
            message,
            refused(&format!("of the kind {:?}", builder.destination)),
        ));
    }
    let Some(body) = &builder.body else {
        return Ok(());
    };
    match body.len() {
        // A page can bring this about, with a `Request` that already has a stream for its body.
        Some(length) if !body.source_is_null() => {
            if body.kept().is_some_and(|kept| kept.len() > length) {
                return Err(Refused::new(
                    message,
                    refused("that keeps more of its body than the length that it declares"),
                ));
            }
            Ok(())
        },
        _ => Err(Refused::asked_by_a_page(
            message,
            refused("with a body whose length is not known"),
        )),
    }
}

/// **Check 19, the page that asks** (issue #1325). The network adds up the bytes of the
/// `keepalive` requests of each page (`pipeline_id`), and ends such a request some time after its
/// page is gone. So a content process names a page that it was given, or a number that it made
/// itself (see [`count_for_a_page_that_is_known`]), and no other process's. A navigation has a
/// narrower rule ([`tab_of_the_process`]).
///
/// **A request without a page** passes, unless it is a `keepalive` one: there is nothing to add
/// its bytes to (the network panics at it). It goes on under a page that is no page of the engine
/// ([`count_for_a_page_that_is_known`]). The engine's requests all name a page.
///
/// A worker's manager has no namespace of its own, and a service worker's manager is given no
/// page: it names the page that registered the worker. No number of such a process is refused.
fn a_page_of_the_process_asks(
    record: &ProcessRecord,
    message: &'static str,
    builder: &RequestBuilder,
) -> Result<(), Refused> {
    if builder.mode == RequestMode::Navigate {
        return Ok(());
    }
    match builder.pipeline_id {
        None if builder.keep_alive => Err(Refused::new(
            message,
            format!(
                "it made a `keepalive` request for {} and named no page",
                fetched_address(builder)
            ),
        )),
        Some(page) if !record.may_ask_for(page) => Err(Refused::new(
            message,
            format!(
                "it asked for {} for the page {page:?}, which is not a page of its own",
                fetched_address(builder)
            ),
        )),
        _ => Ok(()),
    }
}

/// **Check 19, what a `keepalive` request counts for** (issue #1325). A number that no page was
/// given under, one that the process made for a frame that the constellation has not heard of
/// yet, say, is not taken as a page of its own: the process can make up any number of them. Nor
/// is a page that went longer ago than [`RELEASED_GRACE`](crate::RELEASED_GRACE): the network
/// may have forgotten that it went, and would give the request no time limit. All such requests
/// of one process count for one page, which is no page of the engine.
///
/// So does every request that names no page (#2738).
fn count_for_a_page_that_is_known(record: &ProcessRecord, message: &mut CoreResourceMsg) {
    let (CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..)) =
        message
    else {
        return;
    };
    let is_known = match builder.pipeline_id {
        None => false,
        Some(page) => {
            !builder.keep_alive || (record.was_given_pipeline(page) && !record.has_gone(page))
        },
    };
    if !is_known {
        builder.pipeline_id = Some(record.page_of_unknown_numbers());
    }
}

/// **Check 42, the tab that a request is for.** The network tells the window of a request, and
/// asks it about the request, for the tab that the request names (`target_webview_id`); the
/// question for a password and a download go to that tab as well.
///
/// - A **navigation** names the tab of the page that it is for, and the page is one that the
///   process holds in that tab. A navigation that names no tab is refused: Servo's own always
///   name one (`components/script/navigation.rs`). What its client says of the page, that it is a
///   frame or the tab's own page, must be what the constellation made it: the network hands a file
///   to the tab as its download, and the window lets a request go as the tab's own document, only
///   for a navigation that says it is no frame's (`net::download::is_navigation_of_a_tab`).
/// - Any **other request** may name a tab that the process holds a page of, and one that it held
///   a page of before: the second is not passed on as it is ([`for_a_tab_of_the_process`]).
/// - A request that is no navigation may name **no tab**, as Servo's own does for the script of a
///   service worker. The network asks no password for it, gives it to no tab as a download, and
///   asks the window about it for no tab.
fn tab_of_the_process(
    record: &ProcessRecord,
    message: &'static str,
    builder: &RequestBuilder,
) -> Result<(), Refused> {
    let (tab, page) = (builder.target_webview_id, builder.pipeline_id);
    if builder.mode == RequestMode::Navigate {
        if let (Some(tab), Some(page)) = (tab, page) &&
            record.holds_pipeline_of(page, tab)
        {
            return a_navigation_says_what_its_page_is(record, message, builder, page);
        }
        return Err(Refused::new(
            message,
            format!(
                "it navigated to {} for the page {page:?} in the tab {tab:?}, which is not a page \
                 of its own in that tab",
                fetched_address(builder)
            ),
        ));
    }
    match tab {
        Some(tab) if !record.has_held_webview(tab) => Err(Refused::new(
            message,
            format!(
                "it asked for {} for the tab {tab:?}, of which it never held a page",
                fetched_address(builder)
            ),
        )),
        _ => Ok(()),
    }
}

/// The second half of the rule for a navigation, see [`tab_of_the_process`]. A navigation with no
/// client passes: the network takes it for no tab's own.
fn a_navigation_says_what_its_page_is(
    record: &ProcessRecord,
    message: &'static str,
    builder: &RequestBuilder,
    page: PipelineId,
) -> Result<(), Refused> {
    let Some(client) = &builder.client else {
        return Ok(());
    };
    if record.was_made_as_frame(page) == Some(client.is_nested_browsing_context) {
        return Ok(());
    }
    let (said, made) = if client.is_nested_browsing_context {
        ("a frame", "the page of its tab")
    } else {
        ("the page of its tab", "a frame")
    };
    Err(Refused::new(
        message,
        format!(
            "it navigated to {} and said that the page {page:?} is {said}, and the constellation \
             made it {made}",
            fetched_address(builder)
        ),
    ))
}

/// **Check 42, a tab that the process has left.** A request that [`tab_of_the_process`] let
/// through may name a tab that has shown no page of this process for a while: the page was closed,
/// or stays in the session history, and the tab may show another site by now. It goes on for a tab
/// whose page is the process's now, or for none ([`ProcessRecord::webview_for_a_request`]). It is
/// not refused, because a shared worker outlives the page that made it and goes on naming its tab.
///
/// A **navigation**, the first request (`Fetch`) and each redirect that the process follows
/// (`FetchRedirect`), goes by its own page: it is for the tab while the page belongs to what the
/// tab shows, and else for none, never for another tab
/// ([`ProcessRecord::webview_for_a_navigation`]). A process could otherwise hold a redirect back
/// until the tab shows another site, and have its server's question for a password asked there. It
/// is not refused, because a frame that a page makes while it is unloaded honestly loads.
///
/// Any **other request with no client** goes on for no tab (check 45, #2001). It has no place for
/// the address of a page, so the window would judge it by the tab's, which may be another site's
/// for [`RELEASED_GRACE`](crate::RELEASED_GRACE) after the process's page has left the tab. Of the
/// engine's requests only that of a service worker's script has none, and it names no tab.
fn for_a_tab_of_the_process(record: &ProcessRecord, message: &mut CoreResourceMsg) {
    let (CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..)) =
        message
    else {
        return;
    };
    let Some(named) = builder.target_webview_id else {
        return;
    };
    builder.target_webview_id = if builder.mode == RequestMode::Navigate {
        builder
            .pipeline_id
            .and_then(|page| record.webview_for_a_navigation(page, named))
    } else if builder.client.is_none() {
        None
    } else {
        record.webview_for_a_request(named)
    };
}

/// **Check 12, a navigation and the answers that the network kept.** The answer to a navigation is
/// not filtered, and its address is believed: the process holds its site from then on (check 8).
/// So a navigation (`Fetch` or `FetchRedirect`) may not name an answer that was kept of another
/// request (see [`number_kept_answers`]). The network looks for one only for the modes
/// `same-origin`, `cors` and `no-cors`; this does not depend on that. Servo's own navigations
/// name none (`components/script/navigation.rs`).
fn a_navigation_names_no_kept_answer(
    message: &'static str,
    builder: &RequestBuilder,
) -> Result<(), Refused> {
    if builder.mode == RequestMode::Navigate && names_a_kept_answer(builder) {
        return Err(Refused::new(
            message,
            format!(
                "it navigated to {} and named an answer that the network kept, which no \
                 navigation does",
                fetched_address(builder)
            ),
        ));
    }
    Ok(())
}

/// **Check 12, whose answer is kept, and whose is named.** The network keeps the answer to a request
/// that has a `preload_id` under that number, in one store for all processes, and gives it to any
/// later request whose client names the number. With a number that a process chose, an answer that
/// is not opaque, of a site that one process holds, would go whole to another process that names
/// it, and an answer kept under a number that is in use would take the place of the first one.
///
/// So the number that goes to the network is the first process's own, a new one for each request,
/// and the record notes which number of the process it stands for (`ProcessRecord::keep_answer`).
/// The names in a request are translated through that note. A name that is not in it is taken out,
/// and the network fetches the address as if there were no preload. The request is not refused,
/// because an honest page names such a number too: it notes the number of each preload that it asks
/// for, also of one that a rule refused (a `file:` address, say), and sends all of them with every
/// request that it makes from then on.
///
/// The names come first: a request that names its own number would wait for its own answer.
fn number_kept_answers(record: &ProcessRecord, message: &mut CoreResourceMsg) {
    let (CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..)) =
        message
    else {
        return;
    };
    if let Some(client) = &mut builder.client {
        record.translate_kept_answers(&mut client.preloaded_resources);
    }
    if let Some(id) = &mut builder.preload_id {
        *id = record.keep_answer(id);
    }
}

/// **Check 12, the other way to read another site's answer whole.** The network gives a request
/// in mode `WebSocket` the tainting "basic" whatever its address, so that the answer is not
/// opaque and not filtered: the whole body of any address, with the cookies of the address, and
/// from the HTTP cache that every process shares (it is not partitioned), where a `no-cors`
/// answer of the other site that was stored can be read with `ForceCache`. Only a WebSocket's
/// own channel may be for that mode; a request on any other channel is not a WebSocket, and a
/// process that says it is, is refused. (Mode `Navigate` is the other that is tainted so: check
/// 8's.)
fn websocket_mode_is_a_websockets(
    message: &'static str,
    builder: &RequestBuilder,
    channels: &FetchChannels,
) -> Result<(), Refused> {
    if matches!(builder.mode, RequestMode::WebSocket { .. }) &&
        !matches!(channels, FetchChannels::WebSocket { .. })
    {
        return Err(Refused::new(
            message,
            format!(
                "it made a request for {} in the WebSocket mode that is not a WebSocket's: the \
                 network does not filter an answer to that mode",
                fetched_address(builder)
            ),
        ));
    }
    Ok(())
}

/// **Check 6, what is not a content process's to send.** The message is the first process's own.
fn first_process_only(message: &'static str) -> Result<(), Refused> {
    Err(Refused::new(
        message,
        "only the first process sends this message".to_owned(),
    ))
}

/// Whether `record`'s process may send `message`. It only looks: the name that a navigation is
/// for, and the answer that a redirect follows, are not used up ([`rule`] does that).
pub fn check(record: &ProcessRecord, message: &CoreResourceMsg) -> Result<(), Refused> {
    check_using(record, message, Use::Look)
}

fn check_using(
    record: &ProcessRecord,
    message: &CoreResourceMsg,
    using: Use,
) -> Result<(), Refused> {
    match message {
        // Requests. The address, the origin and the mode of a request are the content process's
        // to say. A `file:` address is the page's own only when the page is a `file:` page, the
        // origin must be one the process holds, and a navigation must be to one of its pages.
        // The navigation is checked last: it uses up the name that it was given for.
        CoreResourceMsg::Fetch(builder, channels) => {
            request_number_is_new(record, "Fetch", builder.id)?;
            request_rules(record, "Fetch", builder, channels)?;
            a_navigation_has_the_headers_of_its_load(record, "Fetch", builder)?;
            navigation_to_a_named_address(record, "Fetch", builder, using)
        },
        CoreResourceMsg::FetchRedirect(builder, answer, _) => {
            request_number_is_new(record, "FetchRedirect", builder.id)?;
            request_rules(record, "FetchRedirect", builder, &FetchChannels::Prefetch)?;
            a_navigation_has_the_headers_of_its_load(record, "FetchRedirect", builder)?;
            redirect_that_the_network_answered(record, "FetchRedirect", builder, answer, using)
        },

        // Cookies by address.
        CoreResourceMsg::SetCookieForUrl(url, _, source, _) => {
            cookies_with_source(record, "SetCookieForUrl", url, source)
        },
        CoreResourceMsg::SetCookiesForUrl(url, _, source) => {
            cookies_with_source(record, "SetCookiesForUrl", url, source)
        },
        CoreResourceMsg::SetCookieForUrlAsync(id, url, _, source) => {
            cookies_with_source(record, "SetCookieForUrlAsync", url, source)?;
            cookie_listener_of_the_process(record, "SetCookieForUrlAsync", id)
        },
        CoreResourceMsg::GetCookieStringForUrl(url, _, source) => {
            cookies_with_source(record, "GetCookieStringForUrl", url, source)
        },
        CoreResourceMsg::GetCookiesForUrl(url, _, source) => {
            cookies_with_source(record, "GetCookiesForUrl", url, source)
        },
        CoreResourceMsg::GetCookieDataForUrlAsync(id, url, _) => {
            cookies_of(record, "GetCookieDataForUrlAsync", url)?;
            cookie_listener_of_the_process(record, "GetCookieDataForUrlAsync", id)
        },
        CoreResourceMsg::GetAllCookieDataForUrlAsync(id, url, _) => {
            cookies_of(record, "GetAllCookieDataForUrlAsync", url)?;
            cookie_listener_of_the_process(record, "GetAllCookieDataForUrlAsync", id)
        },
        CoreResourceMsg::NewCookieListener(id, _, url) => {
            cookies_of(record, "NewCookieListener", url)?;
            cookie_listener_that_is_free(record, "NewCookieListener", id)
        },
        CoreResourceMsg::RemoveCookieListener(id) => {
            cookie_listener_of_the_process_or_left_behind(record, "RemoveCookieListener", id)
        },

        // The origin that a service worker's manager answers the requests of.
        CoreResourceMsg::NetworkMediator(_, origin) => {
            mediator_for_a_held_origin(record, "NetworkMediator", origin)
        },

        // Not a content process's to send: the embedder's and the first process's own.
        // `DeleteCookie` is here although it names an address: it has no source, and the network
        // deletes the cookie of that name whatever it is, an `HttpOnly` one too, after which a
        // script's own set of the same name takes its place (session fixation). Only WebDriver
        // sends it (follow-up F16).
        CoreResourceMsg::DeleteCookie(..) => first_process_only("DeleteCookie"),
        CoreResourceMsg::ForgetPreloadsOfPage(_) => first_process_only("ForgetPreloadsOfPage"),
        CoreResourceMsg::EndPrivateSession => first_process_only("EndPrivateSession"),
        CoreResourceMsg::RetirePrivateSession => first_process_only("RetirePrivateSession"),
        CoreResourceMsg::EmbedderGetCookiesForUrl(..) => {
            first_process_only("EmbedderGetCookiesForUrl")
        },
        CoreResourceMsg::EmbedderSetCookieForUrl(..) => {
            first_process_only("EmbedderSetCookieForUrl")
        },
        CoreResourceMsg::EmbedderClearCookies(_) => first_process_only("EmbedderClearCookies"),
        CoreResourceMsg::EmbedderClearSessionCookies(_) => {
            first_process_only("EmbedderClearSessionCookies")
        },
        CoreResourceMsg::DeleteCookiesForSites(..) => first_process_only("DeleteCookiesForSites"),
        CoreResourceMsg::DeleteCookies(..) => first_process_only("DeleteCookies"),
        CoreResourceMsg::DeleteSessionCookies(_) => first_process_only("DeleteSessionCookies"),
        CoreResourceMsg::ListCookies(_) => first_process_only("ListCookies"),
        CoreResourceMsg::GetCacheEntries(_) => first_process_only("GetCacheEntries"),
        CoreResourceMsg::ClearCache(_) => first_process_only("ClearCache"),
        CoreResourceMsg::StoreCacheToDisk(_) => first_process_only("StoreCacheToDisk"),
        CoreResourceMsg::CollectMemoryReport(_) => first_process_only("CollectMemoryReport"),
        CoreResourceMsg::Exit(_) => first_process_only("Exit"),
        // What the gate writes itself, so that the file manager knows whose a thing is.
        CoreResourceMsg::FileManagerForProcess(..) => first_process_only("FileManagerForProcess"),
        CoreResourceMsg::ProcessFilesEnded(_) => first_process_only("ProcessFilesEnded"),

        // **Check 76.** A datagram socket is for a page that the process holds: it ends with
        // that page, and the network counts its limits for that page.
        CoreResourceMsg::OpenDatagrams { page, .. } => {
            pipeline_of_the_process(record, "OpenDatagrams", *page)
        },
        // The identifiers that a process made (F1): the requests, the history states and the pages'
        // keep-alive records. The cookie listeners are with the cookies, above.
        CoreResourceMsg::Cancel(ids) => requests_of_the_process(record, "Cancel", ids),
        CoreResourceMsg::SetResponseBackpressure(id, _) => {
            requests_of_the_process(record, "SetResponseBackpressure", std::slice::from_ref(id))
        },
        CoreResourceMsg::GetHistoryState(id, _) => {
            history_state_of_the_process(record, "GetHistoryState", id)
        },
        CoreResourceMsg::SetHistoryState(id, ..) => {
            history_state_that_is_free(record, "SetHistoryState", id)
        },
        CoreResourceMsg::RemoveHistoryStates(ids) => ids
            .iter()
            .try_for_each(|id| history_state_of_the_process(record, "RemoveHistoryStates", id)),
        CoreResourceMsg::TotalSizeOfInFlightKeepAliveRecords(pipeline, _) => {
            pipeline_of_the_process(record, "TotalSizeOfInFlightKeepAliveRecords", *pipeline)
        },

        // The files and blobs of an origin, and the tokens that give access to them (F2). The
        // revoking and refreshing of tokens is for the gates that the process is given for them
        // (`files::interpose`); the network ignores both on this channel.
        CoreResourceMsg::ToFileManager(message) => {
            files::check(record, message)?;
            if using == Use::UseUp {
                files::use_up(record, message);
            }
            Ok(())
        },
        CoreResourceMsg::RevokeTokenForFile(..) | CoreResourceMsg::RefreshTokenForFile(..) => {
            files::check_token_message(record, message)
        },
    }
}

/// Whether the process had the right to send `message`, which was read after its record was
/// closed ([`crate::gate::Late`]): [`check`].
pub(crate) fn late(record: &ProcessRecord, message: &mut CoreResourceMsg) -> bool {
    check(record, message).is_ok()
}

/// The number of a late request that the process had the right to make is noted, so that the
/// `Cancel` that follows it is not counted either. (A request that goes on to [`rule`] is noted
/// there: its number must be new when `rule` looks.)
fn note_late(record: &ProcessRecord, message: &CoreResourceMsg) {
    if let CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..) =
        message
    {
        record.note_request(builder.id);
    }
}

/// Whether `message`, which [`check`] allows, may be passed on now that `record` may be closed.
/// Every request is decided here (issue #1061): after the close only a `keepalive` request that
/// is answered into a callback (a prefetch has one of the few places of
/// [`MOST_PREFETCHES`](crate::MOST_PREFETCHES), and a closed record passes none on), is no
/// navigation and whose body, if it has one, came with it, and only as many as
/// [`ProcessRecord::admit_after_close`] counts.
fn may_be_passed_on(record: &ProcessRecord, message: &CoreResourceMsg) -> bool {
    let builder = match message {
        CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..) => builder,
        // A socket would outlive the process that asked for it.
        CoreResourceMsg::OpenDatagrams { .. } => return !record.is_closed(),
        _ => return true,
    };
    let answered_into_a_callback = matches!(
        message,
        CoreResourceMsg::Fetch(_, FetchChannels::ResponseMsg(_))
    );
    !record.is_closed() ||
        (answered_into_a_callback &&
            builder.keep_alive &&
            builder.mode != RequestMode::Navigate &&
            builder
                .body
                .as_ref()
                .is_none_or(|body| body.kept().is_some()) &&
            record.admit_after_close())
}

/// [`late`] for the gate of `record`'s process, which passes into `network`. A `keepalive`
/// request outlives its page, and the process may have been collected by the time the gate reads
/// it (issue #1061): an honest one is not dropped but passed on by the [`rule`], with nobody to
/// answer. It is paid for from the budget as long as the network holds it, and cancelled after
/// [`KEEPALIVE_AFTER_CLOSE`](crate::record::KEEPALIVE_AFTER_CLOSE) (#532).
pub(crate) fn late_keeping_alive(
    record: Arc<ProcessRecord>,
    network: GenericSender<CoreResourceMsg>,
) -> impl Fn(&ProcessRecord, &mut CoreResourceMsg) -> bool + Send {
    move |_, message| {
        if !late(&record, message) {
            return false;
        }
        let CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(_)) = message else {
            note_late(&record, message);
            return true;
        };
        let Ok(descriptors) = record.answers().hold_descriptors(DESCRIPTORS_OF_A_SENDER) else {
            note_late(&record, message);
            return true;
        };
        // A callback of the first process: the network never waits for the process.
        let Ok(nobody) = GenericCallback::new(move |_| {
            let _held = &descriptors;
        }) else {
            note_late(&record, message);
            return true;
        };
        let id = builder.id;
        let fetch = CoreResourceMsg::Fetch(builder.clone(), FetchChannels::ResponseMsg(nobody));
        if let Some(fetch) = rule(&record, fetch) &&
            network.send(fetch).is_ok()
        {
            record.cancel_late(&network, id);
            record.note_passed(CHANNEL);
        }
        true
    }
}

/// Answer a message that was not passed on, so that what waits for the answer does not wait for
/// ever (see [`refusal`]).
pub fn answer_refusal(message: CoreResourceMsg, reason: &str) {
    if let Some(refusal) = refusal(message, reason) {
        refusal.write();
    }
}

/// What a message that is not passed on is answered: a request gets a network error, a cookie
/// question gets an empty answer. What has no one waiting is `None`, and a reply channel in it
/// closes. Only the sender and the answer are kept, the rest of the message is dropped here.
fn refusal(message: CoreResourceMsg, reason: &str) -> Option<Owed> {
    let failed = |id, callback: GenericCallback<FetchResponseMsg>| {
        let error = NetworkError::ResourceLoadError(format!("refused by the broker: {reason}"));
        Owed::new(
            callback,
            [
                FetchResponseMsg::ProcessResponse(id, Err(error.clone())),
                FetchResponseMsg::ProcessResponseEOF(
                    id,
                    Err(error),
                    ResourceFetchTiming::new(ResourceTimingType::Error),
                ),
            ],
        )
    };
    match message {
        CoreResourceMsg::Fetch(request, FetchChannels::ResponseMsg(callback)) => {
            Some(failed(request.id, callback))
        },
        CoreResourceMsg::FetchRedirect(request, _, callback) => Some(failed(request.id, callback)),
        CoreResourceMsg::Fetch(_, FetchChannels::WebSocket { event_sender, .. }) => {
            Some(Owed::new(event_sender, [WebSocketNetworkEvent::Fail]))
        },
        CoreResourceMsg::GetCookieStringForUrl(_, reply, _) => Some(Owed::new(reply, [None])),
        CoreResourceMsg::GetCookiesForUrl(_, reply, _) => Some(Owed::new(reply, [Vec::new()])),
        CoreResourceMsg::SetCookieForUrl(_, _, _, Some(reply)) => Some(Owed::new(reply, [()])),
        // A history state that is not the process's is no state, as for a page that has none; a
        // page is waiting for each of these three.
        CoreResourceMsg::GetHistoryState(_, reply) => Some(Owed::new(reply, [None])),
        CoreResourceMsg::SetHistoryState(_, _, stored) => Some(Owed::new(stored, [()])),
        CoreResourceMsg::TotalSizeOfInFlightKeepAliveRecords(_, reply) => {
            Some(Owed::new(reply, [0]))
        },
        CoreResourceMsg::ToFileManager(message) => files::refusal(message),
        CoreResourceMsg::OpenDatagrams { events, .. } => Some(Owed::new(
            events,
            [DatagramEvent::Closed(DatagramRefusal::Broker)],
        )),
        _ => None,
    }
}

/// What the first process does with the answers to one request that it passes on.
enum Watching {
    /// A navigation of this pipeline: the address of each answer, and the one that a redirect
    /// leads to, are the network's word, and are put in the record (check 8).
    Navigation(Navigation),
    /// Any other request: an opaque answer reaches the process only as far as ORB lets it (check
    /// 12).
    Opaque(Box<OpaqueResponseBlocking>),
    /// The same for a script, whose address is noted (check 67).
    Script(Box<OpaqueResponseBlocking>),
}

/// A navigation that was passed on, as far as its answers are read.
struct Navigation {
    pipeline: PipelineId,
    /// The address list of the request that was passed on: what answered with a redirect before.
    url_list: Vec<ServoUrl>,
    /// The redirect led to another site, so the process is told nothing more.
    taken_away: bool,
}

impl Navigation {
    /// What to watch for in the answers to `builder`: `None` for a request that names no page.
    fn watch(builder: &RequestBuilder) -> Option<Watching> {
        let url_list = builder.url_list.iter().map(|url| url.url()).collect();
        Some(Watching::Navigation(Navigation {
            pipeline: builder.pipeline_id?,
            url_list,
            taken_away: false,
        }))
    }
}

/// Whether a redirect from `from` to `to` leads to a page that runs in another process.
fn is_to_another_site(from: &ServoUrl, to: &ServoUrl) -> bool {
    matches!(to.scheme(), "http" | "https") &&
        registered_domain_name(from) != registered_domain_name(to)
}

/// **A redirect to another site** (#941). The page of that site runs in another process, which
/// follows the redirect: this process is not told of it, does not come to hold the site and may
/// not follow. If the answer is no such redirect, or no one takes the page over, it goes on to the
/// process, which may not follow it all the same.
fn leaves_for_another_site(
    record: &ProcessRecord,
    navigation: &Navigation,
    response: &FetchResponseMsg,
) -> Told {
    let FetchResponseMsg::ProcessResponse(_, Ok(metadata)) = response else {
        return Told::NoOne;
    };
    let metadata = metadata.metadata();
    let Some(Ok(location)) = &metadata.location_url else {
        return Told::NoOne;
    };
    if !is_to_another_site(&metadata.final_url, location) {
        return Told::NoOne;
    }
    // The network reads the address to go to from the header, not from `location_url`.
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(location.as_str()) {
        headers.insert(LOCATION, value);
    }
    if let Some(all) = &metadata.headers {
        for value in all.0.get_all(REFERRER_POLICY) {
            headers.append(REFERRER_POLICY, value.clone());
        }
    }
    let mut url_list = navigation.url_list.clone();
    url_list.push(metadata.final_url.clone());
    record.redirected_to_another_site(
        navigation.pipeline,
        PendingRedirect {
            response: ResponseInit {
                url: metadata.final_url.clone(),
                location_url: metadata.location_url.clone(),
                headers,
                referrer: metadata.referrer.clone(),
                status_code: metadata.status.try_code().map_or(200, |code| code.as_u16()),
            },
            referrer_policy: metadata.referrer_policy,
            url_list,
        },
    )
}

/// The network's answer to a navigation names an address: the one that answered (`final_url`) and,
/// for a redirect that the process follows itself (`redirect_mode` is `Manual`), the one that it
/// leads to (`location_url`). The process holds the site of each from the moment the answer is on
/// its way, and may follow the redirect to the second. The network is where this is read, not the
/// process: a process that says it was sent somewhere has not been. `false` for a redirect that
/// the constellation cannot be told of because too many of the process wait (#719): nothing is
/// noted, and the process must not be given the answer.
fn note_answer(record: &ProcessRecord, pipeline: PipelineId, response: &FetchResponseMsg) -> bool {
    if let FetchResponseMsg::ProcessResponse(_, Ok(metadata)) = response {
        let metadata = metadata.metadata();
        let location = match &metadata.location_url {
            Some(Ok(location)) if !is_to_another_site(&metadata.final_url, location) => {
                Some(location)
            },
            _ => None,
        };
        // What the redirect does to the method and the body of the load is for the
        // constellation to keep, from the network's status.
        if location.is_some() &&
            let Some(status) = metadata.status.try_code() &&
            !record.redirected_within_the_site(pipeline, status.as_u16())
        {
            return false;
        }
        record.hold_answer(pipeline, &metadata.final_url, location);
        if location.is_none() {
            record.page_answered(pipeline, &metadata.final_url);
        }
        // What the page may be said to be at, if it is redirected (`SetFinalUrl`, F10): only an
        // address that the network named in an answer to this page's own navigation, which the
        // process could make only for a page that the constellation named, once.
        record.hold_answer_for_pipeline(pipeline, &metadata.final_url);
        if let Some(location) = location {
            record.hold_answer_for_pipeline(pipeline, location);
        }
    }
    true
}

/// The answer to a watched request, as far as its process has been given it. If the network's
/// channel closes before the end of the answer was seen, the callback that holds this is dropped,
/// and the request is ended in a network error: nothing else would end it, as the process does
/// not see the channel close (issue #1656).
struct Unended {
    id: RequestId,
    target: GenericCallback<FetchResponseMsg>,
    /// Whether the request was passed on: a callback that could not be made is dropped too, and
    /// its request is answered by the refusal.
    passed_on: Arc<AtomicBool>,
    responded: bool,
    /// The end has been seen, or none is owed (a navigation that was taken away).
    ended: bool,
}

impl Unended {
    fn send(&mut self, message: FetchResponseMsg) {
        self.responded |= matches!(message, FetchResponseMsg::ProcessResponse(..));
        self.ended |= matches!(message, FetchResponseMsg::ProcessResponseEOF(..));
        let _ = self.target.send(message);
    }

    /// No end follows. A gate that reads `target` waits for one if the request asked to be told
    /// that it was passed on, and is told that none is owed by a second
    /// [`FetchResponseMsg::Accepted`], which it does not pass on.
    fn let_go(&mut self, accepted: bool) {
        self.ended = true;
        if accepted {
            let _ = self.target.send(FetchResponseMsg::Accepted(self.id));
        }
    }
}

impl Drop for Unended {
    fn drop(&mut self) {
        if self.ended || !self.passed_on.load(Ordering::Relaxed) {
            return;
        }
        let (response, end) = broken_off(self.id);
        if !self.responded {
            self.send(response);
        }
        self.send(end);
    }
}

/// Put a callback of the first process between the network and `target`.
fn watching(
    record: &Arc<ProcessRecord>,
    target: GenericCallback<FetchResponseMsg>,
    mut watching: Watching,
    live: LiveRequest,
    id: RequestId,
    accepted: bool,
) -> Result<GenericCallback<FetchResponseMsg>, SendError> {
    let record = Arc::clone(record);
    // The callback is a channel of the first process: two descriptors more for this request, as
    // long as the network holds it.
    let descriptors = record
        .answers()
        .hold_descriptors(DESCRIPTORS_OF_A_CHANNEL)
        .map_err(SendError::SerializationError)?;
    let passed_on = Arc::new(AtomicBool::new(false));
    let mut answer = Unended {
        id,
        target,
        passed_on: Arc::clone(&passed_on),
        responded: false,
        ended: false,
    };
    let callback = GenericCallback::new(move |received: Result<FetchResponseMsg, SendError>| {
        let _held = (&descriptors, &live);
        let Ok(response) = received else {
            return;
        };
        // What a filter makes of the end is not looked at: the network has ended the answer.
        let last = matches!(response, FetchResponseMsg::ProcessResponseEOF(..));
        match &mut watching {
            Watching::Navigation(navigation) => {
                if navigation.taken_away {
                    return;
                }
                let told = if note_answer(&record, navigation.pipeline, &response) {
                    leaves_for_another_site(&record, navigation, &response)
                } else {
                    Told::TooMany
                };
                match told {
                    Told::NoOne => answer.send(response),
                    Told::Taken => {
                        navigation.taken_away = true;
                        answer.let_go(accepted);
                    },
                    // This thread is shared by all processes and cannot wait.
                    Told::TooMany => {
                        navigation.taken_away = true;
                        record.refuse_asked(
                            CHANNEL,
                            "(redirect)",
                            "too many of its redirects wait for the constellation".to_owned(),
                        );
                        let (response, end) = broken_off(answer.id);
                        answer.send(response);
                        answer.send(end);
                    },
                }
            },
            Watching::Opaque(blocking) => {
                for out in blocking.feed(response) {
                    answer.send(out);
                }
            },
            Watching::Script(blocking) => {
                // Before the process has the script, which may import at once.
                if let FetchResponseMsg::ProcessResponse(_, Ok(metadata)) = &response {
                    record.script_answered(&metadata.metadata().final_url);
                }
                for out in blocking.feed(response) {
                    answer.send(out);
                }
            },
        }
        answer.ended |= last;
    })?;
    passed_on.store(true, Ordering::Relaxed);
    Ok(callback)
}

/// Where the network answers a prefetch: a callback of the first process that drops what it is
/// given, and holds the prefetch's place and descriptors as long as the network holds it. `None`
/// drops the prefetch, which is only a hint, so this is not recorded as a refusal.
fn prefetching(
    record: &ProcessRecord,
    live: LiveRequest,
) -> Option<GenericCallback<FetchResponseMsg>> {
    let slot = record.answers().prefetch_slot()?;
    let descriptors = record
        .answers()
        .hold_descriptors(DESCRIPTORS_OF_A_SENDER)
        .ok()?;
    GenericCallback::new(move |_| {
        let _held = (&slot, &descriptors, &live);
    })
    .ok()
}

/// Put a callback of the first process between the network and a WebSocket's events, to count
/// the WebSocket for as long as the network holds it.
fn websocket(
    record: &ProcessRecord,
    target: ProfileCallback<WebSocketNetworkEvent>,
    live: LiveRequest,
) -> Result<ProfileCallback<WebSocketNetworkEvent>, String> {
    let slot = record
        .answers()
        .websocket_slot()
        .ok_or_else(|| format!("it has {MOST_WEBSOCKETS} WebSockets open already"))?;
    // The callback's channel, and the receiver of what the page sends.
    let descriptors = record
        .answers()
        .hold_descriptors(DESCRIPTORS_OF_A_CHANNEL + 1)?;
    ProfileCallback::new(move |event: Result<WebSocketNetworkEvent, SendError>| {
        let _held = (&slot, &descriptors, &live);
        if let Ok(event) = event {
            let _ = target.send(event);
        }
    })
    .map_err(|error| format!("its events could not be passed on ({error:?})"))
}

/// As [`websocket`], for the events of a datagram socket.
fn datagrams(
    record: &ProcessRecord,
    target: GenericCallback<DatagramEvent>,
) -> Result<GenericCallback<DatagramEvent>, String> {
    let slot = record
        .answers()
        .datagram_slot()
        .ok_or_else(|| format!("it has {MOST_DATAGRAM_SOCKETS} datagram sockets open already"))?;
    // The callback's channel, the receiver of what the page sends, and the socket.
    let descriptors = record
        .answers()
        .hold_descriptors(DESCRIPTORS_OF_A_CHANNEL + 2)?;
    let answers = Arc::downgrade(record.answers());
    GenericCallback::new(move |event: Result<DatagramEvent, SendError>| {
        let _held = (&slot, &descriptors);
        let Ok(event) = event else {
            return;
        };
        // A datagram may be lost. It is, where a quarter of what may wait for the process
        // waits already, so that the process's other answers go on. The socket's beginning and
        // end are not.
        let may_be_lost = matches!(
            event,
            DatagramEvent::Received(..) | DatagramEvent::NotSent(..)
        );
        if may_be_lost &&
            (answers.upgrade()).is_some_and(|answers| {
                answers.unsent_bytes() >= answers.bounds().unsent_bytes / 4
            })
        {
            return;
        }
        let _ = target.send(event);
    })
    .map_err(|error| format!("its events could not be passed on ({error:?})"))
}

/// Whether the request's client names an answer that the network kept (a preload).
fn names_a_kept_answer(builder: &RequestBuilder) -> bool {
    builder
        .client
        .as_ref()
        .is_some_and(|client| !client.preloaded_resources.is_empty())
}

/// Refuse a request whose answer cannot be watched, and answer it.
fn unwatched(
    record: &ProcessRecord,
    name: &'static str,
    message: CoreResourceMsg,
    error: impl std::fmt::Debug,
) -> Option<CoreResourceMsg> {
    let reason = format!("its answer could not be checked ({error:?})");
    record.refuse_asked(CHANNEL, name, reason.clone());
    answer_refusal(message, &reason);
    None
}

/// Whom to tell that the request was passed on, if its sender asked for that.
fn to_accept(message: &CoreResourceMsg) -> Option<(RequestId, GenericCallback<FetchResponseMsg>)> {
    match message {
        CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback)) |
        CoreResourceMsg::FetchRedirect(builder, _, callback)
            if builder.wants_acceptance =>
        {
            Some((builder.id, callback.clone()))
        },
        _ => None,
    }
}

/// A request that is passed on is watched where its answer is read: a navigation, for the
/// address that it was answered with (check 8), and every other request, for what it may be
/// answered with (check 12).
///
/// **Check 12, which answers are filtered: all but a navigation's.** The mode of a request does
/// not say whether its answer is opaque. The network answers a `no-cors` request so, but also a
/// request of another mode, with what it kept of a `no-cors` one (a preload), and a service worker
/// could. The filter reads the network's word for whether the answer is opaque, and passes on
/// whole one that is not, so no list of the ways that lead to an opaque answer is needed here.
///
/// The other ways to send a request: a navigation (`Fetch` in mode `Navigate`, `FetchRedirect`)
/// may name no kept answer ([`a_navigation_names_no_kept_answer`]), and on the channels
/// `WebSocket` and `Prefetch` the network sends the process no body.
///
/// A request whose answer cannot be watched is **not** passed on, and is answered with a network
/// error: the answer would reach the process whole, or, for a navigation, the process would not
/// hold the site that a redirect led to and its page would load by halves.
fn watch(record: &Arc<ProcessRecord>, message: CoreResourceMsg) -> Option<CoreResourceMsg> {
    match message {
        CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback))
            if builder.mode == RequestMode::Navigate =>
        {
            // (A navigation that was passed on is for a pipeline: `navigation_to_a_named_address`
            // refuses one that names none.)
            let Some(watch) = Navigation::watch(&builder) else {
                return Some(CoreResourceMsg::Fetch(
                    builder,
                    FetchChannels::ResponseMsg(callback),
                ));
            };
            match watching(
                record,
                callback.clone(),
                watch,
                record.live_request(builder.id, builder.keep_alive),
                builder.id,
                builder.wants_acceptance,
            ) {
                Ok(callback) => Some(CoreResourceMsg::Fetch(
                    builder,
                    FetchChannels::ResponseMsg(callback),
                )),
                Err(error) => unwatched(
                    record,
                    "Fetch",
                    CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback)),
                    error,
                ),
            }
        },
        CoreResourceMsg::FetchRedirect(builder, answer, callback) => {
            let Some(watch) = Navigation::watch(&builder) else {
                return Some(CoreResourceMsg::FetchRedirect(builder, answer, callback));
            };
            match watching(
                record,
                callback.clone(),
                watch,
                record.live_request(builder.id, builder.keep_alive),
                builder.id,
                builder.wants_acceptance,
            ) {
                Ok(callback) => Some(CoreResourceMsg::FetchRedirect(builder, answer, callback)),
                Err(error) => unwatched(
                    record,
                    "FetchRedirect",
                    CoreResourceMsg::FetchRedirect(builder, answer, callback),
                    error,
                ),
            }
        },
        CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback)) => {
            let blocking = Box::new(OpaqueResponseBlocking::new(&builder.method, &record.media));
            let answers = if matches!(
                builder.destination,
                Destination::Script |
                    Destination::Worker |
                    Destination::SharedWorker |
                    Destination::ServiceWorker
            ) {
                Watching::Script(blocking)
            } else {
                Watching::Opaque(blocking)
            };
            match watching(
                record,
                callback.clone(),
                answers,
                record.live_request(builder.id, builder.keep_alive),
                builder.id,
                builder.wants_acceptance,
            ) {
                Ok(callback) => Some(CoreResourceMsg::Fetch(
                    builder,
                    FetchChannels::ResponseMsg(callback),
                )),
                Err(error) => unwatched(
                    record,
                    "Fetch",
                    CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback)),
                    error,
                ),
            }
        },
        // A prefetch carries no sender, so nothing has counted it. The network is given one of
        // the first process's, which throws the answer away and holds what the request costs.
        CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch) => {
            let live = record.live_request(builder.id, builder.keep_alive);
            let callback = prefetching(record, live)?;
            Some(CoreResourceMsg::Fetch(
                builder.purpose(RequestPurpose::ReadingAhead),
                FetchChannels::ResponseMsg(callback),
            ))
        },
        CoreResourceMsg::Fetch(
            builder,
            FetchChannels::WebSocket {
                event_sender,
                action_receiver,
            },
        ) => match websocket(
            record,
            event_sender.clone(),
            record.live_request(builder.id, builder.keep_alive),
        ) {
            Ok(event_sender) => Some(CoreResourceMsg::Fetch(
                builder,
                FetchChannels::WebSocket {
                    event_sender,
                    action_receiver,
                },
            )),
            Err(reason) => {
                record.refuse_asked(CHANNEL, "Fetch", reason.clone());
                answer_refusal(
                    CoreResourceMsg::Fetch(
                        builder,
                        FetchChannels::WebSocket {
                            event_sender,
                            action_receiver,
                        },
                    ),
                    &reason,
                );
                None
            },
        },
        CoreResourceMsg::OpenDatagrams {
            page,
            ipv6,
            events,
            actions,
            unreadable_report: _,
        } => match datagrams(record, events.clone()) {
            Ok(events) => Some(CoreResourceMsg::OpenDatagrams {
                page,
                ipv6,
                events,
                actions,
                // What the page says is read on the router, in the group of its process.
                unreadable_report: record.unreadable_report(),
            }),
            Err(reason) => {
                record.refuse_asked(CHANNEL, "OpenDatagrams", reason);
                let _ = events.send(DatagramEvent::Closed(DatagramRefusal::TooManySockets));
                None
            },
        },
        other => Some(other),
    }
}

/// What the process holds from now on, because `message` is passed on: the request that it made,
/// the cookie listener that it registered or removed, the history state that it set or removed.
fn note_passed(record: &ProcessRecord, message: &CoreResourceMsg) {
    match message {
        CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..) => {
            record.note_request(builder.id);
            if builder.keep_alive {
                record.note_keepalive(builder.id);
            }
        },
        CoreResourceMsg::NewCookieListener(id, ..) => {
            record.claim_cookie_listener(*id);
        },
        CoreResourceMsg::RemoveCookieListener(id) => record.release_cookie_listener(id),
        CoreResourceMsg::SetHistoryState(id, ..) => {
            record.claim_history_state(*id);
        },
        CoreResourceMsg::RemoveHistoryStates(ids) => {
            ids.iter().for_each(|id| record.release_history_state(id))
        },
        _ => {},
    }
}

/// Put the first process between the process and the answer that the file manager gives to a
/// request for a token (check 24).
fn interpose_replies(
    record: &Arc<ProcessRecord>,
    message: CoreResourceMsg,
) -> Option<CoreResourceMsg> {
    match message {
        CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(blob, reply)) => {
            match files::interpose(record, blob, reply) {
                Ok(reply) => Some(CoreResourceMsg::ToFileManager(
                    FileManagerThreadMsg::GetTokenForFile(blob, reply),
                )),
                // The reply is dropped: what waits for the token sees the channel close.
                Err(refused) => {
                    record.turn_away(CHANNEL, &refused);
                    None
                },
            }
        },
        message @ (CoreResourceMsg::RevokeTokenForFile(..) |
        CoreResourceMsg::RefreshTokenForFile(..)) => {
            match files::pass_token_message(record, message) {
                Ok(message) => Some(message),
                Err(refused) => {
                    record.turn_away(CHANNEL, &refused);
                    None
                },
            }
        },
        message => Some(message),
    }
}

/// The body of a request that the page streams: the network asks the process for each chunk of it
/// through a sender that the process wrote into the request (`RequestBody`'s
/// `IpcSender<BodyChunkRequest>`). That is a plain `IpcSender`, which the scope that the gate reads
/// in does not replace (it replaces the generic senders), so it is replaced here: the fetch
/// thread that asks never waits for a process that does not read (F31).
fn replace_body_stream(
    record: &Arc<ProcessRecord>,
    message: &CoreResourceMsg,
) -> Result<(), String> {
    let (CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..)) =
        message
    else {
        return Ok(());
    };
    let Some(body) = &builder.body else {
        return Ok(());
    };
    let stream = body.clone_stream();
    let mut stream = stream.lock();
    let Some(sender) = stream.take() else {
        return Ok(());
    };
    let scope = record.answers().scope_of(CHANNEL);
    match proxy_ipc_stream(&scope, sender, BODY_STREAM) {
        Ok(proxied) => *stream = Some(proxied),
        // A `keepalive` body that came with the request is sent from there, so a process that
        // has ended since it sent the request loses nothing (issue #1061). The stream stays
        // closed.
        Err(_) if builder.keep_alive && body.kept().is_some() => {},
        Err(reason) => return Err(reason),
    }
    Ok(())
}

/// How a request's body stream is counted and followed (see [`StreamOf`]). One
/// `BodyChunkRequest` holds in memory, besides its descriptor, at most 64 bytes (`Connect` and
/// `Extract` hold one descriptor, `Chunk` nothing). The stream is not measured by serializing the
/// request: `Extract` carries a plain `IpcReceiver`, whose descriptor serializing takes out, so a
/// redirected POST would lose its body in a process that is split off.
const BODY_STREAM: StreamOf<BodyChunkRequest> = StreamOf {
    bytes: 64,
    // `Connect` holds the sender that the chunks are answered into, and a redirected request
    // gets the receiver of its new stream.
    descriptors: |request| match request {
        BodyChunkRequest::Connect(_) | BodyChunkRequest::Extract(_) => 1,
        BodyChunkRequest::Chunk => 0,
    },
    follow: follow_body_stream,
};

/// A redirected request (307, 308) gets its body again: the network makes a new stream
/// (`RequestBody::extract_source`) and sends the process the receiver of it, `Extract`, through
/// the old one, then asks for the chunks through the new one. The first process keeps the
/// receiver, **reads it at once** (the network's thread that asks, and the router that passes the
/// body's chunks on, never wait for the process), and gives the process the receiver of a channel
/// of its own, which it writes into through the process's queue: the same as the first stream,
/// on every redirect. A process that has too many senders answered into gets no new stream, and
/// the stream that it has is closed, so the request fails; it is never left as the network wrote
/// it.
fn follow_body_stream(
    scope: &LaterScope,
    request: BodyChunkRequest,
) -> Result<BodyChunkRequest, String> {
    let BodyChunkRequest::Extract(from_network) = request else {
        return Ok(request);
    };
    let scope = scope().ok_or_else(|| "the process has ended".to_owned())?;
    let (to_process, for_process) = ipc_channel::ipc::channel::<BodyChunkRequest>()
        .map_err(|error| format!("the first process could not make a channel: {error}"))?;
    forward_ipc_stream(&scope, from_network, to_process, BODY_STREAM)?;
    Ok(BodyChunkRequest::Extract(for_process))
}

/// The answer that a request is owed when a sender in it turned it away (the process has as many
/// senders that the first process answers into as it may): the refusal of [`answer_refusal`], a
/// network error for a fetch.
pub fn turned_away(message: CoreResourceMsg, why: &str) -> Option<Owed> {
    let reason = format!("the first process answers for as many requests as it may: {why}");
    refusal(message, &reason)
}

/// The gate to the network of the process that `record` stands for: `rule` (the engine's is
/// [`rule`]; a test can put something around it) and what is owed for a message that was turned
/// away, in front of `target`.
///
/// The record can be closed between `rule` and the send, and the `Cancel` of the close then
/// arrives before the request that it names. So a request that has been sent on is cancelled
/// once more if the record is closed by then; a `keepalive` one has its moment first
/// ([`ProcessRecord::cancel_late`]).
pub fn gate<R>(
    record: &Arc<ProcessRecord>,
    target: GenericSender<CoreResourceMsg>,
    rule: R,
) -> GenericSender<CoreResourceMsg>
where
    R: Fn(&Arc<ProcessRecord>, CoreResourceMsg) -> Option<CoreResourceMsg> + Send + 'static,
{
    let (record_after, network) = (Arc::clone(record), target.clone());
    let late = late_keeping_alive(Arc::clone(record), target.clone());
    // Whether anything was passed on that the file manager counts as the process's.
    let has_files = Arc::new(AtomicBool::new(false));
    let had_files = Arc::clone(&has_files);
    // The request that the gate's thread is sending on.
    let sending = Arc::new(Mutex::new(None));
    let sent = Arc::clone(&sending);
    gate_answering_notify(
        record,
        CHANNEL,
        target,
        move |record: &Arc<ProcessRecord>, message| {
            let message = rule(record, message);
            *sending.lock().unwrap_or_else(PoisonError::into_inner) = match &message {
                Some(
                    CoreResourceMsg::Fetch(builder, _) |
                    CoreResourceMsg::FetchRedirect(builder, ..),
                ) => Some((builder.id, builder.keep_alive)),
                _ => None,
            };
            message.map(|message| match message {
                CoreResourceMsg::ToFileManager(message) if is_counted(&message) => {
                    has_files.store(true, Ordering::Relaxed);
                    CoreResourceMsg::FileManagerForProcess(record.number(), message)
                },
                message => message,
            })
        },
        turned_away,
        late,
        // Every copy of the sender is gone: the process has ended, and all that it sent has been
        // passed on before this.
        move |record: &Arc<ProcessRecord>, network: &GenericSender<CoreResourceMsg>| {
            if had_files.load(Ordering::Relaxed) {
                let _ = network.send(CoreResourceMsg::ProcessFilesEnded(record.number()));
            }
        },
        move || {
            let id = sent.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some((id, keep_alive)) = id &&
                record_after.is_closed()
            {
                if keep_alive {
                    record_after.cancel_late(&network, id);
                } else {
                    // A network that is gone has no request left.
                    let _ = network.send(CoreResourceMsg::Cancel(vec![id]));
                }
            }
        },
    )
}

/// The network reads the body of a request and the actions of a WebSocket from the process itself,
/// past the gates: say in the request whom it tells of a message that it cannot read (issue #835).
/// Every request is written over, so that a process cannot have its messages counted against
/// another. The one exception is a navigation with a body that the constellation put into the
/// process: the first process kept that body and writes it over the request's, so that the
/// network reads the stream of whoever submitted the form, and it is that process that is told
/// of. A request that asks for its answer to be kept for the Cache API names the asking process:
/// no navigation of the engine does, and the handles that its answer carries are in the group of
/// the router of the process that is named here (issue #1450). The gate takes that mark off every
/// request before this (`keep_nothing_for_the_cache_api`): the two conditions on it are for the
/// day the gate of section 6.0a of `docs/design/process-broker.md` lets the mark through.
fn report_unreadable(record: &Arc<ProcessRecord>, message: &mut CoreResourceMsg) {
    if let CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..) =
        message
    {
        let carried = match builder.pipeline_id {
            Some(pipeline)
                if builder.mode == RequestMode::Navigate && !builder.retain_response_for_cache =>
            {
                record.navigation_body(pipeline)
            },
            _ => None,
        };
        // The page of a navigation can be released before this gate reads the request, and what
        // was kept or noted for it goes with it. The stream that came with the request is then
        // not asked: its chunks would be read as the asking process's. The request fails at the
        // network.
        if carried.is_none() &&
            builder.mode == RequestMode::Navigate &&
            !builder.retain_response_for_cache &&
            let Some(body) = &builder.body
        {
            body.close_stream();
        }
        // A form that is sent again has no stream from elsewhere: the asking process writes
        // the body.
        builder.unreadable_report = match carried.flatten() {
            Some(carried) => {
                let report = carried.unreadable_report();
                // A redirect that dropped the body has none to write over.
                if let Some(body) = &mut builder.body {
                    *body = carried;
                }
                report
            },
            None => record.unreadable_report(),
        };
    }
}

/// Whether the file manager counts what `message` makes, or gives up, as the process's.
fn is_counted(message: &FileManagerThreadMsg) -> bool {
    match message {
        FileManagerThreadMsg::SelectFiles(..) |
        FileManagerThreadMsg::PromoteMemory(..) |
        FileManagerThreadMsg::AddSlicedURLEntry(..) |
        FileManagerThreadMsg::DecRef(..) |
        FileManagerThreadMsg::ActivateBlobURL(..) |
        FileManagerThreadMsg::RevokeBlobURL(..) => true,
        FileManagerThreadMsg::ReadFile(..) |
        FileManagerThreadMsg::SetBlobURLPolicy(..) |
        FileManagerThreadMsg::GetTokenForFile(..) |
        FileManagerThreadMsg::RevokeTokenForFile(..) |
        FileManagerThreadMsg::PartitionsOfBlob(..) => false,
    }
}

/// **Check 12, an answer that is kept for the Cache API.** With this mark on a request the network
/// puts a handle into the answer with which the process asks for the body itself, past the filter
/// of this gate, and the network does not look at the preference. The mark is taken off whatever
/// `dom_serviceworker_enabled` says, until the gate for such a handle exists: switching service
/// workers on must not switch the filter off. Section 6.0a of `docs/design/process-broker.md` says
/// what that gate has to do.
fn keep_nothing_for_the_cache_api(message: &mut CoreResourceMsg) {
    if let CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..) =
        message
    {
        builder.retain_response_for_cache = false;
    }
}

/// **Check 67, the referrer of a request** (issue #1601, F49). The network sends the referrer to
/// the server and the content blocker takes it for the page that asks, so it is one that the
/// asking page may give:
///
/// - an address of the process's own ([`ProcessRecord::may_give_as_referrer`]);
/// - for a navigation, one of the origin of a load that the constellation sent this process: the
///   page that made the load may run in another process;
/// - for the import of a module, one of the origin of a script that the network answered this
///   process with: it may be a script of another site.
///
/// Any other is **written over** with "no referrer", and nothing is refused: a page with a
/// `<base>` of another site imports with that base as its referrer, and is not a broken page.
fn only_a_referrer_of_its_own(record: &ProcessRecord, message: &mut CoreResourceMsg) {
    let (CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..)) =
        message
    else {
        return;
    };
    let Some(referrer) = builder.referrer.to_url() else {
        return;
    };
    let may = record.may_give_as_referrer(referrer) ||
        match builder.mode {
            RequestMode::Navigate => record.was_sent_referrer(referrer),
            RequestMode::CorsMode => {
                builder.method == Method::GET &&
                    matches!(
                        builder.destination,
                        Destination::Script |
                            Destination::Worker |
                            Destination::SharedWorker |
                            Destination::ServiceWorker |
                            Destination::Json |
                            Destination::Style |
                            Destination::Text
                    ) &&
                    record.was_answered_script_of(referrer)
            },
            _ => false,
        };
    if !may {
        builder.referrer = Referrer::NoReferrer;
    }
}

/// Check `message` and pass it on, or refuse it, record the refusal and answer it.
pub fn rule(record: &Arc<ProcessRecord>, mut message: CoreResourceMsg) -> Option<CoreResourceMsg> {
    keep_nothing_for_the_cache_api(&mut message);
    match check_using(record, &message, Use::UseUp) {
        Ok(())
            if matches!(&message, CoreResourceMsg::ToFileManager(message)
                if files::too_late(record, message)) =>
        {
            answer_refusal(message, "the page has been left");
            None
        },
        // A process whose record is closed has had its requests cancelled, so only what
        // `may_be_passed_on` allows goes on (a prefetch has no sender, so nothing else turns it
        // away). Dropped and not counted, as a late message is: nobody is left to answer. The
        // number of the request is noted, so that the `Cancel` that follows it is not counted
        // either.
        Ok(()) if !may_be_passed_on(record, &message) => {
            note_passed(record, &message);
            None
        },
        Ok(()) => {
            number_kept_answers(record, &mut message);
            report_unreadable(record, &mut message);
            note_passed(record, &message);
            for_a_tab_of_the_process(record, &mut message);
            say_what_the_first_process_knows(record, &mut message);
            only_a_referrer_of_its_own(record, &mut message);
            count_for_a_page_that_is_known(record, &mut message);
            if let Err(reason) = replace_body_stream(record, &message) {
                let reason =
                    format!("the body of the request could not be answered into: {reason}");
                record.refuse_asked(CHANNEL, "Fetch", reason.clone());
                answer_refusal(message, &reason);
                return None;
            }
            // `None`: a gate or channel that could not be made, refused and recorded.
            let message = interpose_replies(record, message)?;
            // The content process holds back requests over its bound, and stops counting one
            // that nothing is heard of. So it is told, before the network has the request, that
            // this one was read and passed on.
            let accept = to_accept(&message);
            let message = watch(record, message)?;
            if let Some((id, callback)) = accept {
                let _ = callback.send(FetchResponseMsg::Accepted(id));
            }
            Some(message)
        },
        Err(refused) => {
            record.turn_away(CHANNEL, &refused);
            answer_refusal(message, &refused.reason);
            None
        },
    }
}
