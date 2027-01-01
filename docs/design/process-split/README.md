<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The process split as the default: what is missing (issue #942)

State of 31 December 2026. It follows [the measurements](../../measurements/process-split.md), which were made with
`servoshell`. This page adds a trial of our own window on Windows. The lists were read from the issues and documents
of `dev` at `214059eb5c`.

**The two switches.** The *split* runs pages in content processes (`--multiprocess`). The *lockdown* (`--sandbox`)
takes rights away from those processes. The split alone promises no protection: a content process without the
lockdown can do what the user can.

## In brief

- **In a trial on Windows nothing failed under the split, with or without the lockdown, that works in one process**
  (section 3). Ten small tabs of ten sites take 1.4 times the private memory of one process.
- **Before the split is the default** there are two things to do: an open point about memory shared between the
  processes in a long session, and a way to turn the split off, with the checks run both ways (sections 2 and 6).
- **WebAssembly does not come with the split alone.** A release on Boa offers it only with content processes *and*
  the lockdown (issue #2131), and only after the audit of the lockdown (#1595). So a switch to Boa that is not to
  lose WebAssembly waits for both defaults and the audit. It is a decision and not a limit of the program: a
  development build compiles modules in one process too (seen in the trial). The release build on Boa behaved as the
  rule says.
- **The audit can be done within the team.** #1595 asks for somebody who did not write the parts, not for an outside
  firm. The documents must then say plainly which it was (section 5).
- **No first step "a content process only for pages that ask for WebAssembly"** (section 4).

## 1. Where the criteria of #942 stand

| Criterion | State |
| --- | --- |
| Measurements in three modes | Made on Linux and Windows. Left out then: our own window (Windows: section 3 below), sound and video |
| Why a tab keeps the process of its first `about:blank` | Found |
| How much more memory is acceptable | Decided: at most twice one process with ten tabs of ten sites, at most 100 ms more to the first page; sites never share a process |
| The split becomes the default first | **Open** |
| No user namespace and no Landlock: a page says why | Done (#1171) |
| A tab does not keep the process of every site it has left | Done (#1170) |

Of the issues that the decision on the defaults named, those for the split (#934, #940, #843, #532, #805, #788) are
closed, and so are #935 to #939, #941 and #943. #944 and #945 are open for a box or two each.

## 2. The two lists

"Default" says what waits for the item: **split** (the first switch), **lockdown** (the second), or **neither**
(a feature that is off, or no matter of the defaults).

### What an honest page needs

| What | Windows | Linux | Default |
| --- | --- | --- | --- |
| The window's option, frames and redirects of other sites, shared workers, the descriptor budget, `document.open()` | Done | Done | — |
| Large answers, many IndexedDB requests, Back in a window a page opened, painting's share, WebGL translation (#1617, #1628, #1618, #1647, #1579) | Done | Done | — |
| A failed channel no longer ends the first process or a gate (#1804, #2399, #2444) | Done | Done | — |
| What waits for a process is bounded (#719) | Built; one point open: a long-lived process may use up its share of shared memory through messages that nobody read | Same question not looked at | split |
| A way to turn the split off again, and the checks run with the split as the default | Missing | Missing | split |
| A script of another site served with a general type is emptied (#949) | Open; 1 of 1,001 scripts counted | Same | neither |
| About once in 5,000 runs a window is gone (#1882); once in 3,000 a `blob:` video is refused (#2040) | Releases play no audio or video; not seen without it | Open | split, on Linux |
| Audio and video under the lockdown (#460) | Releases play none in any mode. A build that plays would lose it under `--sandbox`: there is no media process for Windows | A media process exists behind a preference; releases have no media library; on Ubuntu it needs a profile (#610) | lockdown, once there is media |
| The trace of a crash under the lockdown has no names (#2005) | Open; hinders us, not a page | Same | lockdown |
| Time zone and language without opening a file (#1976) | Both were right under the lockdown in the trial | Open | lockdown, Linux |

### What a content process that was taken over must not be able to do

| What | Windows | Linux | Default |
| --- | --- | --- | --- |
| The first process checks what a content process asks; the inventory of messages (#1402) | Done for what is on, but for the rows below | Same | — |
| The lockdown itself | Built (#943, #945, #1566); open in #944 and #945: Windows 10, and "it is a boundary" | Built as an allow list (#935 to #939); what is left of #700 is to be read against it | lockdown |
| Numbers that are not pages are held to their sender (#1600) | Partly done | Partly done | lockdown (see below) |
| Look at a shared memory region before using it (#1999) | Open | — | lockdown (see below) |
| Bounds: descriptors written to a process (#2108), request bodies (#1530), cursors (#1783), memory of a process (#2127), the rest of #719 | Open | Open | lockdown; #2127 also serves honest heavy use |
| The first process does not wait without end for a process (#771, #533) | Open | Open | lockdown |
| Fonts are checked before the first process reads them (#684) | Open | Open | lockdown |
| Narrower answers about other pages (#737, #2001, #513) | Open | Open | lockdown |
| Gates for WebGPU, service workers and WebXR (#509, #512) | Off | Off | neither, until switched on |
| **The audit by somebody who wrote none of it (#1595)** | Open | Open | **lockdown** (section 5) |

The issues #1600 and #1999 ask for their work before the *split* is the default. This page puts them with the
lockdown: without the lockdown a content process already has the user's rights, so they protect nothing on their own.
Changing that order is a decision, not part of this page.

## 3. The trial on Windows

Our window (`preck-shell`), built by GitHub from `dev`, on a Windows 11 virtual machine with a GTX 1070, 4 cores,
6 GB and a virtual screen of 60 Hz. Three modes: one process, `--multiprocess`, `--multiprocess --sandbox`.
Small pages written for the trial came from a server on the same machine.

The program was a release build without a recorded profile (`dev` at `214059eb5c`, SpiderMonkey). Each comparison
was run once unless said, on a machine that other jobs used before and after.

| Tried | One process | Split | Split and lockdown |
| --- | --- | --- | --- |
| WebAssembly: compiled at once, later, and in a worker | works | works | works |
| WebGL, storage, cookie, `blob:`, shared worker, a frame of another site, time zone, language, fonts, canvas | same answers | same answers | same answers |
| A window opened by a click (`window.open`, and a link with `rel=opener`) to another origin: message there and back, `window.close()` | works | works | works |
| A `file:` page with a picture and a script | works | works | works |
| A sign-in form, without signing in: typing, copy and paste, password, drop-down list | works | works | works |
| A click on the file field | no dialog seen | no dialog seen | no dialog seen |
| Audio and video (MP3, Ogg, MP4, WebM) | media error | media error | media error |
| IndexedDB (off unless switched on) | absent | absent | absent |

**Nothing was found to fail under the split, with or without the lockdown, that works in one process.** Audio, video and
the file dialog fail in one process too.

**Ten websites**, front pages, positions 1, 2, 5, 6, 7, 10, 12, 13, 14 and 15: the pictures taken after half a minute
show the same pages in all three modes (the one difference: at position 15 the picture in one process was scrolled
down). The titles, which were read for positions 1 to 13, were the same. The ten were also opened as ten tabs of one
window, once in each mode; no process ended, and switching, closing and reopening a tab gave the same titles.

**Memory**, private MiB, all processes together:

| | One process | Split | Split and lockdown |
| --- | ---: | ---: | ---: |
| Small pages of ten sites on the machine: 1 tab | 85, 84 | 93, 91 | 93, 94 |
| 5 tabs | 110, 117 | 138, 144 | 138, 140 |
| 10 tabs | 128 | 180, 187 | 180, 183 |
| Processes with 10 tabs | 1 | 11 | 11 |
| The ten websites: 1 tab | 272 | 299 | 276 |
| 5 tabs | 1,442 | 1,712 | 1,748 |
| 10 tabs | 2,323 | 2,314 | 2,321 |

Two numbers are two rounds; the second round ended early for one process, before ten tabs. With a shared page divided
among the processes that share it, ten small tabs take 141, 246 to 252 and 246 to 249 MiB: 1.8 times one process, inside
the limit of twice.

**Times.** Start until the first page's title, two rounds: one process 535 and 635 ms, split 576 and 662 ms, lockdown 629
and 678 ms. In one of the two rounds the lockdown was more than 100 ms behind one process, so the limit on the first page
is neither shown to hold nor to fail; it needs more runs. A new tab until its title, typical: 34 ms in one process and
79 ms in the other two modes.

**The same on Boa** (a release build of the same kind, `dev` at `7abc1d25`). The pages above and the sign-in form gave
the same answers as with SpiderMonkey in all three modes, but for WebAssembly, as issue #2131 decides: there is none in
one process and none under the split alone, and it works with the split and the lockdown, on the page and in a worker.
The ten small tabs, one round: 148, 199 and 195 MiB of private memory.

### Not covered

Windows 10; a person at the computer; signing in; scrolling; a long session; downloads; printing; Linux (the lists
for Linux come from the issues and the earlier measurements, not from a new run).

## 4. A first step, earlier?

**A content process only for pages that ask for WebAssembly: no.**

- A page "asks" when its script looks for `WebAssembly`, and by then it already runs in a process. Moving it means
  loading it again: what was typed is lost and a request may be sent twice.
- Choosing by a list of sites would be a guess, and every other site would be told that it has no `WebAssembly`.
- The engine has one switch for all pages. A mix of both is new work, and the pages that stay in the window's
  process keep every right.
- A content process without the lockdown gives no protection, which is why the release asks for both (#2131).
  With the lockdown it needs the same audit as locking all pages.

**The split alone as the default:** small, honest if no text promises protection, and it gives stability (a page
that fails takes its own process). It does **not** bring WebAssembly.

**Recommended first step: the split, and then the lockdown, on by default on Windows, the lockdown called a test
measure and not a boundary.** In the trial the
lockdown took nothing from a page that the split alone keeps. WebAssembly on Boa stays off in a release until the audit
(#2131).

**What a release on Boa without WebAssembly costs.** The scripts of the front pages of the 200 target sites were
recorded and searched on 23 December ([WebAssembly's features](../boa-swap/wasm-features.md)): on **46** sites, **19**
of them among the first 100, a script names `WebAssembly` or holds a module. That is not the same as needing it. In
the runs of [the target sites on Boa](../../measurements/boa-sites.md) without it, the front pages of positions 24 and
29 reported `WebAssembly is not defined`. Signed-in use was not looked at.

## 5. The audit

**Open rows** of [section 6 of the checks](../process-broker.md), by their headings and not read against the code
again: F7, F11, F20, F26 to F30, F33 to F35, F37, F39, F42, F43, F53 and F54. Several belong to features that are off
(Bluetooth, service workers, WebGPU, WebXR, the Cache API). #1595 wants each closed, or its rest written down as
accepted.

**Who may audit:** somebody who neither wrote nor approved the part. In this team no reviewer to hand has clearly
stayed outside all of the checks, so the audit is cut into parts and each part goes to a reviewer who did not touch
it, or to a reviewer newly set up for it. The documents then say: *an audit within the team, not by an outside firm.*

**Size** (lines of source with comments, `dev` at `214059eb5c`; the review cards are an estimate):

| Part, Windows first | Lines | Review cards |
| --- | ---: | ---: |
| The checks in the first process (`preck/broker/src`) | 22,900 | 3 to 4 |
| Starting and locking a process on Windows (`preck/process`: the `windows*` files, `launcher.rs`, the compiler's) | 3,700 | 1 |
| The compiler process (`preck/wasm-compiler`) | 450 | with the next |
| Our Windows transport (`ipc-channel` fork, `platform/windows/mod.rs`) | 2,700 | 1 |
| Then Linux: the lockdown files (`linux.rs`, `allow_list.rs`, `call_names.rs`, `media_lockdown.rs`, the compiler's) | 3,800 | 1 to 2 |

The libraries that read a content process's fonts, pictures and drawing commands are not counted. Mending the
findings cannot be sized before there are any.

## 6. The order, as at most eight pieces of work

Sizes: small is one card or less, middle is two or three, large is more.

| # | What | Who is hindered without it | Size |
| --- | --- | --- | --- |
| 1 | Measure the share of shared memory in a long session and mend it if it fills (#719's open point) | A person with a tab open for long | middle |
| 2 | **Split** on by default on Windows, with a way off, the checks in both modes, and the texts | Everyone: one failing page can end the whole browser | small |
| 3 | **Lockdown** on by default on Windows: a page for a system where it cannot start, Windows 10 tried (#944), the texts say "not a boundary" | Everyone, as protection | middle |
| 4 | Numbers held to their sender and the shared region looked at (#1600, #1999) | Protection | middle |
| 5 | Bounds and waits (#2108, #1530, #1783, #771, #533) | Protection: one page can stop the browser | large |
| 6 | A memory budget for each content process (#2127) | A person with heavy pages; protection | middle |
| 7 | Fonts checked before the first process reads them (#684), narrower answers (#737, #2001, #513), the open rows of section 5 | Protection and privacy | large |
| 8 | **Audit** (#1595) and its findings; then WebAssembly on in a release, and #945 closed | Sites that need WebAssembly on Boa | large |

The split needs 1 and 2; the lockdown as a default 3; the word "boundary", and WebAssembly on Boa, all eight. For
Linux, beside these: #1882 and #2040 before the split, #1976, #610 and the rest of #700 before the lockdown.
