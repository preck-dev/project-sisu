<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The groups of the router (#1450)

Part of [the checks of the first process](../process-broker.md). What the router does with an unfinished message is on [the page on unfinished messages](645-unfinished-messages.md).

**The rule.** A channel of the first process that a content process (or a worker manager that is a process) writes into, and that the router reads, is in that process's group (`ProcessRecord::router_group`). A channel without a group shares the default group with all others without one.

| Channel | Where the group is set |
| --- | --- |
| Painting | `paint::gate` (`CrossProcessPaintApi::new_checked`) |
| A request body's chunks, a WebSocket's actions | `http_loader.rs`, `websocket_loader.rs`, from the number that the gate writes into the request. For a navigation's carried body that is the writer's, and the first process writes the body that it kept over the request's (`report_unreadable`) |
| The developer tools: one channel for each content process and each shared worker manager, no longer one for all | `Constellation::process_to_devtools_callback` (`admit_callback`) |
| The handle of a cache | the cache thread, in the group of `OpenCache`'s `writer`. No content process is given one today (F43); the gate of the handle must write it (section 6.0a of `../process-broker.md`) |
| The handle for the body of an opaque response | `ChannelFetchTaskTarget`, in the group of the request's `unreadable_report`. A request with the mark that asks for this handle would name the asking process there, a navigation with another process's body too (`report_unreadable`); the gate takes the mark off today |
| A service worker manager's channel to painting | `new_checked` |

A service worker manager's painting channel applies **no rules**: it sets the group and nothing else. A gate for it is still F21 (its channel to the constellation has a gate since [#1307](1307-service-worker-manager.md), which reads it on a thread of its own), and so is what a page hands to a service worker's scope (`ScopeThings`): its channel to the developer tools stays in the group of that page's process. The route on the router of one process's answers (`answers.rs`) needs no group: nobody else uses that router.

**One without a group cannot be made by accident.** The `Style` check runs `etc/ci/check_router_groups.py`: every place outside `components/script` that makes a route or a set of receivers without a group, also under another name of the two types (`type`, `use .. as`), needs a line in `etc/ci/router_groups_allowed.txt` with the number of places and the reason. It reads words, so the truth of a reason is for the review.

**Tests** (Linux): `preck/broker/tests/router_groups.rs`. One process leaves more messages unfinished than a group may have, in callbacks, relayed senders and cache handles; the other process's three are still read. The answers to `open` and to a `has` after it come in that order. The check's `--self-test` plants routes without a group.

**What this does not do.** A channel that a thread reads by itself has no group; the channel to the Bluetooth thread is the first process's own sender in every content process.

See also [three small points on channels, fonts and file tokens (#1143)](1143-channels-fonts-and-tokens.md).
