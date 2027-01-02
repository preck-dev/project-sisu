<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The page that a request is for (#1325)

Part of check 19 of [the first process checks what a content process asks for](../process-broker.md).

A request names its page (`pipeline_id`). The network adds up the bytes of the `keepalive` requests of each page, at most 64 KiB at a time, and ends such a request some time after its page is gone. The content process writes the number, so the first process looks at it, for every request that is no navigation (a navigation has the narrower rule of [check 42](717-tab-of-a-request.md)).

| What the request names | What happens |
| --- | --- |
| A page that the constellation put into the process and that is there, or went `RELEASED_GRACE` ago or less | It is passed on as it is. A late beacon counts for its page. |
| A page that went longer ago | It is passed on. A `keepalive` request counts for one page that the first process keeps for the process (the stand-in). The network keeps a list of pages that are gone, by time and at least the last 1,024, and gives no time limit to a request of one that has dropped off it. A shared worker goes on naming the page that made it. |
| A number that the process made and that no page was given under | It is passed on. A `keepalive` request counts for the stand-in. |
| Another number | Refused. |
| No page | Refused if it is a `keepalive` request, else passed on for the stand-in (#2738): the network takes a request without a page for the browser's own, and would answer it out of the browser's part of the cache ([kept apart by site](../kept-apart.md#for-the-network)). The stand-in shares with no page, and has no cookies. The engine's requests all name a page. |

The process makes the numbers of its frames itself, and a frame may ask for something before the constellation has heard of it, so such a number cannot be refused. It cannot count for itself either: a process can make up any number of them. The frame's first `keepalive` requests may therefore count apart from its later ones.

A worker's manager has no namespace of its own, and a service worker's manager is given no page at all (it names the page that registered the worker). No number of theirs is refused; a `keepalive` request for a page that the manager was not given counts for the manager's stand-in, not for the registering page.

No pipeline stands for a stand-in, so when a record is closed the first process tells the network that its stand-in is gone. The network then gives the requests that count for it the same time limit as those of any page that has gone, also the requests that the record no longer remembers.

## What can be added up (#1541)

The network counts a `keepalive` request by the length that its body declares, and the content process writes that and the kind of the request. The first process therefore passes one on only if its kind is the one that script sends (none), its body (if it has one) is not a stream and has a length, and it keeps no more bytes than that length. A navigation is never passed on as a `keepalive` request. The network holds what a `keepalive` body streams to the declared length, adds up each request (also one that follows a redirect, and also when several have the same number), and remembers a page that has gone for at least a minute, however many pages go after it.

Tests: `preck/broker/tests/request_pages.rs`, `preck/broker/tests/request_keepalive.rs`, `components/net/tests/resource_thread.rs` and `http_loader.rs`.
