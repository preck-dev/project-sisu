<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The animation frame providers of workers are held to their page (#1600)

A dedicated worker that asks for animation frames is registered in the constellation under a number
that its process wrote. The page that the message is sent for is the sender's own (check 13).

`RegisterWorkerAnimationFrameProvider`, `UnregisterWorkerAnimationFrameProvider` and
`ChangeWorkerAnimationFrameProviderState` replace, remove or set going a provider only if they are
sent for the page that registered it. Otherwise the message is ignored with a warning.

**Not covered:** such a message is not counted against the process, which #1600 still asks for. The
constellation does not know which process sent it: a shared worker's manager sends for pages of
other processes, so counting against the page's process could end one that did nothing. It needs the
gate, which knows the sender, to know whose worker a number is. A process that holds several pages
is one sender for all of them.

Code: `components/constellation/animation_providers.rs`, with its tests.
