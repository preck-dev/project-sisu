<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# A page's messages: `alert`, `confirm` and `prompt`

- **Status:** specification of the message box, built in the window (issue #2491).
- **Builds on:** [the permission question](permission-prompts.md) (the card, the buttons), [the list of a `<select>`](select.md).

The script of the page stops until the person answers. The window draws the box; the page draws no part of it.

## Which box, and whose

- **PM1. The box names the site** that asks, by the origin of the document that called: "example.org says". The origin is sent with the request, so it is not the address that the tab may already have gone on to. Of a long name the end stays. A document with no site of its own (a `data:` address, a file) is "This page". With content processes the broker refuses an origin whose site the sending process does not hold.
- **PM2. A frame of another origin shows none** ([the standard's rule](https://html.spec.whatwg.org/multipage/#cannot-show-simple-dialogs)): `alert` returns at once, `confirm` gives false and `prompt` null. So does a frame of the page's own origin that lies inside a frame whose script runs elsewhere (another site, with content processes).
- **PM3. It holds only its own tab.** The tabs, the toolbar and the address field work as before. The box stays with its tab and is there again when the person comes back.
- **PM4. A tab in the back shows none,** and neither does a page that has gone: the request is answered as cancelled. A box that the person has seen waits. A frame goes with the page that it is in: a frame of a page that has been left shows none either. A page can ask while it is still read, before the engine has announced it: that box waits for the announcement and is then shown.
- **PM5. Going elsewhere answers it.** A load, a reload, Back, Forward and closing the tab answer "cancel" first.
- **PM6. From the second box of a site in a tab** there is a check box, "Stop this site from showing more messages". Ticked, the site's further requests (of all its origins) are answered as cancelled until the new page of the person's load or reload is there: the page that is left stays stopped until then. A load that is stopped, or that brings no new page (a file to save, an address that cannot be opened, an answer with nothing to show: 204 or 205), changes nothing. A load by the person of a place in the shown page (`#...` in the address field) brings a new page, and the counts start again with it. The window never keeps a page from being left, so there is no "stay" to count.

## Place and content

- **PM7. In the page area only,** near its top, in the middle, at most 440 logical pixels wide. All that the browser hangs over the page (a permission question, a panel, a menu) lies over it. An open list of the page's `<select>` is closed. In a window lower than 480 logical pixels the buttons stay in view and all over them scrolls; the keyboard brings the field and the check box into view. In such a window, with a line or the find bar under the toolbar and nothing of the browser's hung over the page, the box lies over those rows too, as a question does, while the keyboard is in the box or the page; a row that the keyboard goes to is not hidden.
- **PM8. The site's words** keep their line breaks, lose control characters and those that turn the direction of the writing, are cut after 10,000 characters and scroll in the box. The default text of a `prompt` is shown cleaned, cut after 2,000 characters; unchanged, it goes back as the page wrote it. What the person types goes to the page as it is, up to 2,000 characters.
- **PM9. The page under the box takes no press,** neither from the pointer or the keyboard nor from an assistive tool. A tool may read it and scroll a part of it into view; anything else that it asks of the page is not passed on, so it gives no leave for a new tab and the keyboard stays where it is.

## Keys

| | |
| --- | --- |
| Tab, Shift+Tab | through the field, the check box, Cancel and OK, and on to the browser's controls |
| Enter | presses what has the keyboard; in the field it is OK |
| Space | presses a button or the check box; in the field it is a space |
| Escape | cancel |

The box takes the keyboard from the page only: a box that appears while the person types an address leaves the keyboard there. The page is given no key while the box is open. A `confirm` and an `alert` begin on OK, a `prompt` in its field.

## For assistive tools

A dialog named by the heading and described by the message (an alert dialog for `alert`), with the text, a text field "Your answer", the check box and the buttons.

## Known limits

- The question that a page asks before it is left (`beforeunload`) is not part of this.
- Pages that share one thread of script with the page that asks (a window that it opened) wait with it, without a box of their own.
