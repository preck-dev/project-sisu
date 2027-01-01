<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The menu of the right mouse button, and a page's file field

- **Status:** built in the window (issue #2492).
- **Builds on:** [the list of a `<select>`](select.md), whose card, place, keys and accessibility tree the menu uses, and [new tabs](new-tabs.md).

## When the menu comes

- **PG1.** A press of the right button on a page, the Menu key or Shift+F10. From the keyboard it is the menu of what has the focus.
- **PG2.** A page that has a menu of its own keeps it: it cancels `contextmenu` and the window shows nothing. With Shift held the right button opens the window's menu, and the page is not asked.
- **PG3.** Only after the person has pressed a button or a key on the page, within five seconds. The page's process cannot bring a menu up by itself.
- **PG4.** It lies in the page area only, where the press was, and closes as the list of a `<select>` does: Escape, Tab, a press beside it, another tab, a new document.

## What is in it

What the window cannot do for the place that was pressed is left out. What it could do but not now is grey.

| Pressed | Entries |
| --- | --- |
| A link | Open link in new tab (behind), Open link in private window (both for `http` and `https`), Copy link address |
| A picture | Save picture, Copy picture (both for `http`, `https` and `data`), Copy picture address |
| Marked text | Copy, Search Qwant for the words (a new tab, in front) |
| A field that takes text | Cut, Copy, Paste, Select all |
| Anything else | Back, Forward, Reload, Save page (`http` and `https`) |

A link with a picture has both groups, with a line between them.

- **"Open link in private window"** opens one that loads the address and is told nothing of the page it came from.
- **"Save picture" and "Save page"** are downloads of the person's: they are in the download list, in a private window in its private list. The file is asked for again, with the cookies the site has for it. "Save page" saves the page's HTML alone.
- **"Copy picture"** reads BMP, GIF, ICO, JPEG, PNG and WebP, up to 32 MiB and 8192 pixels a side. Any other picture leaves the clipboard as it was. In a private window the picture is marked to stay out of the clipboard's history.

## A file field

- **FF1.** A click or a key press of the person on the field opens the system's own file window: one file, several, or a folder, as the field asks, with the kinds of file that it names and "All files" beside them. A script cannot open it without such a press, and a press on the page before does not count for the new one.
- **FF1a.** Of a folder the page is given the files in it, with their names. Their paths within the folder (`webkitRelativePath`) are not given: they belong to the entries API, which the engine leaves off.
- **FF2.** One file window at a time, and only for the page on screen.
- **FF3.** The page is given only what was chosen. With content processes the first process opens the files and passes them on; the check that it makes of the request is the broker's (check 25).
