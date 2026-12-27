<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A service worker manager names its own origin only (#1307)

Part of [The first process checks what a content process asks for](../process-broker.md).

A service worker manager is a process for one origin. It says two things to the constellation (`ServiceWorkerManagerMsg`), and each carries an origin that the constellation used as it came:

| Message | What the constellation does with the origin |
| --- | --- |
| `UpdateWorkerState` | tells every page of that origin the new state of a worker, and the manager of that origin to finish the install |
| `UpdateFound` | tells every page, shared worker manager and service worker manager of that origin of a registration |

A manager that had been taken over named any origin of its kind of session.

**Now**, when the manager is a process, its sender ends in a gate of its own (`admit_service_worker_manager`), and `service_workers::rule` passes a message only if it names the origin that the manager was started for. Any other is refused, counted and logged under the manager's name. Tests: `a_manager_names_no_origin_but_its_own` (`preck/broker/tests/service_workers.rs`).

**The font channel** of a manager that is a process is its own gate too (`admit_font_service`, as for a content process, check 32): it asks under its own number only, and never says that a process has ended. Tests: `a_managers_font_channel_asks_under_its_own_number_only` and `a_managers_font_channel_never_says_that_a_process_has_ended` (`preck/broker/tests/service_workers.rs`). The smoke test starts a real manager process, with service workers switched on, and requires the line that says that a message passed on its `fonts` channel.

**Not done.** No rules are applied to what the manager sends to painting (in its own group of the router since [#1450](1450-groups-of-the-router.md); F21). Its namespace requests pass the gate of check 31 (#1600). The identifiers in the two messages are the manager's word. So the constellation keeps the state updates that wait for pages by the manager's origin and kind as well as the worker's id, only while there is a page to wait for, for at most 64 workers of one manager, and drops them when the manager ends. A page's answer counts for the manager it was told under, also when a redirect has given it another origin since (`components/constellation/serviceworker_updates.rs`, with its own unit tests). Beyond the 64, a manager is told to finish at once. No engine test shows the constellation channel's gate in a real manager process; service workers are off by default (`dom_serviceworker_enabled`).
