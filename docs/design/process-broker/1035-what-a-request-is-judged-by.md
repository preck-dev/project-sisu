<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Checks 45 to 47 and 52: what a request is judged by (#1035)

The table of checks and row F49 are in [the design](../process-broker.md).

**What it was.** Check 43 left four things of a request to the content process's word (F49 (a) to (d)): the headers and the crash report of a load, the address of the page by which the content blocker judges a request, whether the person's act led to a navigation, and whether a preflight is made.

**Refused, or written over.** A load or a navigation with what the engine does not write is refused (check 52), as in check 43. The engine writes the type of a form, and `text/html; charset=utf-8` on the load of what a `javascript:` address gave; the second passes only on a load that carries that text. Such a load is not fetched: the text is the page, at the load's address and in the process of that address's site. So a load with the text, with or without the header, is refused unless the address is of a site that the process holds (the engine writes the address of the document that the text replaces). A `file:` address has no site, and the process of such a page holds a `file:` page from then on (check 4): the load is refused unless the sender holds one already. The page's address and the person's act are written over (checks 45 and 46) and nothing is refused for them: an honest page does not always know the first (a frame whose page is in another process does not), and may be a moment late with the second.

**The page of a request.** It is the page of the tab that the request's page is in. A request with no page, or with one that the first process does not know, is judged by itself ([#2001](https://github.com/preck-dev/project-sisu/issues/2001)): it is given no other page's address, but `https://unknown-page.invalid/`, for which no site's switch is off, and which the third-party test takes for another site when the request has no referrer. An empty place would not do, because the window would fill it with the tab's address. The first process counts these requests and logs the 1st, 2nd, 4th, 8th and so on. Who meets this: an iframe that the page has only just made, if it asks before the constellation has heard of it; a shared worker, once the page that made it has been gone for longer than `RELEASED_GRACE`; and a service worker. Blocking is then on for them also where the person switched it off. A frame whose page is in another process had no page address before and now has one. A request keeps the address that was written into it: one that is still on its way when its tab is closed and the history is cleared is judged by that page, also a frame's, which one process then judges as of no known page (`preck/shell/tests/blocker_no_tab.rs`).

**Preflights (check 47).** Looked at first, by reading, what the engine sends for a page without `unsafe_request` or `use_cors_preflight`: `fetch`, `XMLHttpRequest`, `sendBeacon` and `report-to` set the flag. An `EventSource` that connects again (`Last-Event-ID`) and a `report-uri` report (`application/csp-report`, mode `no-cors`) do not, and are let through by name. A media element's `Range` is safelisted. The rest sends no header of its own. Safelisted headers that hold more than 1,024 bytes together need a preflight too, as in the standard (#1443).

**What this does not close.**

- A taken-over process can send `Last-Event-ID`, or the `report-uri` type with a body of its choice, as far as a page can have the browser send them.
- A WebSocket's handshake is not looked at by check 47, and needs no rule of it: the network writes all of its headers itself (`create_handshake_request`) and never uses the method of the process.
- `document.open()` changes a document's address and does not tell the constellation. A popup made with `window.open("")` and `document.write` has its opener's address for the engine, but its requests are now judged by `about:blank`: the person's switch for the opener's site does not cover them.
- The `referrer` of a request was still the process's; [check 67](1601-referrers-and-blobs.md) holds it now. The blocker's third-party test goes by it when it is there. The person's switch for a site goes by the page's address, or the tab's; when the first process knows neither (a request with no page and no tab, or with no client), the switch is off for no site, and never goes by the `referrer` (`preck_blocker::request::tab_page_for`).
- A request judged by itself is not matched by rules that are limited to particular pages (`$domain=`, or first-party only), so such a rule written for the process's own site does not apply to it. A process that has been taken over can bring this about by naming no page and sending no referrer; a page's own frame, only if it asks before the constellation has heard of it and sends no referrer. Rules for every page, also those for other sites' addresses (`$third-party`), still apply.
- A request that names no client has no place for the page. One that is not a navigation is passed on for no tab, so the window judges it by itself and not by the page of the tab that it names. Of the engine's requests only that of a service worker's script has none, and it names no tab. A navigation keeps the tab of its own page (check 42); with no client, the window goes by that tab's address.
- A process that has been taken over names the page and the tab of a request itself. It may name another of its own pages, in another tab, and have the request judged by that tab's page.
- An address that a page gives its history entry or its fragment reaches the constellation a moment after the page has it. It is of the same origin.
- `Accept` and `Accept-Language` of a navigation are whatever the process writes, unless the window gave them.
- The person's act is not used up: a taken-over process may claim it for any number of loads in the five seconds after the person did something to one of its pages.

| Piece changed | Caught by |
| --- | --- |
| 51 mutants of checks 45 to 47 and 52 in the first process: each rule or condition of them taken out or loosened | the tests named `check_43_`, `check_45_` to `check_47_` and `check_52_` in `preck/broker`; all 51 are caught |
| The constellation does not say the page of a pipeline | no test of the broker runs this wiring of the engine; a request of such a pipeline is judged by itself (#2001) |
