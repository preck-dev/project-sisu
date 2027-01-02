/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! An implementation of the [CORS preflight cache](https://fetch.spec.whatwg.org/#cors-preflight-cache)
//! For now this library is XHR-specific.
//! For stuff involving `<img>`, `<iframe>`, `<form>`, etc please check what
//! the request mode should be and compare with the fetch spec
//! This library will eventually become the core of the Fetch crate
//! with CORSRequest being expanded into FetchRequest (etc)

use std::time::{Duration, Instant};

use http::Method;
use http::header::HeaderName;
use net_traits::pub_domains::is_address_of_sites;
use net_traits::request::{CredentialsMode, Origin, Request};
use net_traits::third_party::NetworkPartition;
use servo_url::ServoUrl;

/// Union type for CORS cache entries
///
/// Each entry might pertain to a header or method
#[derive(Clone, Debug)]
pub enum HeaderOrMethod {
    HeaderData(HeaderName),
    MethodData(Method),
}

impl HeaderOrMethod {
    fn match_header(&self, header_name: &HeaderName) -> bool {
        match *self {
            HeaderOrMethod::HeaderData(ref n) => n == header_name,
            _ => false,
        }
    }

    fn match_method(&self, method: &Method) -> bool {
        match *self {
            HeaderOrMethod::MethodData(ref m) => m == method,
            _ => false,
        }
    }
}

/// <https://fetch.spec.whatwg.org/#cache-entry>
#[derive(Clone, Debug)]
pub struct CorsCacheEntry {
    /// <https://fetch.spec.whatwg.org/#concept-cache-origin>
    pub origin: Origin,
    /// <https://fetch.spec.whatwg.org/#concept-cache-url>
    pub url: ServoUrl,
    /// <https://fetch.spec.whatwg.org/#concept-cache-max-age>
    pub max_age: Duration,
    /// <https://fetch.spec.whatwg.org/#concept-cache-credentials>
    pub credentials: bool,
    /// <https://fetch.spec.whatwg.org/#concept-cache-method>
    /// <https://fetch.spec.whatwg.org/#concept-cache-header-name>
    pub header_or_method: HeaderOrMethod,
    /// <https://fetch.spec.whatwg.org/#cors-preflight-cache>
    /// <https://fetch.spec.whatwg.org/#concept-cache-key>
    ///
    /// What the first process worked out for the request (`docs/design/kept-apart.md`), and not
    /// the key in the request's client, which the page's process writes.
    pub network_partition_key: NetworkPartition,
    created: Instant,
}

impl CorsCacheEntry {
    fn new(
        origin: Origin,
        url: ServoUrl,
        max_age: Duration,
        credentials: bool,
        header_or_method: HeaderOrMethod,
        network_partition_key: NetworkPartition,
    ) -> CorsCacheEntry {
        CorsCacheEntry {
            origin,
            url,
            max_age,
            credentials,
            header_or_method,
            network_partition_key,
            created: Instant::now(),
        }
    }
}

fn match_headers(
    cors_cache: &CorsCacheEntry,
    cors_req: &Request,
    partition: &NetworkPartition,
) -> bool {
    cors_cache.origin == cors_req.origin &&
        cors_cache.url == cors_req.current_url() &&
        (cors_cache.credentials || cors_req.credentials_mode != CredentialsMode::Include) &&
        cors_cache.network_partition_key == *partition
}

/// A simple, vector-based CORS Cache
#[derive(Clone, Default)]
pub struct CorsCache(Vec<CorsCacheEntry>);

impl CorsCache {
    fn find_entry_by_header<'a>(
        &'a mut self,
        request: &Request,
        partition: &NetworkPartition,
        header_name: &HeaderName,
    ) -> Option<&'a mut CorsCacheEntry> {
        self.cleanup();
        self.0.iter_mut().find(|e| {
            match_headers(e, request, partition) && e.header_or_method.match_header(header_name)
        })
    }

    fn find_entry_by_method<'a>(
        &'a mut self,
        request: &Request,
        partition: &NetworkPartition,
        method: &Method,
    ) -> Option<&'a mut CorsCacheEntry> {
        // we can take the method from CorSRequest itself
        self.cleanup();
        self.0.iter_mut().find(|e| {
            match_headers(e, request, partition) && e.header_or_method.match_method(method)
        })
    }

    /// Remove old entries
    pub fn cleanup(&mut self) {
        let now = Instant::now();
        self.0.retain(|entry| {
            entry
                .created
                .checked_add(entry.max_age)
                .is_some_and(|end| now < end)
        });
    }

    /// The max-age of each entry that the cache holds.
    #[cfg(feature = "test-util")]
    pub fn max_ages(&self) -> Vec<Duration> {
        self.0.iter().map(|entry| entry.max_age).collect()
    }

    /// Returns true if an entry with a
    /// [matching header](https://fetch.spec.whatwg.org/#concept-cache-match-header) is found
    pub fn match_header(
        &mut self,
        request: &Request,
        partition: &NetworkPartition,
        header_name: &HeaderName,
    ) -> bool {
        self.find_entry_by_header(request, partition, header_name)
            .is_some()
    }

    /// Updates max age if an entry for a
    /// [matching header](https://fetch.spec.whatwg.org/#concept-cache-match-header) is found.
    ///
    /// If not, it will insert an equivalent entry
    pub fn match_header_and_update(
        &mut self,
        request: &Request,
        partition: &NetworkPartition,
        header_name: &HeaderName,
        new_max_age: Duration,
    ) -> bool {
        match self
            .find_entry_by_header(request, partition, header_name)
            .map(|e| e.max_age = new_max_age)
        {
            Some(_) => true,
            None => {
                self.insert(CorsCacheEntry::new(
                    request.origin.clone(),
                    request.current_url(),
                    new_max_age,
                    request.credentials_mode == CredentialsMode::Include,
                    HeaderOrMethod::HeaderData(header_name.clone()),
                    partition.clone(),
                ));
                false
            },
        }
    }

    /// Returns true if an entry with a
    /// [matching method](https://fetch.spec.whatwg.org/#concept-cache-match-method) is found
    pub fn match_method(
        &mut self,
        request: &Request,
        partition: &NetworkPartition,
        method: &Method,
    ) -> bool {
        self.find_entry_by_method(request, partition, method)
            .is_some()
    }

    /// Updates max age if an entry for
    /// [a matching method](https://fetch.spec.whatwg.org/#concept-cache-match-method) is found.
    ///
    /// If not, it will insert an equivalent entry
    pub fn match_method_and_update(
        &mut self,
        request: &Request,
        partition: &NetworkPartition,
        method: &Method,
        new_max_age: Duration,
    ) -> bool {
        match self
            .find_entry_by_method(request, partition, method)
            .map(|e| e.max_age = new_max_age)
        {
            Some(_) => true,
            None => {
                self.insert(CorsCacheEntry::new(
                    request.origin.clone(),
                    request.current_url(),
                    new_max_age,
                    request.credentials_mode == CredentialsMode::Include,
                    HeaderOrMethod::MethodData(method.clone()),
                    partition.clone(),
                ));
                false
            },
        }
    }

    /// Insert an entry
    pub fn insert(&mut self, entry: CorsCacheEntry) {
        self.cleanup();
        self.0.push(entry);
    }

    /// Forget what is kept for the sites that are named `names`
    /// ([`NetworkPartition::is_of_sites`]), and what their servers answered to any other.
    pub(crate) fn clear_sites(&mut self, names: &[String]) {
        self.0.retain(|entry| {
            !entry.network_partition_key.is_of_sites(names) &&
                !is_address_of_sites(&entry.url, names)
        });
    }

    /// <https://fetch.spec.whatwg.org/#concept-cache-clear>
    pub(crate) fn clear_entries_for_origin_and_url(
        &mut self,
        origin: &Origin,
        url: &ServoUrl,
        partition: &NetworkPartition,
    ) {
        // > To clear cache entries, given a request,
        // > remove any cache entries in the user agent’s CORS-preflight cache
        // > whose key equals the result of determining the network partition key
        // > given request, byte-serialized origin is the result of byte-serializing
        // > a request origin with request, and URL equals request’s current URL.
        self.cleanup();
        self.0.retain(|cache_entry| {
            !(cache_entry.network_partition_key == *partition &&
                cache_entry.origin == *origin &&
                cache_entry.url == *url)
        });
    }
}
