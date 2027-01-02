<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 44: what a tab shows now (#802)

A page of [the first process checks what a content process asks for](../process-broker.md). A number in brackets after a rule is the number of a check there.

**What it was.** A page that another page took the place of stays in its process for as long as the session history keeps it. Since #717 the record knows that such a page is not shown (`enter_tab`, `leave_tab`, [the page on the tab that a request is for](717-tab-of-a-request.md)), but only the requests to the network asked. A taken-over process could open a file picker or a dialog for the page, ask for a permission in its name, or scroll and zoom the tab, while the tab showed another site.

**The question** has one answer for every channel (`Shown`):

| The page | Answer | What becomes of a message that shows something |
| --- | --- | --- |
| Is shown, or is on its way there ([the page on the tab that a request is for](717-tab-of-a-request.md) says which are) | `Now` | Passed on |
| Was left or closed 10 seconds ago or less | `Lately` | Dropped, answered as when the person says no, and not counted. Three kinds are passed on, see below |
| Is a frame that was made in a page that had been left | `MadeOutOfTab` | Dropped, answered and not counted, however late: such a frame may take a minute to load, and its process hears that it is not shown only when the answer to its request comes |
| Was left longer ago | `No` | Refused, answered and counted |

**The embedder's rule asks once.** The constellation says on another thread that a page was left or is shown again, so two questions about one message can have two answers. A question for a permission would stay open for good if its page was left between them, and a read of the clipboard would be passed on without its act if the page was shown again. So `embedder::check` asks the record once, and says with the same answer whether the message is refused, whether it is too late (`Timing`), and whether it takes a place among the open questions or uses up the act. The other channels ask twice: there nothing is counted or used up in between, so the later answer holds.

**What "on its way there" leaves open:** a page at the top that is still loading counts as shown while the tab still shows the page before it. So a process that the tab was sent to can show a dialog or a file picker, or ask for a permission, or scroll or move the focus, over the site that is still there, for as long as it does not end its load and no other navigation takes its place. For the question for a password [the page on the tab that a request is for](717-tab-of-a-request.md) says the same.

When the person goes back, the answer is `Now` again before the page is woken. A frame whose number the constellation does not know yet is shown as much as the pages of its process in that tab.

**Every message that shows something in a tab, or asks the person something there.** "Asked before" is what the record was asked until #802: "a page of the tab" was true for a page in the session history too.

| Message | Asked before | Asks now | In the 10 seconds |
| --- | --- | --- | --- |
| `Status`, `MoveTo`, `ResizeTo`, `SetCursor`, `PlayGamepadHapticEffect`, `UnusedMiddlePress`, `MiddleClickedLink` | a page of the tab (26) | the tab shows a page of the process | dropped |
| `NotifyFullscreenStateChanged` | a page of the tab (26) | the same | into fullscreen: dropped. **Out of it: passed on.** A page leaves fullscreen while it is unloaded, and the window would stay in it |
| `AllowProtocolHandlerRequest`, `AllowUnload` | a page of the tab (26) | the same | dropped: "deny", and "allow" the unloading |
| `ShowSimpleDialog` | the page is the process's, in that tab (26) | the tab shows **that page** | dropped: "cancel" ("OK" for an alert) |
| `ShowEmbedderControl` | the same (26) | the tab shows that page | dropped, and **not answered**: nothing comes back for a control that was not shown. By reading this does no harm, because the next one that the page opens has a new number |
| `RequestPermission` | the document that asks is the process's (11) | the tab shows that page | dropped: "not now"; it takes no place among the open questions |
| `GetClipboardText` for a page | the same, and an act of the person (5, 11) | the tab shows that page | dropped with an error; the act is not used up; the window is told nothing, nor of a refused read (#1061) |
| `ChangePageTitle`, `SetFavicon` | the page at the top is the process's **now** (26) | as before; see "Back" below | dropped (#695), and later too |
| `AccessibilityTreeUpdate` | the active page, its tree and its epoch (26) | as before | refused |
| `SelectFiles` (the file picker) | the page is the process's, in that tab (25) | the tab shows that page | dropped: no file chosen |
| `SendDisplayList` | the page is the process's, in that tab (18) | the tab shows that page. Asked when the message comes, of any page of the process, and again when the data is there, of the page that it names | dropped |
| `UpdateEpoch`, `DelayNewFrameForCanvas`, `ScrollNodeToOffset` | the same (18) | the tab shows that page | dropped |
| `ScrollNodeByKey`, `SmoothScrollNode`, `StopScrollGlide` | the same (18) | the tab shows that page | dropped |
| `ScrollViewportByKey` | a page of the tab (18) | the **top** page is the process's. A frame is refused: Servo sends it for the top page only | dropped |
| `Viewport` (the zoom of the tab) | a page of the tab (18) | the **top** page is the process's. A frame is refused: Servo sends it for the top page only | dropped |
| `GenerateFrame` | a page of each window that it names (18) | a tab of the window shows a page of the process. One message is for all windows in which a script thread drew something, so each is asked about | the window is **taken out**, and the others get their frame; dropped if none is left |
| `LoadUrl` of a page at the top | the page is the process's (13) | the tab shows that page. The constellation drops such a load, but only after the window was asked, and the window shows an address that it cannot open. A frame's load goes into the frame, and is not asked about | dropped |
| `CreateAuxiliaryWebView` (`window.open`) | the opener is the process's (14) | the tab shows the opener | dropped: no window |
| `TraverseHistory` | a page of the tab (14) | the tab shows a page of the process | **passed on:** `history.back()` twice in a row sends the second before the page can hear that the first took it away |
| `MediaSessionEvent` | the page is the process's (14) | the tab shows that page | **passed on:** the media of a page are paused when it is left, and the window would show them playing |
| `ForwardKeyboardScroll`, `FocusRemoteBrowsingContext` | the page or frame that they name is in the group of the tab (17). The page that took the sender's place can be in it, and the constellation does not ask whether the sender is still shown (who may have the focus moved: `docs/design/third-party.md`) | the tab shows the page that **sends** it | dropped |
| `FocusAncestorBrowsingContextsForFocusingSteps` | the sender is fully active (by the constellation), and what it names is in the group (17) | as before | dropped by the constellation |
| `RequestSession` of WebXR, immersive | an act of the person in the last 5 seconds on a page of the window (38) | an act on a page that the window shows **now**. The click may have been on the link that led away from the page | refused: no device |
| `AcquireWakeLock` (#1376) | nothing | the tab shows that page | dropped: the screen is not kept on for it |
| `DiscardTopLevelBrowsingContext` (`window.close`) | it is the tab's page now (17, by the constellation) | as before | refused |
| A request's question for a password, a download | the page of the navigation is shown now (42) | as before | no tab |

**What is not asked, and why:**

- `HideEmbedderControl`, `StopGeolocationWatch`, `StopGamepadHapticEffect`: they take away what the page itself began.
- `RegisterCursor`, `ClearCursors`, the keys, pictures and fonts of painting (`GenerateImageKey`, `GenerateImageKeysForPipeline`, `UpdateImages`, `GenerateFontKeys`, `AddFont`, `AddFontInstance`, `RemoveFonts`): a page keeps them for Back, and they show nothing by themselves.
- `SendInitialTransaction` gives a page its empty first list, and `PipelineExited` says that it is gone. Without the first, a frame that was made late would have none when it is shown.
- `InputEventsHandled`: a page that is left gives back the events that it did not get to.
- `GetWindowRect`, `GetScreenMetrics`, `ShowConsoleApiMessage`: nothing appears in the tab.
- `RequestSession` of WebXR, inline: it shows nothing in a window (38). An immersive session that was granted while the page was shown is not ended when the page is left: it is a channel of its own (F42).
- `ReleaseWakeLock`: it takes away what the page itself began. A lock also ends without it: when the tab no longer shows the page, the constellation releases it (`tell_processes_what_the_tab_shows`), and it grants none to such a page, also for a request that the gate passed just before the page was left.
- `DiscardLeftPage` (#736, #795): it is only for a page that was left, sent by that page itself or by a frame in it, and the constellation looks at that itself (`left_page.rs`).
- `ShowNotification`, `RequestGeolocationPosition`, `StartGeolocationWatch`: they follow an "allow" that was given (29), and show nothing in the tab. **A page in the session history can still be told where the person is, if the tab allowed it.** The same for `SetClipboardText`, `ClearClipboard` and a paste, which need an act of the person in the last 5 seconds (5, 28).
- `PushHistoryState`, `ReplaceHistoryState`, `NavigatedToFragment`: they change the page's own entries. **The first and the last add one to the tab's list, also for a page that was left.** The address that the window shows is the shown page's.

**What is drawn and dropped is drawn again.** On Back a page marks all of itself as changed, so it sends a new list. One thing had to change in the page for that: it waits, before it draws again, until painting says that the pictures of its canvases are there, and nobody says so if `DelayNewFrameForCanvas` was dropped. It no longer waits for that after Back (`Document::set_activity`). Nor does it wait any more for the answer to a stop of a smooth scroll that it sent while it was left, without which it would take in no offset of that box again.

**A screenshot does not wait for what is dropped** (#1395). Painting takes one once it has, from each page, the epoch that the page said it was ready at. A frame that navigates after it said so has its `UpdateEpoch` dropped here, and painting waited for it for good. Now painting remembers which pipelines its frame tree has dropped or are closing, and if one of those is behind, it asks the pages of the web view again (`components/paint/screenshot.rs`).

A frame without an address has its document at once, and its process makes it as fully active. If a page makes such a frame while it is left (in `pagehide`), the constellation has already told the page that it is not active, and until #802 nobody told the frame. So Back was no change for it, and it did not draw again what had been dropped. Now the constellation tells it when it hears of the frame (`handle_script_new_iframe`).

By reading, one gap is left: a frame that becomes ready in the moment in which the person goes back can have its first list dropped, and is empty until something in it changes.

**Back and the title (check 26).** The constellation wakes a page that is shown again, and makes it the active one only after that. The page says its title as it wakes, so a fast page had its title dropped as late. Now a page at the top speaks for the title from the moment that the tab shows it again (`enter_tab`), and no longer from the moment that it is left (`leave_tab`).

**The constellation's calls have a test of the whole engine:** `test_records_are_told_what_a_tab_shows` in `components/servo/tests/multiprocess/shown_in_tab.rs`. A message sent in the wrong order is a race that an honest page nearly always wins, so the test does not look at pages. The records, and the constellation where it sends a page to its process or wakes it, write down each step while a test asks for it (`preck_broker::trail`), with what the record says of the page at that moment. The test loads a page with a frame of another site, goes on to a third site while the page makes two more frames as it is left (one without an address, one of another site), goes back, removes the frame, and ends the process of a page in another tab. It asserts that a page is shown, and speaks for the title if it is at the top, whenever it is woken; that a page has left the tab before the next one is woken or made active; that a frame made late is held as such; that the one without an address is told that it is not active, and is in the tab again before it is woken; that a removed frame and the page of a lost process leave the tab; and that nothing was refused.

**Mutants.** For each piece of the check there is a mutant that takes it out of the code, alone, and a test that has to fail for it: 77 with the broker's tests, 9 with the engine test. What the runs gave is in the pull request (985).

| Piece taken out | Test that has to fail |
| --- | --- |
| For each message of the table that check 44 asks about: it is not asked at all, and (for all but the three that are passed on) it is passed on for a page that was just left (50) | `check_44_a_page_in_the_session_history_…`, whose assertion names the message |
| Out of fullscreen, `TraverseHistory`, `MediaSessionEvent`: dropped for a page that was just left | the same |
| A display list is not asked about again when its data is there: a page just left; one in the history | `a_display_list_for_a_page_that_was_left_is_not_painted` |
| `GenerateFrame`: dropped whole when one of its windows shows a page that was just left; passed on for no window | `check_44_a_window_whose_page_was_left_does_not_cost_another_its_frame` |
| WebXR: an act on a page that was left counts | `check_38_an_act_on_a_page_that_was_left_does_not_ask_for_an_immersive_session` |
| What is dropped is not answered: the embedder's, the file picker, `window.open` | `check_44_what_comes_too_late_is_answered` |
| A late read uses up the act; a late question is counted | `check_44_what_comes_too_late_uses_up_nothing` |
| The embedder's rule asks the record a second time whether the page is shown; the title's rule asks in two steps | `check_44_a_page_that_is_left_while_it_asks_leaves_no_question_open` |
| The four answers for a page, a page that was closed, a frame at the top, another page of the tab, a number that nobody knows | `check_44_a_frame_…`, `…_a_page_that_was_closed_…`, `…_another_page_…`, `…_a_number_that_nobody_knows_…` |
| The title waits until the page is made active; the page that was left keeps it | `check_26_a_page_that_is_shown_again_…` |
| **The constellation:** tells the records of Back, or of a navigation, only after it has woken the page; does not tell of a closed page; tells nobody that a page left; says of a late frame that it is in the tab; does not tell a frame without an address that it is not active; never makes a page active | `test_records_are_told_what_a_tab_shows` |
| In the whole engine: the title waits until the page is made active; a page that was just left is refused | the same |
| The lock of a page that was left stays until the page releases it (#1376) | `a_busy_page_that_is_left_does_not_keep_the_system_awake` in `components/servo/tests/wake_lock.rs` |
