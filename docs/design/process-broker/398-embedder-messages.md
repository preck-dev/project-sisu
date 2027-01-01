<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The embedder: `EmbedderMsg` (37), through `ScriptToEmbedderChan::new_checked`

Section 5.6 of [The first process checks what a content process asks for](../process-broker.md). The numbers of checks and of rows F are those of that page. A test reads the tables below (`preck/broker/tests/embedder.rs`).

**Every message is checked or classified (#398, F3).** `embedder::check` has **no wildcard arm**: a new variant of `EmbedderMsg` does not compile until it has been given a rule (a message that can do nothing but name a window has "window (26)"; one that only the first process sends is refused, 27). The table has a row for each of the 36 messages: the two that #95 checked, the 29 that F3 listed, the two that the list left out (the cursors; a rule with a wildcard arm did not name them either), the two of the middle button (#1227) and the news of a refused read (#1061). A refused message that waits for an answer is answered (`answer_refusal`), so that a page that asked does not wait for ever: a read of the clipboard gets an error, a request for a permission `NotNow`, a position `permission_denied`, a dialog "cancel", the question for a protocol handler "deny", and so on. 34 are built in the tests (`tests/embedder.rs`); the two gamepad messages exist only with the feature `gamepad`, which `components/constellation` passes on to `preck-broker`.

**The two that were checked before #398**

| Message | Checked | By |
| --- | --- | --- |
| `GetClipboardText` | **Yes** | window (26); for `ClipboardReader::Person`, a paste command, one read for one paste (5); for `ClipboardReader::Page(source)`, the document that asks is the process's own (11) and has had an unused activation in the last 2 seconds (5) |
| `RequestPermission` | **Yes** | window (26); the document that asks is the process's own: its origin's site, its page, its `is_frame` (11); at most 16 questions open (11). What is asked for (the feature) is the process's to say; the window decides. The answer is seen, so that a position and a notification follow an allow (29) |

**The 29 that F3 listed, one by one**

| Message | Checked | By |
| --- | --- | --- |
| `Status` | **Yes** | window (26) |
| `ChangePageTitle` | **Yes** | window (26); the process holds a page at the top of it that is the window's page now or is loading, not only an iframe or a page that was left (26) |
| `MoveTo` | **Yes, the window only** | window (26). The size and place of the window are what the window decides (F29) |
| `ResizeTo` | **Yes, the window only** | window (26), as `MoveTo` (F29) |
| `ShowSimpleDialog` | **Yes** | window (26); the dialog's control is a page of the process (26), in the same window as the dialog; the origin that it names, by which the window names the site, is one whose site the process holds, or `null` (`check_26_a_dialog_names_only_an_origin_of_the_process`); it says that a frame asks exactly when the constellation made the document one, and a frame's passes only from a process that holds the window's top page now (`check_26_a_dialog_of_a_frame_comes_from_the_process_of_the_top_page`). A refused dialog is answered (an alert is "ok", a confirm and a prompt "cancel"). How often a page may show one is the window's (F29) |
| `AllowProtocolHandlerRequest` | **Yes, the window only** | window (26); a refused request is answered "deny" |
| `AllowUnload` | **Yes** | window (26); a refused request is answered "allow", so that a page cannot hold a tab open |
| `ClearClipboard` | **Yes** | window (26); an activation of a page of the window, or a copy or cut command, in the last 5 seconds (28) |
| `SetClipboardText` | **Yes** | window (26); as `ClearClipboard` (28) |
| `SetCursor` | **Yes** | window (26); a picture of its own is named by a number of the sender's namespace (#1600) |
| `SetFavicon` | **Yes** | window (26); a page at the top that is the window's page now or is loading, as `ChangePageTitle` (26); the icon's address is one that the page may give a history entry (15, [its page](1627-address-of-an-icon.md)) |
| `GetWindowRect` | **Yes** | window (26); a refused request is answered with the empty rectangle |
| `GetScreenMetrics` | **Yes** | window (26); a refused request is answered with the default metrics |
| `NotifyFullscreenStateChanged` | **Yes, the window only** | window (26). Entering fullscreen is not gated on an act of the user here: the page's script gates it (`has_transient_activation`), and a process that has been taken over can put its own window into fullscreen (F29) |
| `NotifyLoadStatusChanged` | **Yes** | only the first process sends it (27, since #678) |
| `GetSelectedBluetoothDevice` | **Yes** | only the first process sends it (27); answered "none chosen" |
| `RequestGeolocationPosition` | **Yes** | window (26); the window allowed the position to a page of the process (29); a refused request is answered `permission_denied` |
| `StartGeolocationWatch` | **Yes** | the watch is a page of the process in the window that it names (26); the window allowed the position (29); a refused request is answered `permission_denied` |
| `StopGeolocationWatch` | **Yes** | the watch is a page of the process (26) |
| `OnDevtoolsStarted` | **Yes** | only the first process sends it (27) |
| `RequestDevtoolsConnection` | **Yes** | only the first process sends it (27); answered "deny" |
| `PlayGamepadHapticEffect` | **Yes** | window (26); refused is answered `false`. Only with the feature `gamepad` |
| `StopGamepadHapticEffect` | **Yes** | window (26); refused is answered `false`. Only with the feature `gamepad` |
| `ShowNotification` | **Yes** | the notification's window, if it names one, is held (26); the origin that it names is one whose site the process holds, in the form that the web writes it, with a window and with none (29); the window allowed notifications to a page of the process (29). A notification of a worker names no window, and is passed on if any window allowed notifications to the process |
| `ShowConsoleApiMessage` | **Yes** | the window, if the message names one (26); a worker's message names none |
| `ShowEmbedderControl` | **Yes** | the control (the window and the page that it names) is a page of the process (26) |
| `HideEmbedderControl` | **Yes** | as `ShowEmbedderControl` (26) |
| `InputEventsHandled` | **Yes** | window (26) |
| `AccessibilityTreeUpdate` | **Yes** | window (26); the process holds the window's active top-level page, the tree is that page's own, and the epoch is not above the constellation's (26) |

**The two that the list left out**

| Message | Checked | By |
| --- | --- | --- |
| `RegisterCursor` | **Yes** | window (26); the cursor's number is of the sender's namespace (#1600) |
| `ClearCursors` | **Yes** | window (26); each number is of the sender's namespace (#1600) |

**The copied picture** (issue #2575)

| Message | Checked | By |
| --- | --- | --- |
| `SetClipboardImage` | **Yes** | window (26); its width and height are those of its pixels, four bytes for each, and no more than 256 MiB; "Copy picture" was chosen in a menu of the window in the last 5 s, and one choice lets one picture by (28). One for no open choice counts against the process; the first for a choice that is too old (a busy page) does not, and uses that choice up |

**The two of the middle button ([#1227](https://github.com/preck-dev/project-sisu/issues/1227))**

| Message | Checked | By |
| --- | --- | --- |
| `UnusedMiddlePress` | **Yes** | window (26). It names the press, and the window uses it only for that press while it still waits for it: until another press, or 500 ms after the release at most |
| `MiddleClickedLink` | **Yes** | window (26); the page that it names is one of its own in the window; the origin that the link's load names, if it names one, is of a site that the process holds (#1348); an activation of a page of the window in the last 5 seconds that no such link has used, which it uses up (one act, one tab), else it is dropped and not counted. A document that says it is a file must have been put at that address, and a link to a file is dropped for a process that holds no page of a file. The window takes links of the shown tab only, opens at most one for each release of the button that it passed to that page, within 5 seconds, and opens only an address of the web, or a file of the same host from a page that is a file |

**The one for a new document ([#1306](https://github.com/preck-dev/project-sisu/issues/1306))**

| Message | Checked | By |
| --- | --- | --- |
| `NotifyNewDocument` | **Yes** | only the first process sends it (27) |

**Since #802** the rows that show something or ask the person something also ask whether the window shows the page now (check 44): [the page of check 44](802-what-a-tab-shows.md) says which, and what happens to a page that was just left.

**The one that only the first process makes** ([#1061](https://github.com/preck-dev/project-sisu/issues/1061))

| Message | Checked | By |
| --- | --- | --- |
| `ClipboardReadRefused` | **Yes** | refused: only the first process makes it, for a page's read that check 5 refused (27). The window is told that the page asked and is given no way to answer; at most once a second for a page ([#1061](https://github.com/preck-dev/project-sisu/issues/1061)) |

What "yes" means for the rows that say "window only": the process may set what the page may set by the standard (a title, the cursor, the status line, a dialog, a window's size and place) for a window that it holds a page of, and for no other. It does not mean that a page is unable to annoy the person: that is what the window does with the message, and what a content process may do to *its own* window is as much as a page may do in one process. Follow-up F29 lists what is left.
