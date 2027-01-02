<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 75: the limit of descriptors in flight, in both directions (#2108)

Part of [The first process checks what a content process asks for](../process-broker.md). It is
about Linux, which counts a descriptor in an unread message for the user of the process that wrote
it, and refuses a send once that count is above the sender's limit on open descriptors.

## From a content process

A content process is started with a limit on open descriptors below the first process's
(`preck_process::child_limit`): 4,096 under a first process with 8,192. It can have that many in
flight, and one message of 253 more (check 39, F37).

## From the first process

Everything the first process writes into a channel that a content process reads goes through a
queue of that process, and what is unread of it is counted (check 39,
[what is in flight](532-answers-in-flight.md)). The one exception is the start message, which a
new process is sent once (`preck/process/src/first_channel.rs`) and which goes through no queue:

| Queue of one content process | Descriptors unread |
|---|---|
| Answers (every sender that a gate read) | 192 |
| Script port | 32 |
| Hang monitor's control port | 32 |
| Channel of a worker manager, shared or service (a manager's process has no script port) | 32 |
| All content processes together, for a first process with 8,192 | 1,921 |

So a process with the ports of a page has at most 256. At its bound the queue's writer waits: nothing
is dropped, no thread of the first process other than that writer waits, and the other processes
are written to. A queue with nothing unread always writes its next message, whatever the bounds
and the total say, so each of them can be passed by one message for each queue.

**What #2108 added** is the row of the worker managers (`ManagerSender`,
`components/constellation/manager_sender.rs`). The constellation wrote into their channels with a
plain send: what was unread there was bounded only by the socket's buffer and not counted, and once
the buffer was full the constellation waited for the manager to read.

Windows has no such count (F36 bounds the handles there), but a pipe that is full makes a send wait
too, so the managers' channels go through the queue there as well.

## What it does not do

A service worker manager whose queue has stopped is not taken out of the constellation's list:
each later send to it only logs a warning.

## Tests

- `check_39_one_process_has_192_in_answers_and_32_in_each_port` (`preck/broker/tests/answers_in_flight.rs`):
  with the engine's bounds, a process that reads nothing stops at 256; the first process still sends
  a descriptor and answers another process.
- `test_a_shared_worker_manager_that_does_not_read_stops_nothing_else` and
  `test_a_service_worker_manager_that_does_not_read_stops_nothing_else`
  (`components/servo/tests/multiprocess/manager_not_reading.rs`, Linux): the manager's process is
  stopped and sent more than its socket holds, and the page that asked still loads a frame.
