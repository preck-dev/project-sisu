// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which documents share what the engine keeps of the scripts that it has read (issue #2381).
//!
//! A document can find out by time whether the engine has read a text before. So two documents share only if they
//! are of the same site **and** under a top-level document of the same site: a frame must not learn what the same
//! frame loaded under another site. A site here has a scheme. All of it stays in one script thread, so private
//! pages and other processes are apart anyway.
//!
//! Workers and worklets get no number. The engine then shares what they read with nobody.

use std::cell::{Cell, RefCell};
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use js::context::JSContext;
use js::jsapi::GCReason;
use js::rust::wrappers2::JS_GC;
use net_traits::pub_domains::Site;
use rustc_hash::FxHashMap;
use servo_config::pref;
use servo_url::ImmutableOrigin;

use crate::dom::document::Document;
use crate::realms::enter_auto_realm;

thread_local! {
    /// The numbers of the pairs of a top-level site and a document's own site.
    static PAIRS: RefCell<FxHashMap<(Site, Site), NonZeroU64>> = RefCell::default();

    /// The room that this thread has beside what all threads of the process share.
    static ROOM: Cell<Room> = const { Cell::new(Room { given: 0, taken: 0, last_use: None }) };
}

/// The page in front is one of this thread's, so it may keep more (issue #2478).
#[derive(Clone, Copy)]
struct Room {
    /// What the constellation gives, in bytes.
    given: usize,
    /// What the engine has of it now: all, or nothing after a time without use.
    taken: usize,
    /// The engine's count of uses, and when it was first seen.
    last_use: Option<(u64, Instant)>,
}

/// A number that nothing else in this process has.
fn new_number() -> NonZeroU64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    NonZeroU64::MIN.saturating_add(LAST.fetch_add(1, Ordering::Relaxed))
}

/// The site of an origin. An opaque origin is like no other, so it has none.
fn site(origin: &ImmutableOrigin) -> Option<Site> {
    match Site::from_origin(origin) {
        Site::Opaque(_) => None,
        site => Some(site),
    }
}

/// The top-level site and the own site of `document`, or `None` if one of them is opaque or not known.
///
/// Both are those that the document was made with. The tab may show another page by now, so it is not asked, and an
/// address is not either: that of `about:srcdoc` or of a sandboxed document does not say whose it is.
fn pair(document: &Document) -> Option<(Site, Site)> {
    let own = site(document.origin().immutable())?;
    let ancestors = document.internal_ancestor_origin_objects_list();
    let top_level = match ancestors.as_ref()?.last() {
        Some(origin) => site(origin)?,
        None if document.window().is_top_level() => own.clone(),
        // A frame whose container could not be asked.
        None => return None,
    };
    Some((top_level, own))
}

/// Says with which other documents `document` shares. Call it when the document knows its ancestors, and before it
/// runs a script.
pub(crate) fn share_with_documents_of_the_same_sites(cx: &mut JSContext, document: &Document) {
    let number = match pair(document) {
        Some(pair) => PAIRS.with_borrow_mut(|pairs| *pairs.entry(pair).or_insert_with(new_number)),
        None => new_number(),
    };
    if document.window().is_top_level() {
        have_room_again(cx);
    }
    let mut realm = enter_auto_realm(cx, document);
    js::kept_scripts::share_with(&mut realm, number);
}

/// The constellation says how much room this thread has, and says it again from time to time while there is some.
/// Without use since `js_kept_scripts_idle_seconds` the engine gets nothing of it.
pub(crate) fn set_room(cx: &mut JSContext, given: u64) {
    let given = usize::try_from(given).unwrap_or(usize::MAX);
    let mut room = ROOM.get();
    let uses = js::kept_scripts::uses(cx);
    let now = Instant::now();
    let since = match room.last_use {
        Some((last, since)) if last == uses && room.given > 0 => since,
        _ => now,
    };
    room.given = given;
    room.last_use = Some((uses, since));
    ROOM.set(room);
    let idle = Duration::from_secs(pref!(js_kept_scripts_idle_seconds));
    let is_idle = now.duration_since(since) >= idle;
    take(cx, if is_idle { 0 } else { given });
}

/// A new page is a use, also after a long time without one.
fn have_room_again(cx: &mut JSContext) {
    let mut room = ROOM.get();
    if room.given > 0 {
        room.last_use = Some((js::kept_scripts::uses(cx), Instant::now()));
        ROOM.set(room);
        take(cx, room.given);
    }
}

fn take(cx: &mut JSContext, bytes: usize) {
    let mut room = ROOM.get();
    if room.taken == bytes {
        return;
    }
    room.taken = bytes;
    ROOM.set(room);
    let before = js::kept_scripts::bytes();
    js::kept_scripts::set_more(cx, bytes);
    if js::kept_scripts::bytes() < before {
        // What was kept is only gone once it is collected.
        #[expect(unsafe_code)]
        unsafe {
            JS_GC(cx, GCReason::API);
        }
    }
}

/// Keeps what `document` compiled for the next page of its site, while there is room. Call it when a top-level
/// document leaves for good, and its thread has other documents: else the thread goes, and all that is kept with it.
///
/// Nothing is kept if no later document can have its number: that of an opaque origin is its own, and one from before
/// [`forget`] is not given again.
pub(crate) fn keep_code_of(cx: &mut JSContext, document: &Document) {
    let mut realm = enter_auto_realm(cx, document);
    let Some(number) = js::kept_scripts::number(&mut realm) else {
        return;
    };
    if PAIRS.with_borrow(|pairs| pairs.values().any(|given| *given == number)) {
        js::kept_scripts::keep_code(&mut realm);
    }
}

/// Drops all that is kept, for "Clear browsing data", with the sites that were seen.
pub(crate) fn forget(cx: &mut JSContext) {
    PAIRS.with_borrow_mut(|pairs| pairs.clear());
    js::kept_scripts::forget(cx);
}
