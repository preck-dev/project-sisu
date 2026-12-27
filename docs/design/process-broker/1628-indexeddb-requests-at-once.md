<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 63: very many IndexedDB requests at once (#1628)

Each IndexedDB request carries a sender for its answer, and the first process holds only so many for
one gate (check 36, `AnswerBounds::per_channel`, 768). The requests over that were turned away
without an answer, and the page waited for ever. The bound stays; every message now gets an answer.

* **A request over three quarters of the bound** (576) is answered at once with
  `QuotaExceededError` and not passed on. The page can handle the error and go on. If it does not,
  the transaction is aborted, as for any failed request.
* **Requests leave the last quarter** for what ends a transaction (commit, abort) and for opening
  databases. This is no guarantee: a refused request keeps its place until its error is written, so
  a burst of them can fill the quarter for a moment. A commit or abort that comes then, also of
  another transaction, is turned away and gets the error.
* **A message over the whole bound** is answered with the same error: a request, a commit, an abort,
  an open or a schema change.
* **What waits for such an answer**, and how many may, is the rule of every gate that answers:
  [what waits for a request that is turned away](1731-turned-away-requests.md).
* **An Abort that is turned away** ends the transaction without putting the key generators back.
* **A request that was waiting when its transaction was aborted** is answered with `AbortError`
  (`components/storage/indexeddb/mod.rs`).

Requests do not wait for their turn: a request can only run after the transactions before it, and
those can be in other processes, so a queue in the content process could wait on itself.

Code: `storage::indexed_db_rule`, `storage::answer_indexed_db_turned_away`, `gate.rs`. Tests:
`check_63_very_many_indexeddb_requests_are_each_answered_and_stay_bounded`
(`preck/broker/tests/indexeddb_bounds.rs`), `test_indexeddb_many_requests_at_once`
(`components/servo/tests/multiprocess/indexeddb_many_requests.rs`).
