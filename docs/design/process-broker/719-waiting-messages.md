<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What waits in the first process for a content process (#719)

A gate reads one message at a time (#511). Where its reader took the message from the IPC router,
the router emptied the channel at once into a queue without an end, so a content process that
sent faster than the first process read filled its memory.

**The rule: the gate waits.** With several processes, these readers hold a few messages and take
more from the channel only when those have been taken. What is not read stays in the channel, and
the process's own `send` blocks. Nothing is ended and no message is lost. A channel of service
worker managers whose reading thread cannot be started is not made: a private session that needs
it counts as not started, and the browser goes on.

| Reader | How it waits |
|---|---|
| The constellation: messages of script, media processes, hang alerts | `route_for_processes`, 16 messages (`WAITING_FOR_THE_CONSTELLATION`) and 16 MiB, shared memory counted (`WAITING_BYTES_FOR_THE_CONSTELLATION`); one larger message waits alone |
| The constellation: what service worker managers say, of private and other windows | `service_worker_manager_channel`, as the first row |
| The threads of client storage and of cache storage | each has a second channel, which only the processes' gates send into, read as the first row. The constellation sends into the other channel, so it never waits behind a process. If the second cannot be read, the storage threads are not started: a private session then counts as not started |
| The constellation: requests for pipeline numbers | the queue behind the namespace gates holds 16 (`queue_for_processes`) |
| The window (embedder) | the gate waits when the window is behind by 512 of its messages (`UNTAKEN_PER_GATE`) or 4 MiB of them, shared memory counted and 128 KiB more for each region of it (`UNTAKEN_BYTES_PER_GATE`, `REGION_WEIGHT_PER_GATE`): a region holds a descriptor, so about 32 pictures wait, however small |

The window keeps one queue for the constellation's and the processes' messages, so their order
holds: a new document is announced before the page's first message. The gate puts a marker behind
every half of the bound and, before it puts the next marker, waits until the window has taken this
one or the queue is gone. The window takes messages only when it runs its loop, so the number is
large: a page that logs 10,000 lines is not held to a few in each round.

**Painting: what is too much is dropped.** What a process says to painting passes its rules on the
router's thread, which all processes share and which cannot wait. So it is counted there, for each
process until its `Gate:paint` has passed it on, by what it holds in memory: its serialized size,
its shared memory, and the size of the values that reading it made; and `Gate:paint` waits when
painting has not taken 16 MiB or 8,192 messages of it (a marker, as for the window; twice that and
one message can be there). A display list counts with its items and with what its information
holds: scroll frames, embedded pages and container timing candidates. At most 1 GiB or 65,536
messages wait for `Gate:paint`
(`MOST_BYTES_WAITING_FOR_PAINTING`, `MOST_MESSAGES_WAITING_FOR_PAINTING`); one larger message is
taken when nothing waits. The process is not ended: a drop bounds the memory, and an honest page
that is ahead of a busy window loses a picture and not the tab. The most that honest pages were
seen to leave waiting for painting is 30 MiB and 128 messages (#719).

Over the bound, each kind of message that a process may send is one of three:

| Over the bound | Kinds |
|---|---|
| **Gives back**, goes on | `RemoveFonts` that names something the process added; the deletions in an `UpdateImages` (the rest of that message is dropped) |
| **Awaited**, goes on while fewer than 69,632 messages wait in all (the bound in number and 4,096 more) | `GenerateImageKeysForPipeline` (the image cache waits for the batch and asks for no other), `DelayNewFrameForCanvas` (the document is not rendered until painting answers; its keys are taken out, so painting waits for no picture), `GenerateFrame` (which brings that answer), `StopScrollGlide` (the page takes no offset of the node until the answer), `PipelineExited` |
| **May be dropped** | `SendDisplayList`, `UpdateEpoch`, `UpdateProperties`, `SendInitialTransaction`, `ScrollNodeToOffset`, `ScrollNodeByKey`, `SmoothScrollNode`, `ScrollViewportByKey`, `Viewport`, `GenerateImageKey` (the closed reply is the answer), images that are added or changed, `AddFont`, `AddFontInstance` |

A message that is dropped goes with what it holds, as one does for which the process has no
descriptor left (#744): its picture or font is lost, and that is no refusal that counts. After a
dropped display list or epoch the window keeps the old picture until the page draws again, and a
screenshot of a page that does nothing waits until then. A new kind of message is dropped unless
`is_awaited` names it; `paint_waiting.rs` does not compile until it is listed there.

A dropped `ScrollNodeByKey`, `SmoothScrollNode` or `ScrollViewportByKey` starts a glide that painting
never answers, so the page counts the node as gliding until a later glide of it ends, a scroll jumps
or it returns from the back/forward cache (#2716); that costs only speed.

**In total, for all processes.** The constellation's readers are one for all processes, so their
bounds are what all of them together can have waiting there. The window's bound is for each
process; its large messages, of 2 MiB and more, share 64 MiB besides (`UNTAKEN_BYTES_OF_ALL`), in
the order in which they asked, and one larger than that waits alone. The marker behind such a
message gives the room back when the window takes it or drops it. Only the window gives it back,
and the window never waits for a gate.

**Painting, all processes together.** At most 2 GiB wait for the `Gate:paint` threads together
(`MOST_BYTES_WAITING_FOR_PAINTING_OF_ALL`). Each process may have 64 MiB of it whatever the others
have (`LEAST_BYTES_WAITING_FOR_PAINTING_OF_A_PROCESS`), and one larger message when nothing of it
waits, so a full total does not stop an honest process and one process cannot fill it alone. Over
it a message is dealt with as over the process's own bound. With many processes the most is 2 GiB
and for each process its 64 MiB or its one message.

On a computer with less than 8 GiB of memory the total is a quarter of the memory, and one process
has at most half of the total (`PaintingTotal::for_a_computer_with`). A message that cannot be
handed to the `Gate:paint` thread, because painting has gone or the thread was never started, is
not counted.

**Redirected page loads: over the bound, the load fails.** The gate of the network tells the
constellation of each redirect of a navigation (#941) on a thread that all processes share, which
cannot wait. At most 1,024 redirects of a process and 16 MiB of their addresses and headers
(`MOST_WAITING_REDIRECTS`, `MOST_WAITING_REDIRECT_BYTES`; one larger alone) wait for the
constellation. Over that the request is answered with a network error, also for a redirect that
stays in the site, which the constellation must hear of before the process follows it. The process
is not told the other site's address and is not ended; the other processes are not affected.

**Late through this wait is not counted.** While a gate waits, what the process sent meanwhile
stays in the channel, and its page may be closed or left before it is read. After a wait of 1 s or
more, a refusal about a window that the process held a page of is not counted towards ending the
process, for `RELEASED_GRACE` (10 s). The message is still not passed on.

Neither bound is one message: the constellation writes into the same queue without passing the gate, so a
page's title that waits in the channel could come after the end of its load. A process that says
more than the bound while the window is busy can still be overtaken so. A constellation reader that
holds one message also lags the script: in tests under load, going back 21 entries was then refused
as too far (the tests of trimmed history entries failed in 20 of 20 runs; with 16 in 8 of 20,
with no bound in 7 of 20, so those tests are not steady under load either way, #1619). The tests of
discarded entries failed in 20 of 20 runs with one message, in 4 with 16, in 3 with 64 and in 1
with no bound; whether 16 is a little worse than no bound there is not settled by 20 runs.

For each process there then waits, on these paths, at most the window's bound (and one message over it) in the window's queue and
at most 16 in each of the constellation's readers, plus the ones in the gates' hands. A gate has
read its message when it waits, so what the gates hold grows with the number of processes and has
no bound but the size of a single message.
The readers above are shared: a process that floods one can slow the others' messages, and they
go on as the reader does. The constellation never sends into its own channels, and neither reader
waits for a content process.

**Nothing on the router's thread may send into these channels of the constellation:** the
send waits, and the thread is shared by all processes. A process's sender into one of them ends in
a gate with a thread of its own, not in a route on the router's thread.

**Not covered yet** (#719 stays open):

- a total for the window's messages under 2 MiB (up to 4 MiB for each process), and for what the
  gates hold in their hands;
- painting's channel of a service worker manager (`admit_paint_relay`, F21);
- the size of a single message;
- two ways into the threads of client and cache storage that do not go through the second
  channel and end in queues without a bound: the events of client storage connections and the
  operations on a cache handle (`CacheOperation`, among them `AddAll` with whole responses);
- what stays in the sockets: the kernel holds hundreds of small messages, and a message that
  carries shared memory is small. Their regions are the first process's only when it reads them;
- what the first process has sent towards a child (request bodies, #1530).

**Test:** `preck/broker/tests/paint_waiting.rs`: of processes that share a total, the first fills
it, the second still has its least, and what is taken or left behind by a process that has gone is
free again.
`preck/broker/tests/rules.rs`, `check_8_redirects_that_wait_for_the_constellation_are_bounded`:
with a constellation that takes nothing, no more than the bound wait, in number and in bytes, the
rest end in a network error, another process is not affected, and places are free again once taken.
`preck/broker/tests/waiting_memory.rs`: a sender into a gate whose reader takes nothing
gets at most a few messages of 1 MiB of data ahead (before, all 512 did), and with shared memory
at most a few regions are mapped in the first process; all messages arrive once the reader goes
on. For the window, through `admit_with`: at most 8 of 1 MiB with a window that reads nothing; 10,000 console lines reach a window that
rounds every 16 ms within 5 s; at most about 32 pictures of 1 byte wait; measuring a message with shared memory takes no
descriptor (`measure_descriptors.rs`); what is read late after a long wait is not counted; a document
announced first is read first; and the gate goes on when the queue is dropped. Of 4,096 messages of a
service worker manager, through its gate, at most 16 wait for the constellation, and all arrive; a channel whose reading
thread cannot be started is not made. With the thread of client storage or of cache storage behind,
at most 24 of 64 messages of 1 MiB leave a process's sender, and all are answered when it goes on.
Messages of 8 MiB, as data and as shared memory, wait for the
constellation by their bytes, and four processes with messages of 24 MiB have two waiting for the
window. `paint_waiting.rs`: with painting taking nothing, of 100 pictures of 1 MiB and a bound of 32 MiB
only some wait, the deletion of one still arrives, and later pictures are taken again; small
messages are bounded in number; a page whose pictures are taken loses none; every kind that a
process may send arrives as itself, and over a full bound only what is awaited does; what is
awaited has its own bound; 100 deletions count by their size in memory; and of display lists with
many scroll frames and no items only a few are passed on while painting takes none. These tests run on
Linux only.
