<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Cookies of a site that a process shows only embedded (#2390)

Part of [The first process checks what a content process asks for](../process-broker.md). The rule of the engine is in [its own page](../third-party.md).

**Rule.** A cookie message for an address passes, after check 1, only if the process holds a page (or held one a moment ago) that gets the cookies of that address. The page is judged by its own site, the one of the address that the first process put it at or that the network answered it with, and by what the first process noted above it. For a service worker's manager, a page that registered its worker counts. A request that names no page is passed on with its credentials left out unless the same holds. A request that names a page is judged by the network, by that page; a page that was never noted gets no cookies, and a worker's manager, which may name any page, takes cookies only for one that it was given or that registered its worker.

**Storage.** A message for web storage, IndexedDB, the Cache API or the storage manager is refused, after the check that the process holds the site, if the process shows that site in embedded documents only. A process that shows no page of the site is not refused: a worker may run after its pages have closed. Channels and workers need no check of the process's word: the first process puts an embedded document's BroadcastChannel apart and refuses it shared and service workers, by what it noted of the page.

**`blob:` URLs.** The message that makes or revokes one says for which site in the address field, or for none. It passes only if a page of the process is below that site; none, only if the process does not show the URL's site in embedded documents only. A request for one names a page: none or a tab's page on the same condition, another only if the process may speak for it (a navigation is check 8's). The network then answers by what was noted of that page. A revocation for a site below which the URL cannot be read leaves it alone. Which pages a URL is open to is asked by the first process alone, for a [new tab at it](../third-party.md#a-new-tab-at-a-frames-blob-url-2450): from a content process the question is refused. A bound holds the pages that are gone and still noted (16,384); one that is forgotten is refused.

**What it does not close.** A process that shows a site at the top of one tab and in a frame of another may name either page: it has the site's cookies and storage by right. Messages that name a blob by its number go by its origin alone (F25, accepted).

| Piece taken out | Caught by |
| --- | --- |
| `cookies_of` does not ask for a page that gets the cookies | `check_2390_cookies_only_…` in `preck/broker/tests/embedded_cookies.rs` |
| A request without a page keeps its credentials | `check_2390_cookies_only_…` |
| The page is judged by the address asked for, not its own | `check_2390_a_page_is_judged_by_its_own_site` |
| A worker's manager keeps the cookies for any page it names | `check_2390_a_workers_manager_…` |
| `storage_of` does not ask whether only embedded pages show the site | `check_2390_no_storage_…` |
| A `blob:` URL is made for any site in the address field | `check_2390_a_blob_url_…` |
| A request for a `blob:` URL names any page | `check_2390_a_blob_url_…` |
| A `blob:` URL is revoked for any site in the address field | `check_2390_a_blob_url_…` |
| A content process may ask which pages a `blob:` URL is open to | `check_2390_a_blob_url_…` |
| The file manager revokes a URL that is not open to the asker's site | `test_blob_urls_are_apart_…` |
| The record of a content process, a shared worker's manager or a service worker's manager of a private window is not told so (`admit` and `admit_worker` take it as an argument) | `test_every_process_of_a_private_window_has_a_private_record` |
| The first process lets an embedded document's message to a service worker, service worker job or shared worker connection through | `test_the_first_process_refuses_an_embedded_document_the_workers_of_its_site` |
