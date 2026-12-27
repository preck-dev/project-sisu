<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The number of a request is used once (#1519)

A content process names its requests by numbers of its own, and `Cancel` names them by those numbers, the first process's cancel of a closed page too.

- **The first process checks that a new number is new.** A `Fetch` or `FetchRedirect` whose number the process has or had is refused and counted (check 19). The engine makes a new number for every request that it sends: each redirect of a navigation has its own, and so has each new connection of an `EventSource`.
- **What the record knows.** The last `MOST_REQUESTS` numbers, and every request that the network still has, however many came after it: the callback that the first process puts into a request holds the number until the network drops it. There are no more of these than the descriptor budget allows. The close cancels all of them.
- **What it forgets.** A number whose request is over and that `MOST_REQUESTS` others came after. A record that kept every number would grow for as long as its process runs.
- **The network.** Each fetch has a listener of its own, and a `Cancel` of a number goes to every fetch that has it.

Tests: `preck/broker/tests/request_numbers.rs`, the unit test of `components/net/resource_thread.rs`, and in the engine `components/servo/tests/multiprocess/request_numbers.rs`.
