/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#![deny(missing_docs)]

//! A memory cache implementing the logic specified in <http://tools.ietf.org/html/rfc7234>
//! and <http://tools.ietf.org/html/rfc7232>.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc as StdArc, LazyLock};
use std::time::{Duration, SystemTime};

use headers::{
    CacheControl, ContentRange, ContentType, Expires, HeaderMapExt, LastModified, Pragma, Vary,
};
use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use hyper_serde::Serde;
use log::{debug, error, info};
use malloc_size_of::{MallocConditionalSizeOf, MallocSizeOf, MallocSizeOfOps};
use malloc_size_of_derive::MallocSizeOf;
use net_traits::http_status::HttpStatus;
use net_traits::request::{CacheMode, Request};
use net_traits::response::{PackedBody, Response, ResponseBody};
use net_traits::third_party::NetworkPartition;
use net_traits::{CacheEntryDescriptor, Metadata, ResourceFetchTiming};
use parking_lot::{Mutex as ParkingLotMutex, RwLock as ParkingLotRwLock};
use quick_cache::sync::{Cache, PlaceholderGuard};
use quick_cache::{DefaultHashBuilder, Lifecycle, UnitWeighter};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use servo_arc::Arc;
use servo_config::pref;
use servo_url::ServoUrl;
use tokio::sync::mpsc::{UnboundedSender as TokioSender, unbounded_channel as unbounded};
use tokio::sync::{OwnedRwLockWriteGuard, RwLock as TokioRwLock};

use crate::byte_range::ByteRange;
use crate::clearings::{Clearings, Kept, Moment, is_of_sites};
use crate::decoder::unpack;
use crate::disk_cache::DiskCache;
use crate::fetch::methods::{Data, DoneChannel};

/// A duration in seconds.
///
/// This is the same as std::time::Duration except that we do not care about nanosecond precision.
#[derive(
    Copy,
    Clone,
    Default,
    Debug,
    Deserialize,
    MallocSizeOf,
    Serialize,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
)]
struct ApproxDuration(u64);

impl ApproxDuration {
    const fn zero() -> Self {
        Self(0)
    }

    fn is_zero(&self) -> bool {
        self.0 == 0
    }

    fn saturating_sub(&self, rhs: ApproxDuration) -> Self {
        Self(self.0.saturating_sub(rhs.0))
    }

    fn from_secs(seconds: u64) -> Self {
        Self(seconds)
    }
}

impl From<Duration> for ApproxDuration {
    fn from(value: Duration) -> Self {
        Self(value.as_secs())
    }
}

impl std::ops::Add for ApproxDuration {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        Self(self.0.saturating_add(rhs.0))
    }
}

impl std::ops::Sub for ApproxDuration {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        Self(self.0.saturating_sub(rhs.0))
    }
}

impl std::ops::Div<u64> for ApproxDuration {
    type Output = Self;

    fn div(self, rhs: u64) -> Self::Output {
        Self(self.0 / rhs)
    }
}

/// The bytes that the bodies in one memory cache may take, for a computer with `physical` bytes
/// of memory: a thirty-second of it, from 64 MiB to 512 MiB, and 256 MiB where it is not known.
fn memory_limit(physical: Option<u64>) -> u64 {
    const MIB: u64 = 1024 * 1024;
    physical.map_or(256 * MIB, |physical| {
        (physical / 32).clamp(64 * MIB, 512 * MIB)
    })
}

/// The memory of the computer in bytes.
#[cfg(unix)]
#[expect(unsafe_code)]
fn physical_memory() -> Option<u64> {
    // SAFETY: `sysconf` only reads the number that it is asked for.
    let (pages, size) = unsafe {
        (
            libc::sysconf(libc::_SC_PHYS_PAGES),
            libc::sysconf(libc::_SC_PAGESIZE),
        )
    };
    u64::try_from(pages)
        .ok()?
        .checked_mul(u64::try_from(size).ok()?)
}

/// The memory of the computer in bytes.
#[cfg(windows)]
#[expect(unsafe_code)]
fn physical_memory() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is a `MEMORYSTATUSEX` that says its own size, as the call asks.
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(status.ullTotalPhys)
}

#[cfg(not(any(unix, windows)))]
fn physical_memory() -> Option<u64> {
    None
}

/// Counts the uses of stored answers, to tell which was used longest ago.
static USES: AtomicU64 = AtomicU64::new(0);

fn next_use() -> u64 {
    USES.fetch_add(1, Ordering::Relaxed) + 1
}

/// The key used to differentiate requests in the cache: with whom the request shares what the
/// network keeps, and its address (`docs/design/kept-apart.md`).
#[derive(Clone, Debug, Eq, Hash, MallocSizeOf, PartialEq)]
pub struct CacheKey {
    #[ignore_malloc_size_of = "Two short names"]
    partition: NetworkPartition,
    url: ServoUrl,
}

impl CacheKey {
    /// Create a cache-key from a request and its partition.
    pub fn new(request: &Request, partition: &NetworkPartition) -> CacheKey {
        Self::from_url(request.current_url(), partition)
    }

    /// Create a cache-key from a resolved URL.
    pub fn from_url(url: ServoUrl, partition: &NetworkPartition) -> CacheKey {
        CacheKey {
            partition: partition.clone(),
            url,
        }
    }

    /// The key of a request as the network works it out, for tests that look into the cache.
    #[cfg(feature = "test-util")]
    pub fn of_request(request: &Request) -> CacheKey {
        Self::new(request, &crate::http_loader::network_partition(request))
    }

    /// Whether the answers go when the sites that are named `names` are cleared.
    pub(crate) fn is_of_sites(&self, names: &[String]) -> bool {
        is_of_sites(&self.partition, &self.url, names)
    }

    /// The key in the disk cache. `None` if a site of it is opaque: no later run could have that
    /// one again, so the answer is not written to disk.
    pub fn on_disk(&self) -> Option<String> {
        // No part has a space in it.
        Some(format!("{} {}", self.partition.in_words()?, self.url))
    }
}

/// The body of a stored answer.
#[derive(Debug)]
struct StoredBody(ParkingLotMutex<Held>);

#[derive(Debug)]
enum Held {
    /// The bytes of the body, shared with the response that brought them and with those that
    /// are made from this answer.
    Plain(Arc<ParkingLotMutex<ResponseBody>>),
    /// A whole body in the bytes that it came in: each use unpacks a copy of its own.
    Packed(StdArc<PackedBody>),
}

impl StoredBody {
    fn plain(body: Arc<ParkingLotMutex<ResponseBody>>) -> StdArc<Self> {
        StdArc::new(Self(ParkingLotMutex::new(Held::Plain(body))))
    }

    /// Lets go of the unpacked bytes. Who holds them keeps them.
    fn keep_packed(&self, packed: StdArc<PackedBody>) {
        *self.0.lock() = Held::Packed(packed);
    }

    /// The body as responses hold it. `None` if it cannot be unpacked.
    fn get(&self) -> Option<Arc<ParkingLotMutex<ResponseBody>>> {
        let packed = match &*self.0.lock() {
            Held::Plain(body) => return Some(body.clone()),
            Held::Packed(packed) => packed.clone(),
        };
        // Unpacked without the lock, which `trim` takes.
        match unpack(packed.coding, &packed.bytes, packed.length) {
            Ok(bytes) => Some(Arc::new(ParkingLotMutex::new(ResponseBody::Done(bytes)))),
            Err(error) => {
                error!("Could not unpack a stored body: {error}");
                None
            },
        }
    }

    fn is_done(&self) -> bool {
        match &*self.0.lock() {
            Held::Plain(body) => body.lock().is_done(),
            Held::Packed(_) => true,
        }
    }

    /// The bytes that a finished body takes. `None` if it is still arriving.
    fn finished_bytes(&self) -> Option<u64> {
        match &*self.0.lock() {
            Held::Plain(body) => match &*body.lock() {
                ResponseBody::Done(bytes) => Some(bytes.capacity() as u64),
                _ => None,
            },
            Held::Packed(packed) => Some(packed.bytes.len() as u64),
        }
    }

    /// Whether a response shares the bytes.
    fn is_read(&self) -> bool {
        matches!(&*self.0.lock(), Held::Plain(body) if !body.is_unique())
    }
}

