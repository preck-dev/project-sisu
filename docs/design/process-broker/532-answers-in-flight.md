<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 39: what an answer carries is counted until the process has taken it (#532)

A descriptor in a message that has not been read is in flight. Linux counts it for the user of the
process that wrote it, against the limit of the process that sends, and keeps a region of shared
memory allocated while it is there. The first process writes answers into the channels of content
processes (check 39), and an answer is not done with when it has been written.

**The rule (Linux).** An answer, port message or message for a script or hang monitor port that
carries descriptors stays counted after it is written, until the socket says that nothing in it is
unread (`SIOCOUTQ`, `unread_bytes` of the `ipc-channel` fork). Counted are the regions of shared
memory and the senders and receivers in the message, whatever type holds them
(`take_serialized_descriptors` of the fork, asked when the answer is measured), and the channel of
its own that a message larger than one fragment is sent through. A stream that carries receivers
is not measured; what its messages carry is said for each variant (`Extract` and `Connect` of a
request's body stream). The writer asks before each such write, and every 20 ms while anything is in flight, also
while it has other answers to write. Looking at a message without taking it does not count as
taking it. The sender that the answer was written into is held, and counted, as long.

| Bound | Figure | At the bound |
|---|---|---|
| Descriptors in flight of one process | 256: 192 in answers, 32 in each of its two ports | that queue's writer waits |
| Bytes of shared memory in flight of one process | 16 MiB, shared out in the same way | the same |
| Descriptors in flight of all processes together | `min(L / 4, (L - child_limit(L) - 253) / 2)` for the first process's limit L: 1,921 of 8,192, 129 of 4,096 | the same |

Nothing is dropped by these bounds. What waits behind a writer stays in its queue, under the
queue's bounds (check 39), so a process that never reads loses only its own answers. A queue
with nothing in flight writes its next answer whatever the bounds say, so one answer larger than
16 MiB arrives, a process that reads is answered when others have filled the total, and the total
can be passed by one message for each queue.

**Why that total.** Linux refuses a send of a descriptor when the user has more in flight than the
sender's limit. The content processes' own descriptors in flight are at most their limit
(`child_limit(L)`: 4,096, or 512 below L if that is less) and one message of 253. The answers have
half of the room that this leaves under L; the other half is for the messages that are written
whatever the total says.

The queues wait each for itself: a script can wait for an answer while it has not read its port.

The first wait of a process is written to the log, and at its end the most that was unread at once.

Windows duplicates a handle into the process that gets it, so nothing is in flight there (F36 has
its own bound). macOS needs a reading of its own when content processes come to it.
