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
  (section 3). Ten small tabs of ten sites take 1.8 times the memory of one process, counted as the decided limit counts
  it (shared memory once); the limit is twice.
- **The split is the default on Windows (#2584).** What had to come first is done there: what an honest page can leave
  waiting in the first process was measured (#719), Settings and `--one-process` turn the split off, and the checks run
  in both modes. On Linux it is not the default yet: #1882 and #2040 are open (sections 2 and 6).
- **The lockdown follows as a second default**, when a content process that was taken over is kept from the person's
  files, other sites' data and the first process (section 2). It is then called a test measure, not a boundary.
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
| The split becomes the default first | Done on Windows (#2584); **open** on Linux (#1882, #2040) |
| No user namespace and no Landlock: a page says why | Done (#1171) |
| A tab does not keep the process of every site it has left | Done (#1170) |

Of the issues that the decision on the defaults named, those for the split (#934, #940, #843, #532, #805, #788) are
closed, and so are #935 to #939, #941, #943, #1601 and #1656. #944 and #945 are open for a box or two each.

## 2. The two lists

"Default" says what waits for the item: **split** (the first switch), **lockdown** (the second), **boundary**
(neither switch: it comes before the lockdown is called a boundary and before `WebAssembly` on Boa comes on), or
**neither** (a feature that is off, or no matter of the defaults).

### What an honest page needs

| What | Windows | Linux | Default |
| --- | --- | --- | --- |
| The window's option, frames and redirects of other sites, shared workers, the descriptor budget, `document.open()` | Done | Done | — |
| Large answers, many IndexedDB requests, Back in a window a page opened, painting's share, WebGL translation (#1617, #1628, #1618, #1647, #1579) | Done | Done | — |
| A failed channel no longer ends the first process or a gate (#1804, #2399, #2444) | Done | Done | — |
| What an honest page can leave waiting in the first process stays small (#719) | Done: measured, it stays far below 1 GiB, and in a long session of 30 minutes no shared memory stayed unread. No limit was needed | The long sessions of 30 and 45 minutes had nothing refused for shared memory; unread messages are not counted there | split |
| A way to turn the split off again, and the checks run with the split as the default | Done (#2584): the switch in Settings and `--one-process`; the checks run in both modes | Open: one process is still the default | split |
| A script of another site served with a general type is emptied (#949; F18) | Open; 1 of 1,001 scripts counted | Same | neither |
| About once in 5,000 runs a window is gone while videos are taken back (#1882). `no such window` was also reported twice on 29 December on pages without video; whether the cause is the same is not known | Not seen: no `no such window` in the logs of 700 failed Windows jobs, 2 December to 1 January (the checks and the one-off jobs; not runs that ended green, nor throwaway workflows) | Open: which process ends and why | split, on Linux |
| Once in 3,000 runs a `blob:` video is refused (#2040) | Releases play no video; not looked for | Open | split, on Linux |
| Web fonts in a worker and in two tabs, and no panic without descriptors (#1197) | Done (tests, and pull request #713); the issue's last box asks only that this comes before the default | Done | — |
| The checks pass with several processes: some engine tests fail on a busy Windows machine, or now and then when repeated (#1795, #1084) | Done: the tests' own limits and order were at fault, not the engine. Each test of #1795's list passed 20 of 20 rounds under load; one test outside the list still fails now and then (#2645) | #1084 done (200 of 200 rounds) | split (piece 2) |
| Audio and video under the lockdown (#460; F23) | Releases play none in any mode. A build that plays would lose it under `--sandbox`: there is no media process for Windows | A media process exists behind a preference; releases have no media library; on Ubuntu it needs a profile (#610) | lockdown, once there is media |
| The content security policy tests of `WebAssembly` do not run on Windows or with content processes (#2128); [download.md](../boa-swap/download.md) has them as later work | Open | Open with content processes | `WebAssembly` on (piece 8) |
| The trace of a crash under the lockdown has no names (#2005) | Open; hinders us, not a page | Same | lockdown |
| Time zone and language without opening a file (#1976) | Both were right under the lockdown in the trial | Open | lockdown, Linux |

Looked at and left out: #678 (the next Servo merge: its condition is on the merge, and the Cache API is off), and
#2521 and #2563 (who may move the keyboard into a frame: the same in one process and with content processes). File
and colour pickers and the context menu are not built in any mode (#2492 has the file dialog and the menu).

### What a content process that was taken over must not be able to do

| What | Windows | Linux | Default |
| --- | --- | --- | --- |
| The first process checks what a content process asks; the inventory of messages (#1402) | Done for what is on, but for the rows below | Same | — |
| The lockdown itself | Built (#943, #945, #1566); open in #944 and #945: Windows 10, and "it is a boundary" | Built as an allow list (#935 to #939); what is left of #700 is to be read against it | lockdown |
| Numbers that are not pages are held to their sender (#1600, done; what service workers hand on, F21, is a condition of service workers only) | Done | Done | — |
| Look at a shared memory region before using it (#1999) | Open | — | lockdown (see below) |
| What a content process can leave waiting in the first process is bounded against one that was taken over (#719) | Partly done | Partly done | lockdown (see below) |
| Bounds in the first process: descriptors written to a process (#2108), request bodies (#1530), cursors (#1783) | Open | Open | lockdown |
| A memory budget for each content process (#2127) | Open | Open | boundary |
| The first process does not wait without end for a process (#771, #533) | Open | Open | lockdown |
| Fonts are checked before the first process reads them (#684) | Open | Open | lockdown |
| Rows F28, F29, F33 and F39 of the checks (in #513) | Open | Open | lockdown |
| Rows F26 and F30 of the checks (in #513) | Open | Open | boundary |
| Narrower answers about other pages: #2001, and what is left of #737 (its narrower rule is built) | Open | Open | boundary |
| Gates for WebGPU, service workers and WebXR (#509, #512) | Off | Off | neither, until switched on |
| **The audit by somebody who wrote none of it (#1595; F13)** | Open | Open | **boundary** (section 5) |

**What comes before which default** ([decided on 1 January](https://github.com/preck-dev/project-sisu/issues/942#issuecomment-8269601615)).

- **The split may become the default before #1999 and #719**, in the order of #942's fifth box. These two (and #1600,
  which is done)
  concern a content process that has been taken over; without the lockdown it has the rights of the person's account,
  and one process is no better. They are conditions for the *lockdown* being the default. Until then no text promises
  protection (window, limitations, release notes).
- **Except for what an honest page can reach.** If a heavy page can fill the first process's queue under the split and
  not in one process, that part of #719 comes before the split. It is to be measured with one fast sender and one heavy
  real page; nothing needs to change if it stays far below 1 GiB.
- **The memory budget (#2127)** is not needed before the split. It comes before `WebAssembly` on Boa is in a download;
  the fixed counts stay until then.

**The other rows**, by one rule: what keeps a content process that was taken over from reaching the person's files,
other sites' data or the first process comes **before the lockdown is the default**; what only makes the lockdown
stronger, and the audit (#1595), before it is **called a boundary**. The lockdown may be on earlier in our own checks,
not for people. The open rows of section 5 are sorted by the same rule, from their text in that page and not against
the code:

| When | Items |
| --- | --- |
| Before the lockdown is the default | #1999, #719, #2108, #1530, #1783, #771, #533, #684; F27, F28, F29, F33, F34, F39, F42 |
| Before "boundary" | #737, #2001, F13, F26, F30, F37, F53, #1595, and the last box of #945 (#2127: by the decision above) |
| Before the feature is switched on | F7, F11, F21 (service workers only), F35, F43, F54 |

#1600 is done. F21 is a condition of service workers only, not of the split or of the lockdown.

#1783 itself says "before the split"; what it bounds is kept in one process too, so this page does not hold the split
for it. [#700](https://github.com/preck-dev/project-sisu/issues/700) names #945 before the lockdown default; this page
does not ask its last box, "a boundary", of the default.

### The graphics card beside the split (issue #2646)

Without the lockdown, the window on content processes takes the card by the list of tried drivers, as it does in one
process ([the engine on the card](../../shell.md#the-engine-on-the-card)). The card's driver runs in the first process in
both modes, and what a page draws reaches it in both. A content process that was taken over can, without the lockdown,
do what the user can. So one process with the card is no safer than content processes with the card.

**Open for the lockdown.** With `--sandbox` the card is not taken by itself: the driver runs in the first process, which
is not locked down and holds the profile, and drawing commands from a locked-down content process would reach it.
What is still missing is a process of its own for drawing, locked down and without the profile. Whether the lockdown
takes the card before that is to be decided with the lockdown. `--card-for-pages` takes the card in every mode.

## 3. The trial on Windows

Our window (`preck-shell`), built by GitHub from `dev`, on a Windows 11 virtual machine with a GTX 1070, 4 cores,
6 GB and a virtual screen of 60 Hz. Three modes: one process, `--multiprocess`, `--multiprocess --sandbox`.
Small pages written for the trial came from a server on the same machine.

The program was a release build without a recorded profile (`dev` at `214059eb5c`, SpiderMonkey). Each comparison
was run once unless said (the pages of features and of opened windows twice, with the same answers), on a machine that
other jobs used before and after.

| Tried | One process | Split | Split and lockdown |
| --- | --- | --- | --- |
| WebAssembly: compiled at once, later, and in a worker | works | works | works |
| WebGL, storage, cookie, `blob:`, shared worker, a frame of another site, time zone, language, fonts, canvas | same answers | same answers | same answers |
| A window opened by a click (`window.open`, and a link with `rel=opener`) to another origin: message there and back, `window.close()` | works | works | works |
| A `file:` page with a picture and a script | works | works | works |
| A sign-in form, without signing in: typing, copy and paste, password, drop-down list | works | works | works |
| A file field | opens no dialog: not built (#2492) | the same | the same |
| Audio and video (MP3, Ogg, MP4, WebM) | media error | media error | media error |
| IndexedDB (off unless switched on) | absent | absent | absent |

**Nothing was found to fail under the split, with or without the lockdown, that works in one process.** Audio, video and
the file dialog fail in one process too.

**Ten websites**, front pages, positions 1, 2, 5, 6, 7, 10, 12, 13, 14 and 15. In the first round, one visit in each
mode with a new profile, the pictures taken after half a minute show the same pages but for two: position 14 was dark in
one process and light in the other two, with other names in its menu, and at position 15 the picture in one process was
scrolled down. Both were then visited three more times in each mode, by turns, with new profiles:

- Position 14 came dark once in one process, once under the split and once under the lockdown, and light the other six
  times. The menu names differed from visit to visit too. The site gives a visit one look or another in every mode.
- Position 15 was at the top of the page in all nine pictures, which look the same. The scrolled picture was not seen
  again; its cause is not known.

The titles were the same in all modes. The ten were also opened as ten tabs of one window, once in each mode; no process
ended, and switching, closing and reopening a tab gave the same titles.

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

The memory counted is what was in RAM (the working set): private MiB is its private part, not all private memory. On a
machine with 6 GB Windows may have trimmed it, most likely where much is used. The real websites with ten tabs show
almost no surplus, while with five tabs the split takes 270 MiB more; this does not show that the split costs nothing.
With 11 processes 1.8 is the upper end, since Windows counts at most seven sharers of a page
([how it was measured](../../measurements/process-split.md)).

**Times.** The window's title was looked at every 40 ms, so a time can be off by about that much. Start until the first
page's title, in one process, split and lockdown: 635, 662 and 629 ms in the first round; 535, 576 and 678 ms in the
second. The differences to one process are thus between nothing measurable and 143 ms; one was over 100 ms, so the
limit on the first page is neither shown to hold nor to fail. A new tab until its title, typical: 34 ms in one process
and 79 ms in the other two modes, a difference of about one step of the clock.

**On Boa** (a release build of the same kind, but of the older `dev` at `7abc1d25`). Run: the page of features, the
`file:` page, the sign-in form and the ten small tabs. **Not run: the page that opens windows, and the ten websites.**
Two answers differed from SpiderMonkey's:

- WebAssembly, as issue #2131 decides: there is none in one process and none under the split alone, and it works with
  the split and the lockdown, on the page and in a worker.
- The drop-down list: the chosen entry did not change, in all three modes. This build is from before pull request
  #2507, which made the lists open.

The other answers were the same. The ten small tabs, one round: 148, 199 and 195 MiB of private memory.

### Repeated for the switch, 1 January 2027

The same machine, a release build of the switch's branch (pull request #2623, SpiderMonkey, no recorded profile). The
split is the default there and one process is `--one-process`. The lockdown was not tried. Another user of the
processor was seen before the first run (63 % load); after the small pages it was 2 %.

**Time to the first page**, from the start until the window has the page's title (looked at every 10 ms), ten runs
each by turns: median 1,007 ms in one process (721 to 1,196, and 5,178 for the first run of all) and 908 ms with the
split (651 to 1,218). The split was not slower by the median, so the limit of 100 ms more held in this run. Single
runs of one mode differ by more than that limit.

**Memory**, MiB in RAM of all processes, a shared page divided among the processes that share it; two rounds of small
pages of different sites, one round of the ten websites. Windows counts at most seven sharers of a page, so with more
than seven processes the split's sums and ratios here are upper ends:

| | One process | Split | Split against one |
| --- | ---: | ---: | ---: |
| Small pages, 1 tab | 98, 101 | 107, 111 | 1.1 |
| 5 tabs | 123, 126 | 172, 171 | 1.4 |
| 10 tabs | 140, 140 | 231, 243 | 1.5 to 1.7 |
| 20 tabs | 172, 169 | 351, 370 | 1.6 to 2.2 |
| The ten websites, 1 tab | 266 | 289 | 1.1 |
| 5 tabs | 931 | 1,059 | 1.1 |
| 10 tabs | 1,303 | 1,461 | 1.1 |

The lower ends take the shared part of the split's sum times seven divided by the number of processes. Ten tabs are
inside the decided limit of twice one process. With twenty small tabs the figures do not show whether the split takes
more or less than twice; the limit was decided for ten. With the split there was one process for the window and one for each small tab,
and 16 processes with the ten websites.

**Ten websites**, the same positions, opened as ten tabs, each looked at after 20 seconds: the titles were the same in
both modes, the pictures (compared at a small size) show the same pages, no panic was written and the window answered
at the end. `microsoftonline.com` showed "This page could not be loaded" in both modes. Switching, closing and
reopening tabs was not repeated.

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

**Recommended first step: the split on by default on Windows** (pieces 1 and 2 of section 6). The lockdown follows as
a second default when the first row of the table in section 2 is done (pieces 3 and 4, then 5), and is called a test
measure and not a boundary. Until then it is on only in our own checks. In the trial the lockdown took nothing from a
page that the split alone keeps. WebAssembly on Boa stays off in a release until the audit (#2131).

**What a release on Boa without WebAssembly costs.** The scripts of the front pages of the 200 target sites were
recorded and searched on 23 December ([WebAssembly's features](../boa-swap/wasm-features.md)): on **46** sites, **19**
of them among the first 100, a script names `WebAssembly` or holds a module. That is not the same as needing it. In
the runs of [the target sites on Boa](../../measurements/boa-sites.md) without it, the front pages of positions 24 and
29 reported `WebAssembly is not defined`. Signed-in use was not looked at.

## 5. The audit

**Open rows** of [section 6 of the checks](../process-broker.md), by their headings and not read against the code
again: F7, F11, F13, F18, F21, F23, F26 to F30, F33 to F35, F37, F39, F42, F43, F53 and F54. Several belong to features that are off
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
| 1 | Measure what an honest page can leave waiting in the first process (one fast sender, one heavy real page; the share of shared memory in a long session); a change only if it is not far below 1 GiB (#719) | A person with a heavy page or a tab open for long | middle |
| 2 | **Split** on by default on Windows, with a way off, the checks in both modes (with #1197's last box, #1795 and #1084, and the texts, which promise no protection) | Everyone: one failing page can end the whole browser | middle |
| 3 | What the first process takes from a content process is checked: numbers held to their sender (done, #1600), the shared region looked at, fonts checked before they are read (#1999, #684; F27, F28, F42) | Protection | large |
| 4 | Bounds and waits (#2108, #1530, #1783, #771, #533, the rest of #719; F29, F33, F34, F39) | Protection: one page can stop the browser | large |
| 5 | **Lockdown** on by default on Windows: a page for a system where it cannot start, Windows 10 tried (#944), the texts say "not a boundary" | Everyone, as protection | middle |
| 6 | A memory budget for each content process (#2127), before `WebAssembly` on Boa is in a download | A person with heavy pages; protection | middle |
| 7 | What makes the lockdown stronger: #737, #2001; F26, F30, F37, F53 | Protection and privacy | middle |
| 8 | **Audit** (#1595) and its findings; the rest of what [download.md](../boa-swap/download.md) asks before `WebAssembly`: the bridge fuzzed (#2122, starts beside the others), compile waits measured (#2125), the compiler tried on a desktop Windows 10 and 11 (#2119); the policy's tests (#2128); then `WebAssembly` on in a release, and #945 closed | Sites that need WebAssembly on Boa | large |

The split needs pieces 1 and 2; the lockdown as a default also 3 to 5; the word "boundary", and WebAssembly on Boa,
all eight. For Linux, beside these: #1882 and #2040 before the split; #1976, #610 and the rest of #700 before the
lockdown is the default.