impl MallocSizeOf for StoredBody {
    fn size_of(&self, ops: &mut MallocSizeOfOps) -> usize {
        match &*self.0.lock() {
            Held::Plain(body) => body.conditional_size_of(ops),
            Held::Packed(packed) => packed.bytes.len(),
        }
    }
}

// The disk cache holds bodies unpacked, as it always has.
impl Serialize for StoredBody {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let body = self
            .get()
            .ok_or_else(|| serde::ser::Error::custom("a body that cannot be unpacked"))?;
        let body = body.lock();
        body.serialize(serializer)
    }
}

fn deserialize_body<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<StdArc<StoredBody>, D::Error> {
    ResponseBody::deserialize(deserializer)
        .map(|body| StoredBody::plain(Arc::new(ParkingLotMutex::new(body))))
}

fn serialize_body<S: Serializer>(
    body: &StdArc<StoredBody>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    body.serialize(serializer)
}

/// A complete cached resource.
#[derive(Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct CachedResource {
    request_headers: Serde<HeaderMap>,
    #[conditional_malloc_size_of]
    #[serde(
        serialize_with = "serialize_body",
        deserialize_with = "deserialize_body"
    )]
    body: StdArc<StoredBody>,
    #[conditional_malloc_size_of]
    aborted: Arc<AtomicBool>,
    /// The body may have been cut off: see [`Response::end_unknown`]. Not written to disk.
    #[conditional_malloc_size_of]
    #[serde(skip)]
    end_unknown: Arc<AtomicBool>,
    metadata: CachedMetadata,
    location_url: Option<Result<ServoUrl, String>>,
    status: HttpStatus,
    url_list: Vec<ServoUrl>,
    expires: ApproxDuration,
    stale_while_revalidate: ApproxDuration,
    #[conditional_malloc_size_of]
    #[serde(skip)]
    revalidating: StdArc<AtomicBool>,
    last_validated: SystemTime,
    /// When it was last stored or looked up, as counted by [`USES`]. Not written to disk.
    #[ignore_malloc_size_of = "a number"]
    #[serde(skip)]
    last_used: AtomicU64,
    /// When the fetch that brought it began, or when it came back from the disk. Not written to
    /// disk.
    #[serde(skip)]
    pub(crate) began: Moment,
}

impl CachedResource {
    pub(crate) fn is_done(&self) -> bool {
        self.body.is_done()
    }

    /// Whether the body has arrived, all of it: a load that breaks off ends its body too.
    pub(crate) fn is_complete(&self) -> bool {
        self.is_done() && !self.is_not_the_answer()
    }

    /// Whether the body broke off, or may have: nobody is answered with it.
    fn is_not_the_answer(&self) -> bool {
        self.aborted.load(Ordering::Acquire) || self.end_unknown.load(Ordering::Acquire)
    }

    /// Whether this [`CachedResource`] can be used to answer the given `Request`. This
    /// is true if:
    ///
    /// 1. The resource is not for a load that broke off.
    /// 2. The fields named in the `Vary` header match those of the `Request`.
    /// 3. It is not a partial (206) response or the request has a `Range` header. When the request
    ///    has a `Range` header the caller is expected to decide which part of the resource to use.
    /// 4. It is not the answer that a range could not be satisfied (416): that was about the
    ///    range of another request.
    fn can_be_used_to_answer(&self, request: &Request) -> bool {
        if self.is_not_the_answer() {
            return false;
        }
        if !self.vary_header_matches(&request.headers) {
            return false;
        }
        if request.headers.contains_key(header::RANGE) {
            return true;
        }

        // From <https://httpwg.org/specs/rfc9111.html#incomplete.responses>
        // > A cache MAY complete a stored incomplete response by making a subsequent range
        // > request (Section 14.2 of [HTTP]) and combining the successful response with the
        // > stored response, as defined in Section 3.4. A cache MUST NOT use an incomplete
        // > response to answer requests unless the response has been made complete, or the
        // > request is partial and specifies a range wholly within the incomplete response.
        // > A cache MUST NOT send a partial response to a client without explicitly marking
        // > it using the 206 (Partial Content) status code.
        //
        // TODO: Combining partial content to fulfill a non-Range request
        // See <https://httpwg.org/specs/rfc9111.html#combining.responses>.
        self.status.try_code().is_some_and(|code| {
            code != StatusCode::PARTIAL_CONTENT && code != StatusCode::RANGE_NOT_SATISFIABLE
        })
    }

    /// Whether the given request headers match the cached resource's request headers
    /// on every field named in the `Vary` header according to the rules specified in
    /// <https://httpwg.org/specs/rfc9111.html#caching.negotiated.responses>.
    ///
    /// > When a cache receives a request that can be satisfied by a stored response and
    /// > that stored response contains a Vary header field (Section 12.5.5 of [HTTP]), the
    /// > cache MUST NOT use that stored response without revalidation unless all the
    /// > presented request header fields nominated by that Vary field value match those
    /// > fields in the original request (i.e., the request that caused the cached response
    /// > to be stored).
    fn vary_header_matches(&self, request_headers: &HeaderMap) -> bool {
        let cached_headers = self.metadata.headers.read();
        let Some(vary_value) = cached_headers.typed_get::<Vary>() else {
            return true;
        };

        if vary_value.is_any() {
            return false;
        }

        for vary_header_field in vary_value.iter_strs() {
            if request_headers.get(vary_header_field) != self.request_headers.get(vary_header_field)
            {
                return false;
            }
        }

        true
    }

    #[cfg(feature = "test-util")]
    #[expect(missing_docs)]
    pub fn body(&self) -> Arc<ParkingLotMutex<ResponseBody>> {
        self.body.get().expect("a stored body can be unpacked")
    }
}

/// Metadata about a loaded resource, such as is obtained from HTTP headers.
#[derive(Clone, Debug, Deserialize, Serialize, MallocSizeOf)]
struct CachedMetadata {
    /// Headers
    #[conditional_malloc_size_of]
    pub headers: Arc<ParkingLotRwLock<Serde<HeaderMap>>>,
    /// Final URL after redirects.
    pub final_url: ServoUrl,
    /// MIME type / subtype.
    pub content_type: Option<Serde<ContentType>>,
    /// Character set.
    pub charset: Option<String>,
    /// HTTP Status
    pub status: HttpStatus,
}

/// Whether a cached response is fresh or requires validation before or after use.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ValidationStatus {
    /// The response is fresh and can be used without any revalidation.
    Valid,
    /// The response is stale.
    Stale {
        /// Whether the stale response can be served immediately, leaving the
        /// caller responsible for revalidating it in the background.
        revalidate_in_background: bool,
    },
}

/// Wrapper around a cached response, including information on re-validation needs
pub(crate) struct CachedResponse {
    /// The response constructed from the cached resource
    pub response: Response,
    /// Whether the stored response is fresh or stale
    pub validation_status: ValidationStatus,
    /// Single-flight guard for the background revalidation.
    pub revalidation_guard: StdArc<AtomicBool>,
}

pub(crate) type CacheEntry = std::sync::Arc<TokioRwLock<Vec<CachedResource>>>;
type QuickCache =
    Cache<CacheKey, CacheEntry, UnitWeighter, DefaultHashBuilder, MemoryCacheLifecycle>;
type QuickCachePlaceholderGuard<'a> = PlaceholderGuard<
    'a,
    CacheKey,
    CacheEntry,
    UnitWeighter,
    DefaultHashBuilder,
    MemoryCacheLifecycle,
>;

/// Is this state assigned to the private or public side.
#[derive(Debug)]
pub enum HttpCacheAssignment {
    /// Public Cache State, possibly stored to disk at the given path.
    Public(PathBuf),
    /// Private Cache State, not stored to disk.
    Private,
}

