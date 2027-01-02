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
- **PG3.** Only after the person has pressed a button or a key on the page, within five seconds. The page's process cannot bring a menu up by itself. The press opens one menu or one file window, and only for the frames that it counts for, as in FF1: a frame of another site gets its menu for a press in it, or for the Menu key or Shift+F10 while it has the keyboard, and not for a press beside it. A menu that the page takes away again itself gives its press back, so that of two quick presses on a busy page the second has its menu.
- **PG4.** It lies in the page area only, where the press was, and closes as the list of a `<select>` does: Escape, Tab, a press beside it, another tab, a new document.

## What is in it

What the window cannot do for the place that was pressed is left out. What it could do but not now is grey.

| Pressed | Entries |
| --- | --- |
| A link | Open link in new tab (behind), Open link in private window (both for `http` and `https`), Copy link address |
| A picture | Save picture (for `http`, `https` and `data`), Copy picture, Copy picture address |
| Marked text | Copy, Search Brave Search (or the engine that is chosen) for the words (a new tab, in front) |
| A field that takes text | Cut, Copy, Paste, Select all |
| Anything else | Back, Forward, Reload, Save page (`http` and `https`) |

A link with a picture has both groups, with a line between them.

- **"Open link in private window"** opens one that loads the address and is told nothing of the page it came from.
- **"Save picture" and "Save page"** are downloads of the person's: they are in the download list, in a private window in its private list. The file is asked for again, with the cookies the site has for it. Of a `data:` address the list keeps only the kind (`data:image/png`). "Save page" saves the page's HTML alone.
- **"Copy picture"** (issue #2575) copies the picture that the page shows, in its own size, with its transparency; of an animation, the first frame. The page's process hands over the pixels that it has decoded, with width and height: the first process, which holds everything and is not locked in, decodes nothing of the page's. It passes them on only if the sizes are those of the pixels and no more than 256 MiB, and one picture for each time the person chooses the entry: a click or another entry is not enough (check 28). The page is told nothing, also where the picture is of another site. It is grey for a picture that did not load, for an SVG, and for a larger one. What is copied is the picture that the menu was opened on, also when the page gives the element another one meanwhile. The window packs it on a thread of its own. A page that is too busy to hand it over loses the copy, and after 6 s the line says: "The picture was not copied. The page took too long to hand it over."
- **In a private window** a copied picture carries the marks of a private copy (rule PV2). On Windows the window writes it itself, because the clipboard library leaves the marks off a picture. The menu's copied text (Copy, Cut, Copy link address, Copy picture address) comes from the page's process the way any page's copy does, and was marked already.

## A file field

- **FF1.** A click or a key press of the person on the field opens the system's own file window: one file, several, or a folder, as the field asks, with the kinds of file that it names and "All files" beside them. A script cannot open it without such a press, and a press on the page before does not count for the new one. A press opens one file window or one tab ([new-tabs.md](new-tabs.md), NT5), not both: the first of the two requests to reach the window has it. On a site that may open tabs by itself, a tab asked for after the file window still opens, behind, as one without a click ([new-tabs.md](new-tabs.md), NT7 and NT8). The press counts for the frame it was made in, for the frames around it and for the frames of the same origin below it, by the rule and the code of a new tab ([new-tabs.md](new-tabs.md), NT5): a frame of another site cannot use a press on the page around it, and its request leaves the press to the page that was pressed. The engine gives a page no activation for a press in a frame of another site inside it, so the page cannot ask from such a press either. It must also be the last click or key press: one made after it takes its place. A choice in the list of a `<select>` counts as a press on the frame that holds the list.
- **FF1a.** Of a folder the page is given the files in it, with their names. Their paths within the folder (`webkitRelativePath`) are not given: they belong to the entries API, which the engine leaves off.
- **FF2.** One file window at a time, and only for the page on screen. A new document in the tab ends the request: what is chosen in a window that is still open then is given to no page.
- **FF3.** The page is given only what was chosen. With content processes the first process opens the files and passes them on; the check that it makes of the request is the broker's (check 25).
- **FF4.** The file window of a private window leaves nothing behind on Windows: the chosen file does not go into the recent items, the window opens in the folder for downloads whatever was chosen before, and the folder chosen there is not where the next one opens. Windows does keep that a file window of this identity was used, and its size. On Linux the same file window is opened as for an ordinary window, and what the system keeps of it was not looked at.
