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

`Paint` cuts a long list during a burst of scrolling to the part around the view (four viewports
on each side). While script is busy no new list comes, so a person who scrolls further than that
sees the background until one does. Before this change the page stood still instead.