/// A simple memory cache.
/// Elements will be evicted based on the cache heuristic. We weight elements
/// by the number of entries per given url. We evict currently a whole url.
/// The cache makes extensive use of `Arc::unwrap_or_clone or` and `Arc::into_inner`
/// to modify the cached entries. This is ok because `CachedResource` are cheap to clone
pub struct HttpCache {
    /// cached responses.
    entries: QuickCache,
    disk_cache: Option<std::sync::Arc<DiskCache>>,
    /// The bytes that the finished bodies in `entries` may take, see [`Self::trim`].
    max_bytes: AtomicU64,
    /// No fewer than the bytes that they take: what the last count found, and all since.
    /// A count under way has taken it out and adds back what it found, see [`Self::count`].
    held_bytes: AtomicU64,
    /// What the person cleared, for all that the [`HttpState`](crate::http_loader::HttpState)
    /// with this cache keeps.
    clearings: StdArc<Clearings>,
}

impl std::fmt::Debug for HttpCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.entries.iter()).finish()
    }
}

impl MallocSizeOf for HttpCache {
    fn size_of(&self, ops: &mut MallocSizeOfOps) -> usize {
        self.entries
            .iter()
            .map(|(_key, entry)| entry.blocking_read().size_of(ops))
            .sum::<usize>() +
            self.disk_cache
                .as_ref()
                .map(|data| data.size_of(ops))
                .unwrap_or(0)
    }
}

impl HttpCache {
    /// Create a new HttpCache with [`HttpCacheAssignment`]
    pub fn new(assignment: HttpCacheAssignment) -> Self {
        let size = pref!(network_http_cache_size)
            .try_into()
            .expect("http_cache_size needs to fit into u64");

        let clearings = StdArc::new(Clearings::default());
        let disk_cache = if pref!(network_http_disk_cache_enabled) &&
            let HttpCacheAssignment::Public(cache_directory) = assignment
        {
            DiskCache::new(cache_directory, clearings.clone())
        } else {
            None
        };

        let memory_cache = Cache::with(
            size,
            size as u64,
            UnitWeighter,
            DefaultHashBuilder::default(),
            MemoryCacheLifecycle::new(disk_cache.clone()),
        );

        Self {
            entries: memory_cache,
            disk_cache,
            max_bytes: AtomicU64::new(memory_limit(physical_memory())),
            held_bytes: AtomicU64::new(0),
            clearings,
        }
    }

    /// See [`HttpState::clearings`](crate::http_loader::HttpState::clearings).
    pub fn clearings(&self) -> &Clearings {
        &self.clearings
    }

    /// Keeps the memory cache within its limit of bytes. To be called when a body has ended,
    /// with `broken_off` if it is not the answer.
    ///
    /// An address whose bodies take more than an eighth of the limit does not stay, so that one
    /// large answer does not push out the rest. Above the limit, the addresses used longest ago
    /// leave until the bodies take no more than seven eighths of it, so that a full cache is not
    /// gone through at each new body. None leaves whose body is still arriving or is being read.
    /// Bodies that broke off answer nobody and are dropped. Who holds a body keeps it.
    pub fn trim(&self, body: &ParkingLotMutex<ResponseBody>, broken_off: bool) {
        let arrived = match &*body.lock() {
            ResponseBody::Done(bytes) => bytes.capacity() as u64,
            _ => 0,
        };
        let max_bytes = self.max_bytes.load(Ordering::Relaxed);
        let held = self.held_bytes.fetch_add(arrived, Ordering::Relaxed) + arrived;
        if held <= max_bytes && arrived <= max_bytes / 8 && !broken_off {
            return;
        }
        self.count(max_bytes);
    }

    /// Goes through the cache, drops what [`Self::trim`] says leaves, and counts what is left.
    fn count(&self, max_bytes: u64) {
        // Taken out rather than overwritten at the end: what arrives while the cache is gone
        // through is added to what is left here, and stays counted.
        let before = self.held_bytes.swap(0, Ordering::Relaxed);
        let share = max_bytes / 8;
        let mut total = 0;
        let mut dropped = 0;
        let mut all_counted = true;
        let mut leaving = Vec::new();
        let mut may_leave = Vec::new();
        for (key, entry) in self.entries.iter() {
            // Somebody is at work on this one.
            let Ok(mut resources) = entry.try_write() else {
                all_counted = false;
                continue;
            };
            resources.retain(|resource| !resource.is_done() || !resource.is_not_the_answer());
            let mut bytes = 0;
            let mut last_used = 0;
            let mut finished = true;
            let mut read = false;
            for resource in resources.iter() {
                match resource.body.finished_bytes() {
                    Some(taken) => bytes += taken,
                    None => finished = false,
                }
                // A response that is made from a stored answer shares its body, unless it is
                // kept packed.
                read |= resource.body.is_read();
                last_used = last_used.max(resource.last_used.load(Ordering::Relaxed));
            }
            drop(resources);
            total += bytes;
            // An address that is left without answers stays: the disk cache takes over from it
            // that it has none.
            if finished && bytes > share {
                leaving.push((bytes, key, entry));
            } else if finished && !read && bytes > 0 {
                may_leave.push((last_used, bytes, key, entry));
            }
        }

        may_leave.sort_by_key(|(last_used, ..)| *last_used);
        let too_large = leaving.len();
        // Those that are too large leave anyway: whether the cache is full is about the rest.
        let too_large_bytes: u64 = leaving.iter().map(|(bytes, ..)| bytes).sum();
        let goal = if total - too_large_bytes > max_bytes {
            max_bytes - share
        } else {
            max_bytes
        };
        leaving.extend(
            may_leave
                .into_iter()
                .map(|(_, bytes, key, entry)| (bytes, key, entry)),
        );
        for (index, (bytes, key, entry)) in leaving.into_iter().enumerate() {
            if index >= too_large && total <= goal {
                break;
            }
            let removed = self
                .entries
                .remove_if(&key, |now| std::sync::Arc::ptr_eq(now, &entry));
            if let Some((key, entry)) = removed {
                total -= bytes;
                dropped += bytes;
                if bytes > 0 &&
                    let Some(disk_cache) = &self.disk_cache
                {
                    let disk_cache = disk_cache.clone();
                    tokio::spawn(async move { disk_cache.store(key, entry).await });
                }
            }
        }

        // Where an entry could not be looked at, `total` says too little.
        let left = if all_counted {
            total
        } else {
            before.saturating_sub(dropped)
        };
        self.held_bytes.fetch_add(left, Ordering::Relaxed);
    }

    /// Counts the bodies of an entry that came back from the disk cache: no load ends for them
    /// that would call [`Self::trim`].
    async fn count_from_disk(&self, entry: &CacheEntry) {
        let bytes = {
            let resources = entry.read().await;
            // Used now: it is not the one to leave first.
            touch(&resources);
            resources
                .iter()
                .map(|resource| resource.body.finished_bytes().unwrap_or(0))
                .sum::<u64>()
        };
        let max_bytes = self.max_bytes.load(Ordering::Relaxed);
        if self.held_bytes.fetch_add(bytes, Ordering::Relaxed) + bytes > max_bytes {
            self.count(max_bytes);
        }
    }

    /// Sets the limit of [`Self::trim`].
    #[cfg(feature = "test-util")]
    pub fn set_max_bytes(&self, max_bytes: u64) {
        self.max_bytes.store(max_bytes, Ordering::Relaxed);
    }

    #[expect(clippy::len_without_is_empty)]
    /// The number of entries in the memory cache. This does not say anything about the disk cache.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Saves removes all elements from the memory cache and stores them in the disk cache.
    pub async fn drain_to_disk(&self) {
        if let Some(disk_cache) = &self.disk_cache {
            log::info!("Storing http cache to disk");
            let entries: Vec<_> = self.entries.drain().collect();
            for (key, entry) in entries {
                disk_cache.store(key, entry).await;
            }
        }
    }

    #[cfg(feature = "test-util")]
    #[expect(missing_docs)]
    pub fn disk_cache(&self) -> Option<StdArc<DiskCache>> {
        self.disk_cache.clone()
    }
}

#[derive(Clone)]
/// The lifecycle hooks of the HttpCache.
/// Responsible for moving data to the disk.
pub struct MemoryCacheLifecycle {
    pub(crate) disk_cache: Option<StdArc<DiskCache>>,
}

impl MemoryCacheLifecycle {
    pub(crate) fn new(disk_cache: Option<StdArc<DiskCache>>) -> Self {
        Self { disk_cache }
    }
}

impl Lifecycle<CacheKey, CacheEntry> for MemoryCacheLifecycle {
    type RequestState = ();

