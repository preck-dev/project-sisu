<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The pieces of a streamed request body (#2845)

A body that a page streams (one without a source) comes from its process in pieces, one for each time the network asks. The network used to ask for the next piece as soon as one had come, into a queue without an end: with a slow server the first process held all that the page gave.

## The rule

| What | Limit |
| --- | --- |
| Pieces of one request that wait in the network or are asked for | 1. The next is asked for when the connection has taken the last |
| Size of one piece | 256 KiB (`BODY_PIECE_LIMIT`); the page's process cuts a larger chunk of its stream |
| Pieces of one content process, over all of its requests | 256, so 64 MiB (`BODY_PIECES_OF_A_PROCESS`). A piece counts until the connection lets go of its bytes. A request beyond that is asked for its next piece when another one's is gone |
| Pieces of one tab, out of those of its process | 128 (`BODY_PIECES_OF_A_TAB`) |
| A piece, or the end of the body, that nobody asked for; a piece that is too large | refused and counted against the process, and the request ends in a network error. A body that was whole already stays so |
| The answer that was asked for when the time limit of a silent process passed or the fetch ended, and comes after that | refused, not counted. The room is free at once |
| A body that the page gave up, or that was refused | not asked for again |

In one process all tabs share one limit of 64 MiB, and each tab has its share of it. A body with a source (text, a `Blob`) is collected whole as before, and the limits above do not bound it. Of a streamed body the developer tools are given at most 16 MiB.

A piece counts from when it is asked for, so a tab that holds 128 streamed uploads open and silent holds up its own 129th, as does one whose 128 pieces wait in connections to a server that reads nothing. A silent one ends after `network_request_body_timeout` (see [a body that stops coming](1423-request-body-that-stops.md)).

The network asks through a channel that the page's process reads. With the processes split the first process puts a channel of its own in between, which it reads at once, so that the network never waits for the process (`replace_body_stream` in `preck/broker/src/resource.rs`, check F31). No lock is held while an ask is sent.

A server that answers before it has read the body, and then neither reads nor closes, leaves the request waiting until the page ends it (issue #2877).

## Tests

- `components/net/http_loader.rs`: one piece at a time and the limit of a process; a body whose writer goes; what is refused and counted; the share of a tab; the room of a piece that the connection holds; a fetch that ends; the developer tools' limit.
- `components/servo/tests/large_uploads.rs`: many uploads over HTTP/2 to a server with large windows that reads nothing; a tab with silent bodies beside another tab.
- `components/servo/tests/large_uploads.rs` (one process) and `components/servo/tests/multiprocess/streamed_uploads.rs` (several): 200 MiB to a server that reads nothing for a while, over HTTP/1.1 and HTTP/2. The page is asked for at most 48 MiB until the server reads, and all of the body arrives in order.
