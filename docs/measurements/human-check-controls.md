<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Can a person answer a robot check in our window? (#2680)

Qwant refused a search in the published 0.9.0. Edge on the same machine and connection was asked
for a verification by Qwant as well, so the request for a check is mostly not about our browser.
This page asks the other half: do the controls of such a check work in our window?

No real check was loaded or answered. [`human-check-controls/`](human-check-controls) holds a page of
our own with the same kinds of controls, in a sandboxed frame of another origin: a slider dragged
by pointer events with pointer capture, a slider dragged by mouse events, a box, and a SHA-256
proof of work in a worker. `run.py` answers it with the system's mouse in the published 0.9.0 and
then in Edge. It ran once, as a job by hand on a GitHub Windows runner (1 January 2027, screen
1024x768, pixel ratio 1). What the run wrote is in
[`results.json`](human-check-controls/results/results.json).

## Result

| | 0.9.0 | Edge |
|---|---|---|
| frame of another origin, secure context | yes | yes |
| proof of work, worker from a blob and from a file | both answered | both answered |
| pointer slider, released inside the frame | solved | solved |
| pointer slider, released outside the frame | **no `pointerup`, the drag stays on** | solved |
| mouse slider, released inside the frame | solved | solved |
| mouse slider, released outside the frame | no `mouseup` | no `mouseup` |
| box | clicked | clicked |
| events are trusted, times in order | yes | yes |

The controls work when the button is released inside the frame. In our window the mouse slider
released inside was measured while the pointer slider's capture was still on, from the step before,
and was solved in spite of it.

## Differences found

1. **Pointer capture ends at the frame's edge.** With the button released outside the frame, the
   frame got neither the last movements nor `pointerup`. The slider kept the capture, and the next
   release inside the frame ended the old drag. A person who drags past the end of a check's frame
   has to click again. The engine keeps the capture in each document
   (`components/script/dom/document/document_event_handler.rs`); where the events outside are lost
   was not traced.
2. **`MouseEvent.movementX` is missing** (`typeof` gives `"undefined"`, in Edge `"number"`).
   `MouseEvent.webidl` does not have it.
3. **`MouseEvent.offsetX` and `offsetY` are wrong.** A click at the same place in the box gave
   68, 248 in our window and 18, 18 in Edge. `mouseevent.rs` takes `clientX` minus the node's
   `client_rect`, whose origin is the width of the border and not the place of the element.

A check that records the path of a drag or the place of a click would see 2 and 3. Whether Qwant's
does is not known.

## Not answered

- Whether a person gets through Qwant's own check from an ordinary computer and connection.
- Why the first search got the harder page "Access is temporarily restricted".
- Touch and pen, other pixel ratios, and a check that draws on a canvas.

The `lost` number in the page's reports is always 0; a lost capture is reported as
`pointer-capture-lost`.
