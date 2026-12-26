<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Addresses in the first process's lines (#2018)

What the first process writes to standard error is kept by terminals, logs and bug reports. So no line that the broker or the constellation writes there by default holds an address, a host or an origin of a page, from any window. This note covers those two only: lines from elsewhere in the browser can still name an address (#2018 stays open for them).

- A worker's manager is labelled with its kind: `SharedWorkerManager`, `ServiceWorkerManager` (`preck_broker::worker_manager_label`).
- A refusal is written with its process, channel and message, and without its reason. A reason quotes what the process asked for, so none is written, also one that quotes nothing today.
- The reason is still kept with the refusal in memory, for tests (`Refusal::line`, `trail::refusals`).

For developers and tests, `PRECK_BROKER_ADDRESSES=1` writes both in full. The smoke test sets it.

**A new line** of the broker or the constellation names a process by its label and a page by its numbers.

Without content processes there is no broker record, and the constellation's lines named no address before this either (read in the code, not run).

Tests: `preck/broker/tests/addresses_in_lines.rs`, `components/servo/tests/multiprocess/worker_lines.rs`.
