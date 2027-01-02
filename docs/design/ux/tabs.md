<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Tabs

- **Status:** specification, with the first build ([#344](https://github.com/Preckster/project-sisu/issues/344))
- **Date:** 13 December 2026
- **Builds on:** [the UX direction](../ux-direction.md), section 3.2 (what the browsers do), section 5.2 (the layout) and section 5.3 (the tab model); [the title bar](title-bar.md) (#80, #546: the row is the title bar); [the commands table](commands.md) (#73: where the keys are); [the permission questions](permission-prompts.md) (#322: rules PQ9, PQ10, PI3); [the site button](site-button.md) (#278); [the pages for a broken site](broken-site.md) (#291); [the settings](settings.md) (#285: "when the browser starts")
- **Elsewhere:** tab groups, which are built, have [their own specification](tab-groups.md).
- **Not here:** search of the open tabs, pinned tabs, vertical tabs. None is built. More windows, and moving a tab from one to another, are in [a second window](windows.md).

## In brief

A window holds an ordered list of tabs, drawn in one row along the top, which is the window's title bar. A tab is a page of its own in the engine. The keys are those that Firefox and Chrome share, and no key is given to two commands. What the site button, the line under the toolbar and the permission question say is about the tab that is shown, and each tab keeps its own while another is shown. A tab that uses the camera, the microphone or the location says so on the tab. When the person has asked for "the tabs from last time", every web page that was open comes back, not only one.

## 1. What the browsers do

| Browser | What it does with tabs | Source |
| --- | --- | --- |
| Firefox | Tabs on top. A tab closes by its button or by a middle click; it moves by dragging along the strip. Ctrl+T opens, Ctrl+W closes, Ctrl+Tab and Ctrl+Page Down go to the next tab, Ctrl+Shift+Tab and Ctrl+Page Up to the previous, Ctrl+1 to Ctrl+8 to the tab in that place, Ctrl+9 to the last, Ctrl+Shift+T reopens the one closed last. Ctrl+Shift+Page Up and Page Down move the tab. Groups come from dragging one tab onto another, and vertical tabs are a choice. | [1][2][5] and [UX direction 3.2](../ux-direction.md) |
| Chrome and Chromium | The same keys, with Ctrl+F4 for close and Ctrl+9 for the rightmost tab. A tab-search button sits in the strip; vertical tabs are an option; tabs can be pinned and grouped. | [3] and [UX direction 3.2](../ux-direction.md) |
| Brave, Edge | Tabs on top; vertical tabs are a choice, from the tab's menu or the tab-actions button. | [UX direction 3.2](../ux-direction.md) |
| Safari | Tabs in their own bar below the toolbar ("Separate"), or moved into the toolbar ("Compact"). | [UX direction 3.2](../ux-direction.md) |
| Vivaldi, Zen, Arc | The tab list is in a side bar or has several layouts; groups, workspaces and spaces. | [UX direction 3.2](../ux-direction.md) |

What this tells us is what the UX direction already said: tabs on top with one toolbar is the common start, the keys are the same in the two browsers that most people know, and the extras (groups, search, vertical lists, spaces) are choices that a person makes later or never. Arc's own figure, that 5.52% of its daily users use more than one Space regularly, argues against building them early.

## 2. What we do, and why

Each rule has an identifier, which the code names where it keeps the rule.

**The row**

- **TB1. One row of tabs, in the title bar, above the toolbar.** There is no separate title bar on Windows or Linux: the one row holds the tabs, the button that opens a tab and, at its right end, the window's three buttons (Minimise, Maximise, Close; [the title bar, section 9](title-bar.md#9-what-was-built-issue-546)). The empty part of the row drags the window; a tab never does. The command line's `--system-title-bar` brings the system's title bar back, with the row under it. A tab is a button-like control with an icon and its name, and a button that closes it where TB3 says; a button that opens a tab stands **after the last tab** while the tabs do not fill the row, and from the moment they do it is fixed at the end of the row, before the window's buttons (TB2).
- **TB2. The tabs share the width of the row.** Each is as wide as the room allows, but not narrower than 96 and not wider than 224 pixels (`tab_min_width` and `tab_max_width` in the palette). Past the least width the row scrolls sideways, and the tab that is shown, or has the keyboard, is brought into sight. A title that does not fit its tab ends in "…", cut between characters; the whole title stays the tab's name for a screen reader and is in its tooltip. The button that opens a tab does not scroll: it follows the last tab until the row is full (TB1), and then stays fixed at the end of the row while the tabs scroll. Reason: Firefox and Chrome shrink the tabs and then scroll; a tab with no readable name helps nobody, so there is a least.
- **TB3. The tab that is shown is told by more than colour.** Its name is bold, and it is raised out of the band of the tabs: the window's own colour with a soft shadow, where the other tabs are flat on the band with a thin line between two of them. The software renderer draws no shadow (it would lay it over the tab again with each new title), so there the colour and the bold name tell it. In high contrast every tab has its edge, there are no lines between, and the shown tab has a bar along its top. An edge all round is not the mark of the shown tab, because the ring of a tab that has the keyboard would look like it.
  - **The button that closes a tab** is on the shown tab, on the tab under the pointer and on the tab that has the keyboard. It is named "Close tab" for a screen reader, and the tab list says which tab is selected. A middle click closes any tab (TB5).
  - **Under the pointer,** a tab that is not shown takes the colour of the border, and its button and the button that opens a tab change their ground when pointed at, so that each can be told on the band.
  - **A tab that has the keyboard** has the ring of every control (#117), in the space between it and its neighbours, with no clear space inside it. The button that opens a tab is drawn the same way.
  - **The name** is the page's title, or the host and the last part of its address (`example.org/report.pdf`), or "New tab" where it has neither, as on a blank page (`about:blank`). An address with no host is named by its file, or by the address itself. A name made from an address is cut after 200 characters. The window's title and the history name a page without a title in the same way.
  - **The icon** is the site's own for a page of the web that loaded, and only one that the engine got for that visit: the window asks for none itself. It is kept in memory with the tab, made at most 28 pixels on a side, and never written. It goes when the engine makes a new page the active one, or the tab moves to another site. A page without one, and a tab brought back and not yet loaded, has the plain shape of a file. A page of the window has its own icon (new tab, Settings, bookmarks, history, downloads), and a page that failed or crashed has the mark of that.

**Opening, closing, switching, moving**

- **TB4. A new tab opens after the last tab and is shown at once,** on the new tab page (#78), with the cursor in the address field.
- **TB5. Closing a tab shows the tab that was to its right, or, if it was the last, the one to its left.** The tab that was shown stays shown if it is not the one closed. A middle click on a tab closes it, and so does its button. Closing the last tab closes the window, as both browsers do on Windows and Linux.
- **TB6. Switching by key follows the browsers.** Next and previous come round from the last to the first and the first to the last. A number from 1 to 8 goes to the tab in that place; if there is none, nothing happens. 9 goes to the last tab, whatever its number. The tabs of a folded group are not counted and not stopped at ([GR9](tab-groups.md#2-rules)).
- **TB7. A tab is moved by dragging it along the row, or by key.** The pointer has to move 4 pixels before a press is a drag, so that a click stays a click. From then on the dragged tab is drawn raised above the row and stays under the pointer at the point where it was taken, as far as the row goes. The others slide aside as soon as its middle passes the middle of a neighbour, and back when it passes that one's middle again (a held thing that is wider than its neighbour has passed once it covers it, so that it can also pass what stands at an end of the row). In a row that is fuller than the window, holding it within 40 pixels of an end scrolls the row, faster the nearer it is. Let go, it slides from where it is into its place. Letting go outside the row asks for the tab to leave the window ([WN5](windows.md)). A press and a release with no move of that size between them is a click and moves no tab, however quickly the button is let go and wherever the pointer goes next: the window hears the release at all times, and the row hears it too, in the order of the press; a pointer that moves along the row with no tab held moves nothing (issue #471). Escape during a drag puts the tab back where it was picked up. The keys do what the drag does, for a person who cannot drag; Firefox and Chrome both list them. A move can take a tab into or out of a group ([GR6](tab-groups.md#2-rules)).
- **TB8. The last closed tabs can be opened again.** Ten are kept, in memory only: they are never written anywhere (the UX direction asks for "reopen closed tab" from the start, and keeps what a person did out of the files). A tab comes back where it was, at the address it had, and into its group if that is still there ([GR10](tab-groups.md#2-rules)). A page that is the window's own (the report, the welcome page) is not kept, and the new tab page is not either, because there is nothing to open again. Clearing the history forgets all of them, and deleting a page or a site from the history forgets its closed tabs; Undo of a deletion does not bring them back ([CL2 of the history](history.md#3-clearing-browsing-data)).

**What follows the tab**

- **TB9. The site button, the line under the toolbar and the permission question belong to the tab that is shown.** What the site button counted and said, the line's words and whether "Details" is open, what was asked and has not been answered: each tab has its own, and a tab that is not shown goes on being told what its page does. A question is shown only while its tab is in front (PQ9), and its half second starts again when the person comes back (PQ10). The site panel is closed when the person leaves the tab (SP3). A page in a tab that is not shown that asks for the camera, the microphone or the location is refused without a question, as the rules of permission questions say for a page that is behind (PG4).
- **TB10. A tab that is using the camera, the microphone or the location says so** (PI3 of [the permission questions](permission-prompts.md)), in its name, in words ("Blue room, camera and microphone in use"), and only where the engine says that it is in use. As of this issue the engine does not say so, so the words are built and wait for it; nothing is said that is not known. A tab whose page uses the camera also has a camera drawn on it, which shows nothing until the engine reports the use. The words stay what a screen reader is given, and the only mark for the microphone and the location.
- **TB11. "The tabs from last time" restores all of them.** While the setting asks for it, the addresses of every tab that shows a page of the web are written, in the order of the row, one to a line, whenever they change, and only then. Their groups are written with them ([GR11](tab-groups.md#2-rules)). At the start all are opened in the same order, and the window shows the first that is in no folded group. When the setting is turned off, the file is taken away, as it was before. With several windows, see [WN8 of the windows](windows.md#2-a-second-window): each window's tabs stand together, with an empty line between two windows.
- **TB12. After a restart that the window asked for, the tabs come back, once, and none is loaded.** When the engine's drawing has ended (issue #968) the window asks to be started again. It then writes the tabs that show a page of the web, with their groups, to a file of their own in the profile folder (`tabs-after-restart.txt`), and writes it anew when they change. The next start reads the file, removes it, and opens those tabs, whatever "When the browser starts, open" says, beside the tab that it would have started with, which is the one shown. None of them is loaded until the person goes to it, so that a page which ended the drawing cannot end it again at the start; until then its tab says its address. The panel says "your tabs with web pages will open again" only if the file was written and holds every one of them: not without a profile folder, not when its settings cannot be read, and not when a tab's address is one that a start does not open. Nothing of a private window is written (there are none yet).

**The browser's own pages**

- **TB12. Bookmarks, History, Settings and Downloads open the same way.** Each is a page of the browser's own, drawn by the window: `about:bookmarks`, `about:history`, `about:settings` and `about:downloads`. Asking for one, by its key, its button, its entry in the menu ([the menu](menu.md), MN7) or its address, shows it in the tab that is in front; if a tab already shows that page, that tab is brought forward instead, so a window has at most one of each. This is the one sentence behind BK5 of [the bookmarks](bookmarks.md), HI4 of [the history](history.md), EL1 of [the settings](settings.md) and DL7 of [the downloads](downloads.md).

## 3. What is not done yet

- A tab that is not shown starts loading at once at a start. Firefox and Chrome load such tabs when they are first shown. This is cheaper in memory and in requests, and is a follow-up.
- The mark of TB10 has nothing to show until the engine reports which page uses the camera, the microphone or the location.

## 4. How it is tested

- `tab.rs`, `tab_row.rs`, `commands.rs` and `permission/window.rs` have their tests without the window (`cargo test -p preck-shell --no-default-features`): the list, the closed tabs, the widths, the drag and the hand that holds a tab (a click, even a quick one followed by a jump of the pointer, moves nothing), the keys against the two browsers' lists with no key twice, and a question that goes with its tab.
- The page test of the window (`preck-shell --check-tabs`, then `--check-tabs-again` on the same profile folder) opens three tabs on three pages, switches with the keys, closes one, opens it again, moves one, and then starts again with "the tabs from last time" and finds all three in the order they were left. `cargo test -p preck-shell --test tabs_page` does the same with the engine alone, with no display, and also shows that what the site button counted belongs to the tab it was counted in.
- The tab list is read from the accessibility tree, as UI Automation does: a `Tab` with a `TabItem` for each tab, named for its page and saying its place in the list, and the selected one (`uia-expected-tree*.txt`, `uia-expected-tree-tabs.txt`). The keyboard reaches each tab and the button that opens one (`focus.rs`, issue #117).

## Sources

Read on 13 December 2026.

- [1] Mozilla Support: "Keyboard shortcuts - Perform common Firefox tasks quickly", https://support.mozilla.org/en-US/kb/keyboard-shortcuts-perform-firefox-tasks-quickly (the Windows & Tabs rows; see [the commands table](commands.md#7-sources) for how it was read).
- [2] Mozilla Support: "Use tabs to organize lots of websites in a single window", https://support.mozilla.org/en-US/kb/tabs-organize-websites-single-window ("To close a tab, just click on the [button] on the tab itself, or middle-click on the tab"; "To move a tab to a different position on the tab strip, just drag it there using your mouse").
- [3] Google Chrome Help: "Chrome keyboard shortcuts", the "Windows & Linux" part, https://support.google.com/chrome/answer/157179?hl=en&co=GENIE.Platform%3DDesktop (Tab & window shortcuts).
- [4] Firefox source, `browser/base/content/browser-sets.inc.xhtml`, https://github.com/mozilla-firefox/firefox/blob/main/browser/base/content/browser-sets.inc.xhtml (the keys `key_selectTab1` to `key_selectLastTab` and the keys that move a tab).
- [5] The UX direction, [section 3.2](../ux-direction.md), whose own sources are numbered there ([1], [15], [16], [26], [33], [44], [48], [53], [54], [56], [57]).

What was not checked: that the browsers close the window with the last tab is their behaviour on Windows and Linux as the browsers' own settings describe it, and was not read from a page in this issue; the tab's name read out by a screen reader is checked in the accessibility tree, not with a screen reader.
