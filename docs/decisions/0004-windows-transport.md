<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# 0004: The Windows transport: a fork of ipc-channel that passes handles through the first process

- **Status:** proposed; it becomes the decision when its pull request is merged
- **Date:** 11 December 2026
- **Issue:** [#91](https://github.com/Preckster/project-sisu/issues/91)
- **Builds on:** [the process split](../design/process-split.md), section 4 (gap G8) and section 6 (step 7); [the process launcher](../design/process-launch.md); [0003](0003-boa-and-wasmtime.md), whose way of carrying a fork is used again here
- **Used by:** #96 (the Windows lockdown)
- **Changed by:** [#243](https://github.com/Preckster/project-sisu/issues/243): the fork's topic `large-send`, and a limit that the launcher sets ([section 8](#8-a-large-message-whose-receiver-is-gone)); [#271](https://github.com/Preckster/project-sisu/issues/271): the topic `receiver-handle`, and a third handle that a child inherits ([section 3](#in-preckprocess-the-first-channel-is-inherited)); [#272](https://github.com/Preckster/project-sisu/issues/272): the topic `child-channel`, by which a child asks the first process for every channel that it makes ([section 9](#9-a-child-asks-the-first-process-for-its-channels))

A content process is to run with almost no permissions. On Windows, the crate that carries every message between the engine's processes, `ipc-channel`, needs each process to be able to open another one, with a right that amounts to full control of it. This record says what is done about that, what else could have been done, and what the choice costs.

## The decision in brief

- **`ipc-channel` is taken from a fork of ours**, `https://github.com/Preckster/ipc-channel`, pinned by the full id of one commit, as [0003](0003-boa-and-wasmtime.md) takes Boa. The fork is ipc-channel 0.23.1, the version this tree already had, with one change that matters: the topic `broker-handles`.
- **A handle inside a message travels as a ticket.** The first process keeps the handles of messages that are on their way. A content process asks the first process, over a pipe that it inherited, to take a handle from it or to give it one. The first process copies the handle out of or into the content process, with the process handle that it has from having started it. **No process opens another, and nothing in the crate calls `OpenProcess`.**
- **A child's first channel is a handle that it inherits.** `preck/process` makes the channel before it starts the child, and the child finds the handle's number on its command line. The child looks up no name.
- **A test token, not a lockdown.** With `--sandbox`, a content process on Windows now runs at low integrity, and the first process labels itself so that a process of a lower level cannot open it with any right. It is there so that a test can show the transport working without a handle to the first process. The lockdown itself is #96.
- **A check keeps it so.** `etc/ci/check_no_openprocess.py`, a step of the `Dependencies` check, fails when the word `OpenProcess` appears in the source of the workspace or of a crate it depends on for Windows, outside a short list of places with a reason each.
- **The fault that this record was merged with is fixed (#243).** A thread that sent a large message to a process that ended before taking it could stay in `send` for ever, because the first process itself held the handle that kept the message's channel open. With the fork's topic `large-send`, that `send` returns an error within about a tenth of a second of the receiver's end, and a process can set a limit for a receiver that is there and takes nothing, which the launcher sets to 30 seconds in a process that starts children. [Section 8](#8-a-large-message-whose-receiver-is-gone) says how, what was measured, and what is still open.
- **Since #272 a child makes no pipe of its own for a channel.** `ipc-channel` makes a channel by making a pipe with a name and opening it by that name, and the tokens of the Windows lockdown refuse that. A child now asks the first process, over the same control pipe, for every channel that it makes; the first process makes the pipe, puts both ends into the child, and keeps neither. [Section 9](#9-a-child-asks-the-first-process-for-its-channels).
- **Nothing is offered to, asked of or reported to the ipc-channel project.** Whether that ever changes is the owner's decision, as in [0003](0003-boa-and-wasmtime.md#what-is-offered-upstream).

## 1. The problem

A channel end or a piece of shared memory inside a message is a handle, and a handle means something only in the process that holds it. ipc-channel 0.23.1 solves that from the sender's side (`src/platform/windows/mod.rs`; the line numbers are those of the published crate):

- **To send**, a process finds out which process made the pipe, opens it with `OpenProcess(PROCESS_DUP_HANDLE, …)` (line 1349), and copies its handles into it. The message carries the numbers that the handles have there, and that process's id.
- **To receive**, a process opens the process that the message names (line 273) and copies each handle out of it (lines 264 to 326).

So a content process that sends a channel to the first process must be able to open the first process with `PROCESS_DUP_HANDLE`. Microsoft's documentation says what that right is worth: "if process A has a handle to process B with PROCESS_DUP_HANDLE access, it can duplicate the pseudo handle for process B. This creates a handle that has maximum access to process B."[1] A content process that can do that to the process that holds the network, the cookies and the files is not confined by anything else we put round it. That is gap G8 of [the process split](../design/process-split.md#4-what-the-sandbox-design-needs-that-is-missing).

The same code has a second weakness, which the design did not list: **a message names handles by their numbers in the receiving process.** A process that can write to a channel can therefore put any number into a message, and the receiver treats it as a handle of its own. The ipc-channel project has an open issue about this code that says so in passing ("the receiver trusts `target_process_id` and the handle values from the message"[2]).

The first channel is the third part of G8. A child found the process that started it by the **name** of a pipe, given on its command line. A process that is locked down may not be allowed to open a pipe by name, and a name is something that another process can try as well.

## 2. The options

| | Option | What it would take | Verdict |
| --- | --- | --- | --- |
| A | **A fork of `ipc-channel` in which handles pass through the first process.** | A change to one back end of one crate: 259 lines added and 201 removed in five of ipc-channel's files, and two new source files (709 lines). Servo's code does not change, because the crate's interface stays as it is. One more fork to carry. | **Chosen.** |
| B | **Another transport for the process boundary on Windows**, written by us or taken from another crate. | `ipc-channel` is not one call that can be swapped. 14 packages of this workspace depend on it; 22 of Servo's source files name it directly, and 216 more use the wrapper that Servo is moving to (`components/shared/base/generic_channel`, 2,479 lines), which is itself built on `ipc-channel`'s senders, receivers, shared memory, receiver sets and router. Messages carry channels inside them through `serde`, which is a property of the crate and not of the pipe under it. A new transport would have to offer all of that again, and every monthly merge of Servo would then meet our version of each of those files. | Rejected: the same work as A inside the transport, plus a rewrite of how Servo uses it, plus the cost of that rewrite at every merge. |
| C | **Keep `ipc-channel` as it is, and let a content process keep the one right it needs**, or give it a handle to the first process when it starts. | Nothing now. | Rejected. It is the gap itself. A handle to the first process with `PROCESS_DUP_HANDLE` is, by Microsoft's account, maximum access to it.[1] |
| D | **The changed crate as a copy inside this repository**, used through `[patch.crates-io]`. | The same change as A, without a second repository. | Rejected. Another project's files, with their own licences, would sit among ours without their history, and the difference from the original would no longer be one `git diff`. [0003](0003-boa-and-wasmtime.md) settled this for Boa, and one way of carrying foreign code is easier to keep right than two. |
| E | **Wait for the ipc-channel project to change it.** | Nothing now. | Rejected. Nobody there has proposed it. Searches of its issues and pull requests for `OpenProcess` and `PROCESS_DUP_HANDLE` on 11 December 2026 found two open issues about this code, neither about the right itself: one about processes in different window sessions,[3] and one about a handle that the receiver leaks for each handle it receives,[2] with a pull request that keeps the design. We ask for nothing there ([0001](0001-servo-fork-layout.md), and the brief above), so waiting has no end. |

Option A changes the least and leaves Servo's code alone. Its cost is the fork, and [section 5](#5-what-the-fork-costs) counts it.

## 3. How it works

### In the fork: tickets

The new code is `src/platform/windows/broker.rs` in the fork. Its rules:

- **One process is the first process.** It keeps a table from tickets to handles. A process that nobody has told otherwise is its own first process, so a program with one process, and the engine in its single-process mode, work as before.
- **A child** is a process that the first process started and gave one end of a **control pipe**. The child passes that handle to `broker::enter_child` before it does anything else with the crate. The first process keeps a handle to the child's process with the right to duplicate handles and no other; it makes it from the handle that starting the child returned, so it opens nothing either.
- **To send handles, a process deposits them.** The first process puts them into its table. A child asks over its control pipe, and the first process copies the handles out of the child. Either way the answer is one ticket for each handle, and the message carries the tickets.
- **To receive, a process redeems the tickets.** The first process takes the handles out of its table. A child asks over its control pipe, and the first process moves the handles into the child and answers with their numbers there.
- **A ticket is 122 random bits** from the system's generator (a version 4 UUID), and it can be redeemed once.

What follows from this:

- **A content process needs no right over any other process.** It reads and writes pipes that it was given.
- **A message no longer names a handle by its number in the receiver.** A ticket that the first process did not give out is refused. A child can only deposit handles of its own: the first process copies them out of the child's process, and it refuses the numbers that Windows reads as "the process itself" and "the thread itself".
- **Two content processes can pass handles to each other** without either knowing the other: the first process copies the handle out of one and into the other.
- **A message keeps its meaning when its channel moves.** In 0.23.1 a message that waited in a channel while the receiving end was sent to another process held numbers that were valid somewhere else; ipc-channel's own test of that case, `cross_process_two_step_transfer_spawn`, is skipped on Windows. A ticket is redeemed by whoever reads the message, wherever that is, and the test runs in the fork.
- **The handle that 0.23.1 leaks for every handle received**[2] is not leaked: a handle is moved, and the code that copied it a second time is gone. This follows from reading the code; this change did not measure it.
- **A message whose handles cannot be had is an error** that the receiver sees, and the channel stays usable. In 0.23.1 a list of handles that could not be read was a panic, and handles that could not be copied were dropped without a word.

### In `preck/process`: the first channel is inherited

`Launcher::spawn` used to make a meeting point with a name and pass the name to the child. On Windows it now makes two things before it starts the child, in `preck/process/src/first_channel.rs`:

1. a control pipe (`broker::ChildLink`), and
2. the channel on which the child will speak first, whose sending end it turns into a plain handle.

Since issue #271 it makes a third:

3. the channel on which the child is told things, whose receiving end it turns into a plain handle. Before, the child made this channel itself and sent its sending end as the first thing that it said. A channel is made by making a pipe with a name and opening it by that name, and the tokens of the Windows lockdown refuse that ([`design/process-lockdown-windows.md`](../design/process-lockdown-windows.md), section 5.11). The fork's topic for it is `receiver-handle`: a receiving end can become a handle and back, as a sending end could.

The child's end of each is marked inheritable for the moment of the start and no longer, one start at a time. The command line of the child carries the numbers: `--content-process inherited:<control>,<first channel>,<channel on which it is told things>`. The child checks that each number is an open pipe, enters the control pipe, and speaks; it makes no channel and opens nothing by name. When the child exists, the launcher starts serving its control pipe; when the child ends, the first channel closes, because the child held its only sending end, and the launcher sees that at once.

On the other systems nothing changes: the token is still the name of a connection. `preck/process` hides the difference, and the engine, which calls `Launcher::spawn` and `preck_process::enter`, is the same on both.

### The test token

`WindowsTestToken` in `preck/process/src/windows.rs` is the `Lockdown` that the build has for Windows. **It is a test tool and not a security boundary.** (Since issue #270 it is no longer what `--sandbox` uses: that is now pieces of the Windows lockdown of #96, whose `low` gives a child the same level with a token that is made low before the child exists ([process-lockdown-windows.md](../design/process-lockdown-windows.md#510-what---sandbox-is-since-270)). The test token is kept, with its tests, which are the tests of this transport; the rest of this section is as it was written.)

- `prepare`, in the first process: the first process puts a label on itself (below), and the child is started suspended. A first process that itself runs at low integrity fails the start, because the token would mean nothing there.
- `adopt`: the launcher lowers the integrity level of the child's token to low, reads it back, and only then lets the child's first thread run. The child never runs a single instruction under the first process's token.
- `enter`, in the child: the child reads the level of its own token and refuses to go on if it is not low.

Windows refuses a process at low integrity every right that writes to a process of a higher level, and `PROCESS_DUP_HANDLE` is one of them. The first process runs at medium integrity, or at high integrity when an administrator started it, as on the runners of our checks.

**Low integrity alone leaves three rights.** The first run of the test on Windows had the child ask for one right after another on the first process. Windows refused it the rights that write and the rights that read, and it opened the first process with `PROCESS_TERMINATE`, `SYNCHRONIZE` and `PROCESS_QUERY_LIMITED_INFORMATION`: a content process could have ended the browser. Those three are what the label that Windows gives a process leaves to a lower level. So the first process now sets its own label to refuse them too (`SYSTEM_MANDATORY_LABEL_NO_EXECUTE_UP`, beside the two that are there by default), which a process may do to itself without any privilege. With that, the test requires every right to be refused: the child cannot open the first process at all.

That is all the token does. A process at low integrity can still read most of what its user can read, and nothing here keeps it from a process of its own level, another content process for one.

`--sandbox` on Windows therefore now starts content processes, where before this change it refused to start any.

## 4. The fork

Everything that [0003](0003-boa-and-wasmtime.md#2-boa) says about how the fork of Boa is kept holds for this one. In short, with the names of this fork:

- **The repository** is `https://github.com/Preckster/ipc-channel`, public, so that Cargo fetches it without credentials. It is not a GitHub fork of `servo/ipc-channel`, so nothing done there shows up in that project's network. Its `PRECK.md` says what it is and lists the topics.
- **The branch** is `preck-0.23.1`, the default branch, cut from the commit that published ipc-channel 0.23.1 (`7448f0ef5cf2754043518f40eacdc9c3eb00c728`). It only moves forward. No branch named `main` is pushed there.
- **The topics**, one commit each, and two for `large-send`:

  | Topic | What it does |
  | --- | --- |
  | `github` | Removes ipc-channel's `.github` directory, so that its workflow does not run in our repository. |
  | `preck` | Adds `PRECK.md` and a notice in `README.md`. |
  | `lock` | Adds a `Cargo.lock`, so that the fork's tests build the same crates every time they run in our checks ([section 5](#5-what-the-fork-costs)). It has no effect on this workspace, which has its own. |
  | `broker-handles` | [Section 3](#in-the-fork-tickets). Windows only. |
  | `large-send` | [Section 8](#8-a-large-message-whose-receiver-is-gone), from #243. Windows only. |
  | `receiver-handle` | A receiving end can be a handle that a child inherits, as a sending end could ([section 3](#in-preckprocess-the-first-channel-is-inherited)), from #271. Windows only. |
  | `child-channel` | [Section 9](#9-a-child-asks-the-first-process-for-its-channels), from #272. Windows only. |
  | `receiver-set-drop` | A read that ended just before it was to be cancelled is fetched like any other. Before, a set of receivers panicked when it was dropped with a message waiting in it, and `try_recv_timeout` could lose a message that came as the time ran out. A receiver whose read began before it joined a set ends that read first, and the set reports what the read brought. From #510. Windows only. |
  | `transit-bound` | The first process holds at most 8,192 handles at once that one child has deposited and nobody has redeemed, and closes what a child that has ended left behind ([section 6](#6-what-it-does-not-do)), from #510. The same for what the first process sends to a child, there with a bound on the shared memory too, from #772. When the child's process has ended, its control pipe is disconnected, so that no thread stays for it, from #718. Windows only. |
  | `read-event` | A read that gets no event from Windows leaves its receiver as it was: before, the pipe's handle was closed and old bytes of the buffer could be read again. From #510. Windows only. |
  | `receiver-ends-alone` | A receiver in a set that cannot be read again ends alone. Before, the whole set returned the error, and the messages collected before it were lost. From #800. Windows only. |
  | `receiver-refused` | A receiver that a set refuses (no pipe, no read access, or tied to another completion port) ends alone. Before, the router panicked and every route of the process ended. When the router's own wake-up channel ends, its panic says so. From #816. Unix, since #1143: a receiver that cannot be added to the `epoll` set (no watch or memory left) is closed and reported as ended, so that its route alone ends; before, the router panicked. Windows, Unix, and the router everywhere. |
  | `packet-is-a-hint` | A set of receivers takes a read as ended when the read itself says so, and a completion packet only as a hint which one to look at. A packet that belongs to none of its reads is passed over, and is no panic; a read that ends at once needs no packet from Windows, because the set posts one of its own; messages of different channels are reported in the order in which they came, which the first process relies on; dropping a set waits at most two seconds. From #873. Windows only. |
  | `read-signal` | A signal that interrupts a read is not an error of its channel: the read goes on for the time that is left. From #772. Unix only. |
  | `no-panic-without-descriptors` | A message whose descriptors the process cannot take, at its limit on open descriptors, is refused whole and is no panic, from #532. |
  | `untrusted-message` | A message cannot end the process that receives it: shared memory is sealed to its size, stated lengths are bounded, and what cannot be taken is an error of that message, from #687. On Windows a receiver that is read by itself, and not in a set, reports such a message as one that does not read too, from #510; before, it reported an error of the channel. |
  | `unfinished-message` | A set of receivers, and so the router, no longer waits for a message of several pieces whose rest has not come: it reads the other channels, with bounds on what it keeps for each group and a limit on how long such a message may stand still ([page](../design/process-broker/645-unfinished-messages.md)), from #645. Linux and Windows (and FreeBSD, OpenBSD, illumos, which we do not build); not macOS. |
  | `read-no-packet` | A read of a receiver, in a set or by itself, queues nothing by itself to the completion port that its end is on, so an end keeps its port ([page](../design/process-broker/710-an-end-keeps-its-port.md)). From #710. Windows only. |
  | `fair-turn` | A set of receivers, and so the router, takes a limited share from a channel in a turn, so that one that is always full does not keep the others waiting ([page](../design/process-broker/1001-a-channel-has-its-turn.md)), from #1001. The limits are for Unix; on Windows a turn was bounded already. |
  | `late-read` | A read that ends just after `try_recv_timeout` or `try_recv` has stopped waiting for it is fetched like any other. Before, the next fetch waited for it without end, and the first process could stand still while it started a content process. From #879. Windows only. |
  | `unreadable-cause` | A message that cannot be read says whose doing that is: the receiving process's own (no descriptor, memory or other resource left) or the sender's, so that the first process does not count its own shortage against a content process ([page](../design/process-broker/835-unreadable-messages.md)), from #1372. Unix and Windows; macOS is not done. |
  | `send-lists` | The channels and shared memory that a thread collects while it writes a message, and those it holds while it reads one, are given up when that ends early, by an error or a panic. All systems. |
  | `callback-panic` | A callback of a router that panics no longer ends the router: the panic is caught, the route's callback is dropped and the other routes go on ([page](../design/process-broker/917-router-panic.md)), from #917. All systems. |
  | `depth-limit` | A message is read only if its values are nested no deeper than 256 levels; a deeper one is returned as one that cannot be read ([page](../design/process-broker/1482-how-deep-a-message-is-nested.md)), from #1482. All systems. |
  | `discard` | A receiver can be dropped together with the handles of the message that waits in it, and never waits for the sender: the gate drops display lists on a thread that all content processes share, from #1285. Only an end that is known to be an overlapped pipe is read. Windows only. |
  | `channel-ends` | Since #1804 the first process does not wait for a content process when it uses or closes a channel end that came from one: a handle that is not a channel end of the kind that this library makes is refused when it is taken in, `try_recv` does not wait for the rest of a message, and a `send` to a content process is queued, unless the thread serves that process only. Windows only. |
  | `fallible-regions` | A shared memory region that cannot be made or copied can be had as an error, and a `send` whose copy cannot be made returns one and sends nothing, from #532. All systems (on macOS a large message can still panic). |
  | `unread-bytes` | A sender can ask how much of what was written into its channel the receiver has not taken, from #532. Linux only. |
  | `early-end` | A channel's end counts only when a second read finds nothing either. Linux can report the end while messages wait, when the sender sends and closes during the read; they were then lost and nobody was told, so that a page load could wait for ever, from #1656. The same loss took the new token of a `blob:` address, from #2040, whose test forces the order. Unix but macOS. |
  | `serialized-count` | How many channels and regions a thread has serialized and not sent, from #532: a measure of an answer counts what its message would carry, whatever types are in it. |
  | `empty-packet` | A packet with no bytes reads as the end of its channel, as before; descriptors that came with it are closed and no longer stay open, from #1656. Unix but macOS. |
  | `failed-connect` | Connecting, making the one-shot server and accepting close their descriptor when they fail, from #2505. ipc-channel's own commit `98bdebaaf656`, which is in its 0.23.2. Unix but macOS. |
  | `region-kind` | A region of shared memory that arrives is used only if it is of the kind that this library makes; a message with another is returned as one that cannot be read, from #1999. Windows only. |

- **The pin** in the root `Cargo.toml` is the full id of the commit of the newest topic: since #2040 that of the test added to `early-end`, `b422f93433f58c544829976c49ada1a120c7b061` (the last commit of its pull request in the fork, a merge that also holds `region-kind`); before, since #1999, that of `region-kind`, `5f9667489d03c143ee5134c29e2d4bbdddb0de45` (the last commit of its pull request in the fork); before, since #2505 that of `failed-connect`, `5d1d9943b48f0c0d1332c352a3bff732d8d021d1` (the last commit of its pull request in the fork); before, since #1656, that of `empty-packet`, `96e559b421aafdaa9e78c12f6384ea89069f8a42` (the last commit of its pull request in the fork); before, since #532, that of `serialized-count`, `349f44ffb4e92f8df12f49b0ce2906d70571f711`; before, since #1656, that of `early-end`, `f4e5aa1566caa630dbf84d7b903251721732309e` (the last commit of its pull request in the fork); before, since #532, that of `unread-bytes`, `e83fb5f35a5fa271f2fcf78b2ccfcb6798d98281` (the merge of its pull request in the fork), which also holds `fallible-regions`; before, since #2010 that of `unfinished-message`, `7d1c67d0796a9347ae717958b9f546ed6743af07` (the last commit of its pull request in the fork, which changes its Windows tests only); before, since #1804, that of `channel-ends`, `dce9aa5bba57dfb834abf4ccdbd2c525d3a92489` (the last commit of its pull request in the fork); before, since #1756, that of `discard`, `4d0f4e82c49cae6c7efc3650bc8901aedb5c27b2` (the merge of its third pull request in the fork); before, since #1285, that of `discard`, `cddef59c3cfccf4c7939023257e2e4d744bd5aca` (the merge of its pull request in the fork), which also holds a second part of `send-lists`; before, since #1143 that of `receiver-refused` (its Unix part), `819c1072a384dd0e7062ace656fe870b11813480` (the merge of its pull request in the fork), which also holds `depth-limit` and `callback-panic`; before, since #1482 that of `depth-limit`, `c8487b87b98ce163895d2880b6f4bb9113e3413a` (the last commit of its pull request in the fork), which also holds `message-size` and `callback-panic`; before, since #917, that of `callback-panic`, in `9f4964c98a2be71ab45d59c7cf2c4fbcf855acb5`, a later merge in the fork that also holds `message-size` (#1482) and the mend of its test; before, since #645, that of `send-lists`, `e89b718d32505491e5531b3f2e2ed75c035c9489` (the merge of its pull request in the fork), which also holds the Windows part of `unfinished-message`; before, since #1372, that of `unreadable-cause`, `fa5531985eccc0d1f09f5270458f056abbaefd61` (the merge of its pull request in the fork); before, since #879, that of `late-read`, `5151c1764e2ddc45051d67ee819e06040468d52f` (the merge of its pull request in the fork), which also holds a second part of `unfinished-message` and `read-no-packet` (on Unix, a group with 8 unfinished messages has its other channels wait instead of losing a message; on Windows, a set posts its own packet for a read that has ended at once); before, since #1001, that of `fair-turn`, `e2317e9a2db36b27e9900338685f5c9c5ab4a47e`; before, since #710, that of the second part of `read-no-packet`, `662fa1fe5ab4d5be1876cf38cc58ca9db3370523` (the merge of its second pull request in the fork), which also holds `unfinished-message`; before, since #873, that of `packet-is-a-hint`, `86cc9e5c83b68bb4eafc745f47d12e9be7f079a9` (the last commit of its second pull request in the fork), which also holds `receiver-refused` (#816) and a steadier test of `no-panic-without-descriptors` (#836); before that, since #772, that of the second part of `transit-bound`, `586e4cd9eff4d69ee2111c041e92b263f242026f`, which also holds `read-event`, `receiver-ends-alone` and `read-signal`; before that, since #510, that of the second part of `untrusted-message`, `e1bdbca7e8d3b2ff608279b57295626c40ef7493`; before that, since #687, that of its first part, `4d0176de8af6f9756984440c9470a683caee5dab`; before that, since #272, that of `child-channel`, `dd1cb11512b88b3834ffc2491c3ad34d975176ee`; before that, that of `receiver-handle` (#271), `ac5d645e176e1ffd6a8ec59ca6503c955cc754e8`, the second commit of `large-send` (#243), `ddc6922d83a100defb8473da00fa5d9332d53da9`, and that of `broker-handles`, `4db1d3d7d6cf6491d2ad84bd47eb0bd035c7c321`. `deny.toml` allows that one address as a Git source, beside those of our other forks.
- **A change to the fork** goes through a pull request in the fork, and then a pull request here moves the pin and does nothing else ([0003, section 4](0003-boa-and-wasmtime.md#4-who-may-move-a-pin-and-how)). For this fork the evidence of a move is: the pull request in the fork; the fork's tests passing on Linux, and on Windows in our `Windows build and test` check; and the smoke test with `--sandbox` passing there. The pull request of #243 moved the pin and, in the same change, made the launcher use what the pin brought (the limit of [section 8](#8-a-large-message-whose-receiver-is-gone), and a test through the launcher): the two are one fix, and the pull request says so. The pull request of #772 did the same: only the launcher can say which child reads the first channel. So did that of #645: only the browser can say which process writes a channel. So did that of #1804: only the broker can say that the writer of a content process's answers serves that process alone, so that its `send` may wait (`preck/broker/src/answers.rs`). So did that of #1285: only the browser can say which receiver is dropped unread.
- **Why 0.23.1 and not 0.23.2.** The ipc-channel project published 0.23.2 on 5 December 2026. This tree had 0.23.1, and nobody moves a pin in passing. Moving to 0.23.2 is a change of its own: a branch `preck-0.23.2`, the topics applied again, and a pull request here.

## 5. What the fork costs

**Carrying it.** The difference from ipc-channel in its own files is 259 lines added and 201 removed, in five files: `src/platform/windows/mod.rs` (how handles are sent and received), `src/test.rs` (the helper that starts the test processes, which on Windows now gives them a control pipe), and 20 lines in three others. A sixth file of ipc-channel, `src/platform/windows/tests.rs`, held its Windows tests of the code that is gone; it is replaced whole by tests of the new code (411 lines out, 338 in). The rest is new files. The topic `large-send` (#243) added 13 lines to `src/platform/windows/mod.rs` and removed 7, which makes the difference 269 lines added and 205 removed in the same five files; its code is one new file of 273 lines, and its tests another of 393. In the twelve months before this record the ipc-channel project made 23 commits up to 0.23.1, six of which touched `src/platform/windows`, and it published five versions in 2026: 0.21.0 in February, 0.22.0 in April, 0.23.0 in September, 0.23.1 in October and 0.23.2 in December. Each release that Servo takes means one new branch and one topic to apply again; a release that rewrites how the Windows back end sends handles would mean writing the topic again.

**The monthly merge of Servo depends on it.** This is the cost that is new. When Servo moves to a newer `ipc-channel`, the merge meets our line in the root `Cargo.toml`, and it cannot build until the fork has a branch for that version. Whoever makes the merge checks the version of `ipc-channel` first, as they check `icu_capi` for Boa.

**It has no checks of its own.** The fork's first commit removes ipc-channel's workflow, and Actions are to be switched off in its settings, as in Boa's (a step for the orchestrator: a worker cannot change a repository's settings). The Windows back end can be tested on Windows only, and our build container is Linux. So the `Windows build and test` workflow here fetches the pinned commit of the fork and runs its tests (`cargo test --locked`, in a checkout beside ours). That is a step that every pull request pays for.

**At run time,** a message with handles that a content process sends or receives costs one exchange on its control pipe, where before it cost opening a process. A message without handles costs what it did. In the first process a handle goes into a table and out again. One figure, from the test in which a child under the token sends the first process 500 messages of each kind, in a debug build on a `windows-2022` runner of our checks: the child took 2.5 microseconds to send a message without a handle and 66.6 microseconds to send one with the sending end of a channel in it; a second run gave 2.2 and 56.0, and a third 4.2 and 97.4. Those are three runs on three runners and not a benchmark, and the test prints the figures and requires nothing of them. The same message with 0.23.1 was not measured, so the figure says what a handle costs now and not whether that is more or less than before.

**Windows is now different from the other systems in how a child gets its first channel,** which is one more thing to keep in mind when reading `preck/process`. The difference is in one file.

## 6. What it does not do

- **It is not a lockdown.** The test token keeps a content process from the first process and from nothing else: not from the user's files, and not from another content process. #96 is the lockdown.
- **A handle whose message was sent and is never received stays open in the first process.** In 0.23.1 such handles stayed in the process that had made the pipe, which was often a content process that ended sooner. Since #510 the first process counts what a child has deposited and nobody has redeemed, and holds at most 8,192 such handles for one child (`MOST_IN_TRANSIT_FOR_A_CHILD`, as many as one message may need): a deposit beyond that is refused whole, and the child's `send` fails. What a child leaves behind is closed 30 seconds after it has ended (`GRACE_AFTER_A_CHILD`), so that messages it sent just before can still be read. **Since #772 the first process also counts what it sends to a child itself**, because a child that has been taken over can read its answers and redeem none of their handles: at most 8,192 handles that the child has not redeemed (`MOST_IN_TRANSIT_TO_A_CHILD`), with at most 512 MiB of shared memory behind them (`MOST_SHARED_IN_TRANSIT_TO_A_CHILD`; a message that is larger by itself goes through when no other shared memory waits). Beyond that the first process's `send` fails, so the child loses that stream, and what is left is closed with the rest 30 seconds after the child has ended. The child is known from the sending end: the child gave it to the first process, or the first process made the channel and gave the child its receiving end; for the first channel, which the child inherits, the launcher says so. Three limits are left. A handle whose message is lost keeps its place in that count until its child has ended, so a child must not receive handles directly from a child that serves others too: it could stop that child from sending any. How much memory is behind the handles that a *child* deposits is not known to the first process, and so not bounded ([#719](https://github.com/preck-dev/project-sisu/issues/719)). And there is no bound for all children together. Since #243 a message that could not be sent is not among these: its sender takes its handles back ([section 8](#8-a-large-message-whose-receiver-is-gone)).
- **Because of that, a large message to a process that had ended could block its sender for ever. Since #243 it does not.** When this record was merged, the reading end of a large message's channel waited in the first process's table, and a receiver that ended first left the thread that sent in `send`. It was seen on a runner and not only reasoned: in a version of the fork that was broken on purpose, so that a child could not take its handles, the test in which the first process sends that child 300,000 bytes did not end in 200 seconds, and the same broken version with a small message in place of the large one failed after the 60 seconds that the test waits. [Section 8](#8-a-large-message-whose-receiver-is-gone) has the cause, the change, how 0.23.1 compares, and what is left: above all, that a channel end inside a message which was sent and never received still stays open, so that whoever waits at its other end waits for ever. That belongs with what happens when a content process dies (G11 of [process-split.md](../design/process-split.md)).
- **The first process does not look at what kind of object a child deposits.**
- **Only a first process and its children pass handles.** A process that was not started through the launcher can still exchange messages without handles with any of them. Nothing in the engine starts a process any other way.
- **A channel is still a named pipe underneath**, made and connected at once by the process that calls `ipc::channel()`. A content process makes channels of its own, so #96 has to allow that or move it to the first process. (It was moved, in issue #272: [section 9](#9-a-child-asks-the-first-process-for-its-channels). A channel is still a named pipe; it is the first process that makes it.)
- **A child inherits every handle of the first process that is inheritable at the moment it starts**, not only the two it is meant to get. Rust's standard library makes its own handles non-inheritable, and the launcher marks the two for one start at a time; a library that makes inheritable handles of its own would leak them into every child. Giving a child an exact list needs a call that Rust's `Command` does not offer in a stable release. This is for #96 as well. **Since #1066 this is settled:** on Windows every content process is made with a written list of the handles that it inherits, also with no lockdown ([process-lockdown-windows.md, 3.6](../design/process-lockdown-windows.md#36-what-a-child-inherits-since-1066)).
- **The first process trusted the framing of a message from a content process**: its lengths, and the size of a large message. The ipc-channel project has an open report about that on Linux.[4] It is not this gap; the topic `untrusted-message` (#687) checks both.

## 7. The check for `OpenProcess`

`python3 etc/ci/check_no_openprocess.py`, a step of the `Dependencies` check. It asks Cargo for the crates that the workspace's members depend on for `x86_64-pc-windows-msvc` through ordinary dependencies, reads every `.rs` file of those crates and of the workspace's own, and looks for the word `OpenProcess` (and `NtOpenProcess` and `ZwOpenProcess`, the system call under it) outside comments. Every place has to be covered by a line of `etc/ci/openprocess_allowed.txt`, which gives the crate, the files and the reason why a content process cannot reach a call from there. It fails on a place that no line covers, and on a line that covers nothing any more.

What it is and is not:

- **It errs on the side of failing.** It reads crates that only the first process uses, and declarations as well as calls. A line in the list is the place where someone has to say why a use is not a call that a content process reaches.
- **It reads Rust only.** The C and C++ code that is built into servoshell (SpiderMonkey above all) and the libraries that it loads are not read. For the code that is built in there is a second check, a step of `Windows build and test`: it reads the import table of the `servoshell.exe` that was just built and fails when the function is in it. When this record was written the program imported from 48 libraries and did not import the function. The libraries that the program loads are listed by that step and not judged: two of the libraries beside the program, `gio-2.0-0.dll` and `libwinpthread-1.dll`, which come with GStreamer, import `OpenProcess`. Whether a content process loads them, and what a call from them is to meet there, is for #96.
- **It reads source and not the program.** A function that is looked up by its name at run time, in a string that does not contain the word, would pass.

`docs/checks.md` says how to run it and how to read a failure.

## 8. A large message whose receiver is gone

Added by [#243](https://github.com/Preckster/project-sisu/issues/243), on 11 December 2026.

### What went wrong

A message of more than about 64 KiB does not fit into one write to a pipe, so ipc-channel sends it through a channel of its own. The message proper carries that channel's receiving end, and `send` then writes the data into the channel and returns when the receiver has read it. Since `broker-handles` the receiving end travels as a ticket, and until the receiver redeems the ticket, the handle is in the first process's table ([section 3](#in-the-fork-tickets)).

A receiver that ended before it had redeemed the ticket left the handle there. The channel therefore still had a receiving end, Windows had no reason to fail the write, and the thread stayed in `send` until the first process ended. The first process holds the table, so it was the first process's own handle that held its own thread: a content process that was killed while the first process sent it something large took that thread with it.

### How ipc-channel 0.23.1 compares

Read from the code of the published crate, not run. In `send` (`src/platform/windows/mod.rs`, lines 1436 to 1452) it moves the receiving end of the large message's channel into the process that **made the pipe** of the channel that the message goes into (`GetNamedPipeServerProcessId`, line 1338), and then writes the data with a plain `WriteFile` (line 1102, in `write_buf`, which `send_raw` calls at line 1386 and `send` reaches at line 1490). So:

- **When the receiver made the channel itself,** the handle is in the receiver and ends with it. The write fails, and `send` returns an error. No fault.
- **When a process that outlives the receiver made the channel,** the handle stays open in that process, and `send` waits for ever: the same fault. The first process makes most of a content process's channels and sends it their receiving ends when it starts, so this is the usual case for a message from the first process to a content process.
- **When the receiver is there and does not read,** `send` waits for as long as that lasts. That is so on every system: on Linux a large message goes through a socket of its own, and `sendmsg` waits when the socket's buffer is full.

So the fork did not bring the fault; it widened it, from channels made by a process that outlives the receiver to every channel. Nothing was reported to the ipc-channel project.

### What the fork does now

The topic `large-send`, in `src/platform/windows/large_send.rs` of the fork:

- **The write can be given up.** The sending end of a large message's channel is opened for overlapped writes, and the sender waits for the write in steps of a tenth of a second.
- **At each step the sender asks whether the receiver is gone.** It asks Windows about its own sending end of the channel that the message proper went into (`PeekNamedPipe`). When the receiving end of that channel has been closed, because its process has ended or has dropped it, nobody can receive the message any more: the write is cancelled, and `send` returns the error (`ERROR_BROKEN_PIPE`).
- **A process can set a limit** for a receiver that is there and takes nothing: `ipc_channel::platform::broker::set_large_send_limit`. When it has passed, `send` returns the error `ERROR_TIMEOUT`. A caller of `IpcSender::send` knows it by its number, `platform::broker::LARGE_SEND_TIMED_OUT`, and not by its kind, which is not `TimedOut`: ipc-channel passes Windows' errors on as `HRESULT`s, which Rust does not sort into kinds. There is no limit unless one is set. It is counted in the steps that the message waited, so the time that the computer was asleep does not count. The message is lost: its receiver, if it reads on, gets an error in the message's place, and then the messages after it. The first process therefore writes nothing more into that channel when it is a content process's (F31 of [process-broker.md](../design/process-broker.md)).
- **Whenever a message cannot be sent, the handles that were deposited for it are taken back** out of the table and closed. That holds for a message of any size; before, a write that failed left them there. A channel end inside the message is closed with them, so whoever waits at its other end sees that the channel has ended.

No process gets a new right by this. Taking a handle back is redeeming one's own ticket and closing what comes, which any holder of a ticket could do before.

### What the launcher does

`preck/process` sets the limit to **30 seconds** (`preck_process::LARGE_SEND_LIMIT`) for the whole process when it starts its first child, unless the program has set a limit of its own before. A process that starts children is a first process, and that is the process which a content process must not be able to stall.

Why 30 seconds: most messages to a content process are taken from their pipes by a thread that does nothing else (`router-proxy`), so a page that computes for a long time still takes them. A large message that nobody has taken for 30 seconds therefore most likely means that the process is not running at all: it is frozen, stopped in a debugger, or swapped out. It can also be a channel that a busy thread of the content process reads itself; which channels those are was not listed. What happens after the error is what Servo does with any `send` that fails. Ending a content process that hangs is not decided here; it is G11 of [process-split.md](../design/process-split.md).

One thing to know when debugging: a content process that is held in a debugger for more than 30 seconds loses a large message that the first process sends it in that time.

### What was measured

On `windows-2022` runners of our checks, in debug builds. The figures are from run [48800209551](https://github.com/Preckster/project-sisu/actions/runs/48800209551), which ran the pinned commit. In brackets are those of the three runs before it in which the tests also passed: [48793362696](https://github.com/Preckster/project-sisu/actions/runs/48793362696) and [48798168697](https://github.com/Preckster/project-sisu/actions/runs/48798168697) ran the first commit of the topic, and [48799225903](https://github.com/Preckster/project-sisu/actions/runs/48799225903) both, with the first still pinned for the launcher's test (the second commit gives the error of the limit a number and changes nothing that runs outside the tests). Each message is 300,000 bytes with the sending end of another channel in it.

| Case | What `send` did |
| --- | --- |
| The first process sends to a child that holds the receiving end and reads nothing | It waits, as on every system (watched for 2 seconds) |
| The child is then killed | An error 23 ms after the kill (66, 32, 101) |
| The same, through the launcher, with a child under the test token | An error 78 ms after the kill (94, 62; the first of the four runs did not have this test) |
| The same child left alone, with a limit of 3 seconds | A time-out error after 3.27 s (3.26, 3.27, 3.25) |
| A child sends to the first process, which drops the receiving end unread | An error; the child had ended 60 ms after the drop (10, 20, 80) |
| One process; the receiving end is dropped while the message waits | An error 63 ms after the drop (47, 72, 15) |

After each of the fork's four the first process's table held none of the message's handles, and the channel inside the message had ended. The launcher's test does not look at the table.

The tests are four in the fork (`src/platform/windows/large_send_tests.rs`, run by the step that runs the fork's tests in `Windows build and test`), and one in `preck/process/tests/windows_token.rs`, which is the third row. The tests require 5 seconds where the table says milliseconds, so that a busy runner does not fail them. Each of the fork's four runs again in a process of its own, where the table is empty and no other test sees the limit.

### Broken on purpose

Each test was shown to fail. Five versions of the fork with one thing broken each were run on a runner (the same run, from the scratch branch `scratch/243-large-send`):

| What was broken | Tests that failed, of the four |
| --- | --- |
| The write is waited for without a step, which is the plain write that was there before | All four. The first says "send did not return within 5s of the kill": the fault of #243, seen on a runner |
| The sender never asks whether the receiver is gone | The three without the limit |
| The limit is never reached | The one with the limit |
| The handles of a message that could not be sent are not taken back | All four: `send` returned its error, and the table still held 2 handles (1 for the child's message) |
| They are not taken back when the write of the message proper fails | The one-process test, where a message is sent after its receiver was dropped |

The launcher's test was shown to fail in the same run: against a copy of the pinned commit with the first of these five changes in it, it ended with "send did not return within 5s of the kill".

### What it does not do

- **A message that was written, and whose receiver ends before reading it, still leaves its handles in the first process's table** until that process ends. Only a sender that is still in `send` takes them back. One consequence is a wait of the same family as the one that was fixed: a sending end inside such a message stays open, so a thread that waits at the other end, for an answer or for the channel to close, waits for ever. 0.23.1 has that too, for channels made by a process that outlives the receiver. Mending it means that the first process drops what waits in its table for a channel that no longer has a reader, which needs the table to know which channel each handle waits for. It is listed as a follow-up of #243 and belongs with G11.
- **A receiving end that is itself inside a message which nobody has received looks open,** because it is open, in the table. A sender to that channel cannot tell that nobody will read; only the limit ends its wait.
- **A channel whose buffer is full of unread messages makes every `send` to it wait,** large or small, as on the other systems: about 68 KiB of messages that the receiver has not taken. The limit does not cover that wait. Nor does it cover the question at each step when another thread is in such a wait on the same channel: the sending ends of a channel are opened for one operation at a time, so the question waits behind that write (reasoned from how Windows treats such a handle, not measured). Both end when the receiver ends.
- **The limit is one number for the whole process,** not one for each channel or each child.
- **Nothing ends a content process that hangs.** After 30 seconds its large message is given up; the process is still there (G11).

## 9. A child asks the first process for its channels

Added by issue #272. Windows only; the fork's topic `child-channel`.

### What was in the way

`ipc-channel` makes a channel in the process that asks for it, in two steps: it makes a pipe with a name (`\\.\pipe\rust-ipc-` and a random number), and opens that pipe by the name to get the other end. Under the tokens that the lockdown of issue #96 is to use, Windows refuses one step or the other: the probe's child, started alone, is refused a channel under every token but the plainest one ([sections 5.1 and 5.4 of the design note](../design/process-lockdown-windows.md#54-the-transport-under-each-token)). A content process of the engine makes channels as soon as it has started, and under the token of the design that was the first thing that ended it ([section 5.7](../design/process-lockdown-windows.md#57-the-engine-under-the-pieces)). Issue #271 took the channel of the start itself out of the child; this takes the rest.

### What the fork does now

- **A child asks.** `platform::channel()`, which is what `ipc::channel()` and `ipc::bytes_channel()` call, begins with three lines: in a process that has a control pipe, which is a child that the first process started ([section 3](#in-the-fork-tickets)), it sends a request over that pipe and gets the numbers of two handles back. The channel for the data of a large message ([section 8](#8-a-large-message-whose-receiver-is-gone)) is asked for in the same way, as a second kind, because its sending end is opened otherwise.
- **The first process makes the pipe, moves both ends into the child, and keeps neither.** It makes the channel as it makes its own, and moves each end with `DuplicateHandle` and the flag that closes the handle where it came from, with the handle to the child that it has had since it started the child. So the two handles in the child are the only ones, and the channel closes when the last holder of an end lets go, as a channel that the child had made would. Nothing calls `OpenProcess`.
- **Every channel of a child is asked for,** also under a token that would allow the name. There is then one way, and it is the one that the checks run under the tokens that are turned on today, which do allow the name.
- **A first process, and a program with one process, make their channels as before.**
- **Each process counts** the channels that it made itself, those that it asked for, and those that it made for its children (`platform::broker::channel_counts`). The probe of the Windows lockdown reads the first two in the child.

No process gets a new right by this. What a child gets is two handles to a pipe that only it holds, which under the test token of issue #91 it could have made itself.

### In `preck/process`

Nothing but the pin: the launcher serves a child's control pipe from the moment the child exists, and a channel is one more kind of request on it. The crate's tests and the probe changed, and are what shows the change.

### What it costs, and what was measured

One request and one answer on the control pipe for each channel that a child makes. [Section 5.12 of the design note](../design/process-lockdown-windows.md#512-a-childs-channels-since-272) has what was measured, made from the log of its run: what a channel costs a child beside one that the first process makes itself, how many channels a content process of the engine asked for, the probe under each token, the engine under them, and the broken versions that each test was shown to fail on.

Issue #272 asked whether the first process should hand a child a stock of ready channels, if a request for each is too costly. The count says that it need not, and there is no stock: [the same section](../design/process-lockdown-windows.md#what-a-channel-costs-and-how-many-there-are).

### What it does not do

- **Nothing limits how many channels a child asks for,** beyond 64 in one request (a child asks for one at a time). Both ends go into the child, so the handles count against the child; the pipes are objects that the first process made, and each lasts until the child closes its ends or ends.
- **A one-shot server is still a pipe that the process makes by name,** and so is the control pipe that a process makes for a child of its own. A search of the engine's code (`components`, `ports`) finds no one-shot server, and `preck/process` uses one on the other systems only; a control pipe is made by the launcher alone. A child of a child is not thought of.
- **A child with no first process** (a control pipe that is broken, a first process that has ended) gets an error for a channel, where before it got a channel. `ipc::channel()` could always return an error; code that unwraps it ends the process. What the engine's content process does then was not tried.
- **The request is one more thing that a child can send the first process.** A request for a kind of channel that does not exist, or whose count does not fit its bytes, is treated as bytes that are no request were before: the first process stops serving that child's control pipe. A request for more than 64 channels is answered with an error, and the next request is served. The fork's tests require both.

## Rejected in the design of the chosen option

- **A handle to the first process in each child, with the right to duplicate handles only.** It would keep ipc-channel's design and move only who opens whom. It is option C by another road.
- **A ticket that is the handle's number in the first process.** Shorter, and it needs no table. But a number can be guessed, and a child could then redeem a handle that was never sent to it.
- **Passing handles through the first process for the children only, and keeping 0.23.1's way inside one process.** Two ways to do one thing, and the old one is the one with the leak.
- **Setting the integrity level in the child, at the start of `enter`.** The child would then run its first instructions under the first process's token, and a lockdown that a process puts on itself is weaker than one that is on it from the start. The Windows lockdown of #96 will be put on from outside, and the test token goes the same way.

## Sources

1. Microsoft Learn, "Process Security and Access Rights", <https://learn.microsoft.com/en-us/windows/win32/procthread/process-security-and-access-rights>, as quoted in [the process split](../design/process-split.md), source [5].
2. ipc-channel, issue 461, "Windows: receiver leaks one handle per received shm region / channel end", open, <https://github.com/servo/ipc-channel/issues/461>, and its pull request 462, open, <https://github.com/servo/ipc-channel/pull/462>. Read on 11 December 2026.
3. ipc-channel, issue 425, "Support for process in different window sessions", open, <https://github.com/servo/ipc-channel/issues/425>. Read on 11 December 2026.
4. ipc-channel, issue 457, "remote-peer can trigger UB/panic in ipc-channel", open, <https://github.com/servo/ipc-channel/issues/457>. Read on 11 December 2026.
