<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 76: datagram sockets for calls (#2822)

Part of [The first process checks what a content process asks for](../process-broker.md). It belongs to step 1 of [calls](../calls.md).

The library that speaks ICE runs in the page's process, which may not open a socket and cannot be trusted. It asks the network (`CoreResourceMsg::OpenDatagrams`), and the first process holds the UDP socket. Nothing in a page asks yet; `dom_webrtc_enabled` is off, and the network opens no socket while it is.

## What the broker checks

| Rule | Where |
| --- | --- |
| The page that the socket is for is one that the process holds or made | `resource::check` |
| A process has at most 4 sockets at once (`MOST_DATAGRAM_SOCKETS`), each with its descriptors in the budget. They count until the process has let go of its sender too, not only until the socket is closed | `resource::watch` |
| A process whose record is closed gets no socket | `resource::may_be_passed_on` |

A refused request is answered with `Closed`.

## What the network checks

These are in `components/net/datagrams.rs`, for the first process is the one that holds the socket. The socket itself is made by the door (`components/net/door.rs`).

| Rule | Refusal |
| --- | --- |
| `dom_webrtc_enabled` is on | `Off` |
| No proxy is set. A change of the setting closes the sockets that are open (XP10, XP12) | `Proxy` |
| The page is there. When it goes, its sockets close; so they do when its process goes | `PageGone` |
| A page has 4 sockets, all pages 64 | `TooManySockets` |
| The sockets of a page know 64 addresses, all 256. When that is full, the address that was only heard longest ago is forgotten for a new one | `TooManyAddresses` |
| A page sends 2 MiB in a second and is given 2 MiB, however often it opens a socket anew; all pages 8 MiB. Each datagram counts 48 bytes of headers beside what it carries | `TooManyBytes` |
| A datagram has at most 1,500 bytes | `TooLarge` |
| The address can be one computer's and is of the socket's family | `NoSuchAddress` |
| To an address of the local network nothing goes until a connection check has come from it. This computer's own addresses, public ones too, count as such, and so does an IPv6 address in the /64 of the one that a datagram to it would leave from, and an address for which the system does not say that one | `LocalAddress` |
| To a public address at which this computer has been seen nothing goes at all, whether or not it has answered or sent a check (see below) | `LocalAddress` |
| To an address that has not answered only connection checks go: STUN Binding and Allocate requests of at most 576 bytes, and one Binding answer for each check that came from it | `NotAnswered` |
| A socket sends 16 checks to an address that does not answer, and 16 more after a check from it. In a minute, 64 without an answer go to one computer and 1,200 to all | `TooManyChecks` |

An address has **answered** a socket when a STUN response came from it with the transaction of a check that the socket sent to it. A check from the address is not that. Until then the page is given nothing from it but checks and such answers.

**The public addresses of this computer** are learned from the `MAPPED-ADDRESS` and `XOR-MAPPED-ADDRESS` of STUN responses to its own checks. The page chooses the server, so what a server says holds only for the page whose socket asked: no other page can write it or find it out. At most 8 are kept for a page, the oldest goes first, and they go with the page. An IPv6 one stands for its /64; one seen through NAT64, 6to4 or Teredo stands for the IPv4 address in it. An IPv4 address is also recognised inside a NAT64, 6to4, Teredo or ISATAP address, and those forms of an address of the local network count as local. A network may translate with a NAT64 prefix of its own, so a public IPv4 address of this computer is also looked for at every place where [RFC 6052](https://www.rfc-editor.org/rfc/rfc6052) can put it, in any IPv6 address. An address that holds it there by chance is refused too, to that page only.

What costs nothing is refused first: the system is asked for its own address only about a datagram that nothing else is against.

**No local address of this computer is told to a page.** The socket's own address is in no event. A STUN message whose `MAPPED-ADDRESS` or `XOR-MAPPED-ADDRESS` says an address of the local network is dropped, whichever of this computer's networks it is of. So is a datagram whose sender is an address of the local network that the system would also send from, on the way to it (a router may send a page's own datagram back so), or for which the system does not say from where it would send. A public address is told, as a STUN server's answer has to.

**A page that reads slowly loses datagrams, not its other answers.** With the processes split, what comes from a socket (and `NotSent`) is dropped while a quarter of what may wait for the process (8 of 32 MiB) waits already. The beginning and the end of a socket are not dropped.

## What this does not do

- **A direct call to a computer of the same local network never connects:** its answer says the local address at which it saw this computer, and is dropped. [Calls](../calls.md), section 4, accepts that.
- A computer of the local network that has a public address counts as one of the internet, unless it is an IPv6 one in this computer's /64 as above (another /64 of the same home, say).
- A public address of this computer is not known before a server that the page asked has said it. So a page that asks no server is not refused the router's public address, unless the system says that it is this computer's own. A server that lies makes the page that chose it be refused an address that is not this computer's.
- Two computers behind one public IPv4 address (one home, or an address that a provider shares among customers) need a relay: each is refused the address at which its server saw it, which is the other's too.
- An answer is not lost with time: an address that answered once stays open as long as the socket. Consent to go on sending ([RFC 7675](https://www.rfc-editor.org/rfc/rfc7675)) is the library's.
- A datagram that was already chosen may still leave just after a proxy is set.
- One page can use up the 1,200 checks of all, and the limits for all pages let pages, private ones too, notice each other.
- With one process, nothing is dropped for a page that reads slowly.
- Names are not looked up. Step 2 needs that for STUN and TURN servers.
- Who can send from another computer's address can make it look as if that one had answered, if they also know the transaction.
- The leak test (XT1) has a row for it that cannot fail yet, since no page can ask. Step 2 turns it on.

## The tests

`components/net/tests/datagrams.rs` has a test for each refusal of the network, `preck/broker/tests/datagrams.rs` those of the broker.