    // Cached Resources that are not complete could get evicted which means they cannot fill their body.
    // We allow unfinished resources to stay in the cache.
    fn is_pinned(&self, key: &CacheKey, val: &CacheEntry) -> bool {
        let pinned = val
            .try_read()
            .map(|cached_resources| cached_resources.iter().any(|resource| !resource.is_done()))
            .unwrap_or(true);
        info!("Key {key:?} is pinned",);
        pinned
    }

    fn on_evict(&self, _state: &mut Self::RequestState, key: CacheKey, value: CacheEntry) {
        info!("Evicting {key:?} from memory cache");
        if let Some(disk_cache_data) = &self.disk_cache {
            let disk_cache_data = disk_cache_data.clone();
            tokio::spawn(async move { disk_cache_data.store(key, value).await });
        }
    }
}

/// Determine if a response is cacheable by default <https://tools.ietf.org/html/rfc7231#section-6.1>
fn is_cacheable_by_default(status_code: StatusCode) -> bool {
    matches!(
        status_code.as_u16(),
        200 | 203 | 204 | 206 | 300 | 301 | 404 | 405 | 410 | 414 | 501
    )
}

/// Determine if a given response is cacheable.
/// Based on <https://tools.ietf.org/html/rfc7234#section-3>
fn response_is_cacheable(metadata: &Metadata) -> bool {
    // This kind of response does not have a body. It just freshens existing cached resources.
    if metadata.status == StatusCode::NOT_MODIFIED {
        return false;
    }

    // Resources with `Vary: '*'` can never be returned as cache results, so
    // do not store them in the cache.
    let headers = metadata.headers.as_ref().unwrap();
    if headers
        .typed_get::<Vary>()
        .is_some_and(|vary| vary.is_any())
    {
        return false;
    }

    // TODO: if we determine that this cache should be considered shared:
    // 1. check for absence of private response directive <https://tools.ietf.org/html/rfc7234#section-5.2.2.6>
    // 2. check for absence of the Authorization header field.
    let mut is_cacheable = false;
    if headers.contains_key(header::EXPIRES) ||
        headers.contains_key(header::LAST_MODIFIED) ||
        headers.contains_key(header::ETAG)
    {
        is_cacheable = true;
    }
    if let Some(ref directive) = headers.typed_get::<CacheControl>() {
        if directive.no_store() {
            return false;
        }
        if directive.public() ||
            directive.s_max_age().is_some() ||
            directive.max_age().is_some() ||
            directive.no_cache()
        {
            // If cache-control is understood, we can use it and ignore pragma.
            return true;
        }
    }
    if let Some(pragma) = headers.typed_get::<Pragma>() &&
        pragma.is_no_cache()
    {
        return false;
    }

    is_cacheable
}

/// Calculating Age
/// <https://tools.ietf.org/html/rfc7234#section-4.2.3>
fn calculate_response_age(response: &Response) -> ApproxDuration {
    // TODO: follow the spec more closely (Date headers, request/response lag, ...)
    response
        .headers
        .get(header::AGE)
        .and_then(|age_header| age_header.to_str().ok())
        .and_then(|age_string| age_string.parse::<u64>().ok())
        .map(ApproxDuration::from_secs)
        .unwrap_or_default()
}

/// Determine the expiry date from relevant headers,
/// or uses a heuristic if none are present.
fn get_response_expiry(response: &Response) -> ApproxDuration {
    // Calculating Freshness Lifetime <https://tools.ietf.org/html/rfc7234#section-4.2.1>
    let age = calculate_response_age(response);
    let now = SystemTime::now();
    if let Some(directives) = response.headers.typed_get::<CacheControl>() {
        if directives.no_cache() {
            // Requires validation on first use.
            return ApproxDuration::zero();
        }
        if let Some(max_age) = directives.max_age().or(directives.s_max_age()) {
            let max_age: ApproxDuration = max_age.into();
            return max_age.saturating_sub(age);
        }
    }
    match response.headers.typed_get::<Expires>() {
        Some(expiry) => {
            // `duration_since` fails if `now` is later than `expiry_time` in which case,
            // this whole thing return `Duration::ZERO`.
            let expiry_time: SystemTime = expiry.into();
            return expiry_time
                .duration_since(now)
                .map(|duration| duration.into())
                .unwrap_or(ApproxDuration::zero());
        },
        // Malformed Expires header, shouldn't be used to construct a valid response.
        None if response.headers.contains_key(header::EXPIRES) => return ApproxDuration::zero(),
        _ => {},
    }
    // Calculating Heuristic Freshness
    // <https://tools.ietf.org/html/rfc7234#section-4.2.2>
    if let Some(ref code) = response.status.try_code() {
        // <https://tools.ietf.org/html/rfc7234#section-5.5.4>
        // Since presently we do not generate a Warning header field with a 113 warn-code,
        // 24 hours minus response age is the max for heuristic calculation.
        let max_heuristic = ApproxDuration::from_secs(24 * 60 * 60).saturating_sub(age);
        let heuristic_freshness = if let Some(last_modified) =
            // If the response has a Last-Modified header field,
            // caches are encouraged to use a heuristic expiration value
            // that is no more than some fraction of the interval since that time.
            response.headers.typed_get::<LastModified>()
        {
            // `time_since_last_modified` will be `Duration::ZERO` if `last_modified` is
            // after `now`.
            let last_modified: SystemTime = last_modified.into();
            let time_since_last_modified: ApproxDuration =
                now.duration_since(last_modified).unwrap_or_default().into();

            // A typical setting of this fraction might be 10%.
            let raw_heuristic_calc = time_since_last_modified / 10;
            if raw_heuristic_calc < max_heuristic {
                raw_heuristic_calc
            } else {
                max_heuristic
            }
        } else {
            // Compatible with other browsers.
            ApproxDuration::zero()
        };
        if is_cacheable_by_default(*code) {
            // Status codes that are cacheable by default can use heuristics to determine freshness.
            return heuristic_freshness;
        }
        // Other status codes can only use heuristic freshness if the public cache directive is present.
        if let Some(ref directives) = response.headers.typed_get::<CacheControl>() &&
            directives.public()
        {
            return heuristic_freshness;
        }
    }
    // Requires validation upon first use as default.
    ApproxDuration::zero()
}

/// The `headers` crate's `CacheControl` does not understand `stale-while-revalidate` directive,
/// so we need to parse the raw `Cache-Control` header values.
/// <https://datatracker.ietf.org/doc/html/rfc5861#section-3>
fn get_stale_while_revalidate(headers: &HeaderMap) -> ApproxDuration {
    for value in headers.get_all(header::CACHE_CONTROL) {
        let Ok(value) = value.to_str() else {
            continue;
        };
        for directive in value.split(',') {
            let directive = directive.trim();
            let Some((name, argument)) = directive.split_once('=') else {
                continue;
            };
            if !name.trim().eq_ignore_ascii_case("stale-while-revalidate") {
                continue;
            }
            // The argument is a number of seconds, optionally quoted.
            let argument = argument.trim().trim_matches('"');
            if let Ok(seconds) = argument.parse::<u64>() {
                return ApproxDuration::from_secs(seconds);
            }
        }
    }
    ApproxDuration::zero()
}

/// Determine whether the request itself demands revalidation.
/// <https://www.rfc-editor.org/rfc/rfc9111.html#section-5.2.1>
fn request_demands_revalidation(request: &Request) -> bool {
    if matches!(
        request.cache_mode,
        CacheMode::NoCache | CacheMode::Reload | CacheMode::NoStore
    ) {
        return true;
    }
    if let Some(directive) = request.headers.typed_get::<CacheControl>() {
        // The request's `no-store` directive is deliberately *not* treated as
        // demanding revalidation: https://www.rfc-editor.org/rfc/rfc9111.html#section-5.2.1.5
        // > "does not apply to the already stored response".
        if directive.no_cache() {
            return true;
        }

        if directive.max_age() == Some(Duration::ZERO) {
            return true;
        }
    }
    false
}

