<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The routes of the first process's router (#835)

Part of [the checks of the first process](../process-broker.md); the numbers F21 and F48 are rows of its section 6.

The first process reads many channels on one thread, `router-proxy`, and `ipc-channel`'s router catches no panic: a callback that panics ends the thread, and every route with it. A content process writes some of these channels itself. Two callbacks panicked on bytes that do not deserialize (`message.expect`, `message.unwrap`). Both now end their own channel only: the WebSocket is closed as failed, the request fails with a network error. The message is counted against the process as `(unreadable)` on `resource`, like one that a gate cannot read. Neither channel passes a gate, so `resource::rule` writes into every request whom the network tells (`RequestBuilder::unreadable_report`, a number that stands for the process's record). It writes over what the process put there.

**The body of a form is its writer's.** In a `POST` navigation one process writes the body, and the process that runs the new page makes the request; for a form of another site that is another process, and for a form that targets an iframe the body also goes through the process of the parent page. The first process follows it: the constellation's gate writes the writer into the body of every load (`RequestBody::unreadable_report`, over what was there); what the constellation sends to a parent page is noted on that process's record (`carry_body`, from `EventLoop::navigate_iframe`), and that body is kept, so that the load that comes back has it again; and the record of the process that gets the page keeps the body with the page's name (`name_navigation`). For such a navigation `resource::rule` writes the kept body and its report over the sender's (#1450). If none is kept, because the page was released before the request was read, the stream in the request is closed and the request fails. A form that is sent again (#926) has its bytes and no body in the load, and the page's process makes the body itself: `name_navigation` notes that, the stream stays open and the report is the asking process's. A kept body holds the writer's stream open, so it is let go with the page that it is kept for, and with the process. A record keeps at most 64 bodies for iframes; over that the constellation does not send the load (#1450). A `javascript:` load is sent to the parent with no body, as its URL is run and not fetched (`frame_request.rs`, which has the test).

A request body that is collected before it is sent is not sent at all when a chunk of it cannot be read, or when its channel closes before it says that it is done. This also ends a wait that had no end: the network looped for ever on a body whose channel the process closed without saying that it was done. A body that is streamed (no known length) has already begun; it ends in an error, so the server can tell that it did not get all of it, and the page gets the network error.

**Every callback on a router of the first process**, and who can write into its channel:

| Callback | Who writes | On a message that cannot be read |
| --- | --- | --- |
| A WebSocket's actions (`websocket_loader.rs`, `CallbackSetter::set_callback`) | **the content process** | the WebSocket fails; counted |
| A request body's chunks (`http_loader.rs`) | **the content process** | the request fails; counted |
| The handle of a cache (`cache_storage.rs`) | **the content process** | dropped, not counted |
| The handle for the body of an opaque response (`shared/net/response.rs`) | **the content process** | dropped, not counted |
| Painting's channel of a content process (`CrossProcessPaintApi::new_checked`, and `paint::rule` in it) | **the content process** | dropped; counted as `(unreadable)` on `paint`, and logged as a refusal is (#1372), but see **Whose doing** below. `paint::rule` has no `unwrap`, `expect`, index or assertion of its own, but one thing that it calls on the same thread panics when the first process has no descriptors left: `gpu::interpose` (for `GenerateImageKey`). It does not depend on what the message holds. #532 settles it (pull request 713) |
| The embedder's callback with one process (`ScriptToEmbedderChan::new`, `shared/embedder/lib.rs`) | the script threads of the one process. A content process of its own gets `new_checked` instead, which reads on a thread of its own | logged and dropped |
| A storage connection, towards the backend (`storage/connection.rs`) | the first process: the gate of the connection (check 69), which reads what the content process writes and counts what does not read | logged and dropped |
| The developer tools' channels (`process_to_devtools_callback`, one for each content process and each shared worker manager; `script_to_devtools_callback` for the script threads of the first process) | **the content process** | logged and dropped, not counted |
| A shared worker manager's lifeline when the manager is a thread (`constellation/sharedworker.rs`, `SharedWorkerLifeline::Thread`) | the first process. A worker's process has a lifeline that is read on a thread of its own instead (issue #771) | the message is not looked at |
| `route_preserving_errors` (`generic_channel/mod.rs`: the constellation's receivers, the storage threads and others) | some of them a content process | the error is passed on as a value; the constellation logs it (`handle_request`), painting too (`servo.rs`) |
| Painting's own channel (`servo.rs`) | the first process | passed on as a value, painting logs it |
| The routes of a process's own router (`answers.rs`) | the first process (the network, the gates' answers) | dropped |
| `watching` (`resource.rs`), the answer of the window to a permission question (`embedder.rs`), the callbacks of WebXR (`webxr.rs`, registry) and geolocation (`geolocation_delegate.rs`), downloads (`network_manager.rs`) | the first process | not passed on, or answered "not now" |
| The memory reporters (`profile/mem.rs`, both) | the first process (`unwrap`) | cannot happen from a content process: the sending end does not leave the first process |
| The fetch thread's answers (`shared/net/lib.rs`) | the network (`unwrap`) | the same |
| A request body made from a string (`create_request_body_with_content`) | the network (`unwrap`); used by content processes only | the same |

**The router also survives a panic in a callback** ([#917](917-router-panic.md)), as a second line of defence. It does not replace the handling here: a dropped route neither fails the WebSocket nor counts the message.

**Whose doing (#1372).** A message can also be impossible to take because of the first process: it is at its limit on open descriptors, or has no memory to map a region, to hold a large message or to watch its channel. The `ipc-channel` fork says so (`SerDeError::is_receivers_fault`, topic `unreadable-cause`, whose row in the fork's `PRECK.md` has the limits). Such a message is refused, kept and logged, and does **not** count towards ending the process. `ProcessRecord::refuse` decides it, so it holds for every gate, painting's way and the network's reports alike. Everything else counts.

**Mutants** (Linux, each taken out alone; the first five tests of `components/net/tests/unreadable_messages.rs`). All nine are caught:

| Taken out or changed | Tests that fail |
| --- | --- |
| The fix in both callbacks (`expect` and `unwrap` as before) | the four that send a message that cannot be read |
| `resource::rule` writes no report into the request | all five |
| `resource::rule` keeps a report that the process put there | the one about what a process writes |
| The WebSocket's message is not counted | both WebSocket tests |
| The body's chunk is not counted | both body tests |
| The WebSocket sends no failure event | the open WebSocket |
| The body's failure does not end the fetch | the streamed body |
| A collected body that is not whole is closed as if it were | the collected body |
| A collected body that is not whole is waited for | the collected body |

**Mutants of the body of a form** (Linux, each taken out alone). The three tests are `an_unreadable_chunk_of_a_forms_body_is_counted_against_its_writer` (net, below "net") and, in `preck/broker/tests/pages.rs`, `a_process_cannot_say_whom_is_told_of_its_body` ("says") and `a_body_that_is_carried_to_an_iframes_parent_keeps_its_writer` ("carried"). All eight are caught. That the constellation's send to the parent notes the writer (`EventLoop::navigate_iframe`) has a test of its own since #917, `the_body_of_a_load_that_is_sent_to_an_iframes_parent_keeps_its_writer` in `components/constellation/event_loop.rs`. That a kept body is let go, and the bound, are tested by `a_kept_body_is_let_go_with_its_page_and_its_process` and `only_so_many_bodies_are_kept_for_iframes` in `pages.rs`.

| Taken out or changed | Tests that fail |
| --- | --- |
| The gate writes no writer into a `LoadUrl` | net, says |
| The gate writes no writer into an iframe's load | carried |
| The gate writes no writer into a new iframe's load | says |
| The gate writes no writer into an auxiliary page's load | says |
| The body is not kept for the page's name | net |
| The kept body of a carried load is not used | carried |
| A carried body is not used up | carried |
| `resource::rule` ignores the kept body | net, `router_groups.rs` |
| The stream is left open when no body is kept | `router_groups.rs` |
