<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 67: the referrer of a request, and the blobs of an origin (#1601)

Part of [The first process checks what a content process asks for](../process-broker.md). The numbers of rows F are those of section 6 there.

## The referrer (F49)

**What it was.** A content process wrote the `referrer` of each request. The network sends it to the server, which may trust it, and the content blocker takes it for the page that asks, so a process that was taken over could claim any page.

**What the first process lets through.** An `http`, `https`, `ws`, `wss` or `blob` address of a site that the process holds, a `file:` address if it holds a `file:` page, and `about:` and `data:` (the network sends nothing for them). And, because an honest page gives these too:

- **For a navigation**, an address of the origin of a load that the constellation sent this process: the page that made the load may run in another process.
- **For the import of a module** (a `GET` in mode `cors` for a script, a worker, JSON, a style sheet or a text), an address of the origin of a script that the network answered this process with: a script of another site imports with its own address as the referrer.

A load that a content process sends (`LoadUrl`, a load in an iframe, a new window, a middle-clicked link) is held to the same, without the second point, because its referrer goes with it to the process of the new page. The pictures, fonts and style sheets of a page are asked for with the document's address, so they need nothing more.

**Written over, not refused.** Any other referrer becomes "no referrer" and the message goes on. A refusal counts towards the end of the process, and there are honest pages that give another: a page with `<base href>` of another site, whose inline script imports, names that base.

**What this does not close.**

- A process may name an origin whose script it can load itself, for the import of a module only: a `GET` in mode `cors`, whose answer it reads only if the server allows its true origin.
- A process that was sent a load from another site's page may name that page's origin on a navigation of its own, and may pass it on in a load of its own.
- A paint worklet's imports are not covered, and lose a referrer of another site. Worklets are off by preference.
- Origins are compared, not addresses: a process may name another path of an origin that passes.
- A record keeps 256 origins of each of the two kinds. Beyond that the oldest is forgotten, and a request goes without a referrer.

| Piece changed | Caught by |
| --- | --- |
| A request's referrer is left as written | `check_67_a_request_keeps_a_referrer_of_its_own_and_no_other` |
| A navigation may not name a sent referrer; the constellation's loads are not noted | `check_67_a_navigation_keeps_the_referrer_that_the_constellation_sent` |
| A redirect is not held to the rule; the load of a page that is put in to follow a redirect is not noted | `check_67_a_redirect_keeps_the_referrer_that_the_constellation_sent_and_no_other` |
| Answered scripts are not noted; the import of a module is not narrowed | `check_67_a_module_that_a_script_of_another_site_imports_keeps_it_as_referrer` |
| The referrer of a load is left as written | `check_67_a_load_takes_its_referrer_along_only_if_the_sender_may_give_it` |
| The referrer of a middle-clicked link is left as written | `check_67_a_link_for_a_new_tab_takes_its_referrer_along_only_if_the_sender_may_give_it` |

The tests are in `preck/broker/tests/referrers.rs`.

## The blobs of an origin (F25): accepted

Check 23 holds the *origin* of a blob, not who made it: a process may name any blob of an origin whose site it holds. This stays, for these reasons.

- **The process has more of that origin than its blobs.** It reads the origin's cookies, web storage and IndexedDB, and makes requests as it. The site is the boundary between processes.
- **A blob is named by a random 128-bit number.** The process must have been told it, or have read it from what the origin's pages keep.
- **The first process cannot tell who was told.** Pages of one origin hand blobs to each other in messages that it does not read (ports, broadcast channels, workers; F9). To tell "the blobs that pages of this process use", it would have to read every such message, and a wrong answer breaks honest pages.

What this gives a process that was taken over: a blob, also of a file that a person chose, that a page of the same site in another process made, if it learns the number. A blob of a site that it does not hold stays refused.
