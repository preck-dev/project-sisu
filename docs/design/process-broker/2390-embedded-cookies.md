<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Cookies of a site that a process shows only embedded (#2390)

Part of [The first process checks what a content process asks for](../process-broker.md). The rule of the engine is in [its own page](../third-party.md).

**Rule.** A cookie message for an address passes, after check 1, only if the process holds a page (or held one a moment ago) that gets the cookies of that address. The page is judged by its own site, the one of the address that the first process put it at or that the network answered it with, and by what the first process noted above it. For a service worker's manager, a page that registered its worker counts. A request that names no page is passed on with its credentials left out unless the same holds. A request that names a page is judged by the network, by that page; a page that was never noted gets no cookies, and a worker's manager, which may name any page, takes cookies only for one that it was given or that registered its worker.

**What it does not close.** A process that shows a site at the top of one tab and in a frame of another may name either page: it has the site's cookies by right.

| Piece taken out | Caught by |
| --- | --- |
| `cookies_of` does not ask for a page that gets the cookies | `check_2390_cookies_only_…` in `preck/broker/tests/embedded_cookies.rs` |
| A request without a page keeps its credentials | `check_2390_cookies_only_…` |
| The page is judged by the address asked for, not its own | `check_2390_a_page_is_judged_by_its_own_site` |
| A worker's manager keeps the cookies for any page it names | `check_2390_a_workers_manager_…` |
