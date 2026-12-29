<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The inventory of the messages of a content process (#1402)

Part of [The first process checks what a content process asks for](../process-broker.md). The numbers of rows F are those of section 6 there.

**The list is a test**, `preck/broker/tests/inventory.rs`. For every channel that a content process holds it names every message, and says one of these: the checks that look at it; that a content process may not send it; the open rows; or why there is nothing to check. The channels that have no list are named, with why, at the head of the test. Each list is also a `match` without a wildcard arm, so a new variant fails the build of the tests. Tests read the design: a row that the list names must not be marked done, each row below must stand at a message, and no channel that the window builds in may be called absent. F21 stands at the painting messages too: a service worker's manager holds that sender unchecked.

**What it does not catch:** a new channel, which has no list until someone writes one (`InitialScriptState` is where to look), and a change to what a gate does with a message (the tests of each check are for that).

## The open rows about other sites, read against the code

| Row | State | What is missing | Issue |
| --- | --- | --- | --- |
| F20 | Open | An identifier that is not a page is not compared with what the sender made: the jobs, clients, workers and registrations of service workers. Routers, ports (checks 64 and 65) and the animation frame providers of workers are held; a refused message about a provider is not counted against the process | #1600 |
| F27 | Open | The namespaces of the threads of a worker's manager are on its record (check 64), but the numbers of its history states and cookie listeners are not held to them | #512 |
| F28 | Open | An "allow" is noted for a window and not for the site that asked, and taking it back is not told to the first process | #513 |
| F30 | Open | The nodes of an accepted accessibility update may graft any tree | #513 |

F25 (a process may name any blob of an origin that it holds) is accepted, and F49 is closed by check 67 ([the page on both](1601-referrers-and-blobs.md)). F17 (a redirect to another site) is closed by #941 ([the page on redirects](941-redirects.md)). F43 (two ways to storage round the gates): the connection to client storage has a gate since #2268 (check 69), and the handle of a cache is still refused.
