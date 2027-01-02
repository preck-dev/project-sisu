<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A held press of a mouse button (#2688)

Part of [The first process checks what a content process asks for](../process-broker.md).

**Rule.** While a mouse button is held, moves and buttons go only to the page that the press was made on, also when the pointer is over another frame, over the page around it, or outside the window. Which page that is, the first process records from the press itself; no message of a content process says it, and `setPointerCapture` only chooses an element inside the document that has the press. Painting, in the first process, gives such an event the press's page and a position in that page's own viewport, and tells nothing of what lies under the pointer. The constellation keeps its own record of the press and sends no other page a move or a button while it stands. The press ends with the release of its last button, when its page or a page around it is no longer shown, when its tab is hidden (the release goes to the tab that is shown then), when its web view is told that it lost the focus (another window may take the release; both of the browser's windows say so), or when a button that it holds is pressed again (its release was lost). At a hidden tab and a lost focus the page of the press is told `pointercancel`, the pointer leaves it, and a capture ends.

**What it does not close.** Where the frame is no longer under the pointer at all, positions are reckoned from where its viewport last was: a frame that the page around it moves or scrolls during the drag, or that is drawn scaled or turned, is told positions that are off by that. A press by a finger is not part of this rule.

| Piece taken out | Caught by |
| --- | --- |
| Painting hit tests a held move as any other | `test_a_drag_stays_with_its_frame_in_…` in `components/servo/tests/multiprocess/pointer_capture.rs` |
| A move outside the viewport is not given to the root element | `test_a_drag_stays_with_its_frame_in_…` |
| The constellation sends a held move to any page | `test_a_held_press_is_for_its_own_page_only` in `components/constellation/constellation_webview.rs` |
| The constellation does not look at the pages around the frame of the press | `test_a_drag_stays_with_its_frame_in_…` |
| A hidden tab keeps its press, in painting or in the constellation | `test_a_drag_stays_with_its_frame_in_…` |
| A lost focus does not end the press, in painting or in the constellation | `test_a_drag_stays_with_its_frame_in_…` |
| The page is not told that its press was taken away | `test_a_drag_stays_with_its_frame_in_…` |
