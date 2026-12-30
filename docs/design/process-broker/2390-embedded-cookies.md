<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Cookies of a site that a process shows only embedded (#2390)

Part of [The first process checks what a content process asks for](../process-broker.md). The rule of the engine is in [its own page](../third-party.md).

**Rule.** A cookie message for an address passes, after check 1, only if the process holds a page (or held one a moment ago) that gets the cookies of that address by what the first process noted above it. A request that names no page is passed on with its credentials left out unless the same holds. A request that names a page is judged by the network, by that page; a page that was never noted gets no cookies.

**What it does not close.** A process that holds a page of a tab and a frame of another site may name either: it has the first one's cookies by right. The rule asks for a page of no particular site above which nothing is, so a process that shows the page of one tab, and another site only in frames, passes for the cookie messages of the second; with a process for each site an honest process is not of that kind.

| Piece taken out | Caught by |
| --- | --- |
| `cookies_of` does not ask for a page that gets the cookies | `check_2390_…` in `preck/broker/tests/embedded_cookies.rs` |
| A request without a page keeps its credentials | `check_2390_…` |
