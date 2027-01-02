<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A second window, and a private window

- **Status:** specification. The window has a second window and a private window; a tab moves between windows of one kind
- **Date:** 22 December 2026
- **Issue:** [#554](https://github.com/Preckster/project-sisu/issues/554)
- **Builds on:** [the UX direction](../ux-direction.md), section 5.8; [the tabs](tabs.md) (TB); [the menu](menu.md) (MN); [the commands](commands.md); [the permission questions](permission-prompts.md) (PA9); [the site button](site-button.md) (SW6, SD7); [the settings](settings.md) (EL8, EG1, EG2); [the address field](address-field.md), section 4.4 and W8; [the pages for a broken site](broken-site.md) (NM6, NC5, NH4, NR10); [crash reports](crash-reports.md) (CR8); [history](history.md), [downloads](downloads.md), [find and zoom](find-and-zoom.md), [bookmarks](bookmarks.md)
- **Also:** [the main window's design](main-window.md), which names the two menu entries and draws no second or private window. The mark of a private window is therefore decided here
- **Not here:** more than one profile; Tor or any relay; pages that ask for a new window (`target="_blank"`, `window.open`), which the window still ignores; reopening a closed window; "always private"; starting the program twice on one profile

## In brief

| Question | Answer |
| --- | --- |
| What is a second window? | Another row of tabs over the same profile: same cookies, history, bookmarks, answers, downloads and settings. |
| What is a private window? | A window whose pages use a second set of cookies, storage, cache and answers, held in memory only. All private windows share that one set. |
| When is it forgotten? | When the last private window closes, not when the program ends. |
| What stays? | Downloaded files, bookmarks, and changes to settings. |
| Does it make a person anonymous? | No, and the window says so. |
| How is it told apart? | The words "Private window" with an icon at the left of the tab row, and that row in reversed light and dark. |
| Keys | Ctrl+N; Ctrl+Shift+N or Ctrl+Shift+P; Ctrl+Shift+W closes a window. |
| Can the engine do it today? | Partly. It has a second set of network and storage threads that nothing turns on, and several things leak between the two ([section 6](#6-what-exists-today)). |

## 1. What the browsers do

| Matter | Firefox | Chrome | Brave |
| --- | --- | --- | --- |
| What a private window keeps apart | No history, search and form entries or download list; cookies in memory; cache and offline data not saved.[1] | No record of sites or site data after the session.[6] Permissions are inherited from the ordinary profile by kind, some and not others.[11] | History, form data, cookies and site data.[10] |
| When it is forgotten | When the last private window closes;[1][2] since version 151 also with a "Clear private session" button, which empties the session without closing the window.[1] | When all Incognito windows close.[6] | When the window closes; "some cookies and site data may be saved for the session".[10] |
| What stays | Bookmarks and downloaded files.[2] | Bookmarks, reading list, downloaded files.[6] | Bookmarks, downloads.[10] |
| What it says it does not hide | "Does not make you anonymous"; not your IP address; sites, providers, employers.[1][2] | Sites, the school, employer or provider.[6] | Sites, the network's owner, the provider.[10] |
| Extra protection inside it | Stronger against trackers and fingerprinting; sends Global Privacy Control.[2] | Blocks third-party cookies.[6] | Offers a second kind that goes through Tor.[10] |
| Suggestions | The address bar still suggests visited sites and bookmarks of ordinary windows.[2] | Not read. | Not read. |
| How it looks | Dark purple with a mask ([direction 3.5](../ux-direction.md#35-privacy-indicators-permission-prompts-private-windows)).[1] | The whole window looks different, as every browser seen does ([direction 5.8](../ux-direction.md#58-private-windows)). | The same ([direction 5.8](../ux-direction.md#58-private-windows)). |
| Keys: new window / private | Ctrl+N / Ctrl+Shift+P.[4] | Ctrl+N / Ctrl+Shift+N; close window Ctrl+Shift+W or Alt+F4.[7] | Ctrl+Shift+N (seen, direction 3.8). |
| Moving a tab | Drag out of the row, or into another window's row.[5] | The same by drag; "Move tab to another window" in the tab's menu.[7][8] | Not read. |
| Tabs from last time | Restores tabs and windows, never private ones; of windows closed one by one, only the last.[3] | "Continue where you left off" reopens the pages.[9] | Not read. |

## 2. A second window

- **WN1. "New window" opens an ordinary window with one tab on the new tab page,** the cursor in the address field, at the size of the window it was asked from. The system places it. *Test:* a page test sends the command and reads two windows, the second with one tab.
- **WN2. Shared, because it is the same person on the same profile:** cookies, site storage, cache, history, bookmarks, answers to sites, the downloads list, every setting, the list of sites where blocking is off, and zoom by site (PZ2). A change is seen in every ordinary window at once. *Test:* a cookie set in one window is read in the other; a bookmark made in one fills the star of the same page in the other.
- **WN3. Its own:** the tabs and their order, the shown tab, the closed tabs (TB8), the address field and its suggestions, the find bar (FP8), open panels and the menu, and the place of the keyboard. Zoom is **not** per window: it belongs to the site, as today, so that one site does not look different by chance. *Test:* unit tests of the two window states; find open in one window is not open in the other.
- **WN4. A question, a line or a card belongs to the window of its tab.** A permission question is shown in that window only, and its half second starts again when the window gets the focus (as PQ10), so that a key meant for another window cannot answer it. A shown tab in a window without focus counts as behind for PG4: its request for location, camera or microphone is refused without a question. *Test:* unit tests of `permission/window.rs` with two windows.
- **WN5. A tab can move to another window of the same kind,** by dragging it out of the row or onto another window's row, or by the tab's menu (Shift+F10, the Menu key or a right click on the tab): "Move to a new window" and "Move to window: *name of its shown tab*". The page moves as it is: it is not loaded again and nothing is sent. "Move to a new window" is not offered for a window's only tab. A window whose last tab leaves is closed. A window that is closing, or asks whether it may, is not offered and takes no tab; where windows overlap, the one that had the keyboard last gets the drop. *Test:* a page test types into a field, moves the tab, reads the field, and the server counts one request.
- **WN6. A tab never moves between an ordinary and a private window,** by drag or by menu: it would carry one side's cookies and history into the other. A drop there puts the tab back. *Test:* unit test of the move, all four pairs of kinds.
- **WN7. Closing a window** (its button, Alt+F4, Ctrl+Shift+W, or Ctrl+W on its last tab, TB5) closes its tabs without asking. Its closed tabs are forgotten with it. The program ends when the last window of either kind is closed. *Test:* page test; the process lives after the first close and ends after the second.
- **WN8. "The tabs of last time"** (EG1) keeps the tabs of every ordinary window that is open, each window's addresses together and an empty line between windows (an older build reads the same file as one window). Closing a window while another ordinary window is open drops its tabs from the file: the person put them away. Closing the last ordinary window keeps its tabs, also if private windows are open. So a crash, an update or the end of the session brings every window back, and closing windows one by one brings back the last, as Firefox does.[3] Nothing of a private window is ever in the file. *Test:* extend `--check-tabs` with two windows: kill and restart shows both; close one and restart shows one.
- **WN9. Keys.** `window.new` is Ctrl+N and `window.close` is Ctrl+Shift+W.[4][7] `window.new_private` is **Ctrl+Shift+N and also Ctrl+Shift+P**: the browsers differ, and a person who presses the key of their old browser should not end up typing into an ordinary window. Each command does what its words say in either kind of window: "New window" from a private window opens an ordinary one. *Test:* the table of the commands and the code agree; neither key reaches the page.
- **WN10. What a second start of the program hands over opens in an ordinary window,** never a private one: it is another program's, or another start's, and the person did not ask for it there. With only private windows open, an ordinary window is opened for it. *Test:* unit test with a private window alone, then with one of each kind.

## 3. A private window

**The rule of direction:** nothing goes from a private window into what is kept or into an ordinary window. A private window may read what the person made themselves (bookmarks, history, settings), but nothing a site could use to recognise them.

- **PV1. All private windows are one private session,** which starts with the first and ends with the last. They share cookies and sign-ins with each other, as in all three browsers.[1][6][10]
- **PV2. Apart, and in memory only:**

  | Kind | In a private window |
  | --- | --- |
  | Cookies, `localStorage`, `sessionStorage`, Cache API, IndexedDB | A second, empty set. None of it is written to a file. |
  | HTTP cache, connections, sign-ins to a server (HTTP authentication), the list of sites that asked for encryption | A second, empty set. The list built into the browser applies to both. |
  | Service workers, shared workers, `BroadcastChannel`, `blob:` addresses | Reach only pages of the same kind of window. A kind of storage or worker that cannot yet be kept apart in memory is not turned on in ordinary windows either until private windows can keep it apart (PV8). |
  | History; visits; the closed tabs | Nothing is added to the history. Closed tabs stay with their window (TB8) and die with it. |
  | Answers to sites | Start empty, not inherited, and die with the session (PA9). Chrome inherits some;[11] we do not, since a site could then recognise the person. |
  | Certificate exceptions, "open without encryption", closed lines | Their own (NC5, NH4, NM6). |
  | Blocking off for a site | The ordinary list applies; a change is in memory only (SW6). A request that a private tab still sends after it is closed is judged so too, also for 10 minutes after the last private window has closed (PV4). Clearing a site's data clears private data only (SD7). |
  | Zoom | Pages open at the default of the settings, **not** at the zoom kept for the site, which a page can read and which would link the two visits. A change lasts for the session and is not written to `zoom.json`. |
  | Sites' icons | A private visit adds nothing to the store of icons on disk ([address field](address-field.md), G2). Its icons are fetched with the private set, held in memory and gone with the session. A bookmark made in a private window keeps no icon from it: it has the plain shape until an ordinary visit stores one. |
  | Count of blocked requests; crash records | Nothing is added (SN7, CR8). |
  | The downloads list | Private rows are shown in private windows only, ordinary rows in ordinary windows only. Private rows are never written to `downloads.json`. |
  | Clipboard | What is copied in a private window, by a page or in the window, is pasted as usual and is marked so that Windows keeps it out of the clipboard's history and the cloud, and so that a clipboard manager on Linux that knows the mark does not keep it. |

  *Test:* for each row, a page test with a server on the loopback address: set it in the private window, read it in an ordinary window of the same site (and the other way round), and find nothing.
- **PV3. Suggestions** are those of section 4.4 of the address field: bookmarks, the history of ordinary windows, open tabs. An ordinary window never offers a private tab. Nothing typed in a private window is kept, and nothing is sent to a search engine as a person types (W8). *Test:* unit tests of `suggest.rs`.
- **PV4. Forgotten when the last private window closes,** in this order: its pages and workers are stopped, every request still on its way is cancelled, then everything in the table is dropped. The changes for blocking are the exception: the pages of the last window can still send requests as they go, which are judged by them, so they stay in memory for 10 minutes more. They are dropped then, or before the first page of the next private window if that opens sooner. A new private window afterwards starts empty. This happens while ordinary windows stay open. A button that empties the session and keeps the window, as Firefox has,[1] is not built for now: closing the private windows and opening one does the same, and a second way to end the session would need its own confirmation and tests. A crash or a killed process forgets the same, since none of it was on disk; what an unfinished download had written goes at the next start (PV5). *Test:* set a cookie, storage, a cached file and an answer; close the last private window; open a new one; the server sees no cookie and asks again for the file, and the question is shown again.
- **PV5. A download still running when the last private window is closed is asked about,** because finishing it would keep the session alive: "A file is still downloading. Closing this window cancels it." with "Keep the window open" (the default) and "Cancel download and close". Cancelling removes the unfinished file. Until a private file is whole it is not `name.part`: it is a number in a hidden folder of this run, `.unfinished-…` in the folder for downloads, so that it says nothing of the file. The end of the private session empties that folder; after a crash or a killed process the next start does (and so does choosing that folder for downloads again). Resume and "Try again" use the private set, never the ordinary cookies. *Test:* page test with a slow file; the server sees which cookies a resumed request carries.
- **PV6. Kept on purpose,** because the person asked for it: a downloaded file, a bookmark, a change of a setting (EL8), and clearing browsing data, which clears ordinary and private data alike. A program that opens a downloaded file, and the system itself, may list it among the recent files; the window cannot prevent that, so its first page says so (section 4). A private download on Windows is still marked as from the internet, but the mark names **no address** (`ZoneId=3` alone; an ordinary one also has `HostUrl`, with the site alone: [rule DL12](downloads.md)). *Test:* unit test of `zone_text`; a bookmark made in private is there after restart.
- **PV7. No file holds anything else of a private session:** no address, title, cookie or content of a page, in the profile, the cache, a temporary folder or the program's own output. The report page says what NR10 says and sends nothing by itself. *Test, the one that closes #554:* a private session visits a page whose address, title, cookie and storage hold a word made up for the run, then closes; no file under the profile, `HOME` or `TMPDIR`, and no line of output, holds the word. The same run watches file opens (`strace -f`) so that a file written and removed again is seen too. Windows has no `strace`: there the run searches the files of its own folders, every file of the account that changed while it ran, and the output.
- **PV8. A page is not told that it is in a private window.** Same user agent, same size for the same window, same colours, same blocking and protection mode. No Global Privacy Control only here and no different cookie rule: the private window adds forgetting, not blocking (direction 5.8), and a difference would mark the visitor. A protection that is good enough for private windows is proposed for all of them. *Test:* a page reads its user agent, size and settings in both and gets the same, and finds the same kinds of storage and workers in both.
- **PV9. A private window is offered only when PV1 to PV8 hold.** Until then "New private window" is not in the menu (MN4) and its keys do nothing. A half private window is worse than none. *Test:* the menu test.

## 4. What it does not hide

The first page of a private window (its new tab page) shows this on a plain dark ground, with the cursor in the address field. It shows no sites, no closed pages, no count, no search field and no "Customise this page". It is the only new tab page with these words.

> **Private window**
>
> **Forgotten when you close all private windows:** the pages you visit, cookies and site data, cached files, and your answers to sites.
>
> **Kept:** files you download, bookmarks you add, and changes to settings. A downloaded file that you open may appear in the system's list of recent files.
>
> **Not hidden:** A private window does not make you anonymous. The sites you visit still see your IP address, and know who you are if you sign in. Your internet provider, your employer or school, and whoever runs your network can still see which sites you connect to. Programs on this computer can watch what you do, and the system may keep traces of its own, such as names of sites it looked up or memory it saved to disk.

- **PV10. The words promise nothing more.** "Anonymous" appears only in "does not make you anonymous"; no "incognito", "secure", "invisible" or "no trace". *Test:* the strings are in one place, and a unit test reads them against this list and this page.

## 5. How a person sees that a window is private

- **PM1. Words and a shape:** at the left end of the tab row, before the first tab, an icon (Lucide `eye-off`, as the menu entry) and the word **"Private"**, in a box with an edge. It is not a control, does not scroll with the tabs, and stays at 600 pixels and at every scale. It stands there whether the row is in the title bar or under the system's title bar. *Test:* the self-check finds it in a private window at 600 pixels and 200%, and not in an ordinary one.
- **PM2. The whole row changes:** in each of the four palettes (Fjord, Birch, Aurora, Kaamos), and in today's light and dark, the tab row's ground is the role Text and the words on it are the role Background: dark where the ordinary window is light, light where it is dark. It is a difference of lightness, not of hue, and needs no new colour. The shown tab keeps its own ground, edge and bold name (TB3). The window buttons, the button that opens a tab and the lines between tabs on that ground are drawn in the role Background, as the words are; the shown tab and a group's band keep their own grounds and text ([main window](main-window.md)). The page area is not changed (PV8). The focus ring on that ground is drawn in the role Background too: today's ring colour is under 3 to 1 on it. *Test:* `check_palette.py` gets both pairs (Background on Text: words 4.5 to 1, ring 3 to 1) in every variant.
- **PM3. In high contrast** the colours are not reversed (the system names its pairs, and this is not one). The box of PM1 is there, and a second line, two pixels, in the window's text colour, runs under the tab row. *Test:* the palette check, and the self-check with `--colours high-contrast`.
- **PM4. In words for the system and a screen reader:** the window's title is **"Private window"**, without the page's name, because the system, its task list and activity logs keep titles. The cost: two private windows look alike in that list. The accessibility tree names the window "Private window", and its first item is the text "Private window", so it is heard when the window gets the focus. *Test:* the tree of a private window; `uia-expected` file on Windows.

## 6. What exists today

Read in the code on the development branch, 22 December 2026. Nothing was run for this section.

**The engine has half of it.** `components/net/resource_thread.rs` (`create_public_http_state`, `create_private_http_state`) and `components/storage/storage_thread.rs` (`new_storage_threads`) make an ordinary and a private set, and `components/constellation/event_loop.rs` gives a page the set that its `is_private` says. `WebViewBuilder::private` (`components/servo/webview.rs`) says which a new view is; the window does not use it yet. Frames and pages opened by a page inherit it. When the last private web view is closed, the engine ends the private session ([#606](https://github.com/preck-dev/project-sisu/issues/606)), in this order: hung scripts of the private pages are told to stop, their shared and service workers are told to exit, later private pages get new and empty network and storage threads, and the old threads cancel every request (downloads too) and drop all that they hold. An old page holds senders of the old threads only, so what it writes late reaches no one. The old threads end when no event loop of theirs is left.

| Kind of data | Apart today? | What is missing, and where |
| --- | --- | --- |
| Cookies, HTTP cache, authentication, HSTS, CORS cache, history state, certificate exceptions, connections | Yes (`resource_thread.rs`; private cache is memory) | Nothing. |
| `localStorage`, `sessionStorage`, Cache API, `storage` events | Yes, in memory (`storage/webstorage/`, `cache_storage.rs`, `constellation.rs`) | Nothing. |
| IndexedDB, client storage | Yes, in memory (`vedro/registry.rs`, `SqliteEngine::without_files`). A database holds at most about 1 GiB, SQLite's limit for one in memory | Nothing. |
| Shared workers | Yes: keyed by origin and `is_private` | Nothing. |
| `BroadcastChannel` | Yes: keyed by origin and kind (`constellation/broadcastchannel.rs`) | Nothing. |
| Service workers | Yes: a manager for each origin and kind, with the network threads of that kind (`constellation.rs`). Off by default in every window (`config/prefs.rs`) | Nothing. The kind filter in the install flow (`UpdateWorkerState`) and the kind in the key for `postMessage` to a service worker (`ForwardDOMMessage`) have tests (`servo/tests/private_pages.rs`). `UpdateFound` is filtered by kind in the same way; a manager that is a process names its own origin only, in both messages (check #1307). The state updates that wait for pages are kept for each origin and kind of manager, a bounded number for each, and go when the manager ends (`serviceworker_updates.rs`). |
| `blob:` addresses | Yes: a store for each kind (`net/resource_thread.rs`) | Nothing. |
| The page that replaces a crashed one | Yes: it has the old page's kind (`constellation.rs`, since [#604](https://github.com/preck-dev/project-sisu/issues/604)) | Nothing. |
| Downloads asked again, and resumed | Yes: `DownloadFetch::private_session` (`servo/network_manager.rs`). A download keeps the session that it began in and fails once that has ended | The window asks before the last private one closes on a download (PV5, `preck/shell/src/app/private.rs`). |
| Clearing and listing site data and cache | Yes: a `PageKind` on the calls (`servo/site_data_manager.rs`) | The window has no control that clears one site's data yet (SD7). Setting a cookie and `cookies_for_url_async` are for ordinary pages only. |
| Writing at exit | Only the ordinary set is written | Nothing. |
| Sites' icons | The window keeps and shows none yet | The store of [#537](https://github.com/Preckster/project-sisu/issues/537) is built to the row of PV2. |

**Since step 5 (#603) a tab moves to another window** (WN5, WN6): by its menu, or dragged out of the row. The page moves as step 4 says; `app/moved.rs` says what goes with the tab, and `app/windows/moving.rs` finds the window that it was let go on. A system that does not say where its windows are (Wayland) gives a tab that is dragged out a window of its own. A tab of a private window moves only to another private window, also a new one (WN6).

**Since step 2 (#600) the shell has several ordinary windows:** `app/windows.rs` holds them in an `iced::daemon`, each window has its own pages, rendering context and AccessKit adapter in one Servo (`engine.rs`), and `preck-shell --check-windows` is the page test of WN1, WN2 and WN7. Since step 3 (#601) the tabs of last time are those of every window (WN8, `app/open_tabs.rs`), and the three runs of `--check-tabs-windows` are its page test. What follows is as it was before.

**The shell had one window.** `preck/shell/src/app.rs` used `iced::application` and one `App` that holds tabs, pages, permissions and every file of the profile together. `engine.rs` draws all pages into one `SoftwareRenderingContext`; two windows that show pages at once need one each. A page's id holds the painter it was made for (`WebViewId` in `components/shared/base/id.rs`); the engine can move a page to another window without loading it again (step 4, below). `bridge.rs` holds one AccessKit adapter. The shell gives the engine no storage folder, so the engine's own data is in a temporary folder and is gone at exit.

**The shell's private state** ([#607](https://github.com/preck-dev/project-sisu/issues/607)). A window has a kind (`window_kind.rs`), and in a private one its pages are private pages and history, the tabs of last time, the count of blocked requests, answers to sites, the blocking switch, the broken-site memory, zoom and the list of downloads are kept apart or not at all (PV2). **The private window** ([#608](https://github.com/preck-dev/project-sisu/issues/608)) is opened by `window.new_private` and its menu entry. It does not close by itself, so that the system's close asks too (PV5). What a second start of the program hands over opens in an ordinary window, never a private one. The page test of PV7 is `etc/ci/check_private_session.py`, which runs `preck-shell --check-private` (`app/windows/private_check.rs`) on Linux. A tab that moves (WN5) never goes between a private and an ordinary window (WN6).

## 7. The build issues, in order

Each is one pull request. 1 to 5 are the second window; 6 to 10 the private one.

1. **Shell: separate what belongs to the program from what belongs to a window** (`app.rs`, `app/`). No change that a person can see.
2. **A second window:** `iced::daemon`, a rendering context and an AccessKit adapter for each window, `window.new`, `window.close`, the menu entry, closing (WN1 to WN4, WN7, the keys of WN9).
3. **Tabs of last time with several windows** (WN8).
4. **Engine: move a page to another window without loading it again.** Starts with a short trial of the two ways (move the view between painters, or a painter for each tab).
5. **Shell: moving tabs,** the tab's menu and the drag (WN5, WN6). Needs 4.
6. **Engine: private pages:** the switch on `WebViewBuilder`, and the crashed page keeps its kind. Needs 1.
7. **Engine: close the leaks:** `BroadcastChannel`, `blob:`, service workers, IndexedDB and client storage without files.
8. **Engine: the end of a private session,** and a kind on clearing, listing and `fetch_download` (PV4, PV5).
9. **Shell: private state** (PV2, PV3, PV5, PV6). **Connect** what exists for permissions, the blocking switch and the broken-site memory, with one `WindowKind`. **Build** it for zoom, history, counts, downloads, sites' icons (once there is a store of them) and the Windows mark. May be two pull requests: downloads apart.
10. **The private window itself:** command, keys, menu entry, mark, title, first page and its words, and the test of PV7 (PM1 to PM4, PV7 to PV10). Needs 2 and 6 to 9.

### How a page moves (step 4)

`WebView::move_to_rendering_context` moves a page to another window (not while the graphics device of the new place is lost, or either place waits for a new one: it then answers `false` and the page stays): **the view moves between painters.** The page's id, its font and image keys and its content process stay as they are, and the page is told nothing but a viewport of another size. The window that it moves to gets a second painter of the same `PainterId`, with its own WebRender: it is given the fonts and images of the first, the page's display lists go with the page, and what is added or removed later is given to both (`components/paint/paint.rs`, `move_webview`).

**Why not a painter for each tab,** which needs no engine work. A trial on 25 December 2026 made 12 pages of 1280×800 pixels in one process (Linux, a debug build, drawn by the processor). Each page after the first added:

| Way | Memory | Threads |
| --- | --- | --- |
| All pages in one painter, as now | about 5 MiB | 1 |
| A painter for each tab, on a rendering context of its own | about 89 MiB | 8 |
| A painter for each tab, all on one OpenGL context | about 57 MiB | 8 |

Everyone would pay that for every tab, to move one now and then. Moving the view costs it once for each window that a page has been moved to. Not measured: Windows.

## Sources

Read on 22 December 2026.

- [1] Mozilla Support, "Private Browsing - Use Firefox without saving history": https://support.mozilla.org/en-US/kb/private-browsing-use-firefox-without-history
- [2] Mozilla Support, "How Private Windows protect you": https://support.mozilla.org/en-US/kb/common-myths-about-private-browsing
- [3] Mozilla Support, "Restore previous session": https://support.mozilla.org/en-US/kb/restore-previous-session
- [4] Mozilla Support, "Keyboard shortcuts": https://support.mozilla.org/en-US/kb/keyboard-shortcuts-perform-firefox-tasks-quickly
- [5] Mozilla Support, "Use tabs to organize lots of websites in a single window": https://support.mozilla.org/en-US/kb/tabs-organize-websites-single-window
- [6] Google Chrome Help, "Browse in Incognito mode": https://support.google.com/chrome/answer/95464
- [7] Google Chrome Help, "Chrome keyboard shortcuts": https://support.google.com/chrome/answer/157179
- [8] Google Chrome Help, "Manage tabs in Chrome": https://support.google.com/chrome/answer/2391819
- [9] Google Chrome Help, on start-up ("Continue where you left off"): https://support.google.com/chrome/answer/95314
- [10] Brave Help Center, "What is a Private Window?": https://support.brave.app/hc/en-us/articles/360017840332-What-is-a-Private-Window
- [11] Chromium source, `components/content_settings/core/browser/host_content_settings_map.cc` (`ProcessIncognitoInheritanceBehavior`): https://github.com/chromium/chromium/blob/main/components/content_settings/core/browser/host_content_settings_map.cc

What was not checked: no browser was run for this page; how the others treat zoom, certificate exceptions and service workers in a private window; which tabs Brave brings back; that Firefox and Chrome refuse to move a tab between an ordinary and a private window (WN6 is our rule either way).
