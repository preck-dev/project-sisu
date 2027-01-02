<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The pieces of a streamed request body (#2845)

A body that a page streams (one without a source) comes from its process in pieces, one for each time the network asks. So does a body with a source (text, a `Blob`) that is too large to be collected (#2877). The network used to ask for the next piece as soon as one had come, into a queue without an end: with a slow server the first process held all that the page gave.

## The rule

| What | Limit |
| --- | --- |
| Pieces of one request that wait in the network or are asked for | 1. The next is asked for when the connection has taken the last |
| Size of one piece, of any body | 256 KiB (`BODY_PIECE_LIMIT`); the page's process cuts a larger chunk |
| The place of one tab that no other tab can take | 1 piece |
| Shared pieces of one content process, over all of its requests | 256, so 64 MiB (`BODY_PIECES_OF_A_PROCESS`). A piece counts until the connection lets go of its bytes. A request beyond that is asked for its next piece when another one's is gone |
| Shared pieces of one tab | 128 (`BODY_PIECES_OF_A_TAB`) |
| A body with a source that is collected whole | at most 16 MiB (`COLLECTED_BODY_LIMIT`), and 64 MiB of them for each process (`COLLECTED_BYTES_OF_A_PROCESS`), counted until the connection lets go. A `keepalive` body that is collected: 64 KiB |
| A body that is larger, or finds no room to be collected | goes out a piece at a time with its declared length, under the limits above. It is not refused and does not wait to be collected |
| A body longer than it may be, or shorter than declared where it goes out in pieces | the request ends in a network error |
| A piece, or the end of the body, that nobody asked for; a piece that is too large | refused and counted against the process, and the request ends in a network error. A body that was whole already stays so |
| The answer that was asked for when the time limit of a silent process passed or the fetch ended, and comes after that | refused, not counted. The room is free at once |
| A body that the page gave up, or that was refused | not asked for again |

In one process all tabs share these limits, and each tab has its own place and its share. The places of the tabs come on top of the 256, one for each tab that sends a body. Of a body the developer tools are given at most 16 MiB.

A tab with the windows that it opened can take all shared places and keep them, with silent bodies or with a server that reads nothing. Every other tab still sends its bodies, one piece at a time. A silent body ends after `network_request_body_timeout` (see [a body that stops coming](1423-request-body-that-stops.md)).

## A server that answers and reads no more (#2877)

The fetch gives the page the answer when all of the body has been taken. If the answer has come and a piece then waits `network_request_body_timeout` for the connection to take it, the rest of the body is given up and the page gets the answer. The connection is closed when the answer's body has come, or at the latest after the same time again: over HTTP/1.1 nothing else ends such a request, and over HTTP/2 hyper offers no way to reset one stream that waits for the server's window. So the other requests on that HTTP/2 connection fail with it.

Not covered: a server that never answers and reads nothing keeps the request until the page ends it, as before. A body that fits into what the connection holds counts as taken, and its connection stays as long as the server keeps it. A server that sends a large answer while it reads a large body is read only when the body has been taken, as for a streamed body before; with more than 16 MiB of a body with a source, that is now so too.

The network asks through a channel that the page's process reads. With the processes split the first process puts a channel of its own in between, which it reads at once, so that the network never waits for the process (`replace_body_stream` in `preck/broker/src/resource.rs`, check F31). No lock is held while an ask is sent.

## Tests

- `components/net/http_loader.rs`: one piece at a time and the limit of a process; a body whose writer goes; what is refused and counted; the share and the own place of a tab; the limits of a collected body; the room of a piece that the connection holds; a fetch that ends; the developer tools' limit.
- `components/servo/tests/large_uploads.rs`: many uploads over HTTP/2 to a server with large windows that reads nothing; a tab with silent bodies beside another tab.
- `components/servo/tests/large_uploads.rs` (one process) and `components/servo/tests/multiprocess/streamed_uploads.rs` (several): 200 MiB to a server that reads nothing for a while, over HTTP/1.1 and HTTP/2. The page is asked for at most 48 MiB until the server reads, and all of the body arrives in order.
- `components/net/tests/broken_uploads.rs`: a server that answers early and reads no more, over HTTP/1.1 and HTTP/2, and one that reads slowly; 2 GiB with a declared length.
- `components/servo/tests/large_uploads.rs`: a `Blob` too large to collect, sent again after a redirect.
