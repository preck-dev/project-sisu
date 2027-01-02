<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What moves in the window

- **Status:** built with issue [#1223](https://github.com/preck-dev/project-sisu/issues/1223)
- **Date:** 24 December 2026
- **Code:** `preck/shell/src/motion.rs` (the lengths, in one place), `animate.rs` (the widgets that move), `surfaces.rs` and `app/motion.rs` (what comes and goes)

A movement shows what happened: where a tab went, where a menu came from. It is short, it starts with what a person did, and nobody waits for it. The one thing that moves by itself is the line that shows a page is loading.

## The table

"Ease-out" is fast at first and gentle at the end.

| Part | What moves | How long | How |
| --- | --- | --- | --- |
| Buttons, menu rows, suggestions, rows of the sidebar and of lists, tabs | The colour under the pointer | 100 ms in, 150 ms out | a fade, ease-out |
| The same, buttons and rows | The colour when pressed | 50 ms | a fade, ease-out |
| A tab that opens | It grows from nothing where it stands | 150 ms | ease-out |
| A tab that closes | Its face shrinks to nothing while the others close over it | 150 ms | ease-out |
| Tabs, group labels and bands, the button that opens a tab | They slide to their new places | 150 ms | ease-out |
| A dragged tab, or a dragged group | It is under the pointer, raised, with a shadow | while it is held | with the pointer, no delay |
| The same, let go or put back with Escape | It slides from where it is into its place | 150 ms | ease-out |
| A full row, with something held near an end | The row scrolls | while it is held there | up to 900 pixels a second, faster nearer the end |
| A menu, the menu of a tab or of a tab group, the site panel, the downloads panel, a question, a notification, the suggestions | Comes down 8 px and unrolls; goes back up | 120 ms in, 80 ms out | ease-out |
| The find bar | Slides down from under the toolbar, and back | 150 ms in, 100 ms out | ease-out |
| The sidebar of Bookmarks, History and Downloads | Slides in from the left, and out | 180 ms in, 150 ms out | ease-out |
| A switch in Settings and in the site panel | The knob slides and the colour changes with it | 120 ms | ease-out |
| The line while a page loads | It crosses the toolbar | 2 s for one trip, over and over | even, by the clock |

Nothing else moves. Choosing a tab, going to another page and resizing the window change at once, as in Firefox, Chrome and Edge. Nothing that a person starts is over 200 ms (a test of `motion.rs` holds each length to that).

## Rules

1. **A click or a key acts at once.** Every widget is laid out where it ends; only the drawing is on its way. A press in the middle of a movement goes to what is there at the end, and a second one starts from where the first had come.
2. **The accessibility tree has the end state at once.** What has been closed is gone from the tree while its picture is still going, and it takes no press and no key.
3. **Less motion.** When the system asks for it (read on Windows only), or with the setting `accessibility.motion` at "Reduce motion", nothing moves: every change is made at once and the loading line stands still. A dragged tab still follows the pointer, and a full row still scrolls under it: that is the person's own movement. The setting `accessibility.motion_pages`, which tells web pages, is another thing and does not change the window.
4. **High contrast.** Colours change at once, because a mix of the two colours of a change can be hard to read. Things still slide.
5. **A window in which nothing happens draws nothing.** A widget asks for another picture only while something of it is moving.
6. **Going to a tab moves nothing** of that tab: its find bar and sidebar are just there. A question comes once: in a low window it changes its place without coming again. A sidebar that is already seen, on Settings or as rows, is just there as a column too.
7. **The page is sized once.** The find bar slides into a row that has its height at once, so that the web page is not sized again for every picture.

## Why these, and not more

The window is drawn by the graphics card where there is one, else by the processor. For the processor, a movement of a large area costs a large picture each time, so the movements are kept small: a row of tabs, a card, a bar. There is no fading of a whole panel, which the drawing has no way to do but colour by colour; a short slide says the same.

## Not moved

The caption buttons' own menu and tooltips (the system's and the toolkit's), the sidebar as rows in a narrow window, the pages of the window itself, and scrolling, which is a matter of its own.
