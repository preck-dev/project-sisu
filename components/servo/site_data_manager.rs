/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::{Cell, RefCell};

use bitflags::bitflags;
use cookie::Cookie;
use log::warn;
use net_traits::pub_domains::registered_domain_name;
use net_traits::{CookieOperationId, ResourceThreads, SiteDescriptor};
use rustc_hash::FxHashMap;
use servo_constellation::PrivateSessionThreads;
use servo_url::ServoUrl;
use storage_traits::StorageThreads;
use storage_traits::webstorage_thread::{OriginDescriptor, WebStorageType};
use url::Url;

use crate::CookieSource;

/// Whose data a call of [`SiteDataManager`] or [`crate::NetworkManager`] is about: the two are
/// kept apart (`docs/design/ux/windows.md`, PV2).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageKind {
    /// Ordinary pages.
    Ordinary,
    /// Private pages, of the private session now.
    Private,
    /// Both, as "clear browsing data" does (PV6).
    Both,
}

impl PageKind {
    /// The things of this kind, out of those for ordinary and for private pages.
    pub(crate) fn of<T>(self, ordinary: T, private: T) -> impl Iterator<Item = T> {
        let (ordinary, private) = match self {
            PageKind::Ordinary => (Some(ordinary), None),
            PageKind::Private => (None, Some(private)),
            PageKind::Both => (Some(ordinary), Some(private)),
        };
        ordinary.into_iter().chain(private)
    }
}

