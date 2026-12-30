<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Sites embedded in other sites (#2390)

A site that is embedded in others could follow a person from one to the next with the same cookies everywhere. The first step is to refuse: **on by default**, until keeping apart is built (`cookies.third_party` in [the first-run screen](first-run.md)). Cookies are refused now, and the window has a setting and exceptions. Storage is not built yet.

## The rule

A site is a scheme and a registered domain. Each page has what is **above** it: nothing (the page of a tab), one site, or several (`net_traits::third_party::Above`). The first process writes it, from its own tree, before it sends the page to its process, and it does not change: a page keeps its answer after the tab has moved on. An `about:` page counts by the origin it was given, and a page that is sandboxed without `allow-same-origin` counts as no site (a `sandbox` in a `Content-Security-Policy` header is not counted for the pages below it). A window that a page opens is the page of a tab. A shared worker asks in the name of the page that started it, so what is above a page that connected to one is kept until the worker's manager ends.

Cookies go with a request, and are taken from its answer, if what is above the page, together with the origin that asks, is one site and that of the address. A navigation is judged by what is above the page it loads. Each address of a redirect is asked for itself. So a frame of another site gets none, nor does anything below it, also a frame of the top site again; nor does a picture or a `fetch` that a page takes from another site. A page of an opaque origin (`data:`, a sandboxed one) is no site.

Such a request carries no HTTP authentication either: none from the address or the cache of passwords, and a `401` to it is not answered.

`document.cookie` of such a document is empty and keeps nothing. Its `cookieStore` is empty, resolves a write without keeping it and sends no changes.

## With content processes

The network is in the first process and reads what that process wrote. A content process is held to it too ([its check](process-broker/2390-embedded-cookies.md)).

## Private windows

A private session always refuses, whatever the two preferences say (`net_traits::third_party::refuses`). The network knows its state for private pages, `document.cookie` and `cookieStore` know their script thread, and the first process knows the records of private processes.

## Exceptions

- `network_cookies_third_party_blocked` (on): off, and nothing is refused.
- `network_cookies_third_party_allowed_sites`: host names, separated by commas, each the registered domain of a site in the address field. In its pages embedded sites have their cookies. The window adds a site from the panel of its site button and lists them in Settings.

## In the window

- The setting `cookies.third_party`: `blocked` (the usual value in both protection modes) or `allowed`. Only `allowed` allows.
- The list `cookies.third_party_sites` in the settings file: site names (registered domains).
- Both are given to the engine before the first page and again at each change. A private window always refuses, whatever the setting and the list say: it offers no button, and its panel says so.
- The panel does not ask the engine what it refused. It says "refused" when a request of the page, other than the page's own, went to another scheme or registered domain and the blocker did not stop it.

## Not kept apart

The HTTP cache, the cache of preflights, HSTS, TLS sessions and connections, and every kind of site storage (`localStorage`, `sessionStorage`, IndexedDB, the Cache API, BroadcastChannel, shared and service workers).
