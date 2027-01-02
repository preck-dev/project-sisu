<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Storage, the HTTP cache and connections kept apart by site (#2391, with #2126)

**State, 2 January 2027:** a design, built in part. Of [the steps](#the-steps), 1 (#2737: each request has its partition) and 2 to 4 (#2738: the HTTP cache, preflights, texts of `<style>` elements; connections and TLS sessions; HSTS) are built. Cookies, storage and workers are not kept apart by it yet. The code was read on `dev` at `0d0436f9f0`, not run. What is built, the refusal, is in [third-party.md](third-party.md).

**In short.**

- **Two keys, both made by the first process** from what it already notes of each page (`net_traits::third_party::Above`). No key is taken from what a content process says.
- **The network is always kept apart,** whatever the setting for cookies says, in private windows too: cache, preflights, connections and TLS sessions. There is no exception for a site.
- **Cookies and storage of an embedded site are kept apart when `cookies.third_party` is `partitioned`.** `blocked` stays as it is today. A private window always refuses, as today.
- **HSTS gets no key.** A host's own wish is taken and followed only where that host is not embedded. That needs no new file and tells nobody anything.
- **Workers are always apart,** also where the setting or an exception allows embedded sites their cookies (#2126).
- **Nobody's profile has to be converted.** What a site keeps as a site of its own stays where it is, under the name it has.
- **The cost in our recordings is small:** of the 14 sites, one would fetch scripts again that an earlier one had brought, 2.0 % of all script bytes. It is a count, not a time ([below](#what-it-costs)).

## What the others do

From their documents and source, read on 1 January 2027; not tried.

| | Firefox | Chromium |
| --- | --- | --- |
| The key | The site at the top, and whether a page of another site is in between: `(scheme,baseDomain,[port],[ancestorbit])` ([OriginAttributes.h](https://github.com/mozilla-firefox/firefox/blob/main/caps/OriginAttributes.h)) | Three keys, below |
| HTTP cache | By that key | Top site **and** the frame's own site ([network_isolation_key.h](https://github.com/chromium/chromium/blob/main/net/base/network_isolation_key.h)). Navigations of a tab that another site began have a mark of their own, and what has an opaque site is not stored (`HttpCache::GenerateCacheKey`) |
| Connections, TLS sessions, DNS | By that key. Behind a proxy, connections are not kept apart (`privacy.partition.network_state.connection_with_proxy` is off) | Top site and one bit: is the frame of another site ([network_anonymization_key.h](https://github.com/chromium/chromium/blob/main/net/base/network_anonymization_key.h)). Requests with and without credentials have separate connections |
| HSTS | By that key, `http` and `https` counted as one (`nsSiteSecurityService.cpp`) | No key. Followed for navigations of a tab only: [announced for version 137](https://developer.chrome.com/release-notes/137). In the source of today the switch `kHstsTopLevelNavigationsOnly` is off by default, so we do not know who has it |
| Storage, channels, shared and service workers | Origin and that key ([MDN](https://developer.mozilla.org/en-US/docs/Web/Privacy/Guides/State_Partitioning)) | Origin, top site and the bit for a page of another site in between ([storage partitioning](https://privacysandbox.google.com/cookies/storage-partitioning)) |
| Cookies of embedded sites | Kept apart, and given back whole by the Storage Access API or by rules of thumb | Kept apart if the cookie says `Partitioned` |
| A site as its own | No key: what it kept before stays valid | The same |
| What it cost them | Loading 0.09 % to 0.75 % longer up to the 80th percentile, at most 1.32 % at the 85th ([Mozilla](https://blog.mozilla.org/security/2021/01/26/supercookie-protections/)) | 3.6 % more misses, about 4 % more bytes, first contentful paint 0.3 % later ([Chrome](https://developer.chrome.com/blog/http-cache-partitioning)). The second site in the cache's key cost nothing more that they could measure ([explainer](https://github.com/shivanigithub/http-cache-partitioning)) |

The Fetch Standard asks for a key with the top-level site for the cache, the preflights and connections, and leaves a second part to the browser.

## What we have, with its key today

Ordinary and private pages have separate stores throughout (`HttpState`, `StorageThreads`), so "private or not" is not repeated. "Embedded" means embedded in another site, by the rule of [third-party.md](third-party.md#the-rule).

### The network (`components/net`, in the first process)

| What | Where | Key today | On disk in the window |
| --- | --- | --- | --- |
| HTTP cache in memory | `http_cache.rs`, `CacheKey::new`, `CacheKey::from_url` | **Built (#2738):** the partition and the address | no |
| HTTP cache on disk | `disk_cache.rs`, `DiskCache::get`, `store`; `CacheKey::on_disk` | **Built (#2738):** both sites and the address as text | off (`network_http_disk_cache_enabled`) |
| Preflights | `fetch/cors_cache.rs`, `match_headers` | **Built (#2738):** origin, address, credentials and the partition, also for workers | no |
| Connections, also HTTP/2 | `connector.rs`, `Road::client_for`: a client of `hyper-util` for each partition, whose pool goes by scheme, host and port | **Built (#2738):** top-level site, whether embedded, scheme, host, port | no |
| TLS sessions | the same client's `rustls::ClientConfig`, with a store of its own (`Resumption`) | **Built (#2738):** top-level site, whether embedded, server name | no |
| TLS of WebSockets | `http_loader.rs`, `http_network_fetch`: a new configuration for each | shared with nothing | no |
| Places for connections | `connections.rs`, `Target`, `State::shares` | **Built (#2738):** destination site and top-level site; tab | no |
| DNS answers | `door.rs`, `DirectConnector`: asks the system each time. We keep none | the system's | no |
| HSTS | `hsts.rs`, `HstsList::is_secure_for`, `apply_hsts_rules`, `update_hsts_list_from_response`. **Built (#2738):** taken and followed only where the host's site is not embedded ([below](#each-store-and-what-it-becomes)) | host | `hsts_list.json` |
| Cookies | `cookie_storage.rs`, `CookieStorage::cookies_map` | registered domain, then the cookie's own rules. Embedded sites are refused (`http_loader.rs`, `may_use_cookies`) | `cookie_jar.json` |
| Passwords of HTTP sign-ins | `resource_thread.rs`, `AuthCache`; `http_loader.rs`, `auth_from_cache` | origin. Embedded sites are refused | deleted at each start and close |
| Preloads | `fetch/preload_store.rs`, `PreloadStore` | the page | no |
| `blob:` addresses | `filemanager_thread.rs`, `FileStoreEntry::partitions` | origin and `BlobPartition`: **apart already** | no |
| Exceptions for certificates | `connector.rs`, `CertificateErrorOverrideManager` | the certificate: the person's own choice | no |

### Storage, channels and workers

| What | Where | Key today | On disk in the window |
| --- | --- | --- | --- |
| `localStorage` | `components/storage/webstorage/mod.rs`, `environments`, `get_origin_location` | origin | `localstorage.json`, and a folder for each origin named by a UUID made from it |
| `sessionStorage` | the same, `session_data` | tab, origin | no |
| IndexedDB | `components/storage/indexeddb/mod.rs`, `IndexedDBDescription` | origin, name | the window does not turn it on |
| What says where a database lies, and the quota | `components/storage/client_storage/mod.rs`; `StorageKey` in `components/shared/storage/client_storage/mod.rs`, "currently just a tuple origin"; the column `shelves.origin` in `components/vedro/vedro/registry.rs` | origin | the registry's file is there; no site has a database in it |
| Cache API | `components/storage/cache_storage.rs`, `caches_by_storage_key` | `StorageKey`, which is the origin today | in memory only, and not turned on |
| BroadcastChannel | `components/constellation/broadcastchannel.rs`, `ChannelsKey` | origin; for embedded documents also the tab's page | no |
| `storage` events | `constellation.rs`, `handle_broadcast_storage_event` | origin; none to or from embedded documents | no |
| Shared workers | `constellation.rs`, `shared_worker_managers`, `shared_worker_channels` | **origin**. Inside the manager `WorkerKey` has the top-level site, as the page's process gives it (`components/script/sharedworker_manager.rs`) | no |
| Service workers | `constellation.rs`, `sw_managers` (`ServiceWorkerManagerKey`); `serviceworker_manager.rs`, `registrations`; `third_party.rs`, `RegistrantsKey`; `resource_thread.rs`, `CoreResourceManager::sw_managers`, which is written and never read | **origin** | registrations are in memory only; not turned on |

Embedded documents are refused IndexedDB, the Cache API and both kinds of workers today, and have web storage in memory. So the keys by origin alone matter now where the setting is `allowed` or an exception holds, and everywhere once the setting can be `partitioned`.

### What a content process keeps

| What | Where | Key today |
| --- | --- | --- |
| Pictures, web fonts | one `ImageCache` and one `FontContext` for each document (`script_thread.rs`) | the document: nothing to do |
| Compiled scripts | `components/script/boa/runtime/kept_scripts.rs`, `pair` | top-level site and own site: **apart already**. Workers share with nobody |
| Texts of `<style>` elements | `components/script/dom/css/stylesheetcontentscache.rs`, `StylesheetContentsCacheKey` | **Built (#2738):** text, base address, quirks mode, top-level site and own site, in one script thread, while an element uses it |

These two tables and the ones above are the list that #2126 asks for.

## The two keys

### For the network

```rust
/// In `net_traits::third_party`.
pub struct NetworkPartition {
    /// The site in the address field.
    top: Site,
    /// The asking document's own site, if it is embedded in another one.
    inner: Option<Site>,
}
```

| Who asks | `top` | `inner` |
| --- | --- | --- |
| A tab, for its page | the site of the address, **anew for each address of a redirect** | none |
| The page of a tab, for anything | its own site | none |
| A frame, for its page | the top of `Above` | none if `Above::allows(address)`, else the site of the address, anew for each redirect |
| A document in a frame, for anything | the top of `Above` | none if it is not embedded, else its own site |
| A worker | as the page in whose name it asks | the same |
| The browser itself, no page named | a partition of its own, shared with no page | none |
| A content process that names no page | an opaque site of that process ([the stand-in](process-broker/1325-the-page-of-a-request.md)) | its own site |
| A page that was never noted | an opaque site, so shared with nobody | none |

- **The cache and the preflights use the whole key. Connections and TLS sessions use `top` and whether there is an `inner`.** Two embedded sites in one page cannot ask the cache about each other; a connection for each of them too would cost many handshakes. Chromium cuts at the same place.
- **A page of the top site inside another site's frame counts as embedded** (`inner` is then the same site as `top`), as it does for cookies today.
- It is worked out in `main_fetch`, which runs once for each address of a redirect, and is kept in `FetchParams`, **not in `Request`**: a content process writes the request. `main_fetch` first waits for the note of the page (`wait_for_the_note`), which today only requests with credentials do.
- **For a navigation it is worked out twice in `main_fetch`:** at the start, because the HSTS list is asked with it, and again after step 10. The upgrade of insecure requests (steps 5 and 6) and `apply_hsts_rules` (step 10) turn `http:` into `https:` in place, without a redirect, and a `Site` holds the scheme. With the first answer alone, a tab opened by `http://c` would have `http` c as `top` and `https` c as its address: the header by which c renews its HSTS entry would not be taken, and the page would be cached and connected apart from c's other pages. The second answer is the one that stays in `FetchParams`. For a frame it also decides anew whether there is an `inner`.
- **Two places make new `FetchParams` after that and do not pass `main_fetch` again. Both take the partition over from the request they are made for:** step 8.2 of `http_network_or_cache_fetch`, whose new params serve the request that is repeated (`ask_again`) and the one after a sign-in; and `cors_preflight_fetch`, which is given only the request today.
- **A missing partition is never the browser's own.** `FetchParams::new` asks for an `Option<NetworkPartition>`, without a default. `None` means "not worked out yet" and is right only for the two callers that go on to `main_fetch` (`fetch/methods.rs`, and the redirect in `resource_thread.rs`). If the cache, the preflights or the connections meet `None`, they take an opaque site, so the request shares with nobody. The browser's own partition is given only where the request names no page.
- The document's origin is the one that `may_use_cookies` uses, so what checks 7 and 8 of the broker hold a process to holds here too.
- `client.network_partition_key` stays for the standard's steps in script, and the network stops reading it.

### For storage, cookies, channels and workers

The type that `blob:` addresses have already: `BlobPartition`, renamed `Partition` = `Option<Site>`. `None` is the site as a site of its own; `Some(top)` is the site embedded below `top`. The key of a store is the origin and this.

One function in `net_traits::third_party` answers for cookies and storage, in place of `is_embedded`, `cookies_allowed` and `has_storage_of`:

```rust
pub enum Kept {
    /// What the site has as a site of its own: not embedded, or the person allows it.
    AsItsOwn,
    /// Apart, below this site.
    Below(Site),
    /// Refused, as today.
    Refused,
}
```

`Below` only if the setting is `partitioned`, the session is not private, and neither the top site nor the document's origin is opaque. In all other cases the answer is today's.

**Workers ask another function,** `worker_partition(page, origin)`, which looks at `Above` alone and not at the setting or the exceptions.

## Each store, and what it becomes

**HTTP cache.** `CacheKey` gets the partition. `CacheKey::from_url`, with which an unsafe request drops the answers at related addresses, takes the partition of that request, so only that partition's answers go; the Fetch Standard has the same limit. [The limits](../http-cache.md#limits) stay one for all partitions, as that page says already. On disk the key is the text `top inner address`, with spaces between, which no address contains. A key with an opaque site is not written to disk.

**Preflights.** `CorsCacheEntry::network_partition_key` is filled from `FetchParams`. Workers then have a key as well.

**Connections and TLS sessions.** The pool of `hyper-util` cannot take a key of ours: its `PoolKey` is a private pair of scheme and authority. So `Road` holds **one client for each partition**, made when it is first asked for:

- Each client gets a clone of the TLS configuration **with a new `Resumption`**. A clone alone would go on sharing the store of sessions. The verifier, the gate and the limits are shared as they are now.
- At most 64 clients; the one that was used longest ago goes first. That closes its idle connections; requests that are under way keep theirs. A request that shares with nobody gets a client that is not kept, as it would push out another. A change of the proxy drops all of them, as it drops the one client now (XP10). Each comes with a second one that keeps no connection, for the repeat of a request that a closed connection lost (#2786); the two share their store of sessions, and go together.
- Also behind a proxy. Firefox leaves that out; we see no reason to.
- `ConnectionLimits`: the quarter of the places that one destination site may have is counted for each destination **and `top`**. One tab can then no longer fill, or watch, the share that another tab's site has at the same destination. The bound on all connections, and the half for one tab, stay. This closes most of what [connections.md](connections.md#what-a-page-can-learn) has under "Left".

**DNS.** Nothing to key: we keep no answers, and the system's own cache is not ours to divide. A page can go on asking by time whether the computer has looked up a name lately, as in the other browsers wherever the system keeps answers. This is the part of the first criterion that cannot be met without a resolver of our own.

**HSTS.** The list that comes with the browser holds for every request, as now. What a host asks for itself is **taken and followed by one rule**: the partition has no `inner`, and the address is of the site `top`. That is a tab's navigation, or a request of a page that is not embedded to its own site. Requests of the browser itself count too, as now. Every place in `components/net` that asks the list or writes to it goes through one function that is given the partition and the address.

- "No `inner`" alone is not enough: a picture of c in the page of a has none either, and could then leave a mark.
- Today `may_use_cookies` decides what is taken, in `http_network_fetch` and for `process_ws_response` (`takes_cookies`). With `allowed` or an exception it says yes for embedded sites too, and `Kept::Below` must not become another yes. So both places stop asking it for HSTS, and neither the setting, an exception nor `Kept` has a say. (Built: `NetworkPartition::is_of_the_site_of` is the rule. With `network_apart_enabled` off, every request counts as the browser's own, and so for HSTS too.)
- Why not a key, as in Firefox: it would need a new file format, and an embedded site could then still write a mark below each site. With this rule it can neither write nor read.
- What is lost: a page that itself came without encryption, and embeds something by an `http:` address, no longer gets it over TLS because of an earlier visit. On an encrypted page such a request is upgraded or blocked as mixed content before that.

**Cookies.** `CookieStorage` gets a second map beside `cookies_map`: by top site, then as now. A request, its answer, `document.cookie`, `cookieStore` and its listeners use the map that `Kept` names. The messages for cookies name the partition, and the broker passes one only if a page of the process has it. 150 cookies for a host hold in each partition; all partitions together keep at most 3,000, the longest unused go first. The attribute `Partitioned` needs nothing: here every cookie of an embedded site is apart. Passwords of HTTP sign-ins stay refused to embedded sites.

**Storage.** `StorageKey` gets the partition and takes the place of `ImmutableOrigin` in the messages for web storage, IndexedDB, the Cache API and client storage. `StorageKey::serialize` gives the bare origin for `None`, as now, and `https://b.example^https://a.example` for b below a; `^` cannot be in an origin. The registry and the UUID of the folder take that text as they take the origin today. `persist()` of an embedded site is answered with no.

**Channels and `storage` events.** With `Below`, BroadcastChannel goes by origin and top site, so frames in two tabs below one site hear each other. With `Refused` it goes by the page, as now. A `storage` event goes to documents with the same origin and the same partition.

**Workers (#2126).** `shared_worker_managers`, `shared_worker_channels` and `ServiceWorkerManagerKey` get `worker_partition`. So do the places that look pages up by origin for a service worker (`handle_request_from_service_worker_manager`, `ForwardDOMMessage`, `serviceworker_updates.rs`), `RegistrantsKey` in `third_party.rs`, and the broker's record of a manager. `WorkerKey::top_level_site`, which the process gives, goes. An embedded document may start a worker where `Kept` is not `Refused`. Workers are apart even where the cookies are not, because a worker asks the network in the name of the page that started it: one worker for two top sites would carry answers from one partition into the other.

**Texts of `<style>` elements.** The key gets the pair that `kept_scripts.rs` works out (now `Document::sites_to_share_by`). A document without a pair shares with nobody.

## What stays shared, and can be learned

- The system's DNS answers (above).
- The limits that hold for all: the cache's memory and the places for connections. A page can see that something of its own was pushed out, not by whom.
- **Requests with and without cookies of one partition share connections.** The Fetch Standard separates them, and so does Chromium. It tells no site about another, so it is not in the steps. It costs handshakes, and wants a measurement of its own.
- A script thread: the frames of one embedded site in one tab share it across the sites that the tab has shown, while the history keeps those pages ([third-party.md](third-party.md#not-kept-apart)). That is for the process split.
- A tab that goes through another site by a redirect is that site's own page for a moment, with its own cookies. No key helps against that.

## What it costs

**The 14 sites** are those on which the window was measured on both engines ([distance.md](boa-swap/distance.md#6-the-window-on-real-sites)): positions 1, 7, 9, 10, 11, 13, 17, 19, 30, 31, 41, 42, 43 and 50 of the [list](../measurements/compatibility-target-sites.csv). Whole visits to them were not recorded; their scripts were, on 23 December 2026 with those of the other target sites. Counted: a person visits the sites once each, in the order of the list, with an empty cache. How many bytes of scripts does a site need that an earlier site has brought already? Today these could come from the cache, afterwards not. The same content counts as the same script whatever its address, so this is **the most that it can be for scripts**. Bytes are after gzip.

| Sites | With scripts of their own files | All such scripts | Needed again | Sites that need any again |
| --- | ---: | ---: | ---: | ---: |
| The 14 | 10 | 5.6 MB | 0.11 MB, 2.0 % | 1 (position 30: 112 of 616 kB) |
| Positions 1 to 50 | 40 | 40.5 MB | 2.9 MB, 7.2 % | 8 (position 29 alone 1.9 MB) |
| All 200 | 170 | 202.9 MB | 36.5 MB, 18.0 % | 117 |

The list has several groups of sites with the same scripts (positions 66 to 69, for example), which a person hardly visits one after the other, so the last row is far above everyday use.

**Whole visits** are recorded for positions 14, 57, 89 and 100, with every answer. Of 614 answers that may be stored (26.0 MB), 5 were stored by an earlier one of the four: 308 kB, 1.2 %. Of the 88 hosts that the four asked, counted for each visit, 6 had been asked before: at most so many handshakes more.

**Not counted:** pictures, styles and fonts of the 14 sites; what a page and its frames share today within one visit, as the recordings do not say which frame asked; time; and memory for more copies of one answer. The fourth criterion stays open for step 9. The figures of Firefox and Chromium above come from real use and are the better forecast.

## People who have a profile already

The window keeps three things of sites between runs ([data-folder.md](ux/data-folder.md)): cookies, `localStorage` and the HSTS list.

| | What happens at the update |
| --- | --- |
| Cookies and `localStorage` of a site as a site of its own | Nothing. Same file, same folder, same key. Nobody is signed out |
| Those of embedded sites | There are none: they were refused. Who had `allowed` keeps `allowed`, and there an embedded site goes on with what it has as a site of its own |
| The HSTS list | Nothing |
| The HTTP cache, connections, TLS sessions | They end with the window anyway |
| The setting, "User-friendly" | Its usual value becomes `partitioned`, as [first-run.md](first-run.md#71-what-each-mode-sets) has it. Embedded sites begin to keep things, apart for each site. The settings file does not hold a value that equals the usual one, so a person who chose `blocked` by hand is not told apart from one who never looked. The release notes must say it |
| The setting, "Privacy first" | `blocked`, as now |
| Exceptions for sites | Stay, and mean the same |
| servoshell with the disk cache turned on | The cache begins empty. It uses a new table and drops the old one: `DiskCacheMetadata::from` stops the program at a key that is no address |

**Going back to an older version** must not fail either:

- Cookies kept apart are a new field of `cookie_jar.json`, **with `#[serde(default)]`**: without it the file of the version before does not parse, the jar begins empty (`create_public_http_state`), and everybody is signed out. An older version leaves it out when it reads and writes the file: those cookies are lost, and none becomes an ordinary one. They must not go into `cookies_map` under a made-up name.
- The list of embedded `localStorage` is a file of its own, `localstorage-embedded.json`. An older version stops with an error at a name in `localstorage.json` that is no address (`SiteDataManager::site_data`). It leaves the folders of embedded sites lying until the data is deleted at close or the newer version is back.
- An older version takes the value `partitioned` for `blocked`: only `allowed` allows (`settings/window.rs`, `embedded`).

**Clearing.** To clear a site means: what it keeps as its own, what it keeps below others, **and** what others keep below it. Chromium clears the last, not the middle one; a person who clears a site means both. "Cookies and site data" clears all partitions. That and "Cached files" also forget the preflights and the HTTP clients, with their idle connections and TLS sessions (built, #2738: `HttpState::forget_preflights_and_connections`); the HSTS list in memory stays until the browser closes. "Cookies and site data" also forgets the passwords of HTTP sign-ins, and "Cached files" leaves them (built, #2869). The list of sites with data (`SiteDataManager::site_data`) names a pair under both its sites.

**What the network forgets of one site** (built, #2869: `SiteDataManager::clear_site_data` with cookies, `HttpState::forget_sites`; ordinary and private windows each for themselves). A site is named without its scheme, so `http` and `https` go together.

| | Goes | Stays |
| --- | --- | --- |
| HTTP cache, in memory and on disk; preflights | every partition with the site as `top` or as `inner`, and in all others, the browser's own too, what came from the site's addresses: its server could know the browser again by a mark in such an answer (an `ETag`), as by a cookie, and its cookies go everywhere too | what other sites' pages asked of other sites |
| Connections and TLS sessions | the two clients with the site as `top`: its pages, and all that they embed. And every other client that was used for a server of the site (`Clients::asked`), whoever asked. The pool cannot drop one host, so the other servers of such a client see one new connection and handshake | the clients that were never used for a server of the site |
| Passwords of HTTP sign-ins (`AuthCache`) | those for every server of the site, at any port | those for the servers of other sites |
| HSTS | what the site's own hosts asked for | the list that comes with the browser, which says nothing about the person, and what other sites asked for |

- **Why HSTS goes for the site:** its pages can ask their own subdomains by `http:` and see which of them are remembered, and so read a mark that outlives the cookies. And nothing else would end it: the list is written to `hsts_list.json` while the browser runs and at close. After everything is cleared, the window deletes that file, and the engine does not write it again before close, which is why the list may stay in memory until then.
- **Why not all of it:** it protects the person. Without its entry, the next visit by an `http:` address can be read and changed on the way until the site has asked again. That price is paid for the site that the person cleared, and for no other.
- **An open page goes on,** with new connections, and can keep things again by what it asks for after the clearing. To reload such pages is for the window ([SD5](ux/site-button.md#57-the-sites-data)).
- The window's button for one site, "Clear this site's cookies and data" in the panel of the site button (#2876), calls `clear_site_data`.

**What was under way** (built, #2888: `clearings.rs`). Nothing that began before a clearing is stored after it, whether everything was cleared or one site. One number for each kind of window (`Clearings`) goes up with each clearing, which is noted with what it cleared and for which sites. A fetch notes the number on the thread that also clears, before it begins (`FetchContext::began`). Its preflights, the redirects that the network follows for it and a refresh in the background go by the same number.

| Store | What is asked before it stores |
| --- | --- |
| Cookies and HSTS, of WebSockets too | the site of the address that answered |
| HTTP cache in memory, preflights | the two sites of the partition, and that of the address: the rule by which they are cleared |
| HTTP cache on disk | the same, for the moment that the answer in memory was asked for. So one that had left the memory and was not on disk yet is not written either. What comes back from the disk counts from then; a clearing holds the disk cache from before it is noted until the answers are deleted, so none comes back in between |
| Connections and TLS sessions | the same. A request from before that connects after the clearing gets a client of its own, which goes with it: it can carry a cookie that was cleared |

- **The page still gets the whole answer.** Only what would be kept is left out, and only in the stores that were cleared: after "Cached files" the cookie is stored, after "Cookies and site data" the file is.
- **A 304 from before** does not renew an answer that was stored after the clearing. The server is asked for the whole.
- **Not held back:** cookies that a script sets, since an open page goes on. A navigation that is redirected: each address is a fetch of its own, so one that begins after the clearing may store its answer, also if the redirect to it was asked for before. And clearing only the cookies without an expiry, or those of one address by WebDriver, is not noted.

## The steps

Each step is a pull request with its tests, and `dev` is whole after each. **1 comes first. 2, 3 and 4 need only 1, and so does 7 for what is refused or allowed today. 5 and 6 need 1, and 8 needs 5, 6 and 7.** The issue's boxes are ticked by the steps, not by this page.

| | What | Where | Done when |
| --- | --- | --- | --- |
| 1 | `NetworkPartition`, worked out in `main_fetch` and kept in `FetchParams`; `Partition` and `worker_partition`. An engine preference `network_apart_enabled`, on, only so that one build can be measured both ways; it is not in Settings | `shared/net/third_party.rs`, `net/fetch/methods.rs`, `fetch_params.rs` | Unit tests for each row of [the table](#for-the-network), with redirects, a page of the top site inside another one, a sandboxed page, a page never noted. Tests that the preflight, the request repeated by `ask_again` and the one after a sign-in have the partition of the request they belong to, and that `None` shares with nobody. Tests that a navigation by `http:` which is upgraded, by the HSTS list and as an insecure request, in a tab and in a frame, has the partition of the `https:` address |
| 2 | HTTP cache, in memory and on disk; preflights; texts of `<style>` elements | `http_cache.rs`, `disk_cache.rs`, `cors_cache.rs`, `http_loader.rs`; `stylesheetcontentscache.rs` | The tests below; `docs/http-cache.md` says it |
| 3 | A client for each partition, with TLS sessions of its own; places by destination and top site | `connector.rs`, `http_loader.rs`, `connections.rs` | The tests below; a test that the 65th client ends the oldest and breaks off no request; `connections.md` says it |
| 4 | HSTS: a host's own wish taken and followed only where it is not embedded, whatever the setting for cookies | `hsts.rs`, and every caller; for what is taken `http_network_fetch` and `process_ws_response` | The tests below, with `blocked`, `allowed` and an exception |
| 5 | `StorageKey` with the partition through all storage threads and messages; the broker checks it as it checks `blob:` addresses (`has_blob_partition`); clearing. Nothing changes for pages yet: nobody gets `Below` | `shared/storage`, `storage`, `script/dom/storage`, `indexeddb`, `serviceworker/cachestorage.rs`, `preck/broker/src/storage.rs`, `site_data_manager.rs` | A folder written by the version before is read unchanged; a folder written by this one is read by the version before |
| 6 | Cookies apart, with the broker's check | `cookie_storage.rs`, `http_loader.rs`, `websocket_loader.rs`, `resource_thread.rs`, `document.rs`, `cookiestore`, `preck/broker` | The same two for `cookie_jar.json`; the first with a file that lacks the new field, whose cookies are all still there |
| 7 | Workers, channels and `storage` events (#2126) | `constellation.rs`, `sharedworker.rs`, `serviceworker_updates.rs`, `broadcastchannel.rs`, `sharedworker_manager.rs`, `preck/broker` | Closes #2126: with an exception for both of two top sites, the same shared worker address in a frame of each gives two workers; two tabs of one site share one |
| 8 | The value `partitioned`: preference `network_cookies_third_party_partitioned` beside `.._blocked`, which stays true with it, so that code that does not know the new one refuses; the setting, its words, the panel of the site button, the usual value of "User-friendly" | `prefs.rs`, `third_party.rs`, `preck/shell/src/settings`, `first-run.md`, `ux/settings.md`, `third-party.md`, `limitations.md` | In the window: an embedded site signs in, is still signed in after a restart, and is not below another site. **The release notes say** that "User-friendly" goes from refusing embedded sites their cookies and storage to keeping them apart, and that this also holds for a person who chose `blocked` by hand there, who cannot be told from one who never looked ([why](#people-who-have-a-profile-already)): who wants `blocked` has to choose it again |
| 9 | The cost, before and after with one build and the preference of step 1, rounds in turns | a page in `docs/measurements` | Ten sites: 1, 7, 9, 10, 11, 19, 30, 42, 43, 50. One visit each in order, then all again. For each: time until loaded, requests, bytes, new connections and handshakes, memory of the cache. Recorded visits for the time, as live sites change |

Step 5 is the largest by the number of places, step 3 the one with the most risk. Steps 2 to 4 give people the most, as they need no setting: they are worth having before 5 to 8.

### Tests

**Count at the server, not by the clock.** "A page cannot find out by time" holds if the second site's request reaches the server as the first one did, and a test can count that without failing on a busy machine. Each test has `a.localhost` and `b.localhost` in the address field, both with something of `c.localhost`, in one process and in several, and a control: a second visit below the **same** site does use what was kept.

| Kind | The server must see |
| --- | --- |
| HTTP cache: a picture, a script, a frame's page, a preload | the request again below b |
| HTTP cache: a frame of c and a frame of d below a | the same address asked by each |
| Preflights, from a page and from a dedicated worker | `OPTIONS` again below b |
| Connections, HTTP/1.1 and HTTP/2 | another connection below b, and another for c's own frame than for the page's picture from c. The same for a preflight and for the request after a sign-in |
| TLS sessions | a full handshake below b after the connection of a has closed |
| Places for connections | with c's share below a filled, a request to c below b goes out at once |
| HSTS, taken | c below a sends the header, as a picture, as a frame and for a WebSocket, each with `allowed` too; then c is opened by `http:` in a tab: the request comes without encryption. And the other way: c is known, is opened by `http:` in a tab, comes over TLS and sends a new `max-age`, which is taken (with `max-age=0`, the next `http:` request comes without encryption) |
| HSTS, followed | c visited in a tab and asked by `http:` in a page without encryption: the request comes without encryption; c typed into the address field: over TLS |
| Cookies, each kind of storage, channels, workers | what was kept below a is not there below b, nor in c's own tab; it is there below a after a restart |

**Web platform tests** to watch: `fetch/http-cache/split-cache.html`, `fetch/connection-pool/network-partition-key.html`, `cors/preflight-cache-partitioning.sub.window.js`, `IndexedDB/idb-partitioned-*`, `cookies/partitioned-cookies/`, `FileAPI/BlobURL/cross-partition*`.

## Not part of this

- The Storage Access API, and rules of thumb that give an embedded site its own cookies back. Until then the person makes an exception for the site.
- `SameSite`: `cookie.rs` does not check it at all yet. When it does, a cookie that says `Lax` or `Strict` is not taken from an embedded site.
- A mark in the cache for navigations that another site began, as in Chromium.
- A SOCKS user name for each top site, so that a proxy such as Tor uses separate ways. Step 3 makes it possible.
