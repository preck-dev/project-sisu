<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The animation frame providers of workers are held to their page (#1600)

A dedicated worker that asks for animation frames is registered in the constellation under a number
that its process wrote. The page that the message is sent for is the sender's own (check 13).

`RegisterWorkerAnimationFrameProvider`, `UnregisterWorkerAnimationFrameProvider` and
`ChangeWorkerAnimationFrameProviderState` replace, remove or set going a provider only if they are
sent for the page that registered it. Otherwise the constellation ignores the message with a
warning.

**The gate counts what it refuses.** The constellation does not know which process sent a message:
a shared worker's manager sends for pages of other processes. The gate does, so it notes the
workers that a process has registered, each with its page. It refuses, and counts against the
sender:

* a message that sets going or removes a provider of a worker that the process did not register for
  that page;
* a registration of a worker that another process has registered;
* a registration of a worker that the process has registered for another of its pages (the
  constellation keeps the first, so noting the second would lose count of it);
* a registration beyond 256 workers of one page at a time
  (`MOST_ANIMATION_PROVIDERS_OF_A_PAGE`), or 4,096 of all pages of the process
  (`MOST_ANIMATION_PROVIDERS_OF_A_PROCESS`).

The refusal does not end a process (check 50). The numbers of a process are free again when it
removes the provider, when the constellation takes the page from it and when it ends. Messages that
are read late, of an ended process or of a page that has just gone (`RELEASED_GRACE`), are not
refused for their number, unless another process has it, or the process has it for another of its
pages. Such a registration is not noted.

Code: `preck/broker/src/animation_providers.rs`, `constellation::check`, and
`components/constellation/animation_providers.rs`. Tests:
`preck/broker/tests/animation_providers.rs`, the unit tests of the constellation's module and
`components/servo/tests/multiprocess/animation_providers.rs` (honest workers are refused nothing).
