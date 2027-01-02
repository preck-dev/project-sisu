<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Specification: the site button and its panel

- **Status:** proposed; it becomes the specification when its pull request is merged
- **Date:** 10 December 2026
- **Revised:** 10 December 2026, by issue [#132](https://github.com/Preckster/project-sisu/issues/132), to the owner's decisions 3 and 4 of the UX direction. Each changed statement carries the mark "(changed by decision 3 of the UX direction)" or "(changed by decision 4 of the UX direction)"; what was taken out is listed in [section 14](#14-for-the-owner)
- **Changed:** 11 December 2026, with [the specification of the blocker's lists](../blocker-lists.md) (follow-up 2 of its section 14, issue #222): notes in rules SE1, SE3, SN1, SN5 and SN6, in section 12 and in follow-up 2 of section 15, each marked "(changed with the blocker's lists, #222)"
- **Issue:** [#75](https://github.com/Preckster/project-sisu/issues/75)
- **Builds on:** [the UX direction](../ux-direction.md), sections 5.6, 5.7 and 8, and [the specification of the address field](address-field.md), rules D2, D4, D7, D11 and D15 and item 4 of its section 12
- **Touches:** #76 (permission prompts), #77 (the broken-site flow), #78 (the new tab page), #79 (settings), #73 (commands and keys), #82 (palette and sizes), #72 ([the route for screen readers](../accessibility-route.md)), #81 (the usability test) and #55 (the minimal window)

The site button stands at the left end of the address field. It says, in one small shape, what the browser knows about the page in front of the person, and it opens the one panel where everything about this site is found: whether the connection is encrypted, whether ads and trackers are blocked and what was blocked, which of the two protection modes is on (changed by decision 3 of the UX direction), what the site has been allowed to do, what to try when the site does not work, and a way to clear what the site has stored. This document settles the button's states, the panel's contents and exact words, what the number counts, what the switch for this site does and what it reloads, the list behind "Show", and how all of it works from the keyboard and with a screen reader. Each rule has a short name (SB2, SN1, SW3 and so on) so that code, tests and review comments can point at it. The names begin with S so that they cannot be confused with the rules of the address field.

It is a specification for a browser that has neither this button nor a blocker yet. Nothing in it has been tried with people. Where a number, an order or a wording is a judgement and not a finding, the text says so, and [section 16](#16-assumptions-and-limits) collects those places.

## In brief

| Question | Answer |
| --- | --- |
| What does the button look like? | For a page from a site it has one of three shapes: a shield when blocking is on; the same shield with a bar struck through it when blocking is off for this site; a warning triangle, with the words "Not secure" beside it, when the connection is not encrypted or cannot be trusted. A page that is not from a site (a file, a page of the browser's own) gets a fourth, plain shape. There is no padlock and no tick. |
| How are the states told apart without colour? | The four shapes differ in outline, so they differ when drawn in one colour. The third also has words beside it. Every state is spelled out in the button's description for assistive tools and in its tooltip. A test draws the shapes in black and white and compares them ([section 11.2](#112-st2-the-shapes-without-colour)). |
| What is in the panel? | In this order: the site's name; the connection, in two sentences; the switch for blocking on this site, and how many requests were blocked on this page, with "Show"; one line that names the protection mode, User-friendly or Privacy first, with a button that leads to the settings where it is switched (changed by decision 3 of the UX direction); what the site has been allowed to do; "Site not working?", in two steps; "Clear this site's cookies and data"; and a link to the settings for all sites. Nothing in the panel mentions donations (changed by decision 4 of the UX direction). [Section 5](#5-the-panel) gives every word. |
| What does the number count? | Requests that the page on screen tried to make and the blocker stopped before anything was sent, since that page was loaded in this tab. One request, one count. It does not count parts of a page that were only hidden, cookies, or requests stopped for another reason ([section 6](#6-what-the-count-counts)). |
| What does the switch do, and what does it reload? | It turns blocking off, or on again, for the site named in the address field, in every tab, until the person changes it back. It reloads the tab it was turned in, at once, and no other tab. It does not reload a page that is the answer to a form the person sent ([section 7](#7-the-switch-for-this-site)). |
| What is behind "Show"? | A list, inside the same panel, of the sites the stopped requests were going to, with a count each, and under each site the addresses. They are text, not links. The list lives in memory with the page and is never written to disk ([section 8](#8-the-list-behind-show)). |
| Does any of this depend on the blocking library? | No. The interface asks the blocker one question for each request and understands four answers ([section 6.2](#62-what-the-interface-needs-from-the-blocker)). The switch is carried out by not asking, so the blocker needs no notion of an exception. The section lists what is assumed. |
| Keyboard and screen reader? | The panel opens with Enter or Space, keeps Tab inside it, and closes with Escape, which puts focus back on the button. Every control has a name and a role; nothing a person needs is in unfocusable text alone ([section 9](#9-keyboard-pointer-and-focus) and [section 10](#10-what-a-screen-reader-announces)). |
| What is new for the owner? | No decision is needed to build this. Decision 3 is answered: there are two protection modes, chosen at installation, and the panel shows which is on and links to where it is switched (changed by decision 3 of the UX direction). [Section 14](#14-for-the-owner) has three notes, one of them a question that belongs with #77: whether a person may go on past a certificate warning at all. |

## 1. What issue #75 asks for, and where it is

| Issue #75 and its ticket ask for | Where |
| --- | --- |
| The three states of the button, distinguishable without colour | [Section 3](#3-the-button): rules SB2, SB3 and SB6, and 25 worked examples in 3.4 |
| The panel's contents and exact wording | [Section 5](#5-the-panel), and the words about the connection in [section 4.2](#42-the-words-about-the-connection) |
| What the blocked count counts | [Section 6](#6-what-the-count-counts): rules SN1 to SN9, and 13 worked examples in 6.3 |
| The per-site switch and what it reloads | [Section 7](#7-the-switch-for-this-site): rules SW1 to SW10, and five worked cases in 7.3 |
| The list behind "Show" | [Section 8](#8-the-list-behind-show) |
| Keyboard use and focus | [Section 9](#9-keyboard-pointer-and-focus) |
| What a screen reader announces | [Section 10](#10-what-a-screen-reader-announces) |
| Consistency with the address-field specification | [Section 3.5](#35-how-this-fits-the-address-field); the examples were also compared with that specification's model (the model, which is deleted: see follow-up 13) |
| An interface that does not depend on the blocking engine, and what it assumes | [Section 6.2](#62-what-the-interface-needs-from-the-blocker) |

## 2. Words used here

| Word | Meaning |
| --- | --- |
| Site name | As in [the address field's specification](address-field.md#2-words-used-here): the public suffix and the one label before it. For `news.example.co.uk` it is `example.co.uk`. |
| This site | The site name of the page whose address is in the address field. Where a host has no site name (a numeric address, `localhost`, a single word), this site is the whole host. Frames inside the page do not change it. |
| A page from a site | A page loaded over `http:` or `https:`. Everything else (a file, a page of the browser's own, a `data:` address) is a page that is not from a site. |
| The blocker | The part of the browser that decides whether a request made by a page may go out. The roadmap names a library for it; this document does not depend on which ([section 6.2](#62-what-the-interface-needs-from-the-blocker)). |
| Request | One attempt by a page to fetch something: a script, an image, a frame, a message sent in the background. |
| Blocked | Stopped by the blocker before anything was sent. |
| The browser's engine | The engine that loads and draws pages. Where this document says "the engine", it means this one. The search engine, which the address field's specification calls "the engine", does not come into this document. |
| The panel | The panel that the site button opens. |

Names such as `example.org`, `example.net`, `tracker.example` and `evil.test` are reserved for documents and tests and belong to nobody.[23]

## 3. The button

### 3.1 Four appearances

```text
 blocking on                (S)     example.org/guide/start                * |
 blocking on, 11 blocked    (S) 11  example.org/guide/start                * |
 blocking off               (S/)    shop.example.net/basket                * |
 not secure                 (!) Not secure  example.com/login              * |
 not from a site            (p)     about:settings                         * |
```

`*` is the bookmark star, **there in every line**; on a page that is not from a site (the last line) it is greyed, because the page cannot be kept ([rule BK4 of the bookmarks](bookmarks.md)). The number in the second line is made up to show the layout.

| In the drawing | Shape | Described so that it can be drawn |
| --- | --- | --- |
| `(S)` | A shield | A closed outline, flat along the top and coming to a point at the bottom. Nothing inside it. |
| `(S/)` | A shield struck through | The same outline with one straight bar across it from the upper left to the lower right. The bar reaches beyond the outline at both ends, and the outline is broken where the bar crosses it, so that the bar is still seen at the smallest size. |
| `(!)` | A warning triangle | A triangle standing on its base, with an exclamation mark inside. The words "Not secure" stand to its right and belong to the button. |
| `(p)` | A page | An upright rectangle with one corner folded over. |

These are descriptions, not artwork. The artwork is Lucide's `shield`, `shield-off`, `triangle-exclamation-point` and `file` ([the window's icons](icons.md), issue #537), drawn as outlines in the colour of the button's text. They differ from the words above in small ways: the shield's top edge rises to a point in the middle, and the struck-through shield's bar runs from corner to corner of the picture. The look of the icons, like the colours and the name, is set late and in one place ([the UX direction](../ux-direction.md#7-decisions-for-the-owner), under its table of decisions). What this document fixes is that there are four, what each means, and that their outlines differ.

### 3.2 The rules

**SB1. One button, always in the same place.** It is the first thing in the address field, at its left end, in every tab and every window, private windows included. It is never hidden and never disabled, so the address never shifts sideways because the button came or went.

**SB2. A page from a site puts the button in one of three states.**

| State | When | Shape | Beside the shape |
| --- | --- | --- | --- |
| Blocking on | The connection is encrypted and checked, and the blocker is working for this site | The shield | The number of SB4, when something was blocked |
| Blocking off | The connection is encrypted and checked, and the blocker is not working for this site: the person turned it off here, or turned it off for all sites, or it could not start | The shield struck through | Nothing |
| Not secure | The connection is one of the four kinds that [rule SC2](#41-the-rules) calls not secure | The warning triangle | The words "Not secure" |

**SB3. When more than one is true, "Not secure" wins, then "Blocking off".** A connection that is not encrypted affects everything the person types and reads on the page, and it is not of their choosing; blocking that is off was their own choice, and the panel says it again. So a page without encryption on which blocking is also off shows the triangle. Nothing is lost for someone who cannot see the shape, or who wants both facts: the button's description (SA1) and its tooltip always state both.

**SB4. The number.** When blocking is on and at least one request was blocked on this page, the count of [section 6](#6-what-the-count-counts) stands directly to the right of the shield, inside the button. It shows `1` to `99`, then `99+`; the panel gives the exact figure. It is not shown in the "Not secure" state, where a number beside those words could be read as part of them ("3 Not secure"); the panel and the description still give it. It is not shown when nothing was blocked: there is no `0`.

**SB5. A page that is not from a site gets the plain form:** the page shape, no number, no words beside it. That is: a file on the computer; a page of the browser's own, the new tab page among them; a `data:` address; a `blob:` address whose maker is not known; and a page of ours that is shown because a load failed. A `blob:` address made by a web page takes the state of the page that made it, as [rule D11 of the address field](address-field.md#32-the-rules) gives it that page's site name. On these pages the button still opens the panel, which says in a sentence what kind of page this is ([section 5.8](#58-pages-that-are-not-from-a-site-and-private-windows)). The shield is not used here: it would claim protection where there is nothing to protect against.

**SB6. Without colour.** The four shapes differ in outline, so they can be told apart when drawn in a single colour, on a screen without colour, and in the system's high-contrast themes. Colour may be added, for instance a warning colour for the triangle, but nothing depends on it.[1] The "Not secure" state also carries words. Each shape, and the number, has a contrast of at least 3 to 1 against the field; the words "Not secure" and the number, being text, have at least 4.5 to 1.[1] [Section 11.2](#112-st2-the-shapes-without-colour) is the test.

**SB7. No padlock, and no tick.** Chrome's makers found in 2021 that 11% of the people they studied understood what the padlock meant, wrote that it "does not indicate website trustworthiness", and announced that a neutral symbol would take its place in Chrome 117.[5] An encrypted connection is the ordinary case and says nothing about whether the site is honest, so the button does not celebrate it. Firefox draws a tick on its shield for the same state.[2] Assumption: a tick would be read as approval of the site in the way the padlock was; nobody has tested that. The plain shield stands for something the browser does, not for a quality of the site. Whether people read it that way is a question for #81.

**SB8. The button describes the page that is on screen.** It changes in the same frame in which the address changes ([rule D2 of the address field](address-field.md#32-the-rules)). While a new page is on its way and the old one is still shown, the button is the old page's. While the field holds text the person has typed and not yet sent, the button goes on describing the page on screen ([rule D15](address-field.md#32-the-rules)). Until a page is shown (the first empty page of a tab, a load that failed, a page that crashed) the button and the panel name no site, and the panel offers nothing that is kept for one: no switch and no "Clear" (issue #2914).

**SB9. It keeps still.** No state is animated, and the number does not move, flash or change colour. The number is redrawn at most once a second, however fast the count rises. Firefox, by contrast, briefly enlarges its shield to show the number the first time a site is visited in a session.[3] A page that keeps asking for something that is blocked would otherwise make the number a thing that moves by itself for as long as the page is open.[1]

**SB10. Size.** The button is at least 24 by 24 logical pixels and preferably 32, like every control ([item 10 of section 8 of the UX direction](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect)).[1] The shape, the number and the words "Not secure" are one target: a click on any of them opens the panel. The words are what a worried person will click, and the panel is where they are explained.

**SB11. Pressing it opens the panel; pressing it again closes it.** With the pointer or with Enter or Space ([section 9](#9-keyboard-pointer-and-focus)). Resting the pointer on the button, or giving it keyboard focus, shows a tooltip with its name and its description (SA1). The tooltip goes away on Escape without moving the pointer or the focus, stays while the pointer is on it, and stays until the pointer or the focus leaves.[1]

**SB12. The button never asks for attention.** It carries no dot, does not pulse, and the panel never opens by itself. The list of times the browser speaks first is in [section 5.12 of the UX direction](../ux-direction.md#512-updates-and-attention), and this button is on it only through the permission prompt of #76.

**SB13. What else may use the button belongs to #76,** within these limits. A permission prompt hangs from the button and does not change its state. A mark that the camera, the microphone or the location is in use may be added beside the button, in words as "Not secure" is; it must not replace one of the four shapes, because then the person would lose the fact that the shape carries.

### 3.3 Beside the other browsers

"(seen)" means seen running on 10 December 2026 and written down in [observations.md](observations.md).

| Question | What others do | Ours |
| --- | --- | --- |
| How many states, and which? | Firefox has one shield in three forms: with a tick when the connection is encrypted and its protection is on, with an x when its protection is off for the site, and with a red strike when the connection is not secure.[2] Chrome has three symbols for the connection alone.[4] | The same three as Firefox, which is where [the UX direction](../ux-direction.md#56-how-protection-is-shown) took them from, with a fourth, plain form that claims nothing (SB5). |
| A padlock? | Chrome's makers announced the end of its padlock, for the reason in SB7.[5] | None. |
| How is a connection without encryption marked? | Chrome: the words "Not secure".[4] | The same words ([rule D4 of the address field](address-field.md#32-the-rules)), with the triangle. |
| A number? | Firefox is adding a number beside its shield, and animates it once.[3] Brave draws a small number on its icon (seen). | A number beside the shield, still (SB4, SB9). |
| Is the button also the way in to permissions? | Firefox adds a second icon to the address bar when a site has been given permissions.[18] Chrome's symbol opens "View site information", where permissions are changed.[21] | One button and one panel for all of it. |

### 3.4 Worked examples

The outcomes below were produced by a small model of the rules, run on 10 December 2026 with Node 22.23.3. The model and its output were in `site-button/model`. It was a throwaway: these tables are unit tests since issue #278 ([section 11.1](#111-st1-the-tables-of-this-document-as-unit-tests)), and the model is deleted. "Connection" is the kind of [section 4](#4-the-connection). "Description" is what assistive tools are given after the button's name (SA1). The counts are made up.

| # | Page on screen | Connection | Blocking | Blocked | Shape | Number | Words beside it | Description |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | `https://example.org/guide/start` | encrypted | on | 0 | blocking on |  |  | Blocking is on. |
| 2 | `https://example.org/guide/start` | encrypted | on | 1 | blocking on | 1 |  | Blocking is on. 1 request blocked on this page. |
| 3 | `https://example.org/guide/start` | encrypted | on | 11 | blocking on | 11 |  | Blocking is on. 11 requests blocked on this page. |
| 4 | `https://news.example.co.uk/world` | encrypted | on | 140 | blocking on | 99+ |  | Blocking is on. 140 requests blocked on this page. |
| 5 | `https://shop.example.net/basket` | encrypted | off for this site | 0 | blocking off |  |  | Blocking is off for this site. |
| 6 | `http://example.com/login` | not-encrypted | on | 3 | not secure |  | Not secure | Not secure. The connection to this site is not encrypted. Blocking is on. 3 requests blocked on this page. |
| 7 | `http://www.example.net/` | not-encrypted | off for this site | 0 | not secure |  | Not secure | Not secure. The connection to this site is not encrypted. Blocking is off for this site. |
| 8 | `https://example.org/` | unverified | on | 2 | not secure |  | Not secure | Not secure. The site's certificate could not be checked. Blocking is on. 2 requests blocked on this page. |
| 9 | `https://example.org/` | weak | on | 0 | not secure |  | Not secure | Not secure. The connection is encrypted with an outdated method. Blocking is on. |
| 10 | `http://192.168.1.1/admin` | not-encrypted | on | 0 | not secure |  | Not secure | Not secure. The connection to this site is not encrypted. Blocking is on. |
| 11 | `http://127.0.0.1:8000/` | this-computer | on | 0 | not secure |  | Not secure | Not secure. The connection is not encrypted. This page comes from this computer. Blocking is on. |
| 12 | `http://localhost:3000/` | this-computer | on | 4 | not secure |  | Not secure | Not secure. The connection is not encrypted. This page comes from this computer. Blocking is on. 4 requests blocked on this page. |
| 13 | `https://example.org/` | encrypted | off for all sites | 0 | blocking off |  |  | Blocking is off for all sites. |
| 14 | `https://example.org/` | encrypted | not working | 0 | blocking off |  |  | Blocking is not working. |
| 15 | `https://example.com.evil.test/login` | encrypted | on | 5 | blocking on | 5 |  | Blocking is on. 5 requests blocked on this page. |
| 16 | `https://xn--bcher-kva.example/` | encrypted | on | 0 | blocking on |  |  | Blocking is on. |
| 17 | `blob:https://example.org/3f1c6b1e-8a52-4d0e-9f0b-2f6a1c7d9e10` | encrypted | on | 2 | blocking on | 2 |  | Blocking is on. 2 requests blocked on this page. |
| 18 | `blob:http://example.com/3f1c6b1e-8a52-4d0e-9f0b-2f6a1c7d9e10` | not-encrypted | on | 0 | not secure |  | Not secure | Not secure. The connection to this site is not encrypted. Blocking is on. |
| 19 | `blob:null/3f1c6b1e-8a52-4d0e-9f0b-2f6a1c7d9e10` | unknown-maker |  |  | plain |  |  | This page was made by another page. |
| 20 | `file:///home/ana/notes/draft.html` | file |  |  | plain |  |  | This page is a file on this computer. |
| 21 | `about:settings` | browser |  |  | plain |  |  | This page is part of the browser. |
| 22 | `about:newtab` | browser |  |  | plain |  |  | This page is part of the browser. |
| 23 | `about:blank` | browser |  |  | plain |  |  | This page is part of the browser. |
| 24 | `data:text/html,<h1>https://example.com/login</h1>` | data |  |  | plain |  |  | This page was written into its own address. |
| 25 | `https://example.org/`, which did not load | failed |  |  | plain |  |  | This page could not be loaded. |

The name of the button is always "Site information".

Rows 6 to 12 are the "Not secure" state: no number is shown beside the words (SB4), and the description gives the count. Row 7 is the case of SB3. Rows 13 and 14 show the struck-through shield for the two ways blocking can be off without the person having turned it off here. Row 15 is a misleading address from the address field's examples: the button and the panel go by `evil.test`. Rows 17 to 19 are `blob:` addresses, and rows 19 to 25 the plain form.

### 3.5 How this fits the address field

| The address field's specification says | Here |
| --- | --- |
| D4: the words "Not secure" stand in front of the address, and are "driven by the state of the connection that the site button of #75 uses". It "fixes the label's words and place; #75 owns the states." | The label is shown in exactly the kinds of connection that SC2 calls not secure. It is part of the button's target (SB10). Its words and its place are unchanged. |
| D2: the field changes in the same frame in which the new page replaces the old | So does the button (SB8). |
| D7: the site name is the strongest part of the address | The site name heads the panel ([section 5.3](#53-the-heading)), and it is the key of the switch (SW1). |
| D11: "What the site button shows for each of these is for #75" | SB5, and rows 17 to 25 of 3.4. |
| D15: with unsubmitted text in the field, the site button goes on describing the page on screen | SB8. |
| A2: the field's description says "Not secure. The connection to this site is not encrypted." | The button's description begins with the same sentence for that kind of connection, and SA1 gives the sentence for the other three kinds, which A2 should use as well. |
| Section 12, item 4, asks this specification for: the states for `http:`, `file:`, `about:`, `data:` and `blob:` pages; the host wrapped over several lines in the panel; the `xn--` form beside the name; a plain sentence when D6 has coded a label | The states: SB2, SB5 and section 4. The other three: [section 5.3](#53-the-heading). |

One thing is left open on purpose. Example 23 of the address field shows "Not secure" for a page from `127.0.0.1`, which is the person's own computer. This document keeps that, and gives such pages their own, truthful second sentence (SC5). The W3C's rules for what may count as a secure setting treat those addresses as potentially trustworthy.[13] Whether the words should be dropped there is [follow-up 12](#15-proposed-follow-ups); it would change that example.

## 4. The connection

### 4.1 The rules

**SC1. The browser's engine says what the connection is; the interface does not guess.** The state comes from what the engine reports about the connection that brought the document now on screen: whether it was encrypted, whether the certificate was checked, and whether the method of encryption is one the engine counts as weak. It does not come from the letters of the address alone ([rule D4 of the address field](address-field.md#32-the-rules)). [Section 12](#12-what-this-needs-from-the-browsers-engine) says what the engine offers for this today. Until the engine reports it, an `https:` address may be taken as encrypted and checked, but only as long as the browser offers no way past a certificate warning and is not started with certificate checking switched off.

**SC2. Ten kinds, of which four are "Not secure".**

| Kind | When | The button |
| --- | --- | --- |
| encrypted | `https:`, the certificate was checked, and the engine does not call the encryption weak | "Blocking on" or "Blocking off" |
| not-encrypted | `http:`, to anywhere but this computer | **Not secure** |
| this-computer | `http:`, to this computer itself: `localhost`, a name ending in `.localhost`, `127.0.0.1` and its neighbours, `[::1]` | **Not secure** |
| unverified | `https:`, and the certificate could not be checked, and the page is shown all the same: the person went on past a warning (if #77 offers that), or certificate checking is switched off for the whole program, which the engine allows for testing | **Not secure** |
| weak | `https:`, checked, and the engine reports the encryption as weak | **Not secure** |
| file | A `file:` address | Plain |
| browser | A page of the browser's own (`about:`), the new tab page and `about:blank` among them | Plain |
| data | A `data:` address | Plain |
| unknown-maker | A `blob:` address that does not name a web page as its maker | Plain |
| failed | A page of ours, shown because the page asked for could not be loaded, whatever the reason, a certificate that could not be checked included | Plain |

A `blob:` address made by a web page has the kind of that page.

**SC3. The words** for each kind are in [section 4.2](#42-the-words-about-the-connection). The first line states the fact. The second says what it means for the person, in one or two sentences.

**SC4. "Encrypted" never says "safe".** The first line for an encrypted connection is "The connection is encrypted." The second line says what that gives, and then: "This says nothing about who runs the site." Chrome's help says of the same state: "Even on secure sites, be careful with your personal information."[4] The panel uses none of the words "safe", "secure site", "trusted" or "protected" about a site.

**SC5. This computer.** A page from the person's own machine is not encrypted, and the label says so, as the address field's examples do. Its second line is different from that of a page from the network, because the risk is different: nothing travels over a network.

**SC6. The state is that of the tab's own document.** A frame inside the page does not change it. An encrypted page cannot hold parts that were loaded without encryption: the W3C's rule is that such requests are upgraded to an encrypted connection, and blocked if that cannot be done,[12] and the engine's code does both (section 12). There is therefore no state for "partly encrypted", and no setting may bring one about. If the engine should ever report a part of an encrypted page as loaded without encryption, that is a fault to be fixed in the engine, and until it is, the page is shown as "Not secure" with the words of the kind "not-encrypted": what is true of a part can be used to change the whole.

**SC7. One line about the certificate, when the engine can give it.** Under the two lines of an encrypted, unverified or weak connection: "Certificate issued by Example Trust Services." Firefox gives the issuer one step further in, in a panel about the connection.[18] The line lets a careful person see when something on their network is standing in for the site. The line is built from the connection that was already made; opening the panel fetches nothing. A full view of the certificate is not specified here ([follow-up 9](#15-proposed-follow-ups)).

**SC8. An unverified connection can be given up.** For the kind "unverified" that came from the person going on past a warning, the section has one button, "Stop trusting this certificate". It forgets that choice and reloads the tab, which brings the warning of #77 back.

### 4.2 The words about the connection

| Kind | First line | Second line |
| --- | --- | --- |
| encrypted | The connection is encrypted. | What you send and receive cannot be read or changed on the way. This says nothing about who runs the site. |
| not-encrypted | The connection is not encrypted. | Anyone on the network between you and this site can read and change what you send and receive. Do not type passwords or card numbers here. |
| this-computer | The connection is not encrypted. | This page comes from this computer, so nothing travels over a network. |
| unverified | The connection is encrypted, but the site's certificate could not be checked. | You chose to go on. This site may not be the one its address names. |
| weak | The connection is encrypted with an outdated method. | Someone on the network may be able to read or change what you send and receive. |
| file | This page is a file on this computer. | It was not loaded over a network. |
| browser | This page is part of the browser. | It was not loaded over a network. |
| data | This page was written into its own address. | It does not come from a site. |
| unknown-maker | This page was made by another page. | Where that page came from is not known. |
| failed | This page could not be loaded. | Nothing from a site is on screen. |

Other browsers' words for the same two main cases, for comparison. Firefox, for its tick: "The connection between Firefox and the website is encrypted to prevent eavesdropping."[2] Chrome, for a connection without encryption: "The site doesn't use a private connection. Someone may be able to view and change the information you send and get through this site."[4]

## 5. The panel

### 5.1 What it looks like

```text
 (S) 11  www.example.org/guide/start
  +------------------------------------------------------------+
  | example.org                                                |
  | You are on www.example.org                                 |
  |------------------------------------------------------------|
  | The connection is encrypted.                               |
  | What you send and receive cannot be read or changed on     |
  | the way. This says nothing about who runs the site.        |
  |------------------------------------------------------------|
  | Block ads and trackers on this site               [ On ]   |
  | Changing this reloads the page.                            |
  | 11 requests blocked on this page                  Show  >  |
  | Protection mode: Privacy first          [ Change mode ]    |
  |------------------------------------------------------------|
  | What this site may do                                      |
  |   Use your location   until you close the tab   [ Remove ] |
  |------------------------------------------------------------|
  | Site not working?                                          |
  |   1. Turn blocking off for this site and reload            |
  |   2. Still not working? Tell us about it                   |
  |------------------------------------------------------------|
  | Clear this site's cookies and data                         |
  | Settings for all sites                                     |
  +------------------------------------------------------------+
```

The count and the permission in this drawing are made up to show the layout. The line "Protection mode" is new (changed by decision 3 of the UX direction); section 5.4 says what it is and where its button leads.

It is the panel of [section 5.6 of the UX direction](../ux-direction.md#56-how-protection-is-shown), with four changes, each for a reason given below: the label of the switch no longer changes with its state (SP5); the switch says beforehand that it reloads (SW3); the connection has a second sentence (SC4); and a last line leads to the settings.

### 5.2 The rules

**SP1. One panel, hanging from the button.** It opens below the toolbar, with its left edge under the button. It never covers the address field, and it opens and closes without animation, like the panel of suggestions ([section 7.2 and rule A10 of the address field](address-field.md#72-focus)).

**SP2. It opens only when the person asks:** by the button, or by the command that #73 will list. Never by itself (SB12).

**SP3. It never describes a page that is no longer on screen.** If the document in the tab is replaced while the panel is open, the panel's contents are replaced in the same frame. If the new page is of another site, the panel closes, focus returns to the button, and a screen reader is told why (SA6). A button that clears data or changes a switch must not change its meaning under the person's hand. A reload that the panel itself caused (SW3, SD5) is the same site, so the panel stays.

**SP4. The sections, in a fixed order:** who (the heading), the connection, blocking (which holds the line that names the protection mode, section 5.4; changed by decision 3 of the UX direction), what the site may do, "Site not working?", the site's data, and the link to settings. A section that does not apply to the page is left out, not greyed: [section 5.8](#58-pages-that-are-not-from-a-site-and-private-windows) says which.

**SP5. Labels do not change; states are words.** The switch's label is "Block ads and trackers on this site", whatever its state, and the state is shown as the word "On" or "Off" in the switch, not by colour or position alone.[1] The W3C's guide to such controls calls it "critical" that a switch's label does not change with its state.[14] The UX direction's drawing had "Blocking ads and trackers on this site", which reads as a statement of fact even when the switch beside it is off.

**SP6. Size.** The panel is 440 logical pixels wide at the ordinary text size, and wider with larger text ([the design of the main window](main-window.md)). It is as tall as its contents, and never taller than the page area; beyond that it scrolls inside, with the heading staying in view. Text wraps; nothing in the panel is cut off with `…` except an address in the list of section 8. The width is a judgement.

**SP7. Opening the panel sends nothing.** Not for the certificate, not for the list, not for an icon ([principle 4 of the UX direction](../ux-direction.md#51-principles)). [Section 11.4](#114-st4-opening-the-panel-sends-nothing) is the test.

**SP8. A change takes effect when it is made.** There is no "Save" or "Done". The one thing that cannot be undone, clearing the site's data, asks first ([section 5.7](#57-the-sites-data)).

**SP9. One thing hangs from the button at a time.** While a permission prompt of #76 is open, pressing the button gives focus to the prompt and does not open the panel. The prompt has to be answered or dismissed first.

**SP10. Every word is in the text module** that [item 14 of section 8 of the UX direction](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect) asks for. Sentences with a number in them need a form for one and a form for many in English, and more forms in other languages.

**SP11. The panel never mentions donations.** Not in any section, in any state, for any kind of page, and not in a sentence, a button, a tooltip, a description for assistive tools or a message that the panel announces (changed by decision 4 of the UX direction). The owner's decision is that the browser does not mention donations anywhere. The panel's one invitation, "Tell us about it" in step 2 of "Site not working?", asks for a report of a broken site and for nothing else. Section 11.1 has the check.

### 5.3 The heading

The first thing in the panel is the site name, in the strongest colour and the largest text of the panel, shown by the address field's rules D5 and D6. Under it, each on a line of its own and only when it applies:

| When | Line under the site name | Example |
| --- | --- | --- |
| The host is longer than the site name | "You are on" and the whole host. A long host wraps over as many lines as it needs, breaking after a dot; it is never cut. The address field shows one line; this is where the whole host can always be read. | You are on `example.com.account.security.verification.session.login.evil.test` |
| A label of the host is shown in its own script (rule D6) | "Also written" and the host in its coded form | Also written `xn--bcher-kva.example` |
| Rule D6 has shown a label in its coded form because it failed the look-alike check | "Part of this name is shown in code, because its letters can be mistaken for other letters." | under `xn--80ak6aa92e.com` |
| The host has no site name | No line: the heading is the whole host | `192.168.1.1` |

For a page that is not from a site, the heading is one of: "File on this computer", "Page of the browser", "Page without a site", "Page not loaded".

### 5.4 Blocking

```text
 Block ads and trackers on this site                 [ On ]
 Changing this reloads the page.
 11 requests blocked on this page                    Show  >
 Protection mode: Privacy first              [ Change mode ]
```

**The switch** is specified in [section 7](#7-the-switch-for-this-site). Its label and the sentence under it never change.

**The row under it** says what blocking has done on this page:

| Blocking | Blocked on this page | The row reads | Show |
| --- | --- | --- | --- |
| on | 0 | Nothing blocked on this page so far. | no |
| on | 1 | 1 request blocked on this page | yes |
| on | 11 | 11 requests blocked on this page | yes |
| on | 1204 | 1204 requests blocked on this page | yes |
| off for this site |  | Nothing is blocked on this site. | no |
| off for all sites |  | Blocking is turned off for all sites. | no |
| not working |  | Blocking is not working: its lists could not be loaded. | no |

Numbers are written as the language of the interface writes them (in English, 1,204). "Show" is a button; it opens the list of [section 8](#8-the-list-behind-show).

**The protection mode** (changed by decision 3 of the UX direction). There are two modes, User-friendly and Privacy first, and the person chose one at installation, or at first start where there is no installer. The panel shows which is on, in one line under the row above, and links to where it is switched. It does not switch it.

| The mode is | The line reads |
| --- | --- |
| User-friendly | Protection mode: User-friendly |
| Privacy first | Protection mode: Privacy first |

- **Why the panel shows it.** What a mode sets applies to every site and every window, and a stricter mode may break a site. The person who opens this panel because a site does not work is helped by seeing which mode is on, and that the switch for this site is only one of the two places that matter. This is a proposal; nobody has tried it with people ([follow-up 10](#15-proposed-follow-ups)).
- **The button, "Change mode",** closes the panel and opens the settings at "Privacy and protection" (#79), where the mode is switched; it is the same place as "Settings for all sites" (SD8), and it carries out no change by itself. Nothing in the panel asks "are you sure", because nothing is changed there. What happens to cookies and data when the mode is switched is for #129 to say, in the settings and not here.
- **What each mode sets is #129's,** and is not repeated or summarised in the panel. The panel names the mode and nothing more; the two names are fixed by the owner's decision.
- **There is always a mode,** so the line has no "not chosen" state. The line is part of the blocking section: it is shown on every page from a site, whatever the state of the switch, and on no other page ([section 5.8](#58-pages-that-are-not-from-a-site-and-private-windows)). It is the same in a private window.
- **The line is a sentence and a button, nothing else:** no switch, no icon, and no colour that carries the mode; the words say it, as SB6 asks of the button.

**When blocking is off for all sites, or is not working,** there is no switch for this site, because turning it would do nothing. The row is followed by a button, "Open settings", which opens the settings for blocking (#79).

**When the page on screen was loaded under the other setting** (SW4, SW5), one more line says so, with a button:

| When | Line | Button |
| --- | --- | --- |
| Blocking was turned off after this page was loaded | This page was loaded with blocking on. Reload it to load what was blocked. | Reload |
| Blocking was turned on after this page was loaded | This page was loaded with blocking off. Reload it to block what it loads. | Reload |
| The switch was turned on a page that is the answer to a form | Blocking is now off for this site. This page was not reloaded, because that would send your form again. (Or "now on".) | Reload and send the form again |

**In a private window,** one more sentence stands under "Changing this reloads the page.": "In a private window, this choice is forgotten when the last private window is closed." (SW6)

### 5.5 What this site may do

The section lists every answer the browser remembers for this site: what was allowed, what was refused, and for how long. What can be remembered, and for how long, is #76's to settle; this document fixes the frame.

- **The heading** is "What this site may do".
- **Each remembered answer is a row:** what, the answer and how long it holds, and a "Remove" button that forgets the answer, so that the site has to ask again. For example: "Use your location", "until you close the tab", Remove.
- **When nothing is remembered,** the section has one line: "Nothing beyond showing its pages. It has to ask first." It is shown, not left out, so that a person learns that this is the place.
- **Something in use now** (camera, microphone, location) is a row with the words "in use now" and a "Stop" button. How the button itself shows it is #76's, within SB13.
- **Removing takes effect at once** and does not reload the page. If the thing is in use, it is stopped.

### 5.6 Site not working?

```text
 Site not working?
   1. Turn blocking off for this site and reload
   2. Still not working? Tell us about it
```

The words are those of [section 5.6 of the UX direction](../ux-direction.md#56-how-protection-is-shown). Firefox and Brave give the first step in nearly the same words (seen), and Brave's help goes on to the second: if the site works with its protection off, report it.[7]

- **Step 1 is a button** that does exactly what turning the switch off does (SW3), reload included. Its words say that it reloads.
- **When blocking is already off for this site,** step 1 is not a button but a sentence: "1. Blocking is already off for this site." When blocking is off for all sites or not working, it reads "1. Blocking is not on."
- **Step 2 is a button** that opens the report of #77. Pressing it sends nothing: #77 shows the report first. It can be pressed whether or not step 1 was taken.
- **The section is shown for pages from a site only.** A page of ours that is shown because a load failed says on the page itself what to do, which is #77's to specify.

### 5.7 The site's data

**SD1. One button: "Clear this site's cookies and data".** It concerns the site name, so it covers `www.example.org` and `shop.example.org` together. Firefox has the same action in the same panel.[19]

**SD2. What is cleared** is everything the site has stored on the computer through the browser: its cookies, the storage its pages can write to, and the cached copies of its files. What is not: the history, bookmarks, the answers of section 5.5, and the blocking switch. They are the person's records about the site, not the site's. The words "cookies and data" promise no more than is done: until the browser's engine can clear every kind of storage it has for one site, the button must not be shipped under these words (section 12).

**SD3. It asks first, inside the panel.** Pressing the button replaces the panel's contents with:

```text
 Clear cookies and data for example.org?
 You will be signed out of example.org, and what it has stored on
 this computer will be removed. Open pages of example.org will be
 reloaded.
                                          [ Cancel ]   [ Clear ]
```

Deleting stored data is the kind of action for which the W3C asks for a step to review and confirm,[1] and offering a confirmation before a person commits to such an action is one of the best-known usability heuristics.[22] Chrome warns likewise that deleting cookies may sign a person out.[20] Focus starts on "Cancel", the less destructive answer.[15] Escape is "Cancel".

In a private window the explanation says which part goes (SD2, SD7): "You will be signed out of example.org in private windows, and what it has stored in private windows will be removed. Open pages of example.org in private windows will be reloaded."

**SD4. It acts on the site named in the question,** which is fixed when the question is shown. If the tab moves to another site meanwhile, the panel closes (SP3) and nothing is cleared.

**SD5. Afterwards, the open pages of that site are reloaded,** in every tab of the same kind of window. A page left running would write its data back within moments, and "cleared" would not be true. A page that is the answer to a form the person sent is not reloaded (SW4): its panel shows "Reload and send the form again". The panel returns to its ordinary contents with focus on the place where the button was.

**SD6. When the site has stored nothing,** the button is replaced by the sentence "This site has stored nothing on this computer." (Not built with issue #2876: the engine cannot say whether it keeps cached files of a site, so the window cannot know that the sentence is true. The button is always there.)

**SD7. Ordinary and private windows are apart.** In an ordinary window the button clears what the site stored in ordinary windows; in a private window, what it stored in private windows, and the section adds: "In a private window, what a site stores is deleted when the last private window is closed." The question of SD3 says "in private windows" too.

**SD8. "Settings for all sites"** is the last line of the panel. It closes the panel and opens the settings at "Privacy and protection" (#79). Firefox ends its panel the same way (seen).

### 5.8 Pages that are not from a site, and private windows

| Page | Sections shown |
| --- | --- |
| From a site | All |
| A file | The heading and the connection's two lines. Nothing is blocked for a file, and a file has no site to remember anything for. |
| A page of the browser's own | The heading and the two lines. |
| A `data:` address; a `blob:` address with no known maker | The heading and the two lines. |
| A page of ours shown because a load failed | The heading and the two lines. What the page itself offers ("Try again", a report) is #77's. |

Whether the blocker acts on what a file or a `data:` page loads from the network is not settled here ([follow-up 3](#15-proposed-follow-ups)).

The line that names the protection mode is part of the blocking section and so is shown for pages from a site only (changed by decision 3 of the UX direction).

In a private window the panel is the same, with the two added sentences of 5.4 and 5.7.

### 5.9 Left out on purpose

| Left out | Why | Revisit |
| --- | --- | --- |
| Switching the protection mode in the panel (changed by decision 3 of the UX direction) | There are two modes, chosen at installation and applying to every site and every window. The panel names the mode and links to the settings where it is switched (section 5.4); a change that reaches every site is not made from a panel about one site. This replaces "[the UX direction](../ux-direction.md#56-how-protection-is-shown) has one protection, the same in every window; a stricter mode, if there is one, lives in settings", which is withdrawn. | With #79 |
| Allowing or blocking one request from the list | It needs a rule editor, and a way to explain rules. One switch is what a person with a broken site needs. | When someone asks |
| Turning blocking off for this page only, or for an hour | Two more things to explain and to test. uBlock Origin has the first behind a modifier key.[8] | After #81 |
| A list of the site's cookies | "Clear" is the action people need; a list is a tool for developers. | With developer tools |
| How much the site has stored, in megabytes | The engine does not report it (section 12). | When it does |
| A full view of the certificate | SC7 gives the issuer. | Follow-up 9 |
| A second icon for permissions | One button, one panel ([section 5.6 of the UX direction](../ux-direction.md#56-how-protection-is-shown)). | Not planned |

## 6. What the count counts

### 6.1 The rules

**SN1. One request stopped by the blocker counts one.** A request counts when a page in this tab tried to make it and the blocker stopped it before anything was sent to the network. It makes no difference whether the page got nothing in return or was handed a harmless local copy in place of what it asked for: in both cases nothing went out. (Changed with the blocker's lists, #222.) Some requests that the engine makes for the page by itself are the page's in this sense, and some are not. The request for the site's icon, when the page names none, is the page's. A request that the engine makes while it reads ahead in the page, and a fresh copy that it fetches in the background, are not (SN5). The table of [section 9.2 of the blocker's lists](../blocker-lists.md#92-the-requests-the-engine-adds) says which is which.

**SN2. Nothing else counts.** Not a request that was sent, even if the blocker changed its address on the way. Not a part of a page that the blocker hid after it was loaded. Not a cookie that was refused. Not a request stopped by something other than the blocker: the engine's own refusal of unencrypted parts on an encrypted page (SC6), the page's own security rules, a failed connection. The words in the panel are "requests blocked", and that is all the number claims. It is not a count of trackers, of companies or of advertisements: the browser has no list that would let it say honestly how many of those there were.

**SN3. The count belongs to the document on screen in this tab.** It starts at nothing when a new document replaces the old one, by a link, by an address typed, or by a reload. It does not start again when only the address changes and the document stays, as pages do when they change their own address. If the engine brings back a document exactly as it was left, as it may on Back and Forward, the document's count comes back with it: the requests it shows were blocked while that document was loading, and "nothing blocked" would be false.

**SN4. Frames and workers of the page count for the page.** A request made by a frame inside the page, or by a worker the page started, is counted in this tab. A request made by a service worker when no page asked for anything belongs to no tab: it is stopped all the same, and it is counted in no tab's number.

**SN5. Every attempt counts.** A page that asks for the same blocked address three times has three requests blocked. Counting attempts needs no judgement about when two requests are "the same", and it is what the words say. The cost is that a page which keeps retrying makes the number climb; SB9 keeps that from being a distraction, and the list of section 8 shows such an address once, with the number of times. (Changed with the blocker's lists, #222.) Two stops are no attempt of the page, and count nothing. One is a stop made while the engine reads ahead in the page: the page asks for the file itself when it comes to the place, and that stop counts. The other is a stop of a fresh copy that the engine fetches in the background: the page asked once, and was answered ([rules BQ3 and BQ6 of the blocker's lists](../blocker-lists.md#91-the-rules)). Where a page itself names an address twice, as with a file that it marks `preload` and then uses, both attempts are the page's and both count.

**SN6. A redirect is a new request.** If a request that was let through is answered with a redirect to another address, the blocker is asked about that address too, and a stop there counts one. (Changed with the blocker's lists, #222.) The window could not carry this out while the engine handed it the first address of a request a second time. Since issue #249 the engine also hands over the address that the redirect points to: `redirect_url` of `WebResourceRequest` in `components/shared/embedder/lib.rs`, read on `dev` at commit `5ecec08616` and not run.

**SN7. A total across tabs exists for the new tab page.** The line that [section 5.5 of the UX direction](../ux-direction.md#55-the-new-tab-page) proposes for the new tab page counts in the same unit: every request the blocker stops adds one, those of service workers included. What is kept of it, for how long, and how "on 37 sites" can be counted without keeping a list of the sites a person visited, is #78's to settle. Requests blocked in private windows are not added to anything that is kept.

**SN8. When blocking is off, nothing is counted,** because nothing is blocked. The count of a page, and its list, are cleared when blocking is turned off for its site, also in a tab that is not reloaded (SW5).

**SN9. The count is never sent anywhere,** and is kept only in memory, with the page.

### 6.2 What the interface needs from the blocker

The roadmap names a library for the blocker, and says that the lists it reads still need checking.[^roadmap] The rules above are written so that the interface would not change if another library were chosen. This is everything the interface needs from the blocker.

[^roadmap]: [ROADMAP.md](../../../ROADMAP.md), "Built-in ad blocking".

**SE1. One question per request.** Before a request made by a page goes out, the browser asks the blocker about it, giving three things: the address asked for; what it is for (a script, an image, a frame, a style sheet, a font, media, a message sent in the background, a connection kept open); and the address of the page in the tab, so that the blocker can tell a request to the page's own site from one to another site. Nothing else: no cookies, no contents. (Changed with the blocker's lists, #222.) Two more words for what a request is for: "a report", and "something else". The engine adds requests to a page that none of the eight words fits, and [rule BQ11 of the blocker's lists](../blocker-lists.md#91-the-rules) proposed the two for them.

**SE2. Four answers.**

| The blocker answers | The browser | Counted (SN1) |
| --- | --- | --- |
| Let it go | sends the request | no |
| Stop it | sends nothing; the page is told the request failed | yes |
| Stop it, and give the page this in its place | sends nothing; the page receives the harmless copy the blocker supplies | yes |
| Let it go, to this address | sends the request to the address the blocker gives, which is the original with a part removed | no |

A blocker that only ever gives the first two answers is enough. The interface does not need to know which rule or which list led to an answer; if the blocker can name it, the list of section 8 may show it (SL8).

**SE3. Every stop is reported to the interface** with the tab it happened in (or none, SN4), the address, and what the request was for. That is what the number and the list are built from. (Changed with the blocker's lists, #222.) Two kinds of stop add to neither: one made while the engine reads ahead in the page, and one of a fresh copy that it fetches in the background (SN5). Since issue #249 the engine marks both kinds of request for the window (`is_reading_ahead` and `is_background_refresh` of `WebResourceRequest`, read on `dev` at commit `5ecec08616` and not run).

**SE4. The switch is carried out by not asking.** When blocking is off for a site, the browser does not ask the blocker about requests of pages in tabs showing that site, and lets them go. The blocker therefore needs no notion of an exception for a site, and the list of sites where blocking is off is the browser's own, in the profile (SW6).

**SE5. If the blocker also hides parts of pages,** that follows the same switch and is not counted (SN2).

**SE6. If the blocker cannot start,** for instance because its lists are missing or damaged, pages load without blocking, the button shows "Blocking off" on every site, and the panel says "Blocking is not working: its lists could not be loaded." (section 5.4). Loading pages unblocked and saying so is preferred to loading nothing.

What this assumes:

- **The blocker decides on the computer, from lists it already has.** No answer needs a lookup over the network.
- **It is fast enough to be asked before every request.** Not measured here.
- **The browser's engine lets every request of a page be seen and stopped before it goes out,** including those of frames and workers, and before a cached copy is used. Section 12 says what was found.
- **The tab's own document is not blocked.** The address the person typed or clicked is always loaded. If that changes, what the person sees instead is a page for #77 to specify.
- **Bringing the lists up to date is a request by the browser itself,** and so needs its own plain statement of what is sent and when, in settings. It is not specified here ([follow-up 3](#15-proposed-follow-ups)).

As an illustration only, this is how the library the roadmap names would fit, going by its published documentation: it has one method "to determine how to handle a network request";[11] the result says whether the request should be blocked, may carry something "to load instead of the original request", and may carry a rewritten address when a rule removed parameters;[10] information about the rule that matched is limited unless a debugging mode is on;[10] and it has separate calls for hiding parts of a page.[11] Those are the four answers of SE2, the optional detail of SL8, and SE5. Nothing above relies on it.

### 6.3 Worked examples

From the same model as section 3.4. "Added to the total" is the count of SN7.

| # | What happens in the tab | Blocked on this page | Added to the total of all tabs |
| --- | --- | --- | --- |
| 1 | A page that asks for nothing the blocker stops | 0 | 0 |
| 2 | Two requests stopped, one let through | 2 | 2 |
| 3 | The same address asked for three times | 3 | 3 |
| 4 | A request stopped and answered with a harmless local copy | 1 | 1 |
| 5 | A request sent with part of its address removed | 0 | 0 |
| 6 | A request the browser's engine stopped as mixed content | 0 | 0 |
| 7 | Requests from a frame and from a worker of the page | 3 | 3 |
| 8 | A request from a service worker that belongs to no tab | 1 | 2 |
| 9 | Reload: the count starts again | 1 | 3 |
| 10 | A link to another page: the count starts again | 0 | 1 |
| 11 | The address changes and the document stays | 2 | 2 |
| 12 | Back to a document that was kept as it was left | 2 | 3 |
| 13 | Blocking turned off for the site, and the page reloaded | 0 | 2 |

In example 8, the request of the service worker is stopped and added to the total, and is in no tab's count. In example 12, the first document had two requests blocked, a second document one, and going back to the first shows two again. In example 13, the two requests blocked before the switch was turned are in the total; after it, the blocker is not asked.

### 6.4 Beside the other browsers

| Question | What others do | Ours |
| --- | --- | --- |
| What is the unit? | Firefox: "The number shows how many trackers were blocked."[3] Brave: "the total number of page elements Brave has blocked on the site during this session".[6] uBlock Origin: "the number of blocked network requests on the current page".[8] | Requests, as uBlock Origin counts (SN1). |
| When does it start again? | Brave: "every time you leave the site or the page is reloaded".[6] | With each new document (SN3). |
| Is there a total? | Firefox has a page for "what’s been blocked on all sites over the past week".[3] | A line on the new tab page, for #78 (SN7). |

## 7. The switch for this site

### 7.1 The rules

**SW1. It is for this site, in every tab.** The switch belongs to the site name in the address field (the whole host where there is no site name). Turning it off turns blocking off for every page whose address in the address field is of that site, in every tab and window. It follows the tab's own page: a frame from `example.org` inside a page of another site is still blocked, and a frame from another site inside a page of `example.org` is not.

**SW2. Off means the blocker is not asked.** No request of such a page is stopped by the blocker, and nothing is hidden by it (SE4, SE5). Everything else stays as it was: the engine's refusal of unencrypted parts on encrypted pages, the "Not secure" state, the answers of section 5.5, and what the site may store. The switch is not a general "lower my guard" switch, and its label says only what it does.

**SW3. Turning it reloads the tab it was turned in, at once.** The setting is saved, and then that tab is reloaded in the ordinary way. A page built with trackers blocked cannot be mended in place: what was stopped has to be asked for again. Firefox does the same: "the page will reload automatically".[3] Because a reload changes what the person is looking at, the sentence "Changing this reloads the page." stands under the switch at all times, where it is read before the switch is used: the W3C's rule is that changing a setting must not change the context "unless the user has been advised of the behavior before using the component".[1] The panel stays open over the reloading page, with focus still on the switch, so that the change can be seen, checked and undone with one more press.

**SW4. Two cases in which it does not reload.**

- **The page on screen is the answer to a form that was sent.** Reloading it would send the form again: an order placed twice, a message posted twice. The setting changes; the page is left; the panel says so and offers "Reload and send the form again" (section 5.4).
- **The page asks before it is left, and the person chooses to stay.** Pages with unsaved work can ask "Leave this page?". The reload is an ordinary one, so the question is asked. If the answer is to stay, the setting is kept, the page is left, and the panel offers "Reload".

**SW5. No other tab is reloaded.** In other tabs showing the same site, the new setting holds for every request from then on, the button changes state at once, and the panel shows the line of section 5.4 with a "Reload" button. Reloading a tab the person is not looking at could lose what they had typed there.

**SW6. It is remembered until the person changes it back.** The site joins a list in the profile, and the button shows "Blocking off" on every later visit, so the choice is never silent. It does not run out after a time: a site that needed it once will need it again, and a switch that turned itself back on would break the site again without warning. uBlock Origin remembers the same choice in the same way.[8] In a private window, the list of ordinary windows applies, but a change made there is kept in memory only and forgotten when the last private window is closed (what that window's pages still send is judged by it for up to 10 minutes more, [windows, rule PV4](windows.md)); otherwise the list would be a record of a site visited privately.

**SW7. When there is nothing to switch,** there is no switch: on pages that are not from a site, and when blocking is off for all sites or is not working (section 5.4).

**SW8. Step 1 of "Site not working?" is the same action** as turning the switch off, under words that fit the moment (section 5.6).

**SW9. The list of sites where blocking is off is shown in settings** (#79), where a site can be taken off it.

**SW10. The switch has two positions and nothing else.** No levels of blocking, no timer, no "this page only" (section 5.9). The protection mode is not a level of this switch: it is chosen for all sites and not in the panel (section 5.4), and it does not change what the switch does (changed by decision 3 of the UX direction).

### 7.2 Why it reloads at once, and what that risks

| Way | Who does it | For | Against |
| --- | --- | --- | --- |
| The switch reloads the page at once | Firefox[3] | One press mends a broken page. What is on screen always matches the switch. | A reload can lose what was typed into the page. |
| The switch changes the setting; a reload button appears beside it | uBlock Origin, when rules are changed in its panel: a reload button appears there[8] | Nothing is lost without a second, deliberate press. | Two presses. After the first, the page looks as broken as before, and a person may conclude that the switch did nothing. |

The first is chosen, with SW4 for the two cases where a reload does real harm. The risk that remains is a page with text typed into a form that has not been sent and that does not ask before it is left. That text is lost, as it is with the Reload button. Whether people expect the reload, and whether they lose work to it, is a question for #81.

### 7.3 Worked examples

From the same model. Four tabs are open: tabs 1 and 2 show pages of `example.org` in an ordinary window, tab 3 a page of `example.com`, and tab 4 a page of `example.org` in a private window. Blocking is on everywhere to begin with.

**Case 1: the switch is turned off in tab 1.**

| Tab | Blocking is now | What happens to it | Line in its panel |
| --- | --- | --- | --- |
| 1: example.org, ordinary window | off for this site | reloaded |  |
| 2: example.org, ordinary window | off for this site | not reloaded: waits for a reload | This page was loaded with blocking on. Reload it to load what was blocked. |
| 3: example.com, ordinary window | on | not reloaded: not affected |  |
| 4: example.org, private window | off for this site | not reloaded: waits for a reload | This page was loaded with blocking on. Reload it to load what was blocked. |

Kept in the profile: example.org.

**Case 2: after case 1, the switch is turned on again in tab 2.**

| Tab | Blocking is now | What happens to it | Line in its panel |
| --- | --- | --- | --- |
| 1: example.org, ordinary window | on | not reloaded: waits for a reload | This page was loaded with blocking off. Reload it to block what it loads. |
| 2: example.org, ordinary window | on | reloaded |  |
| 3: example.com, ordinary window | on | not reloaded: not affected |  |
| 4: example.org, private window | on | not reloaded: not affected |  |

Kept in the profile: nothing.

**Case 3: the switch is turned off in tab 1, whose page is the answer to a form that was sent.**

| Tab | Blocking is now | What happens to it | Line in its panel |
| --- | --- | --- | --- |
| 1: example.org, ordinary window | off for this site | not reloaded: it would send the form again | Blocking is now off for this site. This page was not reloaded, because that would send your form again. |
| 2: example.org, ordinary window | off for this site | not reloaded: waits for a reload | This page was loaded with blocking on. Reload it to load what was blocked. |
| 3: example.com, ordinary window | on | not reloaded: not affected |  |
| 4: example.org, private window | off for this site | not reloaded: waits for a reload | This page was loaded with blocking on. Reload it to load what was blocked. |

Kept in the profile: example.org.

**Case 4: the switch is turned off in tab 1, whose page asks before it is left, and the person stays.**

| Tab | Blocking is now | What happens to it | Line in its panel |
| --- | --- | --- | --- |
| 1: example.org, ordinary window | off for this site | not reloaded: the person chose to stay | This page was loaded with blocking on. Reload it to load what was blocked. |
| 2: example.org, ordinary window | off for this site | not reloaded: waits for a reload | This page was loaded with blocking on. Reload it to load what was blocked. |
| 3: example.com, ordinary window | on | not reloaded: not affected |  |
| 4: example.org, private window | off for this site | not reloaded: waits for a reload | This page was loaded with blocking on. Reload it to load what was blocked. |

Kept in the profile: example.org.

**Case 5: the switch is turned off in tab 4, in a private window.**

| Tab | Blocking is now | What happens to it | Line in its panel |
| --- | --- | --- | --- |
| 1: example.org, ordinary window | on | not reloaded: not affected |  |
| 2: example.org, ordinary window | on | not reloaded: not affected |  |
| 3: example.com, ordinary window | on | not reloaded: not affected |  |
| 4: example.org, private window | off for this site | reloaded |  |

Kept in the profile: nothing. After the last private window is closed, blocking for example.org in a new private window is on.

## 8. The list behind "Show"

### 8.1 The rules

**SL1. It opens inside the panel.** "Show" replaces the panel's contents with the list, under the heading "Blocked on this page" and a "Back" button. It is not a new window or a tab.

**SL2. It is grouped by where the requests were going.** One row for each site name that blocked requests were addressed to, with the number of requests, the largest number first and equal numbers in the order of the alphabet. Above the rows, one sentence gives the sum: "11 requests to 3 sites were blocked on this page."

**SL3. Each row opens to show its addresses.** Under a site, each address that was asked for is listed once, with what it was for, and with the number of times if it was asked for more than once. The address is shown whole, with its scheme, and wraps; an address longer than four lines is cut at its end with `…`.

**SL4. Addresses are text, not links.** They cannot be opened by a click, so nobody visits a tracker by slipping. They can be selected and copied, and a "Copy list" button copies the whole list as plain text.

**SL5. Rows do not move while they are being read.** The list shows what had been blocked when it was opened. If more is blocked meanwhile, a line appears at the top, "3 more blocked since this list was opened.", with a button "Update list". The same rule holds the rows of the address field's suggestions still.

**SL6. It has an end.** At most 200 different addresses are kept for a page. Beyond that the count goes on and the list says how many it does not show: "and 312 more that are not listed". The 200 are a judgement; the aim is that a page cannot use up memory by asking for blocked things.

**SL7. It lives and dies with the page.** The list is kept in memory, for the document it belongs to. It is never written to disk and never sent. It goes into a report of #77 only if that report shows it to the person first and they send it.

**SL8. Why a request was blocked is shown if the blocker can say.** If the blocker names the list that led to a stop, the opened row shows it after each address: "by the list Example Tracking List". The interface works without it (SE2).

**SL9. Nothing can be changed from the list** (section 5.9).

**SL10. Empty states.** With nothing blocked there is no "Show" button, so the list is never opened empty.

### 8.2 An example

From the same model, for a page on which eleven requests were blocked:

```text
11 requests to 3 sites were blocked on this page.
tracker.example   6
    image   https://tracker.example/pixel.gif?n=1
    image   https://tracker.example/pixel.gif?n=2
    background request   https://tracker.example/collect   3 times
    connection   wss://live.tracker.example/socket
example.net   4
    script   https://ads.example.net/banner.js   2 times
    script   https://cdn.example.net/track.js
    frame   https://ads.example.net/frame.html
example.com   1
    script   https://stats.example.com/analytics.js
1 request to 1 site was blocked on this page.
```

The first sentence is the sum for that page, the indented lines are what an opened row shows, and the last line is the sum when one request was blocked.

### 8.3 Beside the other browsers

| What others do | Ours |
| --- | --- |
| Firefox: a "See All" button "to see what Firefox has blocked".[3] | By site (SL2). |
| Brave: "Click the number of blocked trackers to reveal a list of everything blocked by Brave on the current domain".[6] | "Show", beside the number. |
| uBlock Origin: a "More" button opens "a list with details about requests blocked and domains connected on the page".[8] | The same idea, read-only. |
| Edge: "Select Trackers to see which trackers the site uses and how many were blocked."[9] | The same information, by site. |

## 9. Keyboard, pointer and focus

### 9.1 Keys

The whole table of commands and keys is #73's. These rows go into it, with three commands that need names there: "Show site information", "Turn blocking off (or on) for this site", and "Clear this site's cookies and data". No key of its own is proposed for any of them here.

| Key | When | What it does |
| --- | --- | --- |
| Tab, Shift+Tab | In the toolbar | The button is reached in the toolbar's order: Back, Forward, Reload, the site button, the address field. From the address field, Shift+Tab reaches it in one press. |
| Enter, Space | Focus is on the site button | Open the panel; focus moves into it (SK1). If the panel is open, close it. |
| Tab, Shift+Tab | In the panel | Move to the next or the previous control of the panel, in the order they are drawn. From the last, Tab goes to the first. |
| Space, Enter | On the switch | Turn it (SW3). The W3C's pattern for a switch has Space, and Enter as an option.[14] |
| Enter, Space | On a button of the panel | Press it. |
| Escape | In the panel's first view | Close the panel. Focus returns to the site button.[15] |
| Escape | In the list of section 8, or the question of SD3 | Go back to the panel's first view. Focus returns to "Show", or to "Clear this site's cookies and data". |
| Down, Up, Home, End | In the list | Move between rows. |
| Right, Left | On a site's row in the list | Open and close its addresses. Enter and Space do both. |
| Ctrl+C | In the list | Copy the row that has focus. |
| F6 | The panel is open | Close the panel and move on to the page, as F6 does from the toolbar. |
| Ctrl+L, Alt+D | The panel is open | Close the panel and focus the address field ([section 7.1 of the address field](address-field.md#71-keys)). |

### 9.2 Focus

**SK1. Opening the panel moves focus into it, to its heading.** The heading is not a control, but it can hold focus, and it is where a screen reader should start reading. The W3C's guidance for a panel whose content has structure is to start on "a static element at the start of the content".[15] One press of Tab from there reaches the switch.

**SK2. While the panel is open, Tab stays inside it,** and Escape, F6 or a click outside lets the person out in one action. There is no trap.[1]

**SK3. Closing puts focus back on the site button,**[15] except when the person closed it by going somewhere else (F6, Ctrl+L, a click on another control).

**SK4. Focus is always visible, and never under the panel.**[1] The panel hangs below the toolbar, so the button that opened it stays in view.

**SK5. No control is greyed.** A thing that cannot be done here is either left out (SP4, SW7) or is a sentence that says why. A greyed control that cannot take focus is skipped by the keyboard and by screen readers, and explains nothing.

**SK6. Nothing in the panel acts on focus alone,** or after a time. The panel does not close by itself, and nothing in it has a time limit.

**SK7. A page cannot take focus out of the panel,** type into it, or close it, except by being replaced by a page of another site (SP3).

**SK8. All of this rests on focus that the interface keeps for itself.** In the toolkit as published, only text fields can hold the keyboard; [the route for screen readers](../accessibility-route.md#52-what-iced-does-not-give-us) found this, and counts keyboard focus for every control as a piece of work that is owed with or without a screen reader. The heading of SK1, which is not a control at all, needs the same piece.

### 9.3 Pointer

- A click outside the panel closes it and does nothing else: it is not passed on to the page or to the control under it, so a click meant to dismiss the panel cannot follow a link. This is a judgement.
- Every control of the panel is at least 24 pixels high, and rows preferably 32.[1] A click on the switch's label turns the switch.
- The "Remove" buttons, which stand close together when a site has several permissions, are each at least 24 by 24 pixels.[1]

## 10. What a screen reader announces

How the interface reaches a screen reader was the question of #72, and [its answer](../accessibility-route.md) reached `dev` on the day this was written: the interface describes itself as a tree of named, typed elements, written with the AccessKit library, beside the toolkit that draws it. This section says what that tree must hold for the button and the panel. The types are named as AccessKit names them: `Button`, `Dialog`, `Switch`, `Heading`, `Group`, `List`, `ListItem`, `Status` and `Tooltip` all exist there.[17]

Two things in that document matter here. It read, in the code of AccessKit's part for Windows, that an element's description is passed on to assistive tools as its full description, that being open or closed is passed on, and that a `Status` element is passed on as a region whose changes are announced ([its section 5.4](../accessibility-route.md#54-what-the-address-fields-specification-asks-of-it)); it did not look at `Dialog` or `Switch`. And pop-ups and tooltips are among the things its estimate does not cover, and pop-ups among those its trial did not try ([its section 5.3](../accessibility-route.md#53-the-work-and-its-size), and limit 8), and this panel is one.

What a particular screen reader says, and in what order, is its own business; the examples in quotation marks are what one would expect to hear, not what was heard.

**SA1. The button** has the type `Button`, the name **Site information**, and a description that states its state in full. The name never changes, so that it can be learned and asked for by voice. The description is the sentence about the connection, if the connection is not secure or the page is not from a site, and then the sentence about blocking:

| When | Sentence |
| --- | --- |
| not-encrypted | Not secure. The connection to this site is not encrypted. |
| this-computer | Not secure. The connection is not encrypted. This page comes from this computer. |
| unverified | Not secure. The site's certificate could not be checked. |
| weak | Not secure. The connection is encrypted with an outdated method. |
| A page that is not from a site | The first line of section 4.2 for its kind |
| Blocking on, nothing blocked | Blocking is on. |
| Blocking on | Blocking is on. 11 requests blocked on this page. |
| Blocking off for this site | Blocking is off for this site. |
| Blocking off for all sites | Blocking is off for all sites. |
| Blocking not working | Blocking is not working. |

The last column of the table in [section 3.4](#34-worked-examples) is this description for 25 pages. The button also says whether its panel is open. With the page of row 3 a screen reader has: Site information; button; "Blocking is on. 11 requests blocked on this page."; collapsed.

**SA2. The four sentences about a connection that is not secure are the ones the address field's description uses** (its rule A2), so that the field and the button never say different things about one page.

**SA3. The number and the words "Not secure" are not separate elements.** They are part of the button, and what they say is in its description.

**SA4. The panel** has the type `Dialog` and the name **Site information**. Its description is the first line about the connection and the sentence about blocking, so that the two most important facts are heard when it opens: "The connection is encrypted. Blocking is on. 11 requests blocked on this page." Focus is on the heading (SK1), whose text is the site name, of the type `Heading`. Each section is a `Group` with a name: "Connection", "Blocking", "What this site may do", "Site not working?", "Site data", "Settings". The line that names the protection mode and its button are in the group "Blocking" (changed by decision 3 of the UX direction).

**SA5. Nothing a person needs is in unfocusable text alone.** In an application, text that is not a control is passed over by the Tab key, and a person moving with Tab would never hear it. So each such sentence is also the description of the panel or of the control beside it:

| Text | Is also the description of |
| --- | --- |
| The two lines about the connection, and the certificate's line | The group "Connection", and the first line is in the panel's description |
| "Changing this reloads the page.", and the sentence for private windows | The switch |
| "11 requests blocked on this page" | The "Show" button, whose name is "Show what was blocked" |
| The line about a page loaded under the other setting | The "Reload" button beside it |
| "Protection mode: Privacy first" (or "User-friendly") (changed by decision 3 of the UX direction) | The "Change mode" button beside it; the button's name is "Change mode", which is the word that is drawn |
| What a permission is and how long it holds | Its "Remove" button, whose name is "Remove: Use your location" |
| The explanation in the question of SD3 | That view, which is read when it opens |

The names of "Show" and "Remove" begin with the word that is drawn, so that a person who speaks to the computer can say what they see.[1]

**SA6. The results of the person's own actions are announced without moving focus,** as elements of the type `Status`:[1]

| After | Said |
| --- | --- |
| Turning the switch off | Blocking is off for example.org. Reloading the page. |
| Turning the switch on | Blocking is on for example.org. Reloading the page. |
| Turning the switch where SW4 applies | Blocking is off for example.org. The page was not reloaded. |
| Clearing | Cookies and data cleared for example.org. |
| Clearing, if the cookie file could not be written or the disk has not answered | Cookies may not be cleared on the disk yet: free some disk space or close other programs that are using the browser's files, then clear again. |
| Removing a permission | Removed for example.org: Use your location. |
| Copying the list | List copied. |
| The panel closing because the page changed (SP3) | Site information closed. The page changed. |

**SA7. What the page does is not announced.** The count rising, the list growing, the button changing state because a link was followed: none of these speaks. The descriptions change silently and are heard the next time the person goes to the button. The address field already announces a new page.

**SA8. The switch** has the type `Switch`, the name "Block ads and trackers on this site", and the state on or off. The words "On" and "Off" that are drawn in it are its state, not part of its name.

**SA9. The list** of section 8 is a `List` with the name "Blocked on this page" and the sum of SL2 as its description. Each site's row is a `Button` that says whether it is open, with the name "tracker.example, 6 requests".[16] Each address is a `ListItem`: "image, https://tracker.example/pixel.gif?n=1", and "3 times" where that applies.

**SA10. The question of SD3** is read when it opens: its heading, then its explanation, then "Cancel, button", which has focus.

**SA11. The panel works in the system's high-contrast themes, at 200% text size, and at 100%, 150% and 200% scaling.** Text wraps and the panel scrolls; nothing overlaps.

None of this has been heard through a screen reader. The design leans on descriptions (SA1, SA4, SA5), and whether a screen reader says a description when focus arrives, or only when asked, is not known. If it does not, the state of the button has to move into its name, and the sentences of SA5 into the names of their controls. That is a thing to listen for in [the test by hand of the route for screen readers](../accessibility-route.md#8-what-a-person-has-to-try-by-hand). How much the button's description should say, and whether the panel's description helps or is noise, should be tried with people who use a screen reader, there or in the test of #81.

## 11. Tests

### 11.1 ST1: the tables of this document as unit tests

Every row of the table in [section 3.4](#34-worked-examples) is a test of the function that turns a page, a count and the settings into the button's shape, number, words and description. The table of [section 4.2](#42-the-words-about-the-connection) and the table of rows in [section 5.4](#54-blocking) are tests of the text module. Every row of [section 6.3](#63-worked-examples) is a test of the counter, fed with the events its row describes. The five cases of [section 7.3](#73-worked-examples) are tests of the switch, with tabs that record whether they were reloaded. The two rows of the mode table in section 5.4 are tests of the text module too (changed by decision 3 of the UX direction). A further check of the text module (changed by decision 4 of the UX direction): no string that the panel can show, announce or describe contains the word "donat", in any capitals (SP11). The tables are the test data; a row that the real code decides differently is a finding, and either the rule or the table is corrected in this document in the same pull request as the code.

### 11.2 ST2: the shapes without colour

For each of the four shapes, in the light, the dark and the high-contrast palette, at 100%, 150% and 200% scaling:

1. Draw the button, without number or words, and reduce the picture to two values: every pixel is either "drawn" or "not drawn".
2. For each pair of shapes, count the pixels that are drawn in one and not in the other. The test fails if that count is less than a fifth of the pixels drawn in the smaller of the two shapes. The fifth is a starting value: it has to be large enough that the bar of the struck-through shield counts as a difference at the smallest size, and SB2's description of the bar is written to make it so.
3. The contrast of each shape is that of the button's text on the button, which the script of #82 checks: a shape is drawn in that colour (issue #537).[1]

The test does not show that people can tell the shapes apart. That is for #81: a person is shown each shape in grey and asked what it means.

### 11.3 ST3: the count, the switch and the reload, in the window

In the window's self-check, with a stand-in blocker that stops every address containing `blocked-`, and test pages in the repository that ask for a known number of such addresses, from the page, from a frame and from a worker. Each test page puts a new random number in its title every time it runs, as the test pages of the minimal window do, so a reload can be told from no reload.

| Do | Must hold |
| --- | --- |
| Load a page that asks for three blocked addresses, one of them twice | The button shows the shield and `4`; the panel's row reads "4 requests blocked on this page" |
| Reload | The title's number changed; the count is 4 again, not 8 (SN3) |
| Open "Show" | Three addresses in the list, one marked "2 times" (SL3) |
| Open the same site in a second tab; in the first tab, turn the switch off | The first tab's title changed, the second's did not (SW3, SW5); both buttons show the struck-through shield; the second tab's panel has the line of section 5.4 |
| Look at the first tab | No number; "Nothing is blocked on this site."; the stand-in blocker was not asked (SE4) |
| Close the window and start again with the same profile | The site still shows the struck-through shield (SW6) |
| The same in a private window, then close it and read the list of sites where blocking is off, in the profile | The list is as it was before the private window was opened (SW6) |
| Turn the switch on a page that is the answer to a form sent with POST to a server the test runs on `127.0.0.1` | The server received the form once (SW4) |

### 11.4 ST4: opening the panel sends nothing

The method of [test T1 of the address field](address-field.md#91-t1-typing-with-default-settings-causes-no-network-request): the program is watched from outside while a script opens the panel on a page loaded from a file and on a page from the test's own server, opens "Show", goes back, and closes the panel. Once the test page has finished loading, the log must show no new network connection. The control is a run in which the script presses the switch, which reloads the page from the test's server and must show a connection.

### 11.5 ST5: keyboard

In the window's self-check: Ctrl+L, Shift+Tab, Enter. Focus must be on the panel's heading. Then Tab as many times as the panel has controls, plus one: focus must be on the first control again (SK2). Then Escape: the panel is closed and focus is on the site button (SK3). The page must have received no key.

### 11.6 ST6: names and types

Once the window builds the tree of [the route for screen readers](../accessibility-route.md): a test that reads the tree, as that document's probe prints it with `--dump-tree`, and compares the button, the panel, the switch and the "Show" button with SA1, SA4, SA5 and SA8, for rows 3, 5 and 6 of section 3.4.

### 11.7 ST7: clearing

A test page sets a cookie and writes to storage for the test's server on `127.0.0.1`; a second server on `127.0.0.2`, which is another host and so another site (SW1), does the same. After "Clear" for the first, confirmed: the first server receives no cookie on the reload, the second still does (SD1, SD2). After "Cancel": nothing changed (SD3).

## 12. What this needs from the browser's engine

The code of the engine was read on `dev` at commit `8f37086f70`, on 10 December 2026. It was read, not run, and only the files named were looked at, so "not found" means not found there.

| Needed for | What was found | What is missing |
| --- | --- | --- |
| SC1: the state of the connection that brought the document | The network code builds a record for each connection with a state of "insecure", "weak", "broken" or "secure", the certificate chain and more (`TlsSecurityInfo` and `TlsSecurityState` in `components/shared/net/lib.rs`, filled in `components/net/http_loader.rs`). | Nothing in the embedding interface (`components/servo/webview.rs`, `webview_delegate.rs`) hands it to the window. |
| SC2, SC8: certificates accepted in spite of an error | `CertificateErrorOverrideManager` in `components/net/connector.rs` keeps a list of them and can add to it. The engine can also be started with all certificate errors ignored. | A way for the window to ask whether the page on screen was loaded through such an exception, and to remove one. |
| SC6: no unencrypted parts on an encrypted page | `components/net/fetch/methods.rs` upgrades requests for images, audio and video and refuses the rest, following the W3C's steps. | Nothing, by reading. ST3 could add a page that tries. |
| SE1 to SE3: seeing and stopping each request | `WebViewDelegate::load_web_resource` is, by its own comment, "called for all resource loads associated with a `WebView`", and a second method of the same name on `ServoDelegate` covers loads that belong to no page, "such as those for service workers". The request carries its address, what it is for (`destination`), and whether it is the tab's own document (`is_for_main_frame`). The window can answer in the engine's place. | Not established: whether this happens before a cached copy is used; whether connections kept open (WebSocket) pass through it; whether it can be answered quickly enough for every request. (Changed with the blocker's lists, #222.) By reading, the first two are settled: the window is asked before a kept copy is used, and a connection kept open passes through it ([section 11 of the blocker's lists](../blocker-lists.md#11-what-this-needs-from-the-engine-and-the-window)); since issue #249 a field tells the window that a request opens such a connection (`keeps_connection_open` of `WebResourceRequest`, read on `dev` at commit `5ecec08616` and not run). Still not established: whether it can be answered quickly enough for every request. None of it was seen running. |
| SW3: reloading | `WebView::reload`. `WebViewDelegate::request_unload` asks the window before a document is left. | A way to learn that the document on screen is the answer to a form that was sent (SW4). |
| SN3: knowing when a document is replaced, and when one is brought back as it was | The window is told when the address, the loading state and the history change (`notify_url_changed`, `notify_load_status_changed`, `notify_history_changed`). | A way to tell a new document from an old one brought back. The description of the minimal window (pull request #64) says that Back may show the earlier page "as it was left, without running it again". |
| SD1, SD2, SD6: the site's data | `SiteDataManager` in `components/servo/site_data_manager.rs` lists the sites that have data and clears by site, where a site is "equivalent to an eTLD+1", which is the site name. | It knows four kinds of storage (cookies, the two kinds of web storage, and IndexedDB) and says that more "may be added in the future". It clears ordinary or private data, as the caller names it (SD7). The cache goes with the cookies of a site since #2869; by itself it can only be cleared whole (`NetworkManager::clear_cache`). No sizes. |
| Section 5.5 | `WebViewDelegate::request_permission`, and a list of thirteen kinds of permission. | For #76. |

## 13. Settings this specification needs

| Setting | Values | Default | Where a person changes it |
| --- | --- | --- | --- |
| `blocking.enabled` | on, off | on, in both protection modes (changed by decision 3 of the UX direction; the working decision of [#129](https://github.com/Preckster/project-sisu/issues/129) is that both modes block ads and trackers, and #129 settles what each mode sets) | Settings, Privacy and protection |
| The protection mode | User-friendly, Privacy first (the setting's name and storage are #129's; the panel only reads it) | none: the person chooses at installation, or at first start where there is no installer (changed by decision 3 of the UX direction) | Settings, Privacy and protection, which the panel's "Change mode" opens |
| `blocking.off_for_sites` | a list of site names | empty | The switch in the panel; a list in Settings, Privacy and protection, from which a site can be removed |

There is no setting for hiding the number on the button, for the order of the panel's sections, or for the size of the list. Each would be a thing to test and to explain; they can be added when someone needs them.

## 14. For the owner

**No decision is needed for this to be built.** Three things are worth knowing.

1. **The words are proposals.** Every sentence the panel shows is in sections 4.2 and 5. The tone of voice is the owner's by the UX direction; a change of words must not change what they state. In particular they must go on not calling any site "safe" (SC4).
2. **Decision 3 of the UX direction, how strict the browser is out of the box, is answered: there are two protection modes, User-friendly and Privacy first, chosen at installation** (changed by decision 3 of the UX direction). This note used to say the decision was open and what each of its three options (a), (b) and (c) would change here. That is withdrawn, together with the statement that the panel works under each option. What the answer changed in this document:

   | Before | Now |
   | --- | --- |
   | One protection, the same in every window, with no level to choose; a stricter mode "if there is one" in settings (section 5.9) | Two modes, chosen at installation and applying to every site and window; the panel does not switch them (5.4, 5.9) |
   | The panel said nothing about a mode | One line names the mode, with a button "Change mode" that opens the settings where it is switched (5.1, 5.4) |
   | `blocking.enabled` was "on, which is the recommendation"; the decision was the owner's | On in both modes; the setting for the mode itself is #129's (13) |
   | Option (b), clearing everything at every close, would add a sentence to the site's data section | Not added by this document. If #129 makes Privacy first clear site data when the browser closes, the sentence "What sites store is deleted when you close the browser." belongs in section 5.7 for that mode only, and #129 and #79 say so (follow-up 15) |
   | Option (c), asking at first run, gave a person who answered "no" the line "Blocking is turned off for all sites." | Withdrawn: the first-run question is the choice of mode (#129), not a yes or no to blocking. The line "Blocking is turned off for all sites." stays for a person who has turned blocking off in the settings |

   One thing in the panel is proposed here and is not the owner's answer: that it shows the mode at all, and where. It is one line, and it can be dropped without touching anything else.

3. **Whether a person may go on past a certificate warning at all** is a decision about security that belongs with #77, which specifies that warning. This document works either way: the kind of connection called "unverified" (SC2, SC8) exists only if the answer is yes. The safer answer is no; its cost is that a device at home with a certificate of its own making could then be reached only without encryption.

## 15. Proposed follow-ups

None has been filed.

1. **The minimal window (#55, pull request #64).** It shows the words "Not encrypted" beside the address; the address field's rule D4 and this document have "Not secure". It has no site button yet; the plain shape with a panel that says only what kind of page this is would be a first step that needs nothing from the blocker. *Done by issue #278: the site button is built, with the plain shape and the panel, and the words are "Not secure".*
2. **The browser's engine.** The gaps of section 12: the state of the connection and the certificate's issuer for the window; whether the page was loaded through a certificate exception, and a way to remove one; whether `load_web_resource` sees every request, before the cache, connections kept open included, and what asking a blocker there costs; (Changed with the blocker's lists, #222.) by reading, it does see them before the cache, connections kept open included (section 12), so what is left of this gap is seeing it run, and the cost; whether the document is the answer to a sent form; telling a new document from one brought back; clearing every kind of storage and the cache for one site, with ordinary and private data apart.
3. **The blocker.** Confirm the library and check the licences of the lists, as the roadmap already says. Decide whether parts of pages are hidden as well. Say what bringing the lists up to date sends, and when. Decide whether the blocker acts on what a file or a `data:` page loads.
4. **For #76, permission prompts:** the vocabulary of the rows of section 5.5 and what "Remove" forgets; the mark for a camera, microphone or location in use, within SB13; that a prompt takes the button before the panel does (SP9).
5. **For #77, the broken-site flow:** step 2 of "Site not working?"; whether the list of section 8 goes into a report; the certificate warning, and whether going on is offered at all (section 14, note 3); what a person sees if the tab's own document is ever blocked.
6. **For #78, the new tab page:** the total of SN7, in the same unit; what has to be kept to say "on 37 sites", and how that is cleared with the history.
7. **For #79, settings:** `blocking.enabled`, the list of sites where blocking is off, and the place that "Settings for all sites", "Open settings" and "Change mode" lead to; the control that switches the protection mode (changed by decision 3 of the UX direction).
8. **For #73, commands and keys:** the rows of section 9.1 and the three commands named there. *Done by issue #278: two of the three commands are in the table, with no key (note 8 of the commands page); "Clear this site's cookies and data" has no row: it is a button of the panel since issue #2876, and no command yet.*
9. **A view of the certificate,** and a sentence in the panel when the certificate was issued by an authority that was added on this computer and did not come with the browser.
10. **For #81, the usability test:** whether the line "Protection mode" in the panel is noticed and understood, and whether it helps a person with a site that does not work (changed by decision 3 of the UX direction); whether the shield is read as "the browser is blocking" or as "this site is safe" (SB7); whether the three shapes are told apart in grey; whether people expect the reload and lose work to it (section 7.2); whether "Show" is found; whether step 2 is understood as something that sends nothing by itself; SA1 and SA4 with people who use a screen reader.
11. **For #82, palette and sizes:** the four shapes and the number in the script that checks contrast; the icons themselves. *Done by issue #278: the role `shape` and the pair `shape_on_field` are in `palette.toml`, and the script checks them. Changed by issue #537: the shapes are Lucide's and are drawn in the colour of the button's text, so the role and the pair are gone and the pairs of button text measure them.*
12. **Pages from this computer.** Whether `http:` pages from `localhost` and `127.0.0.1` should carry "Not secure" (section 3.5). Dropping it would change example 23 of the address field's specification.
13. **Delete the model** in `docs/design/ux/site-button/model/` when the unit tests of section 11.1 exist. *Done by issue #278: the unit tests of `preck/shell/src/site.rs`, `site_button.rs`, `counter.rs`, `switch.rs`, `shapes.rs` (since issue #537 `icons.rs`) and `panel.rs` hold the tables.*
14. **For the accessibility layer** ([section 5.3 of the route for screen readers](../accessibility-route.md#53-the-work-and-its-size)): the elements of a pop-up panel, with the types of section 10, which its trial did not cover; keyboard focus on a heading (SK1, SK8); and one more step in its test by hand, on whether a screen reader says the button's description when focus arrives. *Done by issue #278 as far as a unit test and the Windows step can show: the panel is a dialog with a heading that can hold the keyboard, groups, a switch and a list; whether a screen reader says the description when focus arrives has not been tried with one.*
15. **For #129, the first-run screen (changed by decision 3 of the UX direction):** the names of the two modes as the panel shows them ("User-friendly", "Privacy first"); what each mode sets; whether the panel's line should say something when the person has changed individual settings away from the mode's values; and whether Privacy first, if it clears site data at close, adds a sentence to section 5.7 (note 2 of section 14).

## 16. Assumptions and limits

- **Nothing here has been built, and nobody has used it.** The tables of sections 3.4, 4.2, 5.4, 6.3, 7.3 and 8.2 come from a model in another language than the browser's. Section 11.1 exists to catch the differences.
- **Judgements, not findings:** the four shapes themselves (SB2, SB5) and that a tick would mislead (SB7); `99+` and once a second (SB4, SB9); that "Not secure" wins over "Blocking off" (SB3); 360 pixels (SP6); counting every attempt (SN5); that the switch does not run out (SW6); 200 addresses (SL6); that a click outside the panel is not passed on (section 9.3); a fifth of the pixels (ST2); the order of the panel's sections.
- **The mode line is a proposal, not a finding** (changed by decision 3 of the UX direction): that the panel should show the mode, in one line, and link to where it is switched, is the author's judgement about what helps a person with a broken site. The owner's decision is only that there are two modes. Nobody has been asked.
- **The reload on turning the switch follows Firefox,** on the strength of its maker's description, not of a test. Section 7.2 names what it risks.
- **The blocker does not exist yet.** Section 6.2 lists what is assumed of it. The fit with the library the roadmap names was read from its documentation, version 0.13.6, and not tried.
- **The engine's code was read, not run** (section 12).
- **No user of a screen reader, of a keyboard alone, of a high-contrast theme or of a screen without colour has been asked.**
- **The panel is a pop-up, and the trial of the route for screen readers did not try pop-ups.** Section 10 says what the tree must hold; that it can be made to hold it, and that a screen reader then reads it, has not been shown.
- **What other browsers do** is taken from their makers' pages, read on 10 December 2026, and from the record of what was seen that day ([observations.md](observations.md)). The browsers were not run again for this document. A statement about another browser is a statement about that day.
- **The sentences in quotation marks in section 10** are what a screen reader is expected to be given. None was heard.

## Sources

Each page was fetched on 10 December 2026. Under each is the wording this document relies on, copied from the page and compared with the page's text by a program before it was accepted. That check shows the words were on the page; whether they support what is said here is the author's reading. Source [17] is a list of names, and the lines under it are entries of that list.

<!-- sources: generated from the ledger -->

- [1] https://www.w3.org/TR/WCAG22 — W3C: Web Content Accessibility Guidelines (WCAG) 2.2
  - "Color is not used as the only visual means of conveying information"
  - "Visual information required to identify user interface components and states"
  - "The visual presentation of the following have a contrast ratio of at least 3:1 against adjacent color(s):"
  - "The visual presentation of text and images of text has a contrast ratio of at least 4.5:1"
  - "The size of the target for pointer inputs is at least 24 by 24 CSS pixels"
  - "Changing the setting of any user interface component does not automatically cause a change of context unless the user has been advised of the behavior before using the component."
  - "the name and role can be programmatically determined; states, properties, and values that can be set by the user can be programmatically set; and notification of changes to these items is available to user agents, including assistive technologies."
  - "status messages can be programmatically determined through role or properties such that they can be presented to the user by assistive technologies without receiving focus."
  - "Any keyboard operable user interface has a mode of operation where the keyboard focus indicator is visible."
  - "When a user interface component receives keyboard focus, the component is not entirely hidden due to author-created content."
  - "then focus can be moved away from that component using only a keyboard interface"
  - "that modify or delete user-controllable data in data storage systems"
  - "A mechanism is available for reviewing, confirming, and correcting information before finalizing the submission."
  - "Where receiving and then removing pointer hover or keyboard focus triggers additional content to become visible and then hidden, the following are true:"
  - "For any moving, blinking or scrolling information that (1) starts automatically, (2)"
  - "the name contains the text that is presented visually"
- [2] https://support.mozilla.org/en-US/kb/how-do-i-tell-if-my-connection-is-secure — Mozilla Support: How do I tell if my connection to a website is secure?
  - "Shield with a check mark"
  - "The connection between Firefox and the website is encrypted to prevent eavesdropping."
  - "with a red strike over it"
  - "You can click the shield icon and toggle the switch to turn protection back on for the site."
- [3] https://support.mozilla.org/en-US/kb/enhanced-tracking-protection-firefox-desktop — Mozilla Support: Enhanced Tracking Protection in Firefox for desktop
  - "The site will be added to your Enhanced Tracking Protection exception list, allowing trackers on it, and the page will reload automatically."
  - "The number shows how many trackers were blocked."
  - "the shield icon briefly animates and expands to show the number of trackers blocked"
  - "to see what Firefox has blocked."
  - "To see what’s been blocked on all sites over the past week, visit your Protections Dashboard."
- [4] https://support.google.com/chrome/answer/95617?hl=en — Google Chrome Help: Check if a site's connection is secure
  - "To check a site's security, to the left of the web address, check the security status symbol:"
  - "Even on secure sites, be careful with your personal information."
  - "The site doesn't use a private connection. Someone may be able to view and change the information you send and get through this site."
  - "Not secure: Proceed with caution. Site connection isn't private."
- [5] https://blog.chromium.org/2023/05/an-update-on-lock-icon.html — Chromium Blog: An Update on the Lock Icon (2 May 2023)
  - "we know that the lock icon does not indicate website trustworthiness"
  - "only 11% of study participants correctly understood the precise meaning of the lock icon"
  - "many users never understood that clicking the lock icon showed important information and controls"
  - "The new icon is scheduled to launch in Chrome 117"
- [6] https://support.brave.app/hc/en-us/articles/360022806212-How-do-I-use-Shields-while-browsing — Brave Help Center: How do I use Shields while browsing?
  - "the total number of page elements Brave has blocked on the site during this session"
  - "The block count for the site listed will reset every time you leave the site or the page is reloaded."
  - "Click the number of blocked trackers to reveal a list of everything blocked by Brave on the current domain"
- [7] https://brave.com/shields — Brave: Brave Shields
  - "By default, Brave Shields are on for every site you visit."
  - "Note that toggling Shields off will only disable for the particular site you’re viewing."
  - "If the site then works as expected, click the “Report a broken site” button"
- [8] https://github.com/gorhill/uBlock/wiki/Quick-guide:-popup-user-interface — GitHub: gorhill/uBlock wiki, Quick guide: popup user interface
  - "Click the large power button to turn off uBO for the current site"
  - "This will be remembered the next time you visit the site."
  - "Shows the number of blocked network requests on the current page."
  - "it will show you a list with details about requests blocked and domains connected on the page"
  - "After modifying the rules, you can quickly reload the page without leaving the popup by clicking on the reload button"
  - "you can also Ctrl-click to turn off uBO only for the current page"
- [9] https://support.microsoft.com/en-us/edge/learn-about-tracking-prevention-in-microsoft-edge — Microsoft Support: Learn about tracking prevention in Microsoft Edge
  - "In the Tracking prevention for this site, turn the toggle Off."
  - "Select Trackers to see which trackers the site uses and how many were blocked."
- [10] https://docs.rs/adblock/latest/adblock/blocker/struct.BlockerResult.html — docs.rs: adblock 0.13.6, struct BlockerResult
  - "Describes how a particular network request should be handled."
  - "Specifies what to load instead of the original request, rather than just blocking it outright."
  - "removeparam may remove URL parameters. If the original request URL was modified at all, the new version will be here."
  - "If debugging was not enabled (see crate::FilterSet::new), rule info will be limited."
  - "Should the request be blocked?"
- [11] https://docs.rs/adblock/latest/adblock/struct.Engine.html — docs.rs: adblock 0.13.6, struct Engine
  - "Use the Engine::check_network_request method to determine how to handle a network request."
  - "Call Engine::url_cosmetic_resources to determine what actions should be taken to prepare a particular page before it starts loading."
- [12] https://www.w3.org/TR/mixed-content — W3C: Mixed Content
  - "Mixed content that user agents are not already blocking should be autoupgraded to a secure transport."
  - "If the request cannot be autoupgraded, it will be blocked."
- [13] https://www.w3.org/TR/secure-contexts — W3C: Secure Contexts
  - "notations 127.0.0.0/8 or ::1/128 [RFC4632], return "Potentially Trustworthy"."
- [14] https://www.w3.org/WAI/ARIA/apg/patterns/switch — W3C WAI-ARIA Authoring Practices Guide: Switch Pattern
  - "it is critical the label on a switch does not change when its state changes"
  - "Space: When focus is on the switch, changes the state of the switch."
- [15] https://www.w3.org/WAI/ARIA/apg/patterns/dialog-modal — W3C WAI-ARIA Authoring Practices Guide: Dialog (Modal) Pattern
  - "When a dialog opens, focus moves to an element inside the dialog."
  - "to a static element at the start of the content and initially focus that element"
  - "it may be advisable to set focus on the least destructive action"
  - "Escape: Closes the dialog."
  - "When a dialog closes, focus returns to the element that invoked the dialog unless either:"
- [16] https://www.w3.org/WAI/ARIA/apg/patterns/disclosure — W3C WAI-ARIA Authoring Practices Guide: Disclosure (Show/Hide) Pattern
  - "When the content is visible, the element with role button has aria-expanded set to true."
- [17] https://docs.rs/accesskit/latest/accesskit/enum.Role.html — docs.rs: accesskit 0.25.2, enum Role
  - "Button = 18,"
  - "Dialog = 66,"
  - "Switch = 29,"
  - "Status = 116,"
  - "List = 24,"
  - "ListItem = 7,"
  - "Heading = 80,"
  - "Group = 78,"
  - "Tooltip = 128,"
- [18] https://support.mozilla.org/en-US/kb/site-information-panel — Mozilla Support: Site Information panel
  - "such as the issuer of a certificate for a secure connection"
  - "you will also see a Permissions icon"
- [19] https://support.mozilla.org/en-US/kb/clear-cookies-and-site-data-firefox — Mozilla Support: Clear cookies and site data in Firefox
  - "To delete cookies, site data, and temporary cached files and pages for a website you're currently visiting:"
  - "Click Clear cookies and site data."
- [20] https://support.google.com/chrome/answer/95647?hl=en — Google Chrome Help: Delete, allow and manage cookies in Chrome
  - "If you delete cookies, you may get signed out of sites that remember you."
- [21] https://support.google.com/chrome/answer/114662?hl=en — Google Chrome Help: Change site settings permissions
  - "To the left of the web address, select View site information"
  - "To protect your data, Chrome removes permissions from sites you haven't used recently."
- [22] https://www.nngroup.com/articles/ten-usability-heuristics — Nielsen Norman Group: 10 Usability Heuristics for User Interface Design
  - "The design should always keep users informed about what is going on, through appropriate feedback within a reasonable amount of time."
  - "They need a clearly marked "emergency exit" to leave the unwanted action without having to go through an extended process."
  - "Either eliminate error-prone conditions, or check for them and present users with a confirmation option before they commit to the action."
- [23] https://www.rfc-editor.org/rfc/rfc6761.txt — RFC 6761: Special-Use Domain Names
  - "Domain Name Reservation Considerations for Example Domains"

<!-- sources: end -->
