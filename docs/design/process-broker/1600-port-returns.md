<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The answer about a port transfer is taken from the router that was sent the port (#1600)

When a global takes a message port, the first process sends the messages that waited for the port to
the global's router. The global answers that it took the port, or gives the messages back if the port
has gone on meanwhile.

The first process now keeps, for as long as the answer is out, which router it sent them to. An
answer from any other router, or about a port for which no answer is out, is refused and leaves the
port as it is. The refusal is one of those that end a process (check 50): every message that
changes a port's record is held to its sender ([check 65](1600-port-holders.md)). It counts
against the process that was given the router's namespace. An answer about a port that no longer exists is ignored, not counted.
A global always names the router that the messages came to, also when it manages no port any more.

**Not covered here:** who may ask to take a port, and the other messages that name a port: see
[check 65](1600-port-holders.md).

Code: `components/constellation/port_transfer.rs`. Tests: its unit tests (the rule, and that a
refusal counts towards ending the process), and
`components/servo/tests/multiprocess/port_returns.rs` (honest pages that send a port on before the
messages for it have arrived).

## A port that is sent on before its completion arrives (#1760)

A global keeps count of the completions that it has asked for and not had
(`PortCompletions`), and notes which of them are older than the last time it sent the port on.
It answers every completion, `CompletePendingTransfer` too. One that is old, or for a port that
it does not have, goes back unused, also when the port has come back to it meanwhile: its newer
request then gets what waits, the old messages first. A request that the first process still holds
when the port is sent off is dropped, and it says so (`CompletionDropped`), so that each request
is answered once in the order of asking. The answer goes out before what arrived is dispatched,
since a handler may send the port on.

While an answer is out, the first process forwards nothing for the port: it keeps what comes
and sends it after the answer "taken", or after what is given back. Until then the one that
was sent what waited is who the kept messages count against, and the port is given up if it
ends (728). A global that asks while another's answer is out is noted only once it is sent what
waited: until then both stay with who sent the port off.

A global is gone when its router is removed or its process has ended. A router is therefore not
removed for having no port left while an answer is out. When a global is gone, nothing more is
kept for a port that it was sent and had not sent on, and a request of it that waits is dropped.
A port that it had sent on goes to who asks for it, with what was kept; only what the gone global
was sent is lost.

A port that is sent off carries the messages that its global had not dispatched, and what waited
for it since goes after them. A global that sends a port on while it still waits for the
completion may have taken in messages of its own meanwhile. Those do not travel in the port: it
sends them to the first process before it says that the port is sent off.

Not covered: a message that the first process forwarded just before it heard that the port was
sent off is posted again by the global that no longer has the port, and may then arrive after
messages that were posted later. While an answer is out, what the holder of the other end posts
counts against the one that was sent what waited, and can fill its share (728).

A shared or service worker's router is not filed under the process of the page that started it,
since the worker outlives it: it is gone only when it removes the router. Nor is it covered that
the end of a process is heard on another channel than its messages: a port that a process sent on
just before it crashed may be heard of afterwards, and then waits for the gone router.