/// Request Cache-Control Directives
/// <https://tools.ietf.org/html/rfc7234#section-5.2.1>
fn get_expiry_adjustment_from_request_headers(
    request: &Request,
    expires: ApproxDuration,
) -> ApproxDuration {
    let Some(directive) = request.headers.typed_get::<CacheControl>() else {
        return expires;
    };

    if let Some(max_age) = directive.max_stale() {
        let max_age: ApproxDuration = max_age.into();
        return expires + max_age;
    };

    let max_age: Option<ApproxDuration> = directive.max_age().map(|max_age| max_age.into());
    match max_age {
        Some(max_age) if expires > max_age => return ApproxDuration::zero(),
        Some(max_age) => return expires - max_age,
        None => {},
    };

    if let Some(min_fresh) = directive.min_fresh() {
        let min_fresh: ApproxDuration = min_fresh.into();
        if expires < min_fresh {
            return ApproxDuration::zero();
        };
        return expires - min_fresh;
    }

    if directive.no_cache() || directive.no_store() {
        return ApproxDuration::zero();
    }

    expires
}

/// The requests that wait for a body that is still arriving, by the address of that body.
///
/// Whoever reads the body from the network wakes them when it ends, with [`wake_waiting`]. That
/// does not depend on what becomes of the request that began the load, or of the cache entry.
static WAITING: LazyLock<ParkingLotMutex<FxHashMap<usize, Vec<TokioSender<Data>>>>> =
    LazyLock::new(Default::default);

fn body_address(body: &Arc<ParkingLotMutex<ResponseBody>>) -> usize {
    std::ptr::from_ref::<ParkingLotMutex<ResponseBody>>(body).addr()
}

/// A channel that gets a message when `body` ends, if it is still arriving.
fn wait_for_body(body: &Arc<ParkingLotMutex<ResponseBody>>) -> DoneChannel {
    // The list is locked before the body is looked at: a body that ends meanwhile is seen as
    // ended here, or `wake_waiting` comes after and finds this request in the list.
    let mut waiting = WAITING.lock();
    if !matches!(*body.lock(), ResponseBody::Receiving(_)) {
        return None;
    }
    let (done_sender, done_receiver) = unbounded();
    waiting
        .entry(body_address(body))
        .or_default()
        .push(done_sender.clone());
    Some((done_sender, done_receiver))
}

/// Tell those who wait for `body` how it ended. The body has to be complete already.
pub(crate) fn wake_waiting(body: &Arc<ParkingLotMutex<ResponseBody>>, end: Data) {
    let senders = WAITING.lock().remove(&body_address(body));
    for done_sender in senders.into_iter().flatten() {
        let _ = done_sender.send(end.clone());
    }
}

/// Create a CachedResponse from a request and a CachedResource.
fn create_cached_response(
    request: &Request,
    cached_resource: &CachedResource,
    cached_headers: &HeaderMap,
    done_chan: &mut DoneChannel,
) -> Option<CachedResponse> {
    debug!("creating a cached response for {:?}", request.url());
    let body = cached_resource.body.get()?;
    let channel = wait_for_body(&body);
    // Looked at after the body: a load that breaks off marks the answer before it ends the body.
    if cached_resource.is_not_the_answer() {
        return None;
    }
    let resource_timing = ResourceFetchTiming::new(request.timing_type());
    let mut response = Response::new(cached_resource.metadata.final_url.clone(), resource_timing);
    response.headers = cached_headers.clone();
    response.body = body;
    if let Some(channel) = channel {
        debug!("existing body is in progress");
        *done_chan = Some(channel);
    }
    response
        .location_url
        .clone_from(&cached_resource.location_url);
    response.status.clone_from(&cached_resource.status);
    response.url_list.clone_from(&cached_resource.url_list);
    response.referrer = request.referrer.to_url().cloned();
    response.referrer_policy = request.referrer_policy;
    response.aborted = cached_resource.aborted.clone();

    let expires = cached_resource.expires;
    let adjusted_expires = get_expiry_adjustment_from_request_headers(request, expires);
    let Ok(time_since_validated) = SystemTime::now().duration_since(cached_resource.last_validated)
    else {
        return None;
    };

    let time_since_validated: ApproxDuration = time_since_validated.into();
    // TODO: take must-revalidate into account <https://tools.ietf.org/html/rfc7234#section-5.2.2.1>
    // TODO: if this cache is to be considered shared, take proxy-revalidate into account
    // <https://tools.ietf.org/html/rfc7234#section-5.2.2.7>
    let has_expired = adjusted_expires <= time_since_validated;

    // - fresh: return immediately, no validation.
    // - stale:
    //    - within the stale-while-revalidate window: return immediately + revalidate in the background
    //    - beyond the stale-while-revalidate window: synchronous validation is required.
    let stale_for = time_since_validated.saturating_sub(adjusted_expires);
    let within_stale_while_revalidate_window = stale_for <= cached_resource.stale_while_revalidate;
    let validation_status = if !has_expired {
        ValidationStatus::Valid
    } else {
        ValidationStatus::Stale {
            revalidate_in_background: within_stale_while_revalidate_window &&
                !cached_resource.stale_while_revalidate.is_zero() &&
                !request_demands_revalidation(request),
        }
    };

    let cached_response = CachedResponse {
        response,
        validation_status,
        revalidation_guard: cached_resource.revalidating.clone(),
    };
    Some(cached_response)
}

/// Create a new resource, based on the bytes requested, and an existing resource,
/// with a status-code of 206. `first_byte` is where `bytes` begin in the whole representation,
/// which is `total` bytes long.
///
/// The part has headers of its own, whose `Content-Range` and `Content-Length` say what it
/// holds: the stored ones describe the stored body (all of a 200, which has no `Content-Range`,
/// or the range of a 206), and whoever reads the answer takes them for its own. The stored
/// headers are not changed.
///
/// Returns `None` if there is no such range to name (no bytes, or bytes beyond `total`).
fn create_resource_with_bytes_from_resource(
    bytes: &[u8],
    resource: &CachedResource,
    first_byte: u64,
    total: u64,
) -> Option<CachedResource> {
    let last_byte = first_byte.checked_add((bytes.len() as u64).checked_sub(1)?)?;
    if last_byte >= total {
        return None;
    }
    let content_range = HeaderValue::from_str(&format!("bytes {first_byte}-{last_byte}/{total}"))
        .expect("digits, spaces and punctuation make a header value");
    let mut headers = resource.metadata.headers.read().clone();
    headers.insert(header::CONTENT_RANGE, content_range);
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(bytes.len()));

    Some(CachedResource {
        request_headers: resource.request_headers.clone(),
        body: StoredBody::plain(Arc::new(ParkingLotMutex::new(ResponseBody::Done(
            bytes.to_owned(),
        )))),
        aborted: Arc::new(AtomicBool::new(false)),
        end_unknown: Default::default(),
        metadata: CachedMetadata {
            headers: Arc::new(ParkingLotRwLock::new(headers)),
            ..resource.metadata.clone()
        },
        location_url: resource.location_url.clone(),
        status: StatusCode::PARTIAL_CONTENT.into(),
        url_list: resource.url_list.clone(),
        expires: resource.expires,
        stale_while_revalidate: resource.stale_while_revalidate,
        revalidating: resource.revalidating.clone(),
        last_validated: resource.last_validated,
        last_used: Default::default(),
        began: resource.began,
    })
}

/// Answer `request` with a part of a stored resource:
/// see [`create_resource_with_bytes_from_resource`].
fn create_cached_part(
    request: &Request,
    bytes: &[u8],
    resource: &CachedResource,
    first_byte: u64,
    total: u64,
    done_chan: &mut DoneChannel,
) -> Option<CachedResponse> {
    let part = create_resource_with_bytes_from_resource(bytes, resource, first_byte, total)?;
    let headers = part.metadata.headers.read();
    create_cached_response(request, &part, &headers, done_chan)
}

