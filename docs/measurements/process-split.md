<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What the process split costs

Issue #942. Three modes are compared: every page in **one** process, pages in content processes
(**split**, `--multiprocess`), and the same with the **lockdown** (`--multiprocess --sandbox`). The
split and the lockdown are off by default; the figures are for deciding when that changes.

## What was decided

- **Acceptable is** at most twice the memory of one process with ten tabs of ten sites, and at most 100 ms more
  to the first page.
- **Memory:** ten target sites are inside the limit on both systems (x 1.35 on Linux, x 1.37 on Windows; with
  the lockdown x 1.41 and x 1.37). Ten very small pages are inside it on Linux (x 1.56). On Windows they are
  between x 1.66 and x 2.07, so probably inside: the system does not let us count shared memory exactly there
  (below).
- **Time:** the first page is inside the limit on both systems: 12 ms more on Linux with the split and 17 ms
  with the lockdown, and not slower on Windows.
- **Different sites never share a process**, whatever the number of tabs: that would give up what the split is
  for.
- **The split becomes the default first**, when what honest pages need is done. It was also not to come
  before a tab stopped keeping the process of every site that it has left; that is done
  ([issue #1170](#what-a-tab-keeps-of-the-sites-that-it-has-left)).
- **The lockdown follows**, when its hardening is done. The hang of site 22 (below) is a fault of its own (#1268)
  and holds up neither default, unless its cause turns out to be the lockdown.

- **The web platform tests show no fault that speaks against the split or the lockdown as such.** 66,879 of 67,193
  tests ended the same in the three modes at once. What the split loses for certain is mostly what the first process
  refuses on purpose, or belongs to features that are switched off. Seven points are left to look at
  ([below](#web-platform-tests)); the first three should be settled before the split becomes the default.

## How it was measured

A release build of `servoshell` without GStreamer, as a published build is, of `dev` at `97fa5edbe2`,
without a window (`--headless`) and with software rendering. The scripts are in
[`process-split/`](process-split/): `job.sh` builds and runs, `measure.py` measures, `tables.py` makes the
tables. `wpt.sh` runs the web platform tests; they ran later, on `dev` at `d1d98b00e3`.

The modes take turns inside each round and a different one begins each time, so that a slow moment of the
machine does not fall on one mode only. Each figure is the median of the rounds.

| What | How | Rounds |
| --- | --- | ---: |
| Memory, small pages | 1, 5, 10 and 20 tabs, each on a site of its own, and all on one site; one page with frames of ten sites | 3 |
| Memory, history | one tab that goes through ten sites, with 20, 3 and 0 pages kept, and once without the first `about:blank` | 3 |
| Memory, target sites | 1, 5, 10 and 20 tabs on sites of [`compatibility-target-sites.csv`](compatibility-target-sites.csv) | 3 |
| Time | from the start of the program to the first page; a new tab; a link to another site and to the same site (the last three five times in each round) | 5 |
| Input | turning the wheel 40 times and typing 29 letters on three heavy sites | 3 |
| Target sites | 36 sites, one visit in each round | 2 |

**Shared memory is counted once.** On Linux it is the proportional set size: a page of memory that four
processes share counts a quarter in each. On Windows it is the working set, divided in the same way, but Windows
counts at most seven sharers. **With more than seven processes the Windows sums are therefore too high**: a page
that N processes share is counted N/7 times, three times with 21 processes and almost six times with 41. How many
pages are shared by how many is not in the results, so for these rows two figures are given:

- the higher is what was measured;
- the lower is `private + shared x 7 / processes`, which is right if every shared page is shared by all processes.

The true figure lies between them. On Linux the shared part stays between 64 and 68 MiB from 11 to 41 processes
with small pages; on Windows it grows from 56 to 179 MiB as measured, so much of that growth is the counting.
`tables.py --windows` prints the lower figures. With seven processes or fewer nothing is counted twice.

## Memory

Medians in MiB; the factor compares with one process.

**Target sites, Linux** (three rounds):

| Tabs | One process | Split | | Split with lockdown | | Processes, split |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 328 | 415 | x 1.26 | 415 | x 1.26 | 3 |
| 5 | 1619 | 1960 | x 1.21 | 1824 | x 1.13 | 25 |
| 10 | 2971 | 4023 | x 1.35 | 4184 | x 1.41 | 69 |
| 20 | 5673 | 7713 | x 1.36 | 7904 | x 1.39 | 94 |

**Target sites, Windows** (three rounds; with more than seven processes from the lower to the measured figure):

| Tabs | One process | Split | | Split with lockdown | | Processes, split |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 170 | 186 | x 1.10 | 189 | x 1.11 | 3 |
| 5 | 1191 | 1191 to 1279 | x 1.00 to 1.07 | 1268 to 1356 | x 1.07 to 1.14 | 18 |
| 10 | 2501 | 2980 to 3425 | x 1.19 to 1.37 | 2946 to 3430 | x 1.18 to 1.37 | 61 |
| 20 | 4988 | 6122 to 6766 | x 1.23 to 1.36 | 6047 to 6747 | x 1.21 to 1.35 | 97 |

Most of the processes belong to frames: on Linux site 22 alone had 46 and 48 with the split.

**Small pages, Linux** (three rounds):

| | One process | Split | | Split with lockdown | | Processes, split |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 tab | 232 | 258 | x 1.11 | 258 | x 1.11 | 3 |
| 5 tabs, a site each | 284 | 386 | x 1.36 | 387 | x 1.36 | 11 |
| 10 tabs, a site each | 340 | 528 | x 1.56 | 530 | x 1.56 | 21 |
| 20 tabs, a site each | 443 | 813 | x 1.84 | 822 | x 1.86 | 41 |
| 20 tabs, all on one site | 442 | 817 | x 1.85 | 820 | x 1.86 | 41 |
| one page, frames of ten sites | 336 | 467 | x 1.39 | 471 | x 1.40 | 13 |

**Small pages, Windows** (three rounds, which differ by 3 MiB at most; ranges as above):

| | One process | Split | | Split with lockdown | | Processes, split |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 tab | 66 | 82 | x 1.25 | 82 | x 1.25 | 3 |
| 5 tabs, a site each | 108 | 162 to 182 | x 1.50 to 1.69 | 162 to 183 | x 1.50 to 1.69 | 11 |
| 10 tabs, a site each | 157 | 260 to 324 | x 1.66 to 2.07 | 260 to 325 | x 1.66 to 2.07 | 21 |
| 20 tabs, a site each | 254 | 459 to 607 | x 1.81 to 2.39 | 460 to 608 | x 1.81 to 2.39 | 41 |
| 20 tabs, all on one site | 254 | 459 to 607 | x 1.81 to 2.39 | 461 to 609 | x 1.81 to 2.40 | 41 |
| one page, frames of ten sites | 153 | 219 to 250 | x 1.43 to 1.63 | 218 to 249 | x 1.43 to 1.63 | 13 |

- The lockdown costs no memory of its own that shows here.
- **Tabs on the same site do not share a process.** Twenty tabs on one site take as many processes as twenty
  sites: the engine looks for a process of the same site only within one tab's group
  (`get_event_loop_for_new_pipeline`), and every tab here was a group of its own.
- Every tab had a second process, that of its first `about:blank`. On Windows its share was 12 MiB with one tab.
  [Issue #1170](#what-a-tab-keeps-of-the-sites-that-it-has-left) has ended that; the tables above are from
  before it and were not measured again.

**One tab that goes through ten sites**, by the number of left pages that the history keeps alive:

| Pages kept | Linux, one process | Linux, split | | Windows, one process | Windows, split | | Processes, split |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 20 | 305 | 421 | x 1.38 | 130 | 193 to 218 | x 1.48 to 1.67 | 12 |
| 20, without the first `about:blank` | 300 | 409 | x 1.36 | 128 | 186 to 207 | x 1.45 to 1.62 | 11 |
| 3 | 273 | 310 | x 1.14 | 90 | 118 | x 1.32 | 5 |
| 0 | 251 | 253 | x 1.01 | 68 | 77 | x 1.13 | 2 |

## Time

Medians in ms. The clock of the Windows run went in steps of about 16 ms, so smaller differences mean nothing
there. (The script has a finer clock since.)

| | Linux, one process | Split | Split with lockdown | Windows, one process | Split | Split with lockdown |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Start to first page | 113 | 125 | 130 | 125 | 62 | 47 |
| New tab | 52 | 121 | 128 | 109 | 109 | 94 |
| Link to another site | 25 | 68 | 71 | 62 | 47 | 47 |
| Link to the same site | 18 | 15 | 16 | 47 | 16 | 16 |

On Linux a page that needs a new process comes about 45 to 75 ms later, and one that stays in its process does
not. On Windows the split is not slower in any of the four. That one process is *slower* there was not expected,
and its cause is not known: its starts took either about 46 or 125 ms, nothing between. This is no promise that
the split makes pages faster.

## Scrolling and typing

Medians in ms for one turn of the wheel and for one letter, as WebDriver sees them:

| | Linux, one process | Split | Split with lockdown | Windows, one process | Split | Split with lockdown |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Scrolling, site 7 | 75 | 109 | 110 | 109 | 109 | 109 |
| Typing, site 7 | 121 | **226** | **227** | 203 | 219 | 218 |
| Scrolling, site 17 | 23 | 24 | 26 | 40 | 32 | 31 |
| Typing, site 17 | 53 | 52 | 53 | 63 | 63 | 63 |
| Scrolling, site 45 | 18 | 19 | 19 | 31 | 31 | 31 |
| Typing, site 45 | 158 | 158 | 158 | 31 | 31 | 31 |

**On Linux a very long page (site 7) reacts more slowly with the split**: a letter takes 105 ms more, and while
typing the time from one frame to the next grows from 30 to 52 ms. All three rounds agree. The other two sites
show no difference. On Windows the same page is about as slow in one process as it is on Linux with the split. The
cause had not been looked for when these figures were taken, and no limit was set for it before the measurement.

### Typing on site 7 (issue #1285)

Timing lines in a release build on Linux showed what goes between the processes for a letter: about 4.4 display
lists, each with 8.1 MB of items and 12.5 KB of spatial tree, the whole list every time. One process hands the
same memory on. The items of a list over 64 KiB now go in shared memory, so that sending them does not wait for
the first process to read them.

Medians for one letter, in ms, as WebDriver sees them, on a shared build machine with much noise (four rounds):

| | One process | Split |
| --- | ---: | ---: |
| Before | 106 | 185 |
| With shared memory | 100 | 165 |

A second series with more timing lines (six rounds, with shared memory) gave 109 and 140, and 12.5 and 15.2
processor seconds for typing the 29 letters.

On Windows (a GitHub runner, release build without link-time optimisation, six rounds) the split is within 20 ms
of one process with shared memory, by little, and single rounds differ from 4 to 26 ms. "Before" is the same
source with only the items sent through the channel again. The median of all letters, in ms:

| | One process | Split |
| --- | ---: | ---: |
| Before | 183 | 229 |
| With shared memory | 190 | 209 |

**On Linux the split does not come within 20 ms of one process with this.** For each list, the content process
still copies it into shared memory (about 6 ms), and the first process copies it out again, because the sender could still
write into it, and checks it (13 ms from the start of waiting for the items until they are read, which includes
some of the sender's copy, and 2 ms for the check). With about 4.4 lists for a letter, that cannot reach the
limit while the whole list is sent each time. It would take sending only what changed, or fewer lists for a
letter; neither was tried.

## Target sites

36 sites, two visits in each mode. A visit **opened** when the load ended without an error and the page answered a
script. It does not mean that the page had the same content each time. Visits that opened, of 72:

| | One process | Split | Split with lockdown |
| --- | ---: | ---: | ---: |
| Linux | 72 | 72 | 70 |
| Windows | 70 | 71 | 71 |

**Every visit that did not open was to site 22**: its load did not end within 60 seconds, and the page then
answered no script.

| Site 22, visits that hung | One process | Split | Split with lockdown |
| --- | ---: | ---: | ---: |
| Linux | 0 of 2 | 0 of 2 | 2 of 2 |
| Windows | 2 of 2 | 1 of 2 | 1 of 2 |

On Windows it came in one process too, so a hang there needs neither the split nor the lockdown. Whether the
hang on Linux has the same cause is not known, and two visits are too few to say whether the lockdown makes it
more frequent. As the tenth tab of the memory measurement the same site loaded in every round, in all modes and
on both systems. The script's own web server has no part in it: target sites are loaded from the network.

**The cause was found later (#1268).** A frame's navigation was answered without a page (204), and the page around
the frame was never told, so its load waited for good, and so did every page around that one. In run 51837402442
(Windows, one process, before the mend) 4 of 20 visits hung; in all four of them, the innermost frames that still
waited had such a navigation. #1401 mends it (#1388), and
`components/servo/tests/multiprocess/load_without_page.rs` and `frame_src_without_page.rs` test it.

With the mend (`dev` at 2dcc578aa9, 20 visits in each mode on each system, a load limit of 60 s), none of 60 visits
on Linux hung. On Windows (run 51847992471) no visit reached the limit, and 54 of 60 ended with the page there (18
of 20 in one process, 16 with the split, all 20 with the lockdown). In the other 2 with one process the browser was
gone. In the other 4 with the split a page of 7 elements stood there, probably the crash page. The cause of these
6 is not known, and where the crash page came, it may be what ended the wait.

**Four sites opened with another page in some visits, three of them with much less content:**

| Visits with the short page | Linux, one process | Split | Split with lockdown | Windows, one process | Split | Split with lockdown |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Site 14: 72 letters and no pictures, otherwise 721 to 814 and 8 | 2 of 2 | 2 of 2 | 2 of 2 | 0 of 2 | 1 of 2 | **2 of 2** |
| Site 18: 15 letters and no pictures, otherwise about 2800 and 8 | 0 of 2 | 1 of 2 | 1 of 2 | 1 of 2 | 2 of 2 | 0 of 2 |
| Site 35: no letters, otherwise 146 | 0 of 2 | 0 of 2 | 0 of 2 | 0 of 2 | 0 of 2 | 1 of 2 |
| Site 35 again, ten visits in each mode (`site.sh`) | | | | 5 of 10 | 8 of 10 | 8 of 9 |

Each of the three gave its second page in one process too, so it needs neither the split nor the lockdown. Why the
sites do this is not known, and the visits are too few to say that a mode makes it more frequent, or that it does
not. **Site 35 has two whole pages, and the one without letters is the larger:** 165 or 184 elements and four style
sheets, against 73 and one. It is not a page that failed to load. The tenth visit with the lockdown has no result:
the script could not read the memory of one of the processes (`OpenProcess`, access denied).

The fourth is site 26: on Linux 497 letters in the second round and 9522 to 9834 in the first, on Windows 497 in
every visit. In each round all three modes were alike, so it speaks against none.

**Memory of a single site.** With the split it is between x 1.04 and x 1.40 of one process on Linux, and between
x 1.01 and x 1.31 on Windows, without three sites there:

- Site 12 took x 1.59 to x 2.11. It has about 40 frames and took 51 and 71 processes.
- Site 14 (x 0.90) compares different pages: one of the two visits with the split got the short one. It does not
  show that the split saves memory. The same holds for sites 14 (x 0.80) and 35 (x 0.74) with the lockdown, and
  the figures of site 18 mix both of its pages too.
- Site 35, page by page, in the ten visits on Windows: its larger page took 209 MiB in one process (median of 5),
  235 with the split (x 1.12, 8 visits) and 236 with the lockdown (x 1.13, 8 visits). The smaller one took 453
  (5 visits), 477 (x 1.05, 2 visits) and 525 (x 1.16, a single visit).
- Site 22 (x 1.21 to x 1.40) compares hung visits: both in one process and one of the two with the split.

**Refused by the broker.** In 4 of the 288 visits with content processes a message was refused because the
process did not hold the origin or address that it named: one visit to site 12 and three to site 22.

**One honest page was refused, and is not any more.** `document.open()` gives a frame at `about:blank` the address
of the page that wrote it, the first process was not told, and it then refused the frame's `history.replaceState()`.
`process-split/refusals.py` showed this on Linux with the split (run 51622870398); in one process nothing was
refused. It also visited both sites ten times more: site 22 had a refusal of the same message in four visits, site 12
in none. [#1410](../design/process-broker/1410-document-open.md) mends it: with it, nothing was refused in the case
or in ten visits to site 22 (run 51699659964, Linux).

## Web platform tests

`wpt.sh` on Linux, in a release build without GStreamer, of `dev` at `d1d98b00e3` (25 December 2026): every test once
in each mode, and those that did not end the same a second time. The tests of sound and video are left out. The run
turns on features that our browser keeps off (WebXR, service workers), as Servo's settings for these tests do.

| First run | One process | Split | Split with lockdown |
| --- | ---: | ---: | ---: |
| Tests | 67,193 | 67,193 | 67,193 |
| Subtests passed | 2,096,720 | 2,095,928 | 2,095,925 |
| Tests that ended with TIMEOUT | 1,363 | 1,417 | 1,421 |
| Tests that ended with CRASH | 29 | 28 | 28 |
| Tests that did not run (SKIP, by Servo's settings) | 2,095 | 2,095 | 2,095 |

**314 tests differed** (0.5 %). All six results of each are in
[`wpt-differing.tsv`](process-split/results/wpt-differing.tsv). After the second run:

| | Tests | Of these WebXR |
| --- | ---: | ---: |
| The three modes agreed the second time | 89 | 0 |
| Better with the split, the same in both runs and with the lockdown | 44 | 24 |
| **Worse with the split, the same in both runs and with the lockdown** | **133** | 68 |
| The split and the lockdown differ from each other, the same in both runs | 7 | 0 |
| Results that changed between the two runs | 41 | 0 |

**The lockdown adds almost nothing to what the split does.** Four tests gave the same result in both runs of
each mode and were worse with the lockdown than in both other modes: two of IndexedDB, one of a service worker's update
and one picture of a flex box. For one of them, `parallel-cursors-upgrade.any.worker`, the log names the cause: the
bound of point 1 below, which the split meets without the lockdown too. For the other three, two runs are too few to
say that the lockdown is the cause.

**The 133 that are worse:**

| Tests | What | Cause |
| ---: | --- | --- |
| 68 | WebXR | Off in our browser. The first process refuses a session that no person asked for. |
| 34 | Service workers | Off in our browser. They time out. For the cookie store the log says why: the worker's process registers a cookie listener with a number that the first process does not take for its own. For `parallel-cursors-upgrade` it is the bound of point 1 below. For the others the cause is not known. |
| 22 | Answers of other sites | Check 12 of [the broker](../design/process-broker.md) (opaque response blocking), on purpose. Eight set a cookie with a `no-cors` request first, whose answer is refused. Scripts with a general type are #949. For the two of `prefetch` the cause is inferred from the subtests. |
| 4 | WebGL | One is slow and does not hang ([known](../design/process-split/wpt-multiprocess/multiprocess-only/webgl.md)). Three ask for more pixels than one process may have (134,217,728), with a very large canvas or with many. For two of these three that is read from the code, not from the log. |
| 5 | Others | Below. |

20 of the 44 that are better have nothing to do with WebXR. 15 of them test what check 12 does, which one process does
not have. **Two of the 44 are better only in how the test ended, and pass fewer subtests.**
`known-mime-type.sub.any.html` ends with OK and not with ERROR, but passes 25 of 39 subtests and not 29: check 12 also
blocks valid scripts that are served as JSON. The WebXR test `ar_hittest_subscription_states_regular` ends with OK and
not with TIMEOUT, but passes none of its 6 subtests and not 4.

**Two of the 41 whose results changed are worse all the same.** The WebGL tests `occlusion-query` and
`sync-webgl-specific` timed out in all four runs with content processes and in neither without; only the number of
subtests changed. They are slow and do not hang
([known](../design/process-split/wpt-multiprocess/multiprocess-only/webgl.md)).

**Left to look at.** None is known to break a site that we aim at:

1. **IndexedDB: a process with more than 768 requests under way has the next ones refused** (`MOST_ANSWER_CHANNELS`, of
   which one gate may have three quarters). The log says `the indexed-db gate already has 768 senders`, and the test
   then waits until its time is over. It depends on how fast the first process answers.
   `parallel-cursors-upgrade`, which opens 2,000 cursors at once, met it in a service worker in all four runs with
   content processes, and in a worker in both with the lockdown. `idbdatabase_createObjectStore`, which makes 1,000
   object stores, met it once in a shared worker with the split and once in an ordinary page with the lockdown.
2. **A single answer of more than 32 MiB is dropped** (`MOST_UNSENT_BYTES`). `fecomponenttransfer-tablevalues-crash`
   has an SVG attribute of 32 MB. It passed in 2 s in one process; with the split the log says that the answer was
   dropped, and the runner gave up after 22 s. On 18 December it still passed with the split. That a large `data:`
   address meets the same limit is likely and has not been tried (#1617).
3. **`window-open-popup`:** after Back in a window that the page opened, reading its `location` is a SecurityError,
   though both are of the same site (#1618).
4. **A style sheet of another site with a wrong type gives `load` and not `error`** (four tests). Check 12 empties the
   answer and takes its type away, and an empty sheet without a type counts as loaded. No content gets through.
5. **`before-after-pseudo-element-scrolling`:** the picture differs from the expected one, in all four runs with
   content processes and in neither without.
6. **`css-images` (fetch metadata):** 20 of 100 subtests pass in one process, and 0 or 1 with the split. The test asks
   for each picture right after its frame's `load`. The results changed a little, so it is not among the 133.
7. **Two that depend on the moment:** `activeelement-after-focusing-different-site-iframe-contentwindow`, where the
   focus reaches a frame of another site later, and `intersection-observer/v2/animated-opacity`. Causes not looked for.

## What the figures do not say

- `servoshell` was measured and not our window, which has parts of its own.
- The small pages come from the same machine. Their times hold no network, so they show what the split adds
  and not how long a page takes.
- There is no graphics card in these machines. Memory of a graphics driver is not in the figures.
- The target sites change between two visits. A difference between modes counts only if it is larger than the
  difference between two visits in one mode.

## What a tab keeps of the sites that it has left

Until issue #1170 a tab kept the process of every site that it had left, up to 20 entries back
(`session_history_max_length`), so that Back is quick. That of its first `about:blank` was one of them: the
first address that was typed in a tab was added after it.

Now the first address that the person gives a tab takes the place of `about:blank`, and the histories of all tabs
together keep at most 3 left pages alive (`session_history_max_kept_pages`). The one that was left longest ago goes
first, and is loaded again, with its `history.state`, if the history goes back to it. It is put where it was
scrolled to, unless it has been scrolled meanwhile. A window that a page opened keeps its `about:blank` behind an
address that the person gives it, as before: the page may have written into it.

**3** since issue #2638; it was 8, which the limit on memory leaves room for with small pages only. A page of a
large site costs about 170 MB on Windows (private memory of one tab after 20 changes between two such sites in one
process, less that with one page, by 8: an estimate from one run). Whoever goes back more than three pages, counted
over all tabs, sees the page load again, and what was typed there is gone. The measurements below were made with 8.

For small pages 8 was inside the limit. Ten tabs of small pages on Linux take 528 MiB with the
split and may take 680 (twice 340). A kept page costs about 17 MiB there (the table above), so 8 of them add
about 136 MiB. This is a sum of the two measurements: ten tabs with 8 kept pages were not measured. On
Windows ten small pages were only probably inside the limit before, and kept pages add to that.

**One tab that goes through ten sites, before and after**, on Linux only: release builds of `servoshell` of
`dev` at `4439a129557`, without and with the change, medians of three rounds in MiB.

| The tab begins with | One process, before | after | Split, before | after | Processes, split, before | after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `about:blank` | 311 | 306 | 420 | 395 | 12 | 10 |
| the first site | 309 | 305 | 415 | 393 | 11 | 10 |
