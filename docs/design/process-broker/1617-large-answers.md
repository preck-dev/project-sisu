<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A large answer reaches its page (#1617)

Part of [the checks of the first process](../process-broker.md); this changes the queue of row 39.

**The fault.** The queue of a process took an answer of any size only while it was empty. A
`data:` address of 32 MiB or more is answered with two large messages, the response (which names
the address) and the body. The body was made while the response was still being written, did not
fit, and was dropped.

**Now** an answer that does not fit under `MOST_UNSENT_BYTES` (32 MiB) waits under a second bound,
`MOST_LARGE_UNSENT_BYTES` (256 MiB). One answer that comes to an empty queue is taken whatever its
size, as before. A `data:` address of 100 MiB gets through, and so do two of 33 MiB at once. The
queue of each port has the same two bounds (#2327: a form's body or a `postMessage` of more than
32 MiB that came while something else waited stopped the port), and the messages of message ports
([#728](728-messages-for-a-port.md)) are counted apart, under their own.

**What a process that does not read can make the first process keep** in the queue of its answers:
32 MiB, and 256 MiB or one larger answer that came to an empty queue, and the ends of the streams
that were cut (below), at most one for each sender. The queue counts them
(`Answers::unsent_bytes`).

**A fetch that loses an answer ends in a network error.** A content process has one sender for all
its fetches, so it does not see the channel close when the first process drops its own copy. An
answer that is dropped, or whose write fails, is followed by the response (if the process was not
given one) and the end of its request, both as errors (`EndOfStream`).

**What this does not do.** What is over the bounds is still lost: a `data:` address of 100 MiB that
is loaded while another waits can fail. A refusal of a request (too many senders) that finds the
queue full is not queued.

**Tests:** `preck/broker/tests/large_fetch_answers.rs` (`data:` addresses of 32 MiB and 100 MiB,
two of 33 MiB at once, a large one behind small ones, the fetches that end in an error, a process
that does not read), `tests/large_answers.rs` (Windows: a write that is given up),
`tests/send_queue.rs` and `tests/port_messages.rs` (a port) and `components/servo/tests/multiprocess/large_data_address.rs` (a
page fetches a `data:` address of 33 MiB; not on Windows, three of 100 MiB, each of which ends).
