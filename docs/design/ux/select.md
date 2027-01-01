<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The list of a `<select>`

- **Status:** specification of the drop-down list, built in the window (issue #2491). A page's message boxes are not part of this page.
- **Builds on:** [the menu](menu.md) (the card, the rows, the keys), [the palette](palette.md).

A page asks the engine for the list when a person presses on a `<select>`. The window draws it and answers with the entries that are chosen. The page draws no part of it.

## Place

- **SL1. In the page area only.** The list never lies over the tabs, the toolbar, the address field, the line under the toolbar or the find bar, and it keeps a strip of the page free between itself and each edge of the page area. So a page cannot use it to draw over what the browser says, and it does not join the toolbar as the browser's own menus do.
- **SL2. Under the control,** its left edge at the control's. Over it where there is not room under it and more over it. If neither side holds three rows, over the control. It is never outside the page area, also for a control that is partly outside.
- **SL3. Width:** that of the control or of the longest entry, whichever is more, at least 200 logical pixels, and never wider than the page area allows. One line for each entry; what does not fit ends in "…", and a screen reader gets the whole of it. Of a very long list, the 200 entries with the most characters are measured (one that is not ASCII counts as two).
- **SL4. Zoom and screens.** The place follows the control at every zoom of the page, in frames too. The rows keep the size of the window's own menus: the zoom of a page does not change them. The list is part of the window, so it is on the screen that the window is on. A new size or scale of the window closes it.

## What is in it

- **SL5. Entries** in the page's order. A group (`<optgroup>`) has its words over it, quieter, and its entries stand in from them. The words of a group cannot be chosen.
- **SL6. A chosen entry** has a tick before it. The entry that the arrow keys are on has the ring. Neither is told by colour alone.
- **SL7. A disabled entry** is grey, and the keys skip it.
- **SL8. A long list scrolls,** with a bar at its right; it opens with the chosen entry in sight.

## Keys and pointer

| | One choice | Several (`multiple`) |
| --- | --- | --- |
| Up, Down, Left, Right | the entry before or after | the same |
| Home, End, Page Up, Page Down | first, last, ten up, ten down | the same |
| Letters and digits | the next entry that begins with what was typed; one letter again goes on to the next with it; after a second a new word begins | the same |
| Space | takes the entry (inside a typed word it is a letter) | ticks or unticks it |
| Enter, Tab | takes the entry and closes | closes and keeps the ticks |
| Escape | closes, nothing changes | closes, nothing changes |
| A press on an entry | takes it and closes | ticks or unticks it |
| A press or the wheel beside the list | closes, nothing changes | closes and keeps the ticks |

- **SL9. The list has the keyboard** while it is open, and the page is given no key. It opens only if the keyboard is still in the page when the page asks: a late list does not take it from the address field. A key of the browser's own (with Ctrl or Alt, F5, F6 and the like) closes the list and does what it does.
- **SL10. The list closes** when the keyboard goes anywhere else, when another tab is shown, when the page goes (a new page, a crash), when the page takes its control away and while a site's question is shown, under which none opens either. A page in the back has no list.

## For assistive tools

A list box named "Choices" (the engine does not say what the page calls the control), with a group for each `<optgroup>` and an option for each entry, which says whether it is chosen and whether it can be. A list of several says that it takes several. The keyboard is told to be on the entry that the keys are on.

## Not built

- The list opens with a press of the pointer only: the engine asks for it on no key.
- A page's script that moves the control does not move an open list.
