<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A connection to client storage has a gate (check 69, issue #2268)

`NewClientStorageConnection` has the constellation hand an end of a content process to the
client-storage thread. The thread answers it with a sender for the process's requests
(`persisted()`, `persist()` and `estimate()` of `navigator.storage`). That sender would come past
no gate, so the message was refused (F43 b).

## What is checked

| What | Where |
| --- | --- |
| `navigator.storage` is switched on (`dom_storage_manager_api_enabled`, the first process's own preference). While it is off the message is refused and counted, as in check 62 | `constellation::check` |
| The origin is of a site that the process holds (and the page is the sender's, check 13). The constellation also compares it with the origin of the page's document | `constellation::check`, `check_origin_against_pipeline` |
| The storage thread is given a callback of the first process, never the process's end. It passes the answers on, and gives the process the sender of a gate in place of the thread's | `storage::gate_connection` |
| Each message on the gate is at most 64 bytes, is a `ToBackend` that reads, and is for an origin whose site the process still holds. A new kind does not compile until the rule names it | `storage::check_connection_message` |
| The storage thread has at most 32 unanswered requests of a connection; the gate reads no further until it has answered one | `storage::connection_gate` |
| A process has at most 64 connections at a time, each with the descriptors of its three channels in the process's share. One more is refused and not counted against the process: a page can ask for it | `storage::gate_connection` |
| Nothing is passed on once the process is to be ended or the constellation has let go of it, or after a `Close`; the thread's end is then dropped | `storage::connection_gate` |

A worker's manager may send the message too (check 37): `navigator.storage` is in workers.

The gate ends when the process drops its sender, and drops the thread's sender with it, so the
thread lets go of the connection.

## What is not checked

- `Persist` says whether the permission was granted, and the process writes it. It is not held to
  the window's answer. (The older `ClientStorageThreadMessage::Persist` of a page's process is gone
  since the merge of Servo of 2 January 2027.)
  **`dom_storage_manager_api_enabled` stays off until `permission_granted` is held to the window's
  "allow"** (as check 29 holds `Allowed`), and `Persist` is taken from a window only, not from a
  worker's manager (F54 of [the main page](../process-broker.md)).
- A message is read whole before its size is known, as at every gate; what bounds that is the
  transport (F44).

## Tests

`preck/broker/tests/storage_connections.rs`; the preference in `storage_connections_off.rs`, the
descriptors in `storage_connection_descriptors.rs` (Linux).
