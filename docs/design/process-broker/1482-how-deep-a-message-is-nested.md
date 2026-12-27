<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 60: how deep a message is nested (#1482)

Part of [the broker's design](../process-broker.md).

A message between processes is read whole before a gate looks at it. Some types can hold a value of their own kind, so the reader in our `ipc-channel` fork has a limit.

**The limit is 256 levels** (`ipc_channel::MOST_NESTED_LEVELS`), for every type. A message with more is one that cannot be read, and is treated as every such message is. A level is what is inside a `Some`, a newtype struct, a sequence (tuples and structs too), a map or an enum.

## The types that can hold themselves

| Type | What is done |
| --- | --- |
| `CanvasCommand` (a batch of commands) | No longer possible: the variant is gone. A canvas message is a list of commands (`CanvasMsg`). |
| `JSValue` (the result of a script) | The script gives at most 100 arrays and objects inside one another (`MOST_CLONED_INSIDE_ONE_ANOTHER`); more is a serialization error. |
| `IndexedDBKeyType` | A key has at most 100 arrays inside one another (`MAX_KEY_DEPTH`); more is not a key. |
| `DebuggerValue`, `ObjectPreview`, `PropertyDescriptor` (the console's preview) | At most 16 objects inside one another, prototypes among them (`MOST_OBJECTS_IN_A_PREVIEW`); further down the preview says `[…]`. |
| `StructuredSerializedData`, `MessagePortImpl`, `PortMessageTask`, `TransformStreamData` (a transferred port holds its waiting messages) | The reader's limit only. Nesting has a use: a port may be sent in a message that waits in a port that is sent. |
| `Response` (`internal_response`: a filtered response holds the one it was made from) | Its own decoder refuses a second level, before the reader's limit. An honest response holds one. |
| `SendableFrameTree` | The reader's limit only. The constellation sends it to painting inside the first process, where it is not written as bytes. |
| `PrefValue` | The reader's limit only. |

The three caps of the script are under the limit, so that an honest page gets an answer of its own and not a message that is lost.

## A value that is kept as bytes

A value of IndexedDB reaches the first process and storage as bytes, which the reader of the message does not look into. The script decodes them later, in whichever process reads the record. It does so with `StructuredSerializedData::from_stored_bytes` (`components/shared/constellation/structured_data/mod.rs`), which reads them with the same limit as a message. A value above the limit cannot be read: the request gets a `NotReadableError`.

## Measured

The reader printed the depth of every message that it read, in a run of the engine's tests with pages in content processes: 3,904 reads, none refused. The deepest had **13 levels** (a batch of canvas commands, when the batch was still a variant of its own); the next had 10 (a message of a script to the constellation). The smoke tests over the sample pages pass on Linux and on Windows with the limit in place.

## Tests

The fork's `src/depth_tests.rs` holds the count, just below and just above. `preck/broker/tests/depth.rs` does the same for five types of the browser, on a thread of 2 MiB: the three that the script caps, `Response` (read to one level), and a port with a waiting message (`StructuredSerializedData`). It also holds `from_stored_bytes` to the limit. `components/servo/tests/multiprocess/nested_values.rs` holds the caps of a script's result and of a key, with pages in content processes: 100 arrays inside one another arrive, 101 are the error. The cap of the console's preview is held by `python/servo/devtools_tests/test_console_tab.py` (`./mach test-devtools`, which the checks of a pull request do not run).
