<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What an ended content process kept in the file manager is given back (#1716)

The file manager of the first process keeps an entry for each blob and chosen file until no
reference to it is left, its blob URL is revoked and no file token for it is out. A content process
that ends, by a crash or because it was ended, says nothing about what it still holds. So the first
process keeps count.

**References and blob URLs, for each process.** The gate to the network writes
`FileManagerForProcess`, with the process's number, around each message that makes or gives up a
reference or a blob URL (`PromoteMemory`, `AddSlicedURLEntry`, `SelectFiles`, `DecRef`,
`ActivateBlobURL`, `RevokeBlobURL`), and the file manager notes what each number holds. A `DecRef`
gives up only a reference that the sender holds; one of another process's is answered with
`InvalidFileID`. When every copy of the sender is gone, after all that it sent was passed on, the
gate sends `ProcessFilesEnded`: the blob URLs that the process made are revoked, unless another
process made the same one valid, and its references are given up. A content process may send
neither of the two messages.

**The number of a new blob** is the sender's to choose. A `PromoteMemory` for a number that is in
the store changes nothing and counts nothing.

**What another process still uses stays:** an entry that another process's slice is cut from, or
that another process has a token for (a request that it made of the blob URL).

**File tokens** are given back when the process's record is closed: the record sends the network a
revocation for each. It does not forget them, so that a revocation that is still on its way is
passed on and not counted. A token that arrives after the close, and one that the record forgets to
make room (`MOST_FILE_TOKENS`), is given back at once: a process with more claims than that loses its
oldest. A token that was handed to a shared worker's manager is the manager's, and is given back when
its record is closed.

**A read under way** ends at the first answer that cannot be sent, and lets go of the file.

In one process nothing is counted: there is no gate, and a process that ends takes the file manager
with it.

Code: `FileManagerStore::release_process` (`components/net/filemanager_thread.rs`),
`resource::gate` and `ProcessRecord::close` (`preck/broker`). Tests: `tests/ended_process.rs` of
`preck-broker`, the tests of the file manager in `components/net/tests/filemanager_thread.rs`, and
`components/servo/tests/multiprocess/ended_process_files.rs`.