/// Support for range requests <https://httpwg.org/specs/rfc9110.html#range.requests>.
///
/// The answer comes with the index in `candidates` of the stored response that it is cut from.
///
/// `None` means that the server is asked: for what [`ByteRange::requested`] leaves to it, for
/// a range that cannot be satisfied, and for one that the stored bytes do not hold.
fn handle_range_request(
    request: &Request,
    candidates: &[&CachedResource],
    done_chan: &mut DoneChannel,
) -> Option<(usize, CachedResponse)> {
    let range = ByteRange::requested(&request.headers)?;

    if let Some((index, complete_resource)) = candidates
        .iter()
        .enumerate()
        .find(|(_, resource)| resource.status == StatusCode::OK)
    {
        // TODO: add support for complete and partial resources,
        // whose body is in the ResponseBody::Receiving state.
        let body = complete_resource.body.get()?;
        let body = body.lock();
        let ResponseBody::Done(ref body) = *body else {
            return None;
        };
        // Looked at after the body, as in `create_cached_response`: the part that is cut here
        // carries no mark of its own.
        if complete_resource.is_not_the_answer() {
            return None;
        }
        let total = body.len() as u64;
        let (first, last) = range.within(total)?;
        let bytes = body.get(usize::try_from(first).ok()?..=usize::try_from(last).ok()?)?;
        let part = create_cached_part(request, bytes, complete_resource, first, total, done_chan)?;
        return Some((index, part));
    }

    // When there isn't a complete resource available, we loop over cached partials,
    // and see if any individual partial response can fulfill the current request for a bytes range.
    // TODO: combine partials that in combination could satisfy the requested range?
    // see <https://httpwg.org/specs/rfc9110.html#combining.byte.ranges>.
    candidates
        .iter()
        .enumerate()
        .filter(|(_, resource)| resource.status == StatusCode::PARTIAL_CONTENT)
        .find_map(|(index, partial_resource)| {
            let content_range = partial_resource
                .metadata
                .headers
                .read()
                .typed_get::<ContentRange>()?;
            let (stored_first, stored_last) = content_range.bytes_range()?;
            let total = content_range.bytes_len()?;
            let (first, last) = range.within(total)?;
            if first < stored_first || last > stored_last {
                return None;
            }
            let body = partial_resource.body.get()?;
            let body = body.lock();
            let ResponseBody::Done(ref body) = *body else {
                return None;
            };
            if partial_resource.is_not_the_answer() {
                return None;
            }
            let from = usize::try_from(first - stored_first).ok()?;
            let to = usize::try_from(last - stored_first).ok()?;
            let bytes = body.get(from..=to)?;
            let part =
                create_cached_part(request, bytes, partial_resource, first, total, done_chan)?;
            Some((index, part))
        })
}

/// Constructing Responses from Caches.
/// <https://tools.ietf.org/html/rfc7234#section-4>
pub(crate) fn construct_response(
    request: &Request,
    done_chan: &mut DoneChannel,
    cache_result: &[CachedResource],
) -> Option<CachedResponse> {
    if !pref!(network_http_cache_enabled) {
        return None;
    }

    // TODO: generate warning headers as appropriate <https://tools.ietf.org/html/rfc7234#section-5.5>
    debug!("trying to construct cache response for {:?}", request.url());
    if request.method != Method::GET {
        // Only Get requests are cached, avoid a url based match for others.
        debug!("non-GET method, not caching");
        return None;
    }

    let mut candidates: Vec<_> = cache_result
        .iter()
        .filter(|resource| resource.can_be_used_to_answer(request))
        .collect();

    // Support for range requests
    if request.headers.contains_key(header::RANGE) {
        return handle_range_request(request, candidates.as_slice(), done_chan)
            .map(|(_, cached_response)| cached_response);
    }

    while let Some(cached_resource) = candidates.pop() {
        // Returning a response that can be constructed
        // TODO: select the most appropriate one, using a known mechanism from a selecting header field,
        // or using the Date header to return the most recent one.
        let cached_headers = cached_resource.metadata.headers.read();
        let cached_response =
            create_cached_response(request, cached_resource, &cached_headers, done_chan);
        if let Some(cached_response) = cached_response {
            return Some(cached_response);
        }
    }
    debug!("couldn't find an appropriate response, not caching");
    // The cache wasn't able to construct anything.
    None
}

/// Freshening Stored Responses upon Validation.
/// <https://httpwg.org/specs/rfc9111.html#freshening.responses>
pub fn refresh(
    request: &Request,
    response: Response,
    done_chan: &mut DoneChannel,
    cached_resources: &mut [CachedResource],
) -> Option<Response> {
    assert_eq!(response.status, StatusCode::NOT_MODIFIED);

    // For a request with a range, refresh the cached resource that its part is cut from, and
    // otherwise the last one that can be used to answer the request.
    // TODO: This should follow the rules specified in
    // <https://httpwg.org/specs/rfc9111.html#freshening.responses> more closely.
    let has_range = request.headers.contains_key(header::RANGE);
    let (cached_resource_index, mut constructed_response) = if has_range {
        let (indices, candidates): (Vec<_>, Vec<_>) = cached_resources
            .iter()
            .enumerate()
            .filter(|(_, resource)| resource.can_be_used_to_answer(request))
            .unzip();
        let (used, cached_response) = handle_range_request(request, &candidates, done_chan)?;
        (indices[used], cached_response.response)
    } else {
        let cached_resource_index = cached_resources
            .iter()
            .rposition(|resource| resource.can_be_used_to_answer(request))?;

        // done_chan will have been set to Some(..) by http_network_fetch.
        // If the body is not receiving data, set the done_chan back to None.
        // Otherwise, create a new dedicated channel to update the consumer.
        // The response constructed here will replace the 304 one from the network.
        let cached_resource = &mut cached_resources[cached_resource_index];
        let body = cached_resource.body.get()?;
        *done_chan = wait_for_body(&body);
        // The load may have broken off since the resource was chosen. Looked at after the body,
        // as in `create_cached_response`.
        if cached_resource.is_not_the_answer() {
            return None;
        }
        // Received a response with 304 status code, in response to a request that matches a cached resource.
        // 1. update the headers of the cached resource.
        // 2. return a response, constructed from the cached resource.
        let resource_timing = ResourceFetchTiming::new(request.timing_type());
        let mut constructed_response =
            Response::new(cached_resource.metadata.final_url.clone(), resource_timing);

        constructed_response.body = body;

        constructed_response
            .status
            .clone_from(&cached_resource.status);
        constructed_response.referrer = request.referrer.to_url().cloned();
        constructed_response.referrer_policy = request.referrer_policy;
        constructed_response
            .status
            .clone_from(&cached_resource.status);
        constructed_response
            .url_list
            .clone_from(&cached_resource.url_list);
        (cached_resource_index, constructed_response)
    };

    // Update cached Resource with response and constructed response.
    let cached_resource = &mut cached_resources[cached_resource_index];

    // Bracket is to minimize lock duration.
    {
        let mut stored_headers = cached_resource.metadata.headers.write();
        stored_headers.extend(response.headers);
        let mut headers = stored_headers.clone().into_inner();
        // What was cut out of a stored response keeps the headers that say what it holds.
        if request.headers.contains_key(header::RANGE) {
            for name in [header::CONTENT_RANGE, header::CONTENT_LENGTH] {
                if let Some(value) = constructed_response.headers.get(&name) {
                    headers.insert(name, value.clone());
                }
            }
        }
        constructed_response.headers = headers;
    }
    cached_resource.expires = get_response_expiry(&constructed_response);
    cached_resource.stale_while_revalidate =
        get_stale_while_revalidate(&constructed_response.headers);
    cached_resource.last_validated = SystemTime::now();

    Some(constructed_response)
}

pub(crate) fn invalidate_cached_resources(cached_resources: &mut [CachedResource]) {
    for cached_resource in cached_resources.iter_mut() {
        cached_resource.expires = ApproxDuration::zero();
    }
}

fn resolve_location_url(
    request: &Request,
    response: &Response,
    header_name: header::HeaderName,
) -> Option<ServoUrl> {
    response
        .headers
        .get(header_name)
        .and_then(|value| value.to_str().ok())
        .and_then(|location| request.current_url().join(location).ok())
}

impl HttpCache {
    /// Returns descriptors for cache entries currently stored in this cache.
    pub(crate) fn cache_entry_descriptors(&self) -> Vec<CacheEntryDescriptor> {
        self.entries
            .iter()
            .map(|(key, _)| CacheEntryDescriptor::new(key.url.to_string()))
            .collect()
    }

    /// Clear the contents of this cache. An answer that was asked for before is not stored later.
    pub fn clear(&self) {
        self.clear_all_or_sites(None);
    }

