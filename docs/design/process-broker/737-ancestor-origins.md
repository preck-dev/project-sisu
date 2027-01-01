<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 17: the origin of the pages above, and no other (#737)

Part of [The first process checks what a content process asks for](../process-broker.md), which has the rule itself in its table of checks.

`GetDocumentOriginDetails` was answered for every page of the browsing context group, so a process that was taken over could learn which sites the frames beside its own show, and the windows that were opened from the same page. A frame needs the pages above it, for `location.ancestorOrigins` and `frame-ancestors`, and nothing else asks. The constellation answers both messages from its own records since #1260 ([no script thread waits for another one](1260-waits-between-script-threads.md)). `GetDocumentOrigin` tells the same and has the same rule; no code of the engine sends it.

The rule looks at every page of the sender's process and not only at the page that asks, because the engine sends some questions for a number that the constellation does not know (a frame that it has not heard of yet, the stand-in for a window of another process). A process gains nothing by it: it may speak for each of its pages.

| Piece taken out or changed | Caught by |
| --- | --- |
| 17: the origin of any page of the group is told, as before, for each of the two messages | `check_17_the_origin_of_a_page_is_told_…` |
| 17: `check_named` does not look at what `pipeline_in_process_or_above` says | `check_17_the_origin_of_a_page_is_told_…` |
| 17: a refused question for an origin is not answered, for each of the two messages | `check_17_the_origin_of_a_page_is_told_…` |
| 17: a question of a page that is being closed is recorded as a refusal (`rule_named`) | `check_17_a_page_that_is_being_closed_…` |
| 17: such a question is passed on when the page that it names is still above another page of the process | `check_17_a_page_that_is_being_closed_…` |
| 17: an iframe that the constellation has not heard of is told nothing while the page that it is judged as is being closed, also what it may be told | `check_17_a_page_that_is_being_closed_…` |
| 17: one page that is being closed is enough, where the message is judged as several | `check_17_a_page_that_is_being_closed_…` |
| 17: a process that holds no page is not refused | `check_17_a_page_that_is_being_closed_…` |
| 17: any question of a page that is being closed is answered without a refusal, not only one about a page above it | `check_17_a_page_that_is_being_closed_…` |
| 17: a message of an iframe that the constellation has not heard of is passed on as one of the page that it is judged as | `check_17_a_page_that_is_being_closed_…` |
| In `ancestors.rs`: only the page that holds the frame counts, and none above it | `check_17_a_process_asks_the_origin_…` |
| In `ancestors.rs`: only the first page of the process counts | `check_17_each_page_of_the_process_counts` |
| In `ancestors.rs`: a page is looked at again when pages lead round in a circle | `check_17_pages_that_lead_round_in_a_circle_end` (it does not end) |

**No unit test covers the constellation's own part** (`Constellation::pipeline_in_process_or_above`: which pages are of the process, and which page holds a frame; `Constellation::is_being_closed`: that the browsing context of the page is gone), as for the rest of check 17. The smoke test shows that it refuses no honest question, with frames of three sites inside each other and after Back.

**What else check 17 tells a process about its group.** Read once for #737, from the engine's code. The last column is what only a process that was taken over would ask.

| Message | What the engine asks it for | What it tells or does beyond that |
| --- | --- | --- |
| `GetTopForBrowsingContext` | the opener | For any browsing context of the group, which tab it is in |
| `GetChildBrowsingContextCount`, `GetChildBrowsingContextId` | `length` of a window of another process, and its frames by number | Nothing: the web platform gives both to a page that can reach the window |
| `FocusRemoteBrowsingContext` | the page that holds a frame, a frame of the page, and `focus()` of a window of another process | The constellation decides by its own rule who may have the focus moved (`docs/design/third-party.md`); a page that may can name any page of the group, not only of those two. It is told nothing |
| `FocusAncestorBrowsingContextsForFocusingSteps` | a frame of the page that has the focus | It can name a browsing context that is no frame of its page. It is told nothing |
| `PostMessage` | a window that the page can reach | Nothing |
| `GetDocumentOriginDetails` | the origins of the pages above | For a page above, its origin also where the frame has `referrerpolicy="no-referrer"`: the frame's own process hides it from `ancestorOrigins`, and needs it for `frame-ancestors` |

The numbers of pages and browsing contexts are counted up, so a process can guess them. Five more messages stood in this table (`GetBrowsingContextInfo`, `IsCurrentlyFullyActive`, `ForwardKeyboardScroll`, `ScriptLoadedURLInIFrame`, `RemoveIFrame`): [they say no more than the engine needs since #995](995-frame-messages.md).
