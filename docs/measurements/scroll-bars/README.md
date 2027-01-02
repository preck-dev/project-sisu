<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A drag of the scroll bar through a long page (2 January 2027)

Issue #2856, step 3 of [`docs/design/ux/scroll-bars.md`](../../design/ux/scroll-bars.md): how often
the screen shows background while the thumb is dragged from the top of a long page to its end.

**Result.** At rest we show none, Edge shows it for 1.45 s of the 2 s drag. While a script changes
the page we show it for 2.0 s, Edge for 1.75 s: we are behind there. A list of the whole page
instead of a cut one brings our time down to about 0.3 to 0.4 s.

## How it was measured

- A Windows 11 virtual machine with a GTX 1070 and a virtual screen (60 Hz, 100 % scaling). It
  does not replace a person at a computer.
- `preck-shell` built from `dev` at 7096104836f, with two temporary log lines: where `Paint` had
  scrolled the page to, and where the page stood in each display list that it installed. It was
  built with SpiderMonkey, not `dev`'s default engine (Boa), with LTO off and 16 codegen units. A
  released build (fat LTO, 1 codegen unit) was not measured. Edge as installed, with an empty
  profile.
- A page of 20,000 rows of 24 px, each with a solid 300 px stripe at its left, so that white in the
  stripe is page that was not drawn. "Changes" is a script that changes one small box in one of the
  first rows in each `requestAnimationFrame`.
- The mouse drags the thumb to the end in 2 s and holds it for 1.5 s. A column of 600 px in the
  stripe is read from each picture that the screen gets (the method of
  [`etc/screen-reading`](../../../etc/screen-reading/README.md), counting white pixels).
- Five runs of each, in turns. Processor load 3 % before and 4 % after.

## Figures

Median of five runs, the range in brackets. "Background" counts pictures with any white in the
column; the time is how long such pictures stood on the screen. Nearly all of them were white from
top to bottom. The browsers put different numbers of pictures on the screen, so compare the times.

| Page | Browser | Pictures | With background | Time with background, ms |
| --- | --- | ---: | ---: | ---: |
| At rest | ours, several processes | 89 | 0 | 0 |
| At rest | ours, one process | 91 | 0 | 0 |
| At rest | Edge | 104 | 75 (66–83) | 1449 (1422–1483) |
| Changes | ours, several processes | 159 | 86 (81–92) | 2013 (1980–2035) |
| Changes | ours, one process | 156 | 86 (82–89) | 2018 (1996–2024) |
| Changes | Edge | 115 | 83 (73–88) | 1754 (1646–1882) |
| Changes | ours, whole lists, several processes | 155 | 16 (14–19) | 379 (286–459) |
| Changes | ours, whole lists, one process | 129 | 11 (8–14) | 284 (221–366) |

Edge was run only as it starts by itself, with several processes. "Whole lists" is a build for
this measurement only, which lists the whole page while it is scrolled.

## The cause

While a page changes, layout lists only what is near the visible area (#2357): 8 viewports before
and after it while the page is scrolled, here about 6,000 px. This drag moves about 240 px each
millisecond, so it leaves that area in about 25 ms.

Our lists did not follow that fast. With several processes a new one was installed every 72 ms
(median; 70 ms with one), in which the drag moves about 17,000 px. When a list arrived, the page was
already 19,000 px from the place it was built for (16,000 px with one process), and had left that
place 92 ms (83 ms) before.

**The cost of one update is the other half of the cause.** The drag is not what makes the lists
slow. Before it, with the page still at the top and its lists cut to 4 viewports before and after,
they already arrived only every 67 ms (one process: 61 ms; median of the last 40 gaps before the
first scroll in each of five runs, taken together). The page's script, which runs once for each
frame, shows the same: by the end of the drag it had run 121 to 144 times in our browser and 440 to
461 times in Edge. So each update of this 20,000-row page takes that long, even with a cut list.
Which part of it costs the time, layout or the list, was not measured.

## What to do

**The one to try first in the issue is not enough by itself.** It is that, while the bar is held, a
list holds the surroundings of the newest place reported and not of an older one. Even a list that
arrived without any delay would be left behind after about 25 ms and stay on the screen for about
70 ms. How much of the 92 ms is an old offset and how much is building and sending was not
measured.

**Proposal: cut no list while the bar is held.** `Paint` knows when it is. It would tell layout with
the scroll offsets, and the wheel and everything else would stay as they are. What the "whole
lists" rows say about it:

- The time with background falls from 2.0 s to 0.3 to 0.4 s, less than Edge's.
- What is left is at the start of the drag, until the first whole list is there. Telling layout at
  the press, before the pointer moves, might shorten it. That was not tried.
- The price: lists of 20,000 rows follow each other more slowly, about 210 ms apart (164 ms with one
  process) instead of 70 ms. So the page's own changes reach the screen less often while the bar is
  held. On a longer page it is slower still. A page at rest has such a whole list already.
- The build of this measurement listed the whole page for every scroll, not only for a held bar.

**A second way, beside the proposal: make one update of a long page cheaper.** New lists would then
follow the drag more closely, and the page's own changes would reach the screen more often, with a
drag and without one. The first step would be to measure whether layout or the list takes the time.
What it would take off the time with background was not measured.

Not measured: a released build (the measured one had SpiderMonkey, LTO off and 16 codegen units), a
real screen, other screen rates, a touch screen, memory, and pages longer than 20,000 rows.
