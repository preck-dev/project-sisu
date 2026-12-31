<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The wheel does not wait for script (#2467)

A wheel notch used to scroll only after the page's script thread had answered whether a listener
prevented it. While scripts are busy, a page that was long painted stood still.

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
the picture that the person sees, and no new message is needed.

- **Step 1 (done): one bit for each document.** `PaintDisplayListInfo::can_prevent_wheel`. Script
  tells layout when a `wheel` listener that is not passive is added to the window or a node, or
  comes with an adopted node. That asks for a new display list, also when nothing else changed.
- **Step 2: areas.** A bit on each hit-test item, beside `touch_action`: the node or one of its
  ancestors in the flat tree has such a listener. The stacking context tree does not follow those
  ancestors (think of a positioned box), so layout has to be told them from the DOM. Listeners
  that are removed are then counted out. Until then a bit that was set stays.
- **Step 3: the time limit and touch.** A notch that has waited **400 ms** scrolls all the same,
  and script's later answer changes nothing. It is Firefox's figure: longer than a page that
  means to prevent the scroll normally takes, short enough that a person does not turn the wheel
  again. The same bits and limit then serve `touchstart` and `touchmove`.

## Where a listener could prevent it

The answer for a wheel is sent as soon as its event has run. It used to be queued as a task,
behind all that already waited, and on a heavy page that was often seconds more.

## Before `Paint` knows

- Before the first display list of a document, it counts as able to prevent: as before. There is
  nothing to hit then either.
- A listener added by a task that is still running is not in the picture yet, and holds the
  scroll from the next picture on. Chromium and Firefox are the same. A page that makes a map or
  a dialog adds the listener in the task that shows it, so both arrive together.

## Frames and content processes

A wheel event goes to the document under the pointer, and listeners of the documents around it
never see it. So only the bit of the document that was hit counts. A scroll that goes on from a
frame to the page around it did not ask the outer listeners before either. In other content
processes it is the same bit in the same display list; a process that lies about it only changes
how its own page scrolls.

## What a page may notice

Script gets the event after the page has moved. Its target is found where the pointer then is,
and `scrollY` may already be the new one. An event that nothing could prevent is not cancelable,
as before.
