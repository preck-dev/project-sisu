<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A request body that stops coming (#1423)

The body of a request is written by the process that made it, one chunk for each time the network asks. The first process waited for the next chunk without a limit, so a page, or a content process that has been taken over, could make a request hold its connection and the part of the body that had come for as long as it liked.

## The rule

| What happens | The request |
| --- | --- |
| Nothing more of the body comes for `network_request_body_timeout` (300 seconds) | ends as a network error, also when the server has begun to answer. The connection and what was held of the body are let go |
| The body comes slowly, but something comes within that time each time | goes on, however long it takes |
| The page ends (its tab is closed, its frame is removed) | is cancelled at once, as any fetch of the page is |
| The process ends | ends at once: the channel of the body closes |

The time is that of the process only: it runs while a piece is asked for and has not come. The next one is asked for only when the connection has taken the last one ([the page on the pieces of a body](2845-pieces-of-a-streamed-body.md)), and the time stands until then, so a server that takes the body slowly does not count against the process.

A page that streams a body and means to be silent for more than 5 minutes (a channel that is kept open for later messages) has its request ended.

The wait is watched by a task of its own (`watch_for_a_stalled_body` in `components/net/http_loader.rs`), not by the body that is given to hyper: hyper does not read that body while a connection is being made or an HTTP/2 window is full, and a body that is collected first (one with a source, such as a `Blob`) is not given to hyper before it is whole.

## What Chrome and Firefox do

Read in their source in December 2026, not measured.

- **Chromium** has no time limit for a request body that stops coming: `services/network/chunked_data_pipe_upload_data_stream.cc` waits for the pipe, and neither it nor `net/http/http_stream_parser.cc` starts a timer. It streams a body over HTTP/2 and HTTP/3 only ([its description](https://developer.chrome.com/docs/capabilities/web-apis/fetch-streaming-requests)).
- **Firefox** has one over HTTP/1.1: a request that has no answer yet ends when nothing has been written to the connection for `network.http.response.timeout`, 300 seconds (`nsHttpConnection::ReadTimeoutTick`). That covers a body that stops. Over HTTP/2 it has no such limit for one stream (`Http2Session::ReadTimeoutTick` pings the connection). It streams a body over HTTP/2 and HTTP/3 only, since Firefox 162.

Both leave a silent upload over HTTP/2 to the server. Here the limit holds for every version of HTTP, because what it protects is the first process, and the time is Firefox's.

## Tests

- `components/net/tests/broken_uploads.rs`: a stall of a collected body, of a streamed one, and after the answer has begun, over HTTP/1.1 and over HTTP/2; a slow body of each kind that is whole.
- `components/net/http_loader.rs`: what waits for the chunks does not keep the copy of the body that the developer tools are given. It lasts as long as the process keeps its sender, so a silent process would keep the copy.
- `components/servo/tests/multiprocess/stalled_uploads.rs`, from a page, with several processes: a stall, a slow upload, a tab that is closed, a frame that is removed, a process that is killed.
