<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# No service worker while they are switched off (#1610)

Check 62 of [the first process checks what a content process asks for](../process-broker.md).

While the preference `dom_serviceworker_enabled` is off, the first process registers, unregisters and looks up no service worker: it refuses each such message of a content process and counts it, and so starts no process for the workers of an origin. It goes by its own preference. With the preference on nothing changes.

An honest page does not ask while the preference is off, because it has no `navigator.serviceWorker`.

With a single process there is no such gate, and pages and the preference are in the same process.

## Tests

`check_62_no_service_worker_is_started_while_they_are_off` in `preck/broker/tests/rules.rs` has the rule. `components/servo/tests/multiprocess/service_workers_off.rs` shows that no process is started, and that one is with the preference on.
