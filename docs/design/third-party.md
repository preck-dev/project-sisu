<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Sites embedded in other sites (#2390)

A site that is embedded in others could follow a person from one to the next with the same cookies everywhere. The first step is to refuse: **on by default**, until keeping apart is built (`cookies.third_party` in [the first-run screen](first-run.md)). Cookies and storage are refused now, and the window has a setting and exceptions.

## The rule

A site is a scheme and a registered domain. Each page has what is **above** it: nothing (the page of a tab), one site, or several (`net_traits::third_party::Above`). The first process writes it, from its own tree, before it sends the page to its process, and it does not change: a page keeps its answer after the tab has moved on. An `about:` page counts by the origin it was given, and a page that is sandboxed without `allow-same-origin` counts as no site, whether the frame around it or its own `Content-Security-Policy` header sandboxes it ([below](#a-page-that-its-header-sandboxes-2593)). A window that a page opens is the page of a tab. A shared worker asks in the name of the page that started it, so what is above a page that connected to one is kept until the worker's manager ends.

Cookies go with a request, and are taken from its answer, if what is above the page, together with the origin that asks, is one site and that of the address. A navigation is judged by what is above the page it loads. Each address of a redirect is asked for itself. So a frame of another site gets none, nor does anything below it, also a frame of the top site again; nor does a picture or a `fetch` that a page takes from another site. A page of an opaque origin (`data:`, a sandboxed one) is no site.

Such a request carries no HTTP authentication either: none from the address or the cache of passwords, and a `401` to it is not answered.

`document.cookie` of such a document is empty and keeps nothing. Its `cookieStore` is empty, resolves a write without keeping it and sends no changes.

## Storage and channels

A document or worker that is embedded by the same rule does not reach what its site has as a site of its own. What it may use instead ends with the page. A tab's own page is never embedded, also with an opaque origin: a page at a `data:` address starts workers as before. In a private window the rule holds for storage and channels whatever the two settings below say.

| | In an embedded document | Why |
| --- | --- | --- |
| `localStorage`, `sessionStorage` | In memory, its own alone, 5 MiB, gone with the document. A reload, a navigation or a second frame of the site begins empty, and no `storage` event is sent or heard | Pages use both without asking first, and many stop with an error where they throw |
| BroadcastChannel | Heard by the embedded documents (and their workers) of the same origin in the same page, and by no others | It holds nothing, so there is nothing to refuse |
| IndexedDB | `SecurityError` | The standard's way to say that there is no storage key; a database in memory is not built |
| Cache API | Every method rejects with `SecurityError` | The same |
| `navigator.storage` | Rejects with `TypeError` | The standard's answer where there is no storage shelf; an estimate would tell how much the site keeps |
| Shared workers | The constructor throws `SecurityError` | A worker is shared by all of a site's pages; one for each embedding page is not built |
| `blob:` URLs | Read by the embedded documents (and their workers) of the same origin below the same site in the address field, in any tab, and by no others. A new tab may show one: [below](#a-new-tab-at-a-frames-blob-url-2450) | The address could be passed to the site's server and read below another site. The first process goes by the page that asks |
| Service workers | `register` and `getRegistration` reject with `SecurityError` | An embedded document does not reach the worker that its site registered, nor registers one |

### A new tab at a frame's `blob:` URL (#2450)

**What the standards and other browsers do.** The File API lets a `blob:` URL be fetched only from the storage key that made it, and says: "Top-level blob URL navigations are not subject to this restriction." A document may also fetch its own address. HTML takes the tie to the opener away from such a navigation: `window.open` and a link are `noopener` if the site of the blob's origin is not the site at the top of the page that opens it. With the tie, the opener would hold a window of a document in another partition, and could talk to it: a way round the partition. Chrome (137 on) does the same and announced Safari and Firefox as partitioning the fetch too; Safari also takes the tie away. We have not tried them ourselves.

**What we do.** `window.open` and links give no tie, as in HTML, and the first process gives the page of an embedded tab (below) no opener and a browsing context group of its own, also where HTML would keep the tie. For a tab that a page sends to a `blob:` address, the first process asks the file manager which pages the address is open to. If only frames made it, it notes the new tab's page as one below the site in the address field where one of them is, so that the network lets it read the entry. Unlike other browsers, the page is then **embedded**: no cookies, no storage, no shared or service worker of its site. A frame wrote that page, and as a page of a tab it would have all that its site keeps. An address that is loaded from there, as `https:`, is an ordinary page again.

| Who sends the tab there | A `blob:` address that only frames made |
| --- | --- |
| A frame of the address's own site, below the site where it was made | Shown, embedded |
| The page of a tab of that site in the address field | Shown, embedded |
| A frame of another site, the site's frame below another site, a tab of any other site, the address's own site too | An empty tab |

A tab of the address's own site is not below the site where the frame made the address, so it gets an empty tab: keeping the two apart goes first. Chrome shows it, and the web platform test `cross-partition-self-fetch` asks for that; we expect it to time out.

An address that a page made in a tab of its own is shown as before, to whoever opens it. No click is asked for: there is no blocker for windows yet. "Open in new tab" and a middle click that the engine turns into a tab count as the page of the link.

**Still an empty tab**, for what only frames made:

- A tab that the window opens itself, as no page asks for it: a typed address, and a middle click on a link in our own window.
- A `blob:` address of a sandboxed frame without `allow-same-origin` (`blob:null/…`): its origin is opaque, and no entry is found by it, whoever asks.

An HSTS header is taken, and what a host asked for by one is followed, only where its site is not embedded, as the list of those hosts would name the person too. The setting and the exceptions have no say in it ([kept-apart.md](kept-apart.md#each-store-and-what-it-becomes)).

## With content processes

The network is in the first process and reads what that process wrote. A content process is held to it too ([its check](process-broker/2390-embedded-cookies.md)): the first process refuses it the storage of a site that it shows only embedded, keeps the channels of embedded documents apart and connects none of them to a worker.

A content process is not given the list of excepted sites. With each page it is told whether an exception holds for the site at the top above it, and a frame that it makes itself takes that over. So script's own view of a change (`document.cookie`, storage) follows with the next load; the first process follows at once.

## Private windows

A private session always refuses, whatever the two preferences say (`net_traits::third_party::refuses`). The network knows its state for private pages, `document.cookie` and `cookieStore` know their script thread, the first process knows the records of private processes, and storage, channels and workers go by the page, which is noted as private.

## Exceptions

- `network_cookies_third_party_blocked` (on): off, and nothing is refused.
- `network_cookies_third_party_allowed_sites`: a list of host names, each the registered domain of a site in the address field. In its pages embedded sites have their cookies and storage. The window adds a site from the panel of its site button and lists them in Settings.

## A page that its header sandboxes (#2593)

The first process learns of a `sandbox` in a `Content-Security-Policy` header only from the document's process, which says what origin its document has. `Pipeline::origin` (`components/constellation/pipeline.rs`) is the one place that gives a document's origin: if the process says that it is opaque, it is, whatever the address. What the process says can only take a site away, never give one. A new place that compares sites asks there.

What is below such a document counts it by one opaque origin, which the first process makes for the document and keeps. So two frames of one site below a tab page with an opaque origin, such as one of a `data:` address, read each other's `blob:` addresses, and a frame below another such page does not. The frames of a page that its header sandboxes are sandboxed too, and have no origin to share.

So such a document is a site of its own for the keyboard, for what is above the pages below it, for a site's saved leave to open tabs, for whether a click around it counts for it, for service workers and for storage events.

**Not covered:** with content processes, the document shares the process of the site of its address, as the choice of process goes by the address.

## Who may move the keyboard into a frame (#2521)

**The standard.** `focus()` on an element or a window first runs the [allow focus steps](https://html.spec.whatwg.org/multipage/#allow-focus-steps): yes if the document may use the policy `focus-without-user-activation`, else yes if its window has transient activation (a click or key press just now), else no. In the standard the policy's default is `'self'`: the page and frames of its origin have it, another frame only if the page gives it with `allow="focus-without-user-activation"`.

**What others do** (from their documents and source, December 2026; not tried):

| Browser | A frame of another origin that calls `focus()` without a click |
| --- | --- |
| Chrome (158 on) | Gets the keyboard, unless the page denies the policy to the frame: Chrome ships it with the default `*`, so that sites go on working. Where it is denied, the frame still may with transient activation, or when the keyboard is in it or in a frame inside it. `autofocus` is ignored in a frame of another origin |
| Firefox | Gets it: we found no check of the policy or of activation in its source |
| Brave | As Chrome: we found no change of this in `brave-core` |

**Our rule** is kept by the first process (`components/constellation/keyboard_focus.rs`), from its own tree of pages, their origins and the input that it passed on. A frame of another **site** than the page of its tab gets the keyboard only:

- when the person has clicked, touched or typed into it, or into a frame inside it, since its document was loaded;
- when the page hands it over (`iframe.focus()`, `iframe.contentWindow.focus()`, the Tab key), or a frame of the page's site with no frame of another site above it does;
- when its site has the keyboard already: its fields, its other frames, and the next document of the frame that has it;
- when the frame that has the keyboard hands it to a frame inside it, or back to one around it, and when a frame takes it back from a frame inside it;
- when an assistive tool puts the focus on a field in it.

The Tab key moves the keyboard one step at a time, into a frame or to the page around it, and only on from the page that has it or one around that. A frame that inherited an opaque origin (a blank frame in a `data:` page) is of the site of the page it has it from. A document that a `sandbox` in its own `Content-Security-Policy` header gives an opaque origin is a site of its own, like one that the frame around it sandboxes ([below](#a-page-that-its-header-sandboxes-2593)). Any other frame of the page's own site is as before. So is a frame that asks to give the keyboard to the page (`parent.focus()`). Sign-in, payment and video frames are clicked by the person or handed the keyboard by the page.

**How it differs.** It is stricter than Chrome and Firefox. A frame of another site that the person has not used, and that moves the keyboard to itself when the page sends it a message, does not get it: the page has to call `focus()` on the frame. We do not read the policy, so `allow="focus-without-user-activation"` gives a frame nothing. Use is kept for as long as the document lives, not only for the moment of transient activation. A refused frame's own script sees its `focus` event and then `blur`, as its process moves first and asks then.

**Web platform tests.** Of `focus/` and `html/interaction/focus/`, one changes: `focus/hasfocus-different-site.html` now times out, and Chrome passes it. There a frame of another site, never used, focuses its own field when the page sends it a message. To the first process that message is like any other, and a page sends many to frames that are to have no keys, so it does not count as handing over.

**Payment fields** (December 2026). Pages of our own with a provider's public test key, clicks and keys as a person's: Braintree's hosted card fields take the keys as before the rule, when the page puts the focus there on load, on a click on a button or a label, when a number is complete, and by the Tab key. Stripe's card and e-mail sign-in fields did not mount in our engine, with or without the rule, so they are not tried.

## In the window

- The setting `cookies.third_party`: `blocked` (the usual value in both protection modes) or `allowed`. Only `allowed` allows.
- The list `cookies.third_party_sites` in the settings file: site names (registered domains).
- Both are given to the engine before the first page and again at each change. A private window always refuses, whatever the setting and the list say: it offers no button, and its panel says so.
- The panel does not ask the engine what it refused. It says "refused" when a request of the page, other than the page's own, went to another scheme or registered domain and the blocker did not stop it.

## Not kept apart

TLS sessions and connections. [The design](kept-apart.md) for that, and for keeping cookies and storage apart instead of refusing them, is not built. (The HTTP cache, the cache of preflights and HSTS are kept apart by it.) With the process split on, the frames of one embedded site share a process across the sites that one tab has shown, while history keeps those pages, and what that process holds in memory is not kept apart.