    /// Drop the answers that are kept for the sites that are named `names`
    /// ([`NetworkPartition::is_of_sites`]), and those that their servers gave to any other, in
    /// memory and on disk. One that was asked for before is not stored later.
    ///
    /// Blocks, as [`Self::clear`] does.
    pub fn clear_sites(&self, names: &[String]) {
        self.clear_all_or_sites(Some(names));
    }

    fn clear_all_or_sites(&self, names: Option<&[String]>) {
        // Held until all is done, or an answer could come back from the disk after the clearing is
        // noted, and be taken for a new one.
        let mut on_disk = self.disk_cache.as_ref().map(|disk_cache| disk_cache.hold());
        self.clearings.note(&[Kept::Answers], names);
        match names {
            None => self.entries.clear(),
            Some(names) => self.entries.retain(|key, _| !key.is_of_sites(names)),
        }
        if let Some(on_disk) = &mut on_disk {
            match names {
                None => on_disk.clear(),
                Some(names) => on_disk.clear_sites(names),
            }
        }
    }

    /// Insert a response for `request` into the cache.
    #[cfg(feature = "test-util")]
    pub async fn store(&self, request: &Request, response: &Response) {
        let guard = self.get_or_guard(CacheKey::of_request(request)).await;
        guard.insert(request, response, self.clearings.now());
    }

    /// Try to construct a cached response for `request`.
    #[cfg(feature = "test-util")]
    pub async fn construct_response(
        &self,
        request: &Request,
        done_chan: &mut DoneChannel,
    ) -> Option<Response> {
        let entry = self.entries.get(&CacheKey::of_request(request))?;
        let cached_resources = entry.read().await;
        construct_response(request, done_chan, cached_resources.as_slice())
            .map(|cached| cached.response)
    }

    /// Whether an answer to `request` is stored in memory.
    #[cfg(feature = "test-util")]
    pub async fn holds(&self, request: &Request) -> bool {
        match self.entries.get(&CacheKey::of_request(request)) {
            Some(entry) => !entry.read().await.is_empty(),
            None => false,
        }
    }

    /// The bytes that the finished bodies stored for the address of `request` take.
    #[cfg(feature = "test-util")]
    pub async fn body_bytes(&self, request: &Request) -> u64 {
        let Some(entry) = self.entries.get(&CacheKey::of_request(request)) else {
            return 0;
        };
        let cached_resources = entry.read().await;
        cached_resources
            .iter()
            .filter_map(|resource| match &*resource.body.0.lock() {
                Held::Plain(body) => match &*body.lock() {
                    // Not the capacity: tests give their bodies any.
                    ResponseBody::Done(bytes) => Some(bytes.len() as u64),
                    _ => None,
                },
                Held::Packed(packed) => Some(packed.bytes.len() as u64),
            })
            .sum()
    }

    /// How many requests wait for the body of a stored answer to `request`.
    #[cfg(feature = "test-util")]
    pub async fn waiting_consumers(&self, request: &Request) -> usize {
        let Some(entry) = self.entries.get(&CacheKey::of_request(request)) else {
            return 0;
        };
        let cached_resources = entry.read().await;
        let waiting = WAITING.lock();
        cached_resources
            .iter()
            .map(|resource| {
                waiting
                    .get(&body_address(&resource.body()))
                    .map_or(0, Vec::len)
            })
            .sum()
    }

    /// Like [`construct_response`](Self::construct_response), but additionally
    /// reports the [`ValidationStatus`] of the constructed response.
    #[cfg(feature = "test-util")]
    pub async fn construct_response_freshness(
        &self,
        request: &Request,
        done_chan: &mut DoneChannel,
    ) -> Option<ValidationStatus> {
        let entry = self.entries.get(&CacheKey::of_request(request))?;
        let cached_resources = entry.read().await;
        construct_response(request, done_chan, cached_resources.as_slice())
            .map(|cached| cached.validation_status)
    }

    /// Invalidate cache entries referenced by Location/Content-Location headers, in the partition
    /// of the request, which is that of `skip_key`, its own key.
    pub(crate) async fn invalidate_related_urls(
        &self,
        request: &Request,
        response: &Response,
        skip_key: &CacheKey,
    ) {
        for header_name in &[header::LOCATION, header::CONTENT_LOCATION] {
            if let Some(location_url) = resolve_location_url(request, response, header_name.clone())
            {
                let location_key = CacheKey::from_url(location_url, &skip_key.partition);
                if &location_key != skip_key {
                    self.invalidate_entry(&location_key).await;
                }
            }
        }
    }

    async fn invalidate_entry(&self, key: &CacheKey) {
        if let Some(entry) = self.entries.get(key) {
            let mut guarded_resources = entry.write().await;
            invalidate_cached_resources(guarded_resources.as_mut_slice());
        }
    }

    /// If the value exist in the cache, return it. If the value does not exist, return a guard you can use to insert values in the cache.
    /// If the guard is alive, all other accesses to this function will block.
    #[servo_tracing::instrument(skip(self))]
    pub async fn get_or_guard(&self, entry_key: CacheKey) -> CachedResourcesOrGuard<'_> {
        let guard_or_value = self.entries.get_value_or_guard_async(&entry_key).await;
        if let Ok(value) = guard_or_value {
            let resources = value.write_owned().await;
            touch(&resources);
            return CachedResourcesOrGuard::Value(resources);
        }
        let guard = guard_or_value.unwrap_err();

        if let Some(disk_cache) = &self.disk_cache {
            if let Some(response) = disk_cache.get(entry_key.clone()).await {
                // It is in neither cache now, so a clearing may have missed it.
                let began = response
                    .read()
                    .await
                    .first()
                    .map(|resource| resource.began)
                    .unwrap_or_default();
                let mut guard = Some(guard);
                let inserted = self.clearings.unless_cleared(
                    began,
                    Kept::Answers,
                    |names| entry_key.is_of_sites(names),
                    || guard.take().map(|guard| guard.insert(response.clone())),
                );
                if let Some(guard) = guard {
                    return CachedResourcesOrGuard::Guard(guard);
                }
                if let Some(Some(Err(_))) = inserted {
                    error!(
                        "Cache guard is invalid. This should not happen. Cache will be in inconsistent state."
                    );
                }
                self.count_from_disk(&response).await;
                let response = response.write_owned().await;
                touch(&response);
                CachedResourcesOrGuard::Value(response)
            } else {
                CachedResourcesOrGuard::Guard(guard)
            }
        } else {
            CachedResourcesOrGuard::Guard(guard)
        }
    }
}

/// Marks the stored answers of one address as used now.
fn touch(resources: &[CachedResource]) {
    let now = next_use();
    for resource in resources {
        resource.last_used.store(now, Ordering::Relaxed);
    }
}

/// Returns an writeable entry into the cache or a guard for insertint an entry
/// The guard will block other queries to the cache entry in both cases.
pub enum CachedResourcesOrGuard<'a> {
    /// The value of the resource in the cache.
    Value(OwnedRwLockWriteGuard<Vec<CachedResource>>),
    /// A guard that blocks requests to the cache entry this guard is for.
    Guard(QuickCachePlaceholderGuard<'a>),
}

