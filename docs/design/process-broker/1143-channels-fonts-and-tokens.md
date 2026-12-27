<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Channels, fonts and file tokens: three small points (#1143)

Part of [the checks of the first process](../process-broker.md). No new check.

**A channel that the router cannot watch.** On Unix the router adds a channel with `epoll_ctl`, which fails when the user has no watch left (`fs.epoll.max_user_watches`) or there is no memory. The router called `unwrap` on the error, which ended its thread and with it every route of the process. It now drops the callback of that route alone, which its owner sees as at the end of a channel, writes a line, and goes on; `ipc-channel` closes the receiver, so a sender gets an error (topic `receiver-refused` in the fork's `PRECK.md`). Test: `preck/broker/tests/watch_limit.rs` (Linux), where a `seccomp` filter gives the kernel's answer at the limit. macOS was not looked at.

**The painting channel of a service worker manager** has had its process's group since #1450: see [the page on the groups of the router](1450-groups-of-the-router.md).

**A font instance that the painter does not know** draws nothing. WebRender numbers the keys that it makes itself, for the fonts and instances that it shares, from 1. They were in the namespace of the painter's own keys, so such an instance could be taken for a shared one of the same number. The shared keys now have a namespace that is no painter's (`SHARED_FONT_NAMESPACE`). Test: `an_instance_that_the_page_never_added_draws_nothing` (`components/paint/font_resources.rs`).

**A file token of a shared worker manager that did not start** (check 24). The claim on a `blob` URL is the manager's from before its process is started. If the manager does not start, or the request cannot be sent to it, the first process takes the claim back (`files::take_back_claim`) before it closes the manager's record, and the token is revoked when the request is dropped. Before, the revocation went to the closed record's gate, which drops it. Test: `check_24_a_claim_of_a_manager_that_did_not_start_is_revoked` (`preck/broker/tests/identifiers.rs`); the two places in the constellation that call it have no test.

**What this does not do.** A manager that starts, takes the request and ends later keeps what any content process that ends keeps: its tokens are not revoked.
