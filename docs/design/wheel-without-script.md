<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The wheel and the finger do not wait for script (#2467)

A wheel notch used to scroll only after the page's script thread had answered whether a listener
prevented it, and so did the first move of a finger. While scripts are busy, a page that was long
painted stood still.

## What other browsers do

Both scroll on a thread that does not run scripts, and ask script only where a listener could
prevent the scroll.

- **Chromium** keeps, beside the painted layers, the regions under a listener that is not passive
  ("non-fast scrollable region", wheel and touch event handler regions). Input outside them does
  not wait.
- **Firefox** puts "dispatch to content" regions into the hit-test information of its display
  list. Inside them it waits for the content process, for at most 400 ms on a desktop
  (`apz.content_response_timeout`), and then scrolls.
- In both, a `wheel`, `mousewheel`, `touchstart` or `touchmove` listener on the window, the
  document, the root element or the body is **passive unless it says `passive: false`**. The DOM
  standard says the same, and the engine already follows it.

## How `Paint` knows

With the display list, which `Paint` needs for its hit test anyway. So the knowledge is as old as
the picture that the person sees, and no new message is needed. There are two kinds, one for the
wheel (`wheel`) and one for the finger (`touchstart`, `touchmove`), and only listeners that are
not passive count.

- **Window, document, root element:** one value for the whole display list,
  `PaintDisplayListInfo::blocks_everywhere`.
- **Any other element:** two bits on each hit-test item, beside `touch_action`. They say that the
  element or one of its ancestors in the flat tree has such a listener. The boxes do not follow
  those ancestors (think of a positioned box), so layout takes them from the DOM: when it builds a
  list and some element has a listener, it walks the flat tree once and keeps what it found until
  a listener changes or layout runs again. A box without a node of its
  own stands for the element that contains it. A listener on a shadow root counts for its host.
- A control that is dragged with a finger without a listener of the page (a slider) is marked for
  touch, so that the page stays under it.

Script tells layout when such a listener is added or removed, and when a node with one is adopted.
That asks for a new display list, also when nothing else changed.

## The time limit

A wheel, or the first move of a finger, that has waited **400 ms** for script scrolls all the same,
and script's later answer changes nothing about the scroll. It is Firefox's figure: longer than a
page that means to prevent the scroll normally takes, short enough that a person does not turn the
wheel again. A click that `preventDefault()` on `touchstart` suppresses stays suppressed. The
preference is `input_event_script_wait_ms`.

## The answers

The answers to the wheel, to touch, to keys and to mouse buttons are sent as soon as their events
have run. They used to be queued as a task, behind all that already waited, and on a heavy page
that was often seconds more. A scroll waits for the first two, the embedder for a key that the page
did not use (`Escape` stops the load), and WebDriver for all four. So a task that a handler queued
may not have run yet when the answer is there. The other answers (pointer moves, input methods,
editing actions, gamepads) are still queued: nobody at the screen waits for them.

## Before `Paint` knows

- Before the first display list of a document, everything waits, as before. There is nothing to
  hit then either.
- A listener added by a task that is still running is not in the picture yet, and holds the
  scroll from the next picture on. Chromium and Firefox are the same. A page that makes a map or
  a dialog adds the listener in the task that shows it, so both arrive together.

## A box that is not laid out yet (#2627)

Since the wheel no longer waits for script, it can meet a picture that is older than the page's
content: a box whose pictures are content (`content: url()`) has nothing to scroll until they are
there, also after `load`. The step would be lost, or would move what is behind the box.

A display list therefore says whether such a picture is on its way
(`PaintDisplayListInfo::layout_outstanding`; pictures that are only painted, such as backgrounds,
do not count, and neither does the picture that the engine makes of an inline `<svg>`, whose size
comes from its attributes). A step of the wheel over such a page is held if the innermost box that a
person can scroll that way has no room at all, or if nothing would move. It is tried once more: when
a new list has brought something to scroll or says that nothing is on its way, and after 100 ms at
the latest (`input_wheel_layout_wait_ms`). Web fonts on their way do not count, and a finger and keys
are not held.

## Frames and content processes

A wheel event goes to the document under the pointer, and listeners of the documents around it
never see it. So only what the document that was hit says counts. A scroll that goes on from a
frame to the page around it did not ask the outer listeners before either. In other content
processes it is the same display list; a process that lies about it only changes how its own page
scrolls.

## What a page may notice

- Script may get the event after the page has moved. Its target is found where the pointer then
  is, and `scrollY` may already be the new one.
- A wheel event is cancelable if a listener on its way is not passive when the event runs. So a
  listener added after the page moved, and one whose answer came after the time limit, gets a
  cancelable event whose `preventDefault()` does nothing to the scroll.

## What a person may notice

Layout cuts a long list during a burst of lists to the part around the view: four viewports on
each side, eight while the person scrolls. A box with a scroll bar of its own is cut the same way,
around what it shows, with viewports of its own size (issue #2363). While script is busy no new list comes, and what has
piled up by then (scroll reports, events) is worked off before the next one. A person who scrolls
further than the list reaches in that time sees the background until the next list. Before this
change the page stood still instead.

Measured on a Windows virtual machine with a virtual 60 Hz screen, a page of 4,000 rows whose
script is busy for 300 ms every 700 ms, under a fast wheel, 8 runs of 18 s each in turns: with
four viewports 180 of 6,549 pictures of the screen showed background, with eight none of 6,588
(a build with timing lines, in which every cut list had the number).
The wait between two lists was 421 ms in the median of the waits over 350 ms (303 ms the busy
script), and 1,324 ms at the longest, so background can still be seen.

That was with pages in the window's own process. Since #2623 they run on Windows in processes of
their own by default, and there more background is left. Measured again on 1 and 2 January 2027
with that default, on the same virtual screen and a busy host, 10 runs each in turns: four
viewports 1,214 of 7,379 pictures, eight 249 of 7,731, Microsoft Edge 6 of 9,167. The same two
programs with `--one-process`: 1,307 of 6,877 and 22 of 6,916. A second series of 15 runs each was
less good: four viewports 1,258 of 11,781, eight 622 of 11,539, Edge 19 of 13,634.

The longer wait was in the page's process (traced, issue #2831). After each new picture the script
thread is asked for the cursor under the pointer, and answers with a hit test. With a process for
each site about 80 such requests waited after the busy script, each took 5 to 15 ms, and they were
answered one after the other before the next list, up to about 850 ms in all. Now the requests are
noted, and each page is answered once, after the list has been sent. Measured on 2 January 2027 on
the same virtual screen, 15 runs each in turns, eight viewports: without the change 289 of 13,303
pictures showed background, with it none of 12,543; with `--one-process` 3 of 12,480 and none of
12,138; Edge 11 of 14,624.

The same series also shows a cost. With the change the screen reader got fewer pictures: 836 a run
against 887 with a process for each site, lower in all 15 runs, and 809 against 832 with
`--one-process`. It also missed more: 31 a run against 11. Both added are 867 against 897 (Edge
979). About 460 pictures with the change (157 without) were not read, so "none of 12,543" is of
those read. The cause is not traced; it is left as a follow-up.

The wheel's first picture and memory did not get worse (4 runs each in turns of four test pages,
both programs, 5 notches with the page's script idle and 5 while it was busy). Notch to the first
changed picture, median: 32.0 ms before and 31.8 ms after with the script idle. While it was busy,
two pages answered in about 32 ms both times and the two whose listeners make the wheel wait for
the script in 429 and 428 ms (`window`), 429 and 433 ms (`content`). Memory of both processes
together, median: private 284 and 283 MB, working set 251 and 252 MB.

## What was measured (31 December 2026)

### By replay: notch to the page moved in `Paint`

Positions 100 and 53 of the target sites, recorded once and replayed
([how](../measurements/boa-speed/replay/README.md)), on Linux without a window, a notch every
0.3 s, five visits each. `dev` at `a949024a15`, built with a recorded profile. Other work ran on
the machine (load 10 to 13). Medians of the visits; notches from the first picture to second 12.

| | 100, as it was | 100 now | 53, as it was | 53 now |
| --- | ---: | ---: | ---: | ---: |
| Longest wait of a notch | 4.7 s | under 1 ms | 0.50 s | under 1 ms |
| Mean wait | 1.6 s | under 1 ms | 0.09 s | under 1 ms |

"As it was" is from [first-usable.md](boa-swap/first-usable.md) (`dev` before pull request 2470,
another machine), so it is no controlled pair. Each notch in the ten visits was scrolled without
asking script, also at 53, where some elements have a listener. A replay ends at `Paint`: it says
nothing about the screen.

### On Windows: notch to the changed picture on the screen

CI's programs in a Windows 11 virtual machine with a GTX 1070 and a **virtual screen** of 60 Hz. A
test page, the time from the notch to the first composed picture that shows the move (desktop
duplication), 20 notches in each cell, medians in ms. "Before" is `dev` at `ab693a89cb` (with
pull request 2470, without 2499), "now" is `a949024a15`. "Busy": a script runs for one second, and
the notch comes while it runs.

| Listener that could prevent the wheel | before, idle | before, busy | now, idle | now, busy |
| --- | ---: | ---: | ---: | ---: |
| None | 48 | 46 | 46 | 46 |
| On an element away from the pointer | 46 | 572 | 45 | **47** |
| On the window | 47 | 571 | 46 | 458 |
| On the content under the pointer | 48 | 569 | 47 | 447 |

- **Where nothing under the pointer can prevent the scroll, a busy script adds nothing.**
- **Where something can, the page moves when the limit of 400 ms is over,** as designed.
- **The issue's figure, under two pictures (33 ms), is not met on this machine, also with script
  idle:** 45 to 48 ms is what the window takes from a notch to the screen with nothing else to do.
  Where the time goes was not measured.

### The walk over the flat tree

Processor time of one walk, one element listening, on pages of blocks of five elements (a `div`
with a paragraph, two spans and a link; same build and machine as the replay, three visits):

| Elements | Listener on a small element | Listener around everything |
| ---: | ---: | ---: |
| 1,000 | 0.5 ms | 0.2 ms |
| 10,000 | 4 ms | 6 ms |
| 100,000 | 38 ms | 87 ms |

On the two sites it was 0.3 ms or less by the median. It was paid for each display list, so the
result is now kept until a listener changes or layout runs again: over 30 changes of a colour the
tree is walked once, not for each of the 32 lists. **A page that runs layout for each picture and
has such a listener still pays it each time.**