impl<'a> CachedResourcesOrGuard<'a> {
    /// Insert into the cache according to http spec. The fetch of `response` began at `began`.
    pub fn insert(self, request: &Request, response: &Response, began: Moment) {
        if !pref!(network_http_cache_enabled) {
            return;
        }

        if request.method != Method::GET {
            // Only Get requests are cached.
            return;
        }
        if request.headers.contains_key(header::AUTHORIZATION) {
            // https://tools.ietf.org/html/rfc7234#section-3.1
            // A shared cache MUST NOT use a cached response
            // to a request with an Authorization header field
            //
            // TODO: unless a cache directive that allows such
            // responses to be stored is present in the response.
            return;
        };
        let Ok(metadata): Result<Metadata, _> = response.metadata().map(Into::into) else {
            return;
        };
        if !response_is_cacheable(&metadata) {
            return;
        }
        let expiry = get_response_expiry(response);
        let stale_while_revalidate = get_stale_while_revalidate(&response.headers);
        let cacheable_metadata = CachedMetadata {
            headers: Arc::new(ParkingLotRwLock::new(Serde(response.headers.clone()))),
            final_url: metadata.final_url,
            content_type: metadata.content_type,
            charset: metadata.charset,
            status: metadata.status,
        };
        let body = StoredBody::plain(response.body.clone());
        let stored = StdArc::downgrade(&body);
        response.as_received.when_arrived(move |packed| {
            if let Some(stored) = stored.upgrade() {
                stored.keep_packed(packed);
            }
        });
        let entry_resource = CachedResource {
            request_headers: Serde(request.headers.clone()),
            body,
            aborted: response.aborted.clone(),
            end_unknown: response.end_unknown.clone(),
            metadata: cacheable_metadata,
            location_url: response.location_url.clone(),
            status: response.status.clone(),
            url_list: response.url_list.clone(),
            expires: expiry,
            stale_while_revalidate,
            revalidating: StdArc::new(AtomicBool::new(false)),
            last_validated: SystemTime::now(),
            last_used: AtomicU64::new(next_use()),
            began,
        };

        match self {
            CachedResourcesOrGuard::Value(mut cached_resources) => {
                // Ensure that any existing complete response is replaced by the new
                // complete response if the two responses match according to the fields
                // named in the `Vary` header.
                if response.status == StatusCode::OK {
                    cached_resources.retain(|cached_resource| {
                        cached_resource.status != StatusCode::OK ||
                            !cached_resource.is_done() ||
                            !cached_resource.vary_header_matches(&request.headers)
                    });
                }

                cached_resources.push(entry_resource);
            },
            CachedResourcesOrGuard::Guard(placeholder_guard) => {
                if placeholder_guard
                    .insert(std::sync::Arc::new(TokioRwLock::new(vec![entry_resource])))
                    .is_err()
                {
                    error!("Could not insert into cache");
                }
            },
        }
    }

    /// If the guard is a value, return it as a mut reference. If the guard is a guard, return None
    pub fn try_as_mut(&mut self) -> Option<&mut Vec<CachedResource>> {
        match self {
            CachedResourcesOrGuard::Value(owned_rw_lock_write_guard) => {
                Some(owned_rw_lock_write_guard.as_mut())
            },
            CachedResourcesOrGuard::Guard(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use net_traits::blob_url_store::UrlWithBlobClaim;
    use net_traits::request::{Referrer, RequestBuilder};

    use super::*;

    /// A stored answer whose load was cut short after the cache had chosen it for a request.
    fn cut_short(url: &ServoUrl, status: StatusCode, body: &[u8]) -> CachedResource {
        let mut headers = HeaderMap::new();
        if status == StatusCode::PARTIAL_CONTENT {
            headers.insert(
                header::CONTENT_RANGE,
                HeaderValue::from_static("bytes 0-3/8"),
            );
        }
        CachedResource {
            request_headers: Serde(HeaderMap::new()),
            body: StoredBody::plain(Arc::new(ParkingLotMutex::new(ResponseBody::Done(
                body.to_vec(),
            )))),
            aborted: Arc::new(AtomicBool::new(true)),
            end_unknown: Default::default(),
            metadata: CachedMetadata {
                headers: Arc::new(ParkingLotRwLock::new(Serde(headers))),
                final_url: url.clone(),
                content_type: None,
                charset: None,
                status: status.into(),
            },
            location_url: None,
            status: status.into(),
            url_list: vec![],
            expires: ApproxDuration::from_secs(60),
            stale_while_revalidate: ApproxDuration::zero(),
            revalidating: StdArc::new(AtomicBool::new(false)),
            last_validated: SystemTime::now(),
            last_used: Default::default(),
            began: Default::default(),
        }
    }

    #[test]
    fn the_limit_of_the_memory_cache_fits_the_computer() {
        const MIB: u64 = 1024 * 1024;
        assert_eq!(memory_limit(None), 256 * MIB);
        assert_eq!(memory_limit(Some(1024 * MIB)), 64 * MIB);
        assert_eq!(memory_limit(Some(8 * 1024 * MIB)), 256 * MIB);
        assert_eq!(memory_limit(Some(64 * 1024 * MIB)), 512 * MIB);
        assert!(physical_memory().is_some_and(|bytes| bytes > 64 * MIB));
    }

    fn request(url: &ServoUrl, range: Option<&'static str>) -> Request {
        let mut request = RequestBuilder::new(
            None,
            UrlWithBlobClaim::new(url.clone(), None),
            Referrer::NoReferrer,
        )
        .build();
        if let Some(range) = range {
            request
                .headers
                .insert(header::RANGE, HeaderValue::from_static(range));
        }
        request
    }

    #[test]
    fn the_times_of_a_request_stay_within_their_limits() {
        let url = ServoUrl::parse("https://example.org/").unwrap();
        for (directive, expires, adjusted) in [
            ("max-stale=0", 60, 60),
            ("max-stale=60", 60, 120),
            ("max-stale=18446744073709551615", 60, u64::MAX),
            ("max-age=60", 10, 0),
            ("max-age=18446744073709551615", 60, 0),
        ] {
            let mut request = request(&url, None);
            request
                .headers
                .insert(header::CACHE_CONTROL, HeaderValue::from_static(directive));
            let result = get_expiry_adjustment_from_request_headers(
                &request,
                ApproxDuration::from_secs(expires),
            );
            assert!(result == ApproxDuration::from_secs(adjusted), "{directive}");
        }
    }

    #[test]
    fn an_answer_that_arrives_during_a_trim_stays_counted() {
        let url = ServoUrl::parse("https://example.org/").unwrap();
        let cache = HttpCache::new(HttpCacheAssignment::Private);
        let resource = cut_short(&url, StatusCode::OK, &[0; 100]);
        resource.aborted.store(false, Ordering::Release);
        let body = resource.body.get().expect("a plain body");
        let entry: CacheEntry = StdArc::new(TokioRwLock::new(vec![resource]));
        cache.entries.insert(
            CacheKey::from_url(url, &NetworkPartition::of_nobody()),
            entry.clone(),
        );
        cache.trim(&body, false);
        assert_eq!(cache.held_bytes.load(Ordering::Relaxed), 100);

        std::thread::scope(|scope| {
            // The count stops at this body until the lock is given back.
            let stopped_at = body.lock();
            // As after a load that broke off, which has the cache gone through.
            let trim = scope.spawn(|| {
                cache.trim(&ParkingLotMutex::new(ResponseBody::Empty), true);
            });
            // The third holder of the entry is the count, so it has begun.
            while StdArc::strong_count(&entry) < 3 {
                assert!(!trim.is_finished(), "the cache was not gone through");
                std::thread::yield_now();
            }
            // An answer that the count does not come across.
            cache.trim(
                &ParkingLotMutex::new(ResponseBody::Done(vec![0; 50])),
                false,
            );
            drop(stopped_at);
        });

        assert_eq!(cache.held_bytes.load(Ordering::Relaxed), 150);

        // Somebody is at work on the entry: its bytes cannot be counted, and stay counted.
        let at_work = entry.try_write().expect("nobody else has the entry");
        cache.trim(&ParkingLotMutex::new(ResponseBody::Empty), true);
        assert_eq!(cache.held_bytes.load(Ordering::Relaxed), 150);
        drop(at_work);
    }

    #[test]
    fn a_body_cut_short_after_it_was_chosen_is_not_the_answer() {
        let url = ServoUrl::parse("https://example.org/").unwrap();
        let resource = cut_short(&url, StatusCode::OK, b"");
        let headers = HeaderMap::new();
        assert!(
            create_cached_response(&request(&url, None), &resource, &headers, &mut None).is_none()
        );
    }

    #[test]
    fn a_range_of_a_body_cut_short_after_it_was_chosen_is_not_served() {
        let url = ServoUrl::parse("https://example.org/").unwrap();
        let ranged = request(&url, Some("bytes=1-2"));
        for status in [StatusCode::OK, StatusCode::PARTIAL_CONTENT] {
            // Bytes that could be cut from, so that only the mark keeps them back.
            let resource = cut_short(&url, status, b"some");
            assert!(
                handle_range_request(&ranged, &[&resource], &mut None).is_none(),
                "{status}"
            );
        }
    }
}
