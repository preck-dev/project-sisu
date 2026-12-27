<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 50: a content process that ignores its end, or keeps breaking the rules, is ended (#844)

The other half of [#771](https://github.com/preck-dev/project-sisu/issues/771), which ends a process whose lifeline closes or is misused. All of it happens on the threads of the lifeline (`preck/broker/src/lifeline.rs`): the constellation waits for nothing and hears of the process only when it is collected.

## Ignoring its end

**Told to end** is either of:

* the constellation has asked the process to close **every page it holds** (`ExitPipeline`), or
* it has let go of the event loop (`ExitScriptThread`, the record is closed).

The first is needed: a process that never answers `ExitPipeline` keeps its event loop, and would never be sent `ExitScriptThread`. A new page in the process takes the first back.

So **a page that is being closed makes no new page**, or a process could keep itself: an iframe (new or navigated) whose parent is closing, a window whose opener is closing, and a navigation by a closing page are dropped, and so is a traversal of the history by a process whose pages are all closing (that message names no page). The window is answered with none. This is no refusal, because an honest page may try while it unloads. The gate drops these, and the constellation drops the first three kinds once more, for a message that passed the gate just before the page was asked to close.

**A process that still runs 30 seconds after it was told to end is ended** (`LifelineTimes::end_grace`). It is looked at about every 5 seconds, so it is gone after 30 to 35 seconds. When the record is closed the 30 seconds begin again: an honest process has them for `unload` (between the two steps) and again for leaving.

Why 30 seconds: the `unload` of an honest page runs in this time, and a slow machine that is swapping must not lose a page's last storage writes. A process that does not end costs memory and a core, not data of another page, so there is no reason to be quick.

For a tab that is closed the engine has a shorter limit of its own: after 3 seconds it ends the scripts that still run, `unload` included ([#855](https://github.com/preck-dev/project-sisu/issues/855)). That happens inside the content process, so a process that was taken over need not do it, and this check does not rely on it.

A process that holds another page that was not asked to close is **not** ended, however long one page takes: it is still needed.

A tab does not show the crash page for a process that held only pages that were being closed (the tab may show another page, of another process, by then). Those pages are only forgotten.

## Refusals

**A process with 1,000 refusals within 60 seconds is ended** (`MOST_REFUSALS_IN_WINDOW`, `REFUSAL_WINDOW`). The refusals that count are those that an honest engine does not send, whatever its pages do. (A refusal about the lifeline ends the process at once, as before.)

This includes what [check 44](802-what-a-tab-shows.md) (#802) refuses: a page that was left more than 10 seconds ago and still draws, scrolls or asks. No honest page is known to repeat one of these quickly; the numbers under "Measured" were taken before that rule.

**Not counted: what a page's script can make an honest engine send**, as often as the script likes. A process is shared by the pages of a site, so a page that could bring it to 1,000 could crash the others. Each of these is refused as before, and only not held against the process (`Refused::counts`):

* an address that the page may not have: a `file:` address from a process with no `file:` page, a `chrome:` address, a `blob:` of another site;
* what needs the person, without them: the clipboard, the position, a notification, an immersive session;
* every limit of the first process: canvases and their pixels, WebGL contexts and their area, answers that are still on their way, bottles, open questions, media starts, memory reporters (also the `UnregisterReporter` of one that was refused), hang alerts, font keys, instances and variations, WebXR's requests, sessions, features, devices and callbacks, requests for a pipeline namespace, the senders that the first process answers into, the messages that wait for painting, a display list that does not arrive in time or [nests too deeply](1014-whole-display-lists.md), and what the system would not give (a thread, a channel);
* `Cancel` and `SetResponseBackpressure` of a request that the record does not have: the engine cancels a request that a script aborts, also one that was refused (a `file:` address) or forgotten;
* what the engine sends about a font after a limit: `RemoveFonts` for keys that it has not added, and `AddFont` or `AddFontInstance` with the key of none;
* what the first process has forgotten to make room: a file token, the address of a navigation or of a redirect. Only after the record has forgotten one is such a refusal not counted;
* an answer for a load that a frame asked for ([#843](843-a-frame-navigates-itself.md)), when the record has no such question. It keeps the questions of 1,024 iframes, and a page may have more that all ask.

**Not counted either:** what a process sends to the constellation, to painting or to the window (and a request for a file picker) if it names a page that the process had and that the constellation has closed, with the window that the page was in (#1489). An honest process names no other window with it, so another one counts, also one that the process holds a page of. Such a message is refused after `RELEASED_GRACE` (10 seconds), or sooner if more than 1,024 other pages of the process were closed since. What a process sends to painting is not ordered with what it sends to the constellation, so an honest one may be that late. A page that the constellation put into another process is not one that this process had, and a refusal for it counts ([#1281](1281-pages-given-away.md)).

**Nor** what a worker's manager sends to the constellation for a page that connected to it and has gone, with the window that the page was in. A shared worker speaks for the page that made it for as long as it runs. When that page is closed and another still uses the worker, every message that the worker sends to the constellation is refused after `RELEASED_GRACE` (10 seconds), as often as it sends: an honest manager gets to 1,000 in under a minute with 17 messages a second. The message is still refused, only not held against the process. A record remembers the last 16,384 pages that have gone. (That such a worker can no longer answer the other pages is a fault of its own, which this check neither makes nor mends.)

Why not fewer than 1,000: an honest process can be refused without its page asking for it, as when a late message is counted. These are a few, or some tens. A process that has been taken over and asks in a loop for what counts reaches 1,000 in seconds. One that stays below the rate, or asks only for what does not count, is not ended: every one of its requests is still refused, and the log stops after 100 lines, so it costs little.

**Not counted either: what a service worker says for a page that has closed** (#1305). A service worker keeps the channels of the page that registered it, not ones of its manager, so what it says after that page has closed is refused on the page's process, as before. While `dom_serviceworker_enabled` is on, the record remembers each page whose registration was passed to the constellation, with its window. Once that page has gone, these refusals are not held against the process: to the constellation, that the page is not shown (check 44, not what the message holds); the console and notifications of that window; a request for a permission in that window for a site that the process holds; the question about `keepalive` bytes of the network; and, for the painter of that window, WebGL, the font service and painting. That the page is not one of the process's own (check 13), and some of these, are already not counted by the rule above, whatever registered. Found by reading and shown with the broker's rules; no run has a service worker (`dom_serviceworker_enabled` is off).

The number of refusals is looked at by the same thread, so the process is gone within about 5 seconds of the thousandth.

**From the thousandth on the process is not listened to** ([#1334](https://github.com/preck-dev/project-sisu/issues/1334)). It may run for some seconds more, and what it has sent is still queued after it is killed. Every gate reads that and drops it: nothing is passed on, asked of the window or answered, and no further refusal is counted or logged. A channel for an answer closes with its message. This is done by the loop of the gates (`gate.rs`), painting, the namespace gate (also for the requests that it holds for the rate), the embedder's channel, the routes that apply no rules (the developer tools', and a service worker manager's to painting), and `constellation::rule_named` for a message that passed the gate just before. A process that is only told to end is not touched: its last messages arrive.

**What gives something back may still pass.** If the decision falls while the rule of a message runs, and the rule has already taken something off the record, the message still goes on; otherwise the first process would keep that thing after the process has ended. These are the destruction of a canvas (with the batch it is in) and of a WebGL context, the unregistration of a memory reporter, the revocation of a file token, the removal of a cookie listener, of history states and of a page's WebXR `devicechange` callbacks, the report of a lost media process, and the deletion of fonts and images in painting (only the deletions of a message go on).

What this does not reach: what a gate had passed on before the decision, and what the network reads from the process past the gates (the chunks of a request body, the actions of a WebSocket), which ends when the process does.

The tab of a process that was ended shows the page for a crashed tab and can be loaded again, as after any lost process (#88). A shared worker's and a service worker's manager are watched the same way and are ended for refusals too. Their records are not closed while they run, so they are not told to end; they end by themselves.

## Measured (24 December 2026)

* **How long an honest process takes to end.** In the web platform tests `workers`, `webstorage`, `html/browsers/history` and `html/browsers/browsing-the-web/unloading-documents`, run with `--multiprocess` on Linux, 1,314 processes ended after they were told to: median 0.038 s, 99th percentile 0.080 s, longest 0.100 s. None was ended by the first process. These pages do little in `unload`; the engine test below has 2 seconds of it. The results of the tests were not compared with a run without this check.
* **Refusals in the same web platform tests:** 12, at most 3 of one process.
    * 2 `resource::Fetch`: a content process asked for `file:///static-import-worker.js` and holds no `file:` page. The refusal is right.
    * 8 `RemoveMessagePortRouter` and 2 `RemoveBroadcastChannelRouter`, all of a shared worker's manager: it spoke for a page that the first process had not put in it. These are of an honest manager: the constellation takes a closed page out of the manager's record, and the worker goes on to speak in that page's name. A worker that ends removes its routers like this; a worker that other pages still use sends much more (see "Not counted" above). When these tests ran, such refusals still counted.
* **Smoke tests** (Linux and Windows): the only refusals are of the `fetch` of a `file:` address that the smoke test makes on purpose.
* **Heavy sites.** The recorded scripts of 190 sites (8,406 scripts) were loaded into local pages with `--multiprocess` in a release build on Linux, 20 seconds each, with nothing else reachable. 172 pages reached `load`. No process was ended. On 9 pages one content process was refused twice: a refresh and a revocation of a `blob:` URL's file token that the first process has no record of giving it. All 9 pages start a shared worker. The lines match the fault of #788: the gate that read the request for a shared worker dropped its own copy of the claim on the `blob:` URL, which revoked the token that the worker's manager then used through the page's gates. The build of this run did not have the fix (pull request 974). The sites were not counted again with it.

## What is given back

The process is collected, so its memory and its descriptors or handles go. The first process's gate threads of the process end when their channels close, which they do when the process is gone.

## What shows it

| What | Test |
| --- | --- |
| A real process that keeps its lifeline and runs on is ended after the time, not before; a second process goes on | `a_process_that_ignores_its_end_is_ended` (`preck/broker/tests/lifeline.rs`, Linux and Windows) |
| One that is about to end is left to | `a_process_that_is_told_to_end_has_the_time_to_do_it` |
| One that asks for ever for what it may not is ended; 999 refusals do not end one | `a_process_that_keeps_asking_for_what_it_may_not_is_ended`, `a_process_that_is_refused_less_often_is_left_to_go_on` |
| Threads, descriptors and handles of the first process do not grow with ended processes | `what_an_ended_process_held_is_given_back` |
| What it sends or has sent after the thousandth refusal is dropped by each gate and not counted | `preck/broker/tests/rule_breaker.rs`; `a_display_list_that_breaks_the_rules_for_the_last_time_is_not_painted` (`tests/display_list.rs`) |
| The count and its window; which pages make a process told to end | the unit tests `check_50_…` of `preck/broker/src/record.rs` |
| A page that is being closed makes no new page; a manager is not ended for a page that has gone | `check_50_…` of `preck/broker/tests/pages.rs` and `workers.rs`. The constellation's second drop has no test: it needs a message that is between the gate and the constellation |
| What a page's script can ask for too often is refused and does not end the process, one test for each kind | `check_50_a_page_…` and the tests of the limits (`preck/broker/tests/`), with 2,000 refusals each |
| What the record has forgotten, and what a service worker says for a closed page, does not end the process | `check_50_a_forgotten_…`, `check_50_a_claim_with_a_forgotten_token_…` and `check_50_a_service_worker_…` (`preck/broker/tests/rules.rs` and `service_worker.rs`) |
| In the engine: a process that breaks the rules is ended, its tab crashes and loads again | `test_a_content_process_that_breaks_the_rules_…` (`process_end.rs`); `ServoTestUtils.speakForAnotherPage` breaks the rule |
| In the engine: a removed frame whose script never returns; a closed tab with 2 seconds of `unload`; a page that is refused all the time, whose process is left to run | `test_a_content_process_…`, `test_a_page_that_is_refused_…` (`components/servo/tests/multiprocess/process_end.rs`, Linux and Windows) |

## What is left

* A process with one page that ignores its closing and another that stays open is not ended. It is still needed by the open page.
* Some bounds that a page could perhaps fill still count: more than 1,048,576 image keys at once, and the late messages of more than 1,024 pages that have just been removed, where they name only the window and not the page (a title, a cursor), or ask the network for a navigation. Neither was tried.
* A shared worker's manager that ignores the constellation's `Exit` or `RemoveOwner` lives until the first process ends, unless it breaks a rule.
