<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 13: the pages that a process gave away (#1281)

Part of [the broker's design](../process-broker.md).

A content process makes the number of each page in a frame of its own pages. When the constellation puts such a page into another process, the number is no longer the first one's to speak for (`ProcessRecord::give_away_pipeline`).

**The record lists the newest 4,096 of these numbers, and keeps a floor for the rest.** When a number is taken out of the list to make room, the floor becomes the highest number taken out so far (`given_away_up_to`). Every number of the process's own that is not above the floor counts as given away. So the memory for each process stays bounded, and nothing is forgotten.

One function answers whether a number is the process's own (`made_number`). The checks of messages, of painting and of the pages that a display list embeds all use it.

**An honest page is not refused because of the floor:**

* A page that the constellation put into this process is looked for among the pages that the process holds, before its number is compared with anything. It may live as long as it likes beside any number of others.
* A new number is above the floor. A process counts its numbers up and tells of each as soon as it has made it ([#1072](1072-numbers-of-new-frames.md)), so a new number is higher than every one that was given away before.

**A page that has closed** may still be named by its process for 10 seconds (`RELEASED_GRACE`). After that, a number that is not above the floor is refused, and so is one that the constellation made. The process had that page, so the refusal does not count towards ending the process ([check 50](844-ending-a-process.md)). A refusal for a page that was given away counts.

A number of the process's own that is above the floor (a frame of the same site) stays the process's after the frame has closed. It is refused only when the process has no page left in the window, and that refusal does not count either: `ProcessRecord::has_gone` asks whether the page is held or was just let go, not who made its number (#1425). The window that is named must be the one that the page was in (`has_gone_from`, #1489).

| Piece taken out or changed | Caught by |
| --- | --- |
| The floor is not looked at | `check_13_more_pages_than_the_record_lists_stay_given_away` (`record.rs`), `check_13_a_page_that_lives_long_beside_thousands_of_given_away_ones_is_not_refused` (`tests/pages.rs`) |
| The floor is not raised | the same two |
| The floor itself does not count as given away | the same two |
| The floor is the last number taken out, not the highest | the first |
| The floor is raised to the newest number, not to the one taken out | the first |
| The list is not looked at | the first two |
| A refusal for a closed page counts, at the constellation's gate | `check_50_a_page_that_has_closed_does_not_end_its_process` (`tests/pages.rs`) |
| The same at painting's gate, for a page named by its pipeline or by WebRender's numbers | `check_50_a_page_that_has_closed_and_still_paints_does_not_end_its_process` (`tests/pages.rs`) |
| The same at the window's gate (#1366): a control, a watch, a document that asks, a link clicked with the middle button, and the window of each of these when the closed page was its last | `check_50_a_page_that_has_closed_and_still_asks_the_window_does_not_end_its_process` (`tests/embedder.rs`) |
| The same for a file picker (#1366) | `check_50_a_page_that_has_closed_and_still_asks_for_files_does_not_end_its_process` (`tests/identifiers.rs`) |
| A refusal for a page that was given away does not count | the same four `check_50_…`, each for its gate |
| A closed page whose number the process made is not taken for one that has gone (#1425) | `check_50_a_closed_frame_with_a_number_of_the_process_does_not_end_it` (`tests/pages.rs`), and the tests of the window's and the files' gate above |
| A number that was never a page is taken for a page that has gone | the same three |
| A page that is there, or was just let go, is taken for one that has gone | `check_50_a_page_that_is_there_or_was_just_let_go_has_not_gone` (`tests/pages.rs`) |
