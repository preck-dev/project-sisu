<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# An answer that is cut ends in an error (#1656)

Part of [the checks of the first process](../process-broker.md).

**What happens.** An answer to a fetch passes two channels of the first process before it is written into the process's sender: the network writes into the first, which the callback that watches the answer reads (`resource::watching`), and that callback writes into the second, which the process's router reads (the route of `generic_channel/answers.rs`). If one of them closes before the end of the answer was read, nothing else would end the fetch: a content process has one sender for all its fetches and does not see the channel close. So the reader ends it: a network error in place of the response, if the process has none, and `BrokenOff` as the end.

It is a guard. The cause that was found, a channel taken as ended while messages still waited in it, is mended in `ipc-channel` (topic `early-end` in its `PRECK.md`).

| Where the channel closes | Who ends the fetch |
| --- | --- |
| The network's, at any point | The callback that watches, when the router drops it. It knows the request's number, so also when nothing had come. |
| The second, after the response or the word that the request was passed on (`Accepted`) | The route, when the router drops it |
| The second, before both | Nobody: the route cannot know which request it was. A fetch thread asks for `Accepted`, which is the first thing written into that channel. |

**A navigation that was taken away** (a redirect to another site, [the page](941-redirects.md)) is not ended: its page is another process's now, and an error would be shown in the old one. The callback says so to the route with a second `Accepted`, which the route does not pass on.

**Tests:** `preck/broker/tests/cut_answers.rs`.
