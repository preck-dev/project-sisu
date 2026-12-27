<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 66: what waits for a request that is turned away (#1731)

A gate turns a message away when a sender in it is over a bound, and some gates answer it all the
same (section 5.0 of [the first process's checks](../process-broker.md) lists them). One rule holds
for all of them, in `gate.rs`:

* **Only the sender and the answer wait** (`Owed`). The rest of the message is dropped on the gate's
  thread, before the answer is queued.
* **The queue of answers counts the size of the answer**, not only what a job costs by itself.
* **The sender's descriptor is taken from the budget** for all content processes (#532).
* **A gate owes at most 256 such answers.** It reads no further until the process takes them.
* **With no descriptor left in the process's share**, the message is answered all the same: its
  sender is the one of the message in hand, which the budget's reserve allows for, and the gate
  reads no further until that answer is written. No answer is dropped for want of a descriptor, and
  each gate holds at most one sender more than the budget says. An answer is still dropped, as any
  is, when the queue of unsent answers is over its bounds in bytes.

The storage thread answers an index operation with an error too when the database is gone
(`AsyncSchemaOperation::notify_error`).

Tests: `check_66_*` (`preck/broker/tests/turned_away.rs`), `check_63_*`
(`preck/broker/tests/indexeddb_bounds.rs`),
`test_an_index_operation_on_a_database_that_is_gone_is_answered`
(`components/storage/tests/storage_thread.rs`).