bitflags! {
    /// Identifies categories of site data associated with a site.
    ///
    /// This type is used by `SiteDataManager` to query, describe, and manage
    /// different kinds of data stored by the user agent for a given site.
    ///
    /// Additional storage categories may be added in the future.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct StorageType: u8 {
        /// Corresponds to the HTTP cookies:
        /// <https://developer.mozilla.org/en-US/docs/Web/HTTP/Guides/Cookies>
        const Cookies = 1 << 0;

        /// Corresponds to the `localStorage` Web API:
        /// <https://developer.mozilla.org/en-US/docs/Web/API/Window/localStorage>
        const Local   = 1 << 1;

        /// Corresponds to the `sessionStorage` Web API:
        /// <https://developer.mozilla.org/en-US/docs/Web/API/Window/sessionStorage>
        const Session = 1 << 2;

        /// Corresponds to the IndexedDB API:
        /// <https://developer.mozilla.org/en-US/docs/Web/API/IndexedDB_API>
        const IndexedDB = 1 << 3;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SiteData {
    name: String,
    storage_types: StorageType,
}

impl SiteData {
    pub fn new(name: impl Into<String>, storage_types: StorageType) -> SiteData {
        SiteData {
            name: name.into(),
            storage_types,
        }
    }

    pub fn name(&self) -> String {
        self.name.clone()
    }

    pub fn storage_types(&self) -> StorageType {
        self.storage_types
    }
}

/// The response data for a pending embedder cookie operation.
pub(crate) enum CookieOperationResponse {
    /// Cookies returned from a get operation.
    Cookies(Vec<Cookie<'static>>),
    /// Acknowledgement that a operation is completed.
    Done,
}

/// A callback for a pending embedder cookie operation,
/// paired with the [`CookieOperationResponse`].
enum CookieOperationCallback {
    Cookies(Box<dyn FnOnce(Vec<Cookie<'static>>)>),
    Done(Box<dyn FnOnce()>),
    DoneAfterResponses {
        remaining_responses: u8,
        callback: Box<dyn FnOnce()>,
    },
}

/// Provides APIs for inspecting and managing site data.
///
/// `SiteDataManager` exposes information about data that is conceptually
/// associated with a site (equivalent to an eTLD+1), such as web exposed
/// storage mechanisms like `localStorage` and `sessionStorage`.
///
/// The manager can be used by embedders to list sites with stored data.
/// Support for site scoped management operations (e.g. clearing data for a
/// specific site) will be added in the future.
///
/// Note: Clearing the HTTP cache as a whole is intentionally not handled by
/// `SiteDataManager`. That functionality lives in `NetworkManager`.
pub struct SiteDataManager {
    public_resource_threads: ResourceThreads,
    public_storage_threads: StorageThreads,
    private: PrivateSessionThreads,
    next_cookie_op_id: Cell<u64>,
    pending_cookie_callbacks: RefCell<FxHashMap<CookieOperationId, CookieOperationCallback>>,
}

impl SiteDataManager {
    pub(crate) fn new(
        public_resource_threads: ResourceThreads,
        public_storage_threads: StorageThreads,
        private: PrivateSessionThreads,
    ) -> Self {
        Self {
            public_resource_threads,
            public_storage_threads,
            private,
            next_cookie_op_id: Cell::new(0),
            pending_cookie_callbacks: RefCell::new(FxHashMap::default()),
        }
    }

    /// The network threads of the pages of `kind`.
    fn resource_threads(&self, kind: PageKind) -> impl Iterator<Item = ResourceThreads> {
        kind.of(
            self.public_resource_threads.clone(),
            self.private.resource_threads(),
        )
    }

    /// Call `send` with each set of network threads of `kind`, for a message that is answered
    /// later. A private session that ends now still reads it, so the answer comes.
    fn send_to_resource_threads(&self, kind: PageKind, send: impl Fn(&ResourceThreads)) {
        if kind != PageKind::Private {
            send(&self.public_resource_threads);
        }
        if kind != PageKind::Ordinary {
            self.private.send_to_resource_threads(send);
        }
    }

    /// The storage threads of the pages of `kind`.
    fn storage_threads(&self, kind: PageKind) -> impl Iterator<Item = StorageThreads> {
        kind.of(
            self.public_storage_threads.clone(),
            self.private.storage_threads(),
        )
    }

    /// Return a list of sites that have associated site data.
    ///
    /// The returned list is filtered by the provided `storage_types` bitflags.
    /// Each [`SiteData`] entry represents a site (equivalent to an eTLD+1)
    /// and indicates which kinds of storage data are present for it (e.g.
    /// localStorage, sessionStorage).
    ///
    /// The returned list is sorted by site name.
    ///
    /// Only the data of the pages of `kind` is included.
    pub fn site_data(&self, kind: PageKind, storage_types: StorageType) -> Vec<SiteData> {
        let mut all_sites: FxHashMap<String, StorageType> = FxHashMap::default();

        let mut add_sites = |sites: Vec<SiteDescriptor>, storage_type: StorageType| {
            for site in sites {
                all_sites
                    .entry(site.name)
                    .and_modify(|storage_types| *storage_types |= storage_type)
                    .or_insert(storage_type);
            }
        };

        if storage_types.contains(StorageType::Cookies) {
            for threads in self.resource_threads(kind) {
                add_sites(threads.cookies(), StorageType::Cookies);
            }
        }

        let mut add_origins = |origins: Vec<OriginDescriptor>, storage_type: StorageType| {
            for origin in origins {
                let url =
                    ServoUrl::parse(&origin.name).expect("Should always be able to parse origins.");

                let Some(domain) = registered_domain_name(&url) else {
                    warn!("Failed to get a registered domain name for: {url}.");
                    continue;
                };
                let domain = domain.to_string();

                all_sites
                    .entry(domain)
                    .and_modify(|storage_types| *storage_types |= storage_type)
                    .or_insert(storage_type);
            }
        };

        for (storage_type, web_storage_type) in [
            (StorageType::Local, WebStorageType::Local),
            (StorageType::Session, WebStorageType::Session),
        ] {
            if storage_types.contains(storage_type) {
                for threads in self.storage_threads(kind) {
                    add_origins(threads.webstorage_origins(web_storage_type), storage_type);
                }
            }
        }

        if storage_types.contains(StorageType::IndexedDB) {
            for threads in self.storage_threads(kind) {
                for origin in threads.indexeddb_origins() {
                    let domain = ServoUrl::parse(&origin)
                        .ok()
                        .and_then(|url| registered_domain_name(&url));
                    let Some(domain) = domain else {
                        warn!("Failed to get a registered domain name for: {origin}.");
                        continue;
                    };
                    *all_sites
                        .entry(domain.to_string())
                        .or_insert(StorageType::empty()) |= StorageType::IndexedDB;
                }
            }
        }

        let mut result: Vec<SiteData> = all_sites
            .into_iter()
            .map(|(name, storage_types)| SiteData::new(name, storage_types))
            .collect();

        result.sort_by_key(SiteData::name);

        result
    }

    /// Clear site data for the given sites.
    ///
    /// The clearing is restricted to the provided `storage_types` bitflags, and to the data of
    /// the pages of `kind`.
    ///
    /// With [`StorageType::Cookies`] goes what the network keeps for the sites: their files in the
    /// HTTP cache, the answers to their preflights, idle connections, TLS sessions, what their
    /// hosts asked for by HSTS, and the passwords of their HTTP sign-ins. A page that is open goes
    /// on, with new connections.
    ///
    /// Returns false if the cookies were asked for and the disk does not hold their clearing:
    /// the file could not be written, or the disk has not answered.
    pub fn clear_site_data(
        &self,
        kind: PageKind,
        sites: &[&str],
        storage_types: StorageType,
    ) -> bool {
        let mut on_disk = true;
        if storage_types.contains(StorageType::Cookies) {
            for threads in self.resource_threads(kind) {
                on_disk &= threads.clear_cookies_for_sites(sites);
            }
        }

        for (storage_type, web_storage_type) in [
            (StorageType::Local, WebStorageType::Local),
            (StorageType::Session, WebStorageType::Session),
        ] {
            if storage_types.contains(storage_type) {
                for threads in self.storage_threads(kind) {
                    threads.clear_webstorage_for_sites(web_storage_type, sites);
                }
            }
        }

        // Open connections are closed, with a `close` event in their pages.
        if storage_types.contains(StorageType::IndexedDB) {
            for threads in self.storage_threads(kind) {
                threads.clear_indexeddb_for_sites(sites);
            }
        }
        on_disk
    }

    /// Clears all cookies of the pages of `kind`.
    ///
    /// An optional callback is provided for async operation.
    ///
    /// Without a callback, returns false if the disk does not hold the clearing, as
    /// [`Self::clear_site_data`] does. With one, returns true: it does not tell.
    pub fn clear_cookies(&self, kind: PageKind, callback: Option<Box<dyn FnOnce()>>) -> bool {
        let mut on_disk = true;
        match callback {
            None => {
                for threads in self.resource_threads(kind) {
                    on_disk &= threads.clear_cookies();
                }
            },
            Some(callback) => {
                let id = self.expect_responses(kind, callback);
                self.send_to_resource_threads(kind, |threads| threads.clear_cookies_async(id));
            },
        }
        on_disk
    }

    /// Delete all session cookies (cookies that have no expiry or max-age) of the pages of
    /// `kind`.
    ///
    /// An optional callback is provided for async operation. Returns what
    /// [`Self::clear_cookies`] does.
    pub fn clear_session_cookies(
        &self,
        kind: PageKind,
        callback: Option<Box<dyn FnOnce()>>,
    ) -> bool {
        let mut on_disk = true;
        match callback {
            None => {
                for threads in self.resource_threads(kind) {
                    on_disk &= threads.clear_session_cookies();
                }
            },
            Some(callback) => {
                let id = self.expect_responses(kind, callback);
                self.send_to_resource_threads(kind, |threads| {
                    threads.clear_session_cookies_async(id)
                });
            },
        }
        on_disk
    }

    /// An operation that is done when each set of `kind` has answered.
    fn expect_responses(&self, kind: PageKind, callback: Box<dyn FnOnce()>) -> CookieOperationId {
        let id = self.next_operation_id();
        self.pending_cookie_callbacks.borrow_mut().insert(
            id,
            CookieOperationCallback::DoneAfterResponses {
                remaining_responses: kind.of((), ()).map(|_| 1).sum(),
                callback,
            },
        );
        id
    }

    /// Returns the cookies of the pages of `kind` for the domain associated with the given
    /// [`Url`].
    pub fn cookies_for_url(
        &self,
        kind: PageKind,
        url: Url,
        source: CookieSource,
    ) -> Vec<Cookie<'static>> {
        self.resource_threads(kind)
            .flat_map(|threads| threads.cookies_for_url(url.clone().into(), source))
            .collect()
    }

    /// Asynchronously returns the cookies of ordinary pages for the domain associated with the
    /// given [`Url`].
    pub fn cookies_for_url_async(
        &self,
        url: Url,
        source: CookieSource,
        callback: impl FnOnce(Vec<Cookie<'static>>) + 'static,
    ) {
        let id = self.next_operation_id();
        self.pending_cookie_callbacks
            .borrow_mut()
            .insert(id, CookieOperationCallback::Cookies(Box::new(callback)));
        self.public_resource_threads
            .cookies_for_url_async(id, url.into(), source);
    }

    /// Sets a cookie for the domain associated with the given [`Url`].
    ///
    /// An optional callback is provided for async operation.
    pub fn set_cookie_for_url(
        &self,
        url: Url,
        cookie: Cookie<'static>,
        callback: Option<Box<dyn FnOnce()>>,
    ) {
        match callback {
            None => {
                self.public_resource_threads.set_cookie_for_url_sync(
                    url.into(),
                    cookie,
                    CookieSource::HTTP,
                );
            },
            Some(callback) => {
                let id = self.next_operation_id();
                self.pending_cookie_callbacks
                    .borrow_mut()
                    .insert(id, CookieOperationCallback::Done(callback));
                self.public_resource_threads.set_cookie_for_url_async(
                    id,
                    url.into(),
                    cookie,
                    CookieSource::HTTP,
                );
            },
        }
    }

    /// Handle a cookie operation response from the resource thread.
    ///
    /// This is called by the event loop when an embedder cookie response is received.
    pub(crate) fn handle_cookie_response(
        &self,
        id: CookieOperationId,
        response: CookieOperationResponse,
    ) {
        let Some(callback) = self.pending_cookie_callbacks.borrow_mut().remove(&id) else {
            warn!("Received cookie response for unknown operation {id:?}");
            return;
        };
        match (response, callback) {
            (CookieOperationResponse::Cookies(cookies), CookieOperationCallback::Cookies(cb)) => {
                cb(cookies);
            },
            (CookieOperationResponse::Done, CookieOperationCallback::Done(cb)) => {
                cb();
            },
            (
                CookieOperationResponse::Done,
                CookieOperationCallback::DoneAfterResponses {
                    remaining_responses,
                    callback,
                },
            ) => {
                if remaining_responses > 1 {
                    self.pending_cookie_callbacks.borrow_mut().insert(
                        id,
                        CookieOperationCallback::DoneAfterResponses {
                            remaining_responses: remaining_responses - 1,
                            callback,
                        },
                    );
                } else {
                    callback();
                }
            },
            _ => {
                warn!("Cookie response type mismatch for operation {id:?}");
            },
        }
    }

    fn next_operation_id(&self) -> CookieOperationId {
        let id = CookieOperationId(self.next_cookie_op_id.get());
        self.next_cookie_op_id.set(id.0 + 1);
        id
    }
}
