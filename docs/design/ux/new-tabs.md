<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# New tabs that a page asks for

Issues [#2490](https://github.com/preck-dev/project-sisu/issues/2490) and
[#2520](https://github.com/preck-dev/project-sisu/issues/2520). A link with `target="_blank"`,
a form with a `target`, and `window.open` reach the window through
`WebViewDelegate::request_create_new`. Each rule has a short name.

## Where the tab goes

- **NT1. In front, right after its opener,** in the opener's group if it is in one. The keyboard is on
  the new page.
- **NT2. Behind, right after its opener,** when Ctrl was held during the click. The middle button on a
  link does the same (the window opens that one itself, and does not answer the engine's second
  request for it).
- **NT3. A size is not honoured:** `window.open` with a width and height opens a tab too. A small
  window would need a second kind of window with its own address field, so that the person can still
  see where they are; that is not built.
- **NT4. While the page is empty** the address field shows `about:blank`, which is what is there (the
  opener may write into it). The address that is being loaded is not shown before its page is there.

## When a tab may be opened

- **NT5. One tab for each click or key press of the person.** The window keeps the record, not the
  page's process: a press of the main or right button on the page, or a key that counts for rule PG1,
  is one *leave*. It ends after 5 seconds, or when it is used, for a tab or for a file window
  ([page-menu.md](page-menu.md), FF1): one of the two, not both. The release of the same click gives no
  second one. The middle button gives none and takes away one that is left. A leave is of one input:
  a request counts only if the engine says that it came of that very click or key press, so one
  that was already on its way does not take the next. A press by a screen reader gives a leave too.
  So does a choice in the list of a `<select>` (mouse, keys or screen reader): one leave for the
  frame that holds the list, of that choice, counted from when it is made. A list that is closed
  without a change of what is chosen gives none, nor does a page that takes its list away.
- **NT6. Without a leave the request is refused** (`window.open` returns `null`), and the site button
  says "A new tab was blocked." with "Allow new tabs on this site".
- **NT7. A site that was allowed** may open without a leave. Such a tab opens **behind**, never in front. The answer is kept for the site, in the profile, and "Block new tabs on this site" takes it
  back. A private window keeps none, as for embedded sites: there every tab needs a click. Settings
  list these sites under "Sites that may open new tabs", where one can be taken back (at once, in
  open pages too), and "Your answers to sites" of "Clear browsing data" empties the list.
  **Whose the answer is:** it is for the site that the question named, the site of the page. That
  page and its frames of the same site have it (also an `about:blank` or `srcdoc` frame, which has
  its parent's origin). A frame of another site in the page does not, and neither does a frame that the
  `sandbox` attribute gives an opaque origin: both need a click, as on a site that was not allowed.
  A frame of the same site that only a response header (CSP `sandbox`) sandboxes still has the
  answer. The first
  process says which origin asked (`CreateNewWebViewRequest::asker_origin`).
- **NT8. Bounds.** An allowed site opens at most 3 tabs without a leave in 10 seconds. A window holds
  at most 20 tabs that were opened without a leave. Past either, the request is refused and said as
  in NT6. So a page cannot open without end, and cannot take the front without a click for each time.

**Which frame.** The click counts for the page that it was on, for the pages around it, and for the
frames below it of the same origin, as in the HTML standard. A frame of another site gets nothing
from a click on the page around it (an advertisement cannot use the person's click), and its request
leaves the click to the page that was clicked. The first process records which page each click and
key press went to (`CreateNewWebViewRequest::activation_reaching_asker`); it does not ask the page's
process.

## Closing

- **NT9. A page closes its own tab,** or its opener does, when the engine says so: the engine holds
  the standard's rule of what a script may close. The window then closes the tab, and shows the opener
  if that tab was in front and the opener is still there.
- **NT10. The only tab of a window** is closed by a script only if a page opened it. Otherwise a page
  given on the command line could close the window. Its page is gone in the engine all the same, so
  a new tab page takes its place.

## What the new tab is

- **NT11. The same kind as its opener:** a private opener gives a private tab, with the private
  blocker, clipboard and storage, and the window's rules for embedded sites. The engine sets this; the
  window takes it from the opener's page.
- **NT12. `noopener`** and a form, a sign-in window that writes to its opener, and a `blob:` preview are
  the engine's work. The window only builds the page from the request (never from an address), which
  keeps the opener where there is one.
