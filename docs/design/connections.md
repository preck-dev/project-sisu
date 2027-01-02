<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Design: who gets a connection

The code is `components/net/connections.rs`. Issues [#743](https://github.com/preck-dev/project-sisu/issues/743) and [#847](https://github.com/preck-dev/project-sisu/issues/847).

## The bounds

`total` is the smallest of 256 and an eighth of the limit on open files, and at least 16.

| Bound | Size | Why |
| --- | --- | --- |
| All connections | `total` | The descriptors and memory of the first process. |
| One destination site, for each site in the address field | a quarter | One site leaves room for the others, and a page neither fills nor watches the share that the page of another site has there. |
| One tab | a half | One page leaves room for the other tabs, however many sites it asks. |
| Kept for the pages of tabs | an eighth of `total` | What the person asks for does not wait for what pages do. |

A connection that finds no place waits. While something waits, connections are closed: first idle ones, the longest idle first, then those whose requests are all of pages that have been gone for 3 seconds (so that `sendBeacon` and `keepalive` can arrive). A download is not counted as a request of its page. If that is not enough for one that only the bound on all connections holds back, busy connections of a tab or a destination site that is over its share are closed, only as many as it is over, the oldest first and those of a download last. One that also carries requests of other tabs is closed for this only if each of those tabs is over its share too. A fetch that is cut off in any of these ways ends in a network error.

## How a connection counts

A connection counts for the tab that asked for it to be made, until it closes. The pool may later hand it to a request of another tab; it still counts for the first one. While another tab's request is on it, it also counts for that tab's share when it is decided what is over (not when it is decided whether that tab may open one more). It counts for one site, the destination of the first request, also behind a proxy. What no tab is named for (a service worker) counts for the site of its origin.

A tab is the whole of it: its frames and its workers, dedicated and shared, included (a shared worker counts for the tab that made it). A frame cannot take more by asking from another origin.

A tab or a site can be over its share: the connections made for the page of a tab are held to none, and the pool may use them again for other requests. A navigation that became a download gets its place as a page does, but from then on it is no page: what is over a share may be closed, the download with it. A tab stays over its share for as long as nobody waits.

## The page of a tab

A request for the top document of a tab (a typed address, a bookmark, a link, Back, Reload, and also a navigation that the page itself starts) is held to neither share and may take the places that are kept. A frame that navigates is not such a page. When every place is taken and none is idle, a busy connection is closed for it and the fetches on it end in a network error: first one that is over a share, then the oldest that is not for the page of a tab, then the oldest of those that are, and a download that is within its share last. A connection that has only just become idle is waited for, but not for longer than about a third of a second.

## Setting up

TCP, the tunnel through a proxy and the TLS handshake (for a WebSocket also the answer to its opening request) must be done within twice `network_connection_timeout` (30 seconds) of getting a place. A handshake that is cut off is tried once more, within the same time, the wait for a second place included. There is no limit on how long an answer may take after that.

## What a page can learn

A shared bound that a page can fill lets it see when another one opens a connection: it takes all places but one and watches how long its own requests wait ([XS-Leaks: connection pool](https://xsleaks.dev/docs/attacks/timing-attacks/connection-pool/)).

- **Chromium** had one limit of 256 for a profile. The XS-Leaks wiki says that from version 145 it [randomizes the capacity](https://xsleaks.dev/docs/defenses/secure-defaults/randomized-capacity/) above that, so that a page cannot tell when the pool is full.
- **Firefox**: we found no defence; Mozilla was asked for its position ([mozilla/standards-positions 1299](https://github.com/mozilla/standards-positions/issues/1299)).
- **Here, done:** when others wait, one tab is brought back to half of the places (but for the pages of tabs themselves and for connections that the request of a tab within its share is on), so it cannot keep all of them but one by itself. It can still be over its half while nobody waits, and then sees that another one starts to wait by losing a connection.
- **Here, done:** the share of a destination is counted for each site in the address field, and idle connections and TLS sessions are found only by pages of the same one ([kept-apart.md](kept-apart.md), #2738). There is one HTTP client for each site in the address field and another for what is embedded below it, at most 64; the one that was used longest ago goes first.
- **Left:** two tabs of one site share what they may have at a destination, so one can make the other wait there, and see that it connects. And two tabs of one site together (a page and a window that it opened) can keep the others out, because their shares add up to more than the others have. Closing this needs a capacity that varies as in Chromium.
